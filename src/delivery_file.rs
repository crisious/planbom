//! An observed delivery file and the authority to move that particular file.
//! No operation replaces a destination. A missing path is never a reservation.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Stamp {
    id: (u64, u64),
    modified: std::time::SystemTime,
    pub size: u64,
    pub crc: u32,
}

pub(super) struct Held {
    file: File,
    path: PathBuf,
    pub stamp: Stamp,
}

fn identify(file: &File) -> io::Result<(u64, u64)> {
    super::handle_id(file).ok_or_else(|| io::Error::other("파일 번호를 확인하지 못함"))
}

fn fingerprint(file: &mut File) -> io::Result<Stamp> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err(io::Error::other("일반 파일이 아니거나 읽기 전용임"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let modified = meta.modified()?;
    if meta.len() != bytes.len() as u64 || modified != file.metadata()?.modified()? {
        return Err(io::Error::other("읽는 도중 파일이 바뀜"));
    }
    Ok(Stamp {
        id: identify(file)?,
        modified,
        size: meta.len(),
        crc: crate::ziputil::crc32_ieee(&bytes),
    })
}

// Reject links in the relative part of the path, including the views directory.
pub(super) fn check_path(dir: &Path, name: &str) -> io::Result<()> {
    let mut path = dir.to_owned();
    for part in Path::new(name) {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                #[cfg(windows)]
                let linked = {
                    use std::os::windows::fs::MetadataExt;
                    m.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let linked = m.is_symlink();
                if linked {
                    return Err(io::Error::other(format!("연결된 경로 {}", path.display())));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

// This lightweight observation is made for *every* name before taking the
// journal. It is also the crash witness for names not covered by an older log.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Initial {
    Missing,
    Directory,
    Unavailable,
    File {
        id: (u64, u64),
        size: u64,
        modified: std::time::SystemTime,
        changed: i128,
        readonly: bool,
    },
}

impl Initial {
    fn from_file(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        if meta.is_dir() { return Ok(Self::Directory); }
        if !meta.is_file() { return Ok(Self::Unavailable); }
        #[cfg(windows)]
        let changed = win::change_time(file)? as i128;
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            meta.ctime() as i128 * 1_000_000_000 + meta.ctime_nsec() as i128
        };
        #[cfg(not(any(windows, unix)))]
        let changed = 0;
        Ok(Self::File {
            id: identify(file)?,
            size: meta.len(),
            modified: meta.modified()?,
            changed,
            readonly: meta.permissions().readonly(),
        })
    }

    pub fn observe(dir: &Path, name: &str) -> Self {
        if check_path(dir, name).is_err() { return Self::Unavailable; }
        let mut open = OpenOptions::new();
        open.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Query attributes only. Do not block an existing writer or follow links.
            open.access_mode(0x80).share_mode(7).custom_flags(0x0220_0000);
        }
        match open.open(dir.join(name)) {
            Ok(f) => Self::from_file(&f).unwrap_or(Self::Unavailable),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::Missing,
            Err(_) => Self::Unavailable,
        }
    }
}

/// No content IO until the whole set (including absences) is reserved.
pub(super) struct Reserved {
    file: File,
    path: PathBuf,
}

impl Reserved {
    pub fn initial(&self) -> io::Result<Initial> {
        Initial::from_file(&self.file)
    }

    pub fn read(mut self) -> io::Result<Held> {
        let stamp = fingerprint(&mut self.file)?;
        Ok(Held { file: self.file, path: self.path, stamp })
    }


    pub fn open(dir: &Path, name: &str) -> io::Result<Option<Self>> {
        check_path(dir, name)?;
        let path = dir.join(name);
        let mut open = OpenOptions::new();
        open.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // GENERIC_READ | DELETE, FILE_SHARE_READ, FILE_FLAG_OPEN_REPARSE_POINT.
            // A competing writer/deleter cannot open this object or already hold it.
            open.access_mode(0x8001_0000).share_mode(1).custom_flags(0x0020_0000);
        }
        let file = match open.open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        #[cfg(not(windows))]
        file.try_lock().map_err(io::Error::other)?;
        Ok(Some(Self { file, path }))
    }

}

impl Held {
    pub fn open(dir: &Path, name: &str) -> io::Result<Option<Self>> {
        Reserved::open(dir, name)?.map(Reserved::read).transpose()
    }

    pub fn stage(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<Stamp> {
        check_path(dir, name)?;
        let path = dir.join(name);
        if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
        let mut open = OpenOptions::new();
        open.create_new(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            open.share_mode(0);
        }
        let mut writer = open.open(&path)?;
        let id = identify(&writer)?;
        writer.write_all(bytes)?;
        writer.sync_all()?;
        // Windows finalizes LastWriteTime when the last writing handle closes.
        drop(writer);
        let staged = Self::open(dir, name)?.ok_or_else(|| io::Error::other("임시 파일이 사라짐"))?;
        if staged.stamp.id != id || staged.stamp.size != bytes.len() as u64
            || staged.stamp.crc != crate::ziputil::crc32_ieee(bytes) {
            return Err(io::Error::other("임시 파일이 바뀜"));
        }
        Ok(staged.stamp)
    }

    pub fn move_to(&mut self, dir: &Path, name: &str) -> io::Result<()> {
        check_path(dir, name)?;
        let dest = dir.join(name);
        #[cfg(windows)]
        win::rename(&self.file, &dest)?;
        #[cfg(not(windows))]
        {
            self.verify(&self.path.clone())?;
            // link(2) fails if a destination exists. Do not fall back to rename
            // across devices or when hard links are unsupported.
            fs::hard_link(&self.path, &dest)?;
            self.verify(&dest)?;
            self.detach()?;
        }
        self.path = dest;
        Ok(())
    }

    pub fn keep_copy(&mut self) -> io::Result<PathBuf> {
        use std::io::Seek;
        for k in 0.. {
            let mut path = self.path.as_os_str().to_owned();
            path.push(format!(".planbom-saved{k}"));
            let mut copy = match File::create_new(&path) {
                Ok(f) => f,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            self.file.rewind()?;
            io::copy(&mut self.file, &mut copy)?;
            copy.sync_all()?;
            return Ok(path.into());
        }
        unreachable!()
    }

    pub fn discard(mut self) -> io::Result<()> {
        #[cfg(windows)]
        return win::delete(&mut self.file);
        #[cfg(not(windows))]
        self.detach()
    }

    #[cfg(not(windows))]
    fn verify(&mut self, path: &Path) -> io::Result<()> {
        use std::io::Seek;
        self.file.rewind()?;
        if super::file_id(path) != Some(self.stamp.id) || fingerprint(&mut self.file)? != self.stamp {
            return Err(io::Error::other(format!("변경된 파일 보존 {}", path.display())));
        }
        Ok(())
    }

    // POSIX advisory locks cannot stop unrelated editors. Move the name out of
    // circulation first, then check what was actually taken before unlinking.
    #[cfg(not(windows))]
    fn detach(&mut self) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        let private = self.path.with_extension(format!("planbom-hold-{}-{}",
            std::process::id(), self.stamp.id.1));
        builder.create(&private)?;
        let held = private.join("held");
        let result = (|| {
            fs::rename(&self.path, &held)?;
            if let Err(e) = self.verify(&held) {
                let _ = fs::hard_link(&held, &self.path);
                return Err(io::Error::other(format!("{e} ({})", held.display())));
            }
            fs::remove_file(&held)
        })();
        let _ = fs::remove_dir(private);
        result
    }
}

#[cfg(windows)]
pub(super) mod win {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: *mut c_void, class: u32, info: *mut c_void, len: u32) -> i32;
    }


    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: *mut c_void, class: u32, info: *mut c_void, len: u32) -> i32;
    }

    // FILE_BASIC_INFO includes ChangeTime, independent of a user-supplied
    // LastWriteTime. No content access is necessary.
    pub fn change_time(file: &File) -> io::Result<i64> {
        let mut basic = [0i64; 5];
        // SAFETY: FILE_BASIC_INFO has four LARGE_INTEGERs and a DWORD, padded
        // to 40 bytes. The array is aligned and lives for the entire call.
        let ok = unsafe {
            GetFileInformationByHandleEx(file.as_raw_handle(), 0, basic.as_mut_ptr().cast(), 40)
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(basic[3]) }
    }

    // Claim the directory before watching it. Otherwise a competing PlanBOM
    // run can create and remove the journal during our first pass, leaving a
    // spurious persistent conflict even though it finished normally. The event
    // lives only while a process has a handle, including on abrupt termination.
    pub fn claim(dir: &Path) -> io::Result<Option<std::os::windows::io::OwnedHandle>> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateEventW(sa: *mut c_void, manual: i32, signaled: i32, name: *const u16) -> *mut c_void;
        }
        let (volume, index) = super::super::file_id(dir)
            .ok_or_else(|| io::Error::other("출력 폴더 번호를 확인하지 못함"))?;
        let name: Vec<_> = format!(r"Local\PlanBOM-delivery-{volume}-{index}")
            .encode_utf16().chain([0]).collect();
        // SAFETY: default security attributes and a live nul-terminated name.
        let raw = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, name.as_ptr()) };
        let status = io::Error::last_os_error();
        if raw.is_null() { return Err(status); }
        // SAFETY: a successful CreateEventW gives us one handle to close.
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        if status.raw_os_error() == Some(183) { return Ok(None); }
        Ok(Some(event))
    }

    // ReadDirectoryChangesW keeps a queue on the directory handle between
    // reads. Drain every completed batch, including changes behind an unrelated
    // notification. One outstanding request, private handle and pinned storage.
    #[repr(C)]
    #[derive(Default)]
    struct Overlapped {
        internal: usize,
        high: usize,
        offset: [u32; 2],
        event: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn ReadDirectoryChangesW(dir: *mut c_void, buffer: *mut u32, len: u32, subtree: i32,
            filter: u32, bytes: *mut u32, op: *mut Overlapped, callback: *mut c_void) -> i32;
        fn GetOverlappedResult(dir: *mut c_void, op: *mut Overlapped, bytes: *mut u32, wait: i32) -> i32;
        fn CancelIoEx(dir: *mut c_void, op: *mut Overlapped) -> i32;
    }

    pub struct Watch {
        dir: File,
        buffer: Box<[u32]>,
        op: Box<Overlapped>,
        pending: bool,
    }

    impl Watch {
        pub fn start(dir: &Path) -> io::Result<Self> {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_LIST_DIRECTORY, FILE_FLAG_OVERLAPPED | FILE_FLAG_BACKUP_SEMANTICS.
            let dir = OpenOptions::new().access_mode(1).share_mode(7)
                .custom_flags(0x4200_0000).open(dir)?;
            let mut watch = Self {
                dir, buffer: vec![0; 16384].into_boxed_slice(),
                op: Box::default(), pending: false,
            };
            watch.request()?;
            Ok(watch)
        }

        fn request(&mut self) -> io::Result<()> {
            *self.op = Overlapped::default();
            // SAFETY: DWORD-aligned buffer and OVERLAPPED stay allocated until
            // completion, including on early returns (Drop cancels and waits).
            let ok = unsafe {
                ReadDirectoryChangesW(self.dir.as_raw_handle(), self.buffer.as_mut_ptr(),
                    (self.buffer.len()*4) as u32, 1, 0x5f, std::ptr::null_mut(),
                    &mut *self.op, std::ptr::null_mut())
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(997) { return Err(err); }
            }
            self.pending = true;
            Ok(())
        }

        fn finish(&mut self) -> io::Result<Option<usize>> {
            let mut bytes = 0;
            let dir = self.dir.as_raw_handle();
            // SAFETY: the only request on this handle. A completion racing
            // cancellation must be inspected, not silently discarded.
            unsafe {
                if GetOverlappedResult(dir, &mut *self.op, &mut bytes, 0) == 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(996) {
                        self.pending = false;
                        return Err(err);
                    }
                    CancelIoEx(dir, &mut *self.op);
                    let ok = GetOverlappedResult(dir, &mut *self.op, &mut bytes, 1);
                    self.pending = false;
                    if ok == 0 {
                        let e = io::Error::last_os_error();
                        return if e.raw_os_error() == Some(995) { Ok(None) } else { Err(e) };
                    }
                }
            }
            self.pending = false;
            Ok(Some(bytes as usize))
        }

        fn relevant(&self, bytes: usize, root: &Path, opening: &super::super::Opening) -> bool {
            // A zero byte result means the OS lost the names (overflow).
            if bytes == 0 || bytes > self.buffer.len()*4 { return true; }
            let mut pos = 0;
            while pos + 12 <= bytes {
                let record = &self.buffer[pos/4..];
                let next = record[0] as usize;
                let len = record[2] as usize;
                if len == 0 || len % 2 != 0 || len > bytes - pos - 12 { return true; }
                // SAFETY: the counted UTF-16 name lies in this completed record.
                let units = unsafe { std::slice::from_raw_parts(record[3..].as_ptr().cast::<u16>(), len/2) };
                let Ok(raw) = String::from_utf16(units) else { return true };
                let name = raw.replace('\\', "/").to_ascii_lowercase();
                // The exclusive begin file is the only entry we create while watching.
                if name != super::super::BEGIN_FILE {
                    if name.contains('~') || name.starts_with(".planbom-write.")
                        || name.contains(".planbom-") || opening.keys().map(String::as_str)
                            .chain(super::super::DELIVERY_FILE_NAMES)
                            .any(|n| n.eq_ignore_ascii_case(&name) || n.starts_with(&format!("{name}/"))) {
                        return true;
                    }
                    // A note that is actually a hard link to a delivery is relevant.
                    if let Some(id) = super::super::file_id(&root.join(&raw)) {
                        if opening.values().any(|s| matches!(s, Initial::File { id: f, .. } if *f == id)) {
                            return true;
                        }
                    }
                }
                if next == 0 { return false; }
                if next < 12+len || next % 4 != 0 || next > bytes-pos { return true; }
                pos += next;
            }
            true
        }

        pub fn changed(mut self, root: &Path, opening: &super::super::Opening) -> bool {
            for _ in 0..64 {
                match self.finish() {
                    Ok(None) => return false,
                    Ok(Some(n)) if !self.relevant(n, root, opening) => {}
                    _ => return true,
                }
                if self.request().is_err() { return true; }
            }
            true // no quiet boundary, including a sustained notification flood
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            if self.pending { let _ = self.finish(); }
        }
    }


    pub fn delete(file: &mut File) -> io::Result<()> {
        let mut delete = 1u8;
        // SAFETY: FileDispositionInfo takes a FILE_DISPOSITION_INFO (one BOOLEAN).
        let ok = unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&mut delete as *mut u8).cast(), 1) };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    pub fn rename(file: &File, dest: &Path) -> io::Result<()> {
        #[repr(C)]
        struct Rename {
            replace: u32,
            root: usize,
            bytes: u32,
            name: [u16; 1],
        }
        let full = std::path::absolute(dest)?;
        let wide: Vec<u16> = full.as_os_str().encode_wide().collect();
        let bytes = std::mem::size_of_val(wide.as_slice());
        let len = std::mem::size_of::<Rename>() + bytes;
        let mut buf = vec![0usize; len.div_ceil(std::mem::size_of::<usize>())];
        let info = buf.as_mut_ptr().cast::<Rename>();
        // SAFETY: word-aligned FILE_RENAME_INFO with room for the full UTF-16
        // tail and a trailing zero. ReplaceIfExists and RootDirectory stay zero.
        let ok = unsafe {
            (*info).bytes = bytes as u32;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), std::ptr::addr_of_mut!((*info).name).cast(), wide.len());
            SetFileInformationByHandle(file.as_raw_handle(), 3, info.cast(), len as u32)
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}
