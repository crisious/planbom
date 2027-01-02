//! Pure Rust shared Stored ZIP packager, the one ZIP reader and IEEE 802.3 CRC-32 helper.
//!
//! Zero external dependencies; compatible with both desktop and `wasm32` targets.

/// Computes IEEE 802.3 CRC-32 (polynomial `0xEDB88320`).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Stage 5 O11: limits for a ZIP read from outside (a BCF file, a test archive).
/// These are design defaults of PlanBOM, not values from the ZIP format: 10,000 entries,
/// 64 MiB for one unpacked entry and 256 MiB for all of them together.
pub const MAX_ENTRIES: usize = 10_000;
/// See [`MAX_ENTRIES`]: design default, not a ZIP format value.
pub const MAX_ENTRY: usize = 64 * 1024 * 1024;
/// See [`MAX_ENTRIES`]: design default, not a ZIP format value.
pub const MAX_TOTAL: usize = 256 * 1024 * 1024;

/// A time for the ZIP headers (MS-DOS date and time, 2-second steps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZipTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl ZipTime {
    /// The UTC time of `secs` seconds since 1970.
    pub fn from_unix(secs: i64) -> ZipTime {
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        // civil from days (Howard Hinnant)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
        let year = yoe + era * 400 + i64::from(month <= 2);
        ZipTime {
            year: year.clamp(0, 9999) as u16,
            month,
            day,
            hour: (rem / 3600) as u8,
            minute: (rem / 60 % 60) as u8,
            second: (rem % 60) as u8,
        }
    }

    /// `YYYY-MM-DDTHH:MM:SS` (what follows is ignored); `None` if it is not that.
    pub fn from_iso(s: &str) -> Option<ZipTime> {
        let b = s.as_bytes();
        let num = |a: usize, n: usize| -> Option<u16> { std::str::from_utf8(b.get(a..a + n)?).ok()?.parse().ok() };
        if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
            return None;
        }
        let t = ZipTime {
            year: num(0, 4)?,
            month: num(5, 2)? as u8,
            day: num(8, 2)? as u8,
            hour: num(11, 2)? as u8,
            minute: num(14, 2)? as u8,
            second: num(17, 2)? as u8,
        };
        // fix-5a2 10: no second 60 (the DOS field holds 0 to 29 two-second steps) and no
        // day the month does not have (31 February)
        ((1..=12).contains(&t.month) && (1..=days_in_month(t.year, t.month)).contains(&t.day) && t.hour < 24 && t.minute < 60 && t.second < 60).then_some(t)
    }

    /// `(date, time)` as the headers keep them. Outside 1980-2107: 1980-01-01 00:00.
    pub fn dos(self) -> (u16, u16) {
        if !(1980..=2107).contains(&self.year) {
            return (33, 0);
        }
        let date = ((self.year - 1980) << 9) | (u16::from(self.month) << 5) | u16::from(self.day);
        let time = (u16::from(self.hour) << 11) | (u16::from(self.minute) << 5) | u16::from(self.second / 2);
        (date, time)
    }
}

/// Days of `month` (1 to 12) in `year` (Gregorian).
fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Builds an uncompressed (Stored, method=0) ZIP archive from `(path, bytes)` entries.
/// Stage 5 O11: a name that is not ASCII sets the UTF-8 flag (bit 11) in both headers;
/// `when` is written as the entries' time (without it: 1980-01-01, date 33 and time 0).
/// A size, an offset or a count the plain ZIP format cannot hold is an error (no ZIP64).
pub fn build_stored_zip(entries: &[(&str, &[u8])], when: Option<ZipTime>) -> Result<Vec<u8>, String> {
    // fix-5a2 10: what the readers refuse is not written either
    let mut names = std::collections::HashSet::new();
    for &(name, _) in entries {
        if name.is_empty() || unsafe_name(name) {
            return Err(format!("ZIP에 쓸 수 없는 이름 (빈 이름, `..`, 절대 경로): {}", crate::p21::clip(name)));
        }
        if !names.insert(name.replace('\\', "/")) {
            return Err(format!("같은 이름을 ZIP에 두 번 쓸 수 없음: {}", crate::p21::clip(name)));
        }
    }
    stored_zip_bytes(entries, when)
}

/// [`build_stored_zip`] without the name checks: tests use it to make the broken archives
/// the readers must refuse.
pub(crate) fn stored_zip_bytes(entries: &[(&str, &[u8])], when: Option<ZipTime>) -> Result<Vec<u8>, String> {
    let (date, time) = when.map_or((33, 0), ZipTime::dos);
    let mut out = Vec::new();
    let mut central = Vec::new();
    let u32_of = |v: usize, what: &str| -> Result<u32, String> {
        u32::try_from(v).ok().filter(|&x| x != u32::MAX).ok_or_else(|| format!("ZIP에 담을 수 없는 {what} ({v}): ZIP64는 지원하지 않음"))
    };
    if entries.len() >= 0xFFFF {
        return Err(format!("ZIP 항목이 너무 많음 ({}개): ZIP64는 지원하지 않음", entries.len()));
    }

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| format!("ZIP 항목 이름이 너무 김 ({}바이트)", name_bytes.len()))?;
        let flags: u16 = if name.is_ascii() { 0 } else { 0x0800 };
        let crc = crc32_ieee(data);
        let size = u32_of(data.len(), "항목 크기")?;
        let offset = u32_of(out.len(), "항목 위치")?;

        // Local File Header (0x04034b50)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // method: Stored (0)
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central Directory File Header (0x02014b50)
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&flags.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // method: Stored (0)
        central.extend_from_slice(&time.to_le_bytes());
        central.extend_from_slice(&date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal file attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external file attrs
        central.extend_from_slice(&offset.to_le_bytes()); // local header offset
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32_of(out.len(), "목록 위치")?;
    let cd_size = u32_of(central.len(), "목록 크기")?;
    let count = entries.len() as u16; // checked above
    out.extend_from_slice(&central);

    // End of Central Directory Record (0x06054b50)
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // central dir start disk
    out.extend_from_slice(&count.to_le_bytes()); // entries on this disk
    out.extend_from_slice(&count.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length

    Ok(out)
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    bytes
        .get(off..off.checked_add(2)?)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    bytes
        .get(off..off.checked_add(4)?)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// One entry of the central directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub flags: u16,
    pub method: u16,
    pub crc: u32,
    pub comp_size: usize,
    pub size: usize,
    pub local_offset: usize,
}

impl ZipEntry {
    fn is_dir(&self) -> bool {
        self.name.ends_with('/') || self.name.ends_with('\\')
    }
}

/// A name that could leave the folder it is unpacked into: `..`, a leading slash or a drive.
fn unsafe_name(name: &str) -> bool {
    let n = name.replace('\\', "/");
    n.starts_with('/') || n.as_bytes().get(1) == Some(&b':') || n.split('/').any(|p| p == "..")
}

/// Stage 5 O11: the one reader of the end record and the central directory, for listing
/// and unpacking. An encrypted entry is read here (and refused when unpacked); ZIP64
/// markers, split archives and more than [`MAX_ENTRIES`] entries are errors.
///
/// fix-5a2 10: which end record. Every record found in the last 64 KiB is a candidate:
/// first those whose comment reaches exactly to the end, lowest first (an end record
/// inside another one's comment is comment text), then the others from the end. The first
/// whose directory reads and whose local records all check (signature, the same name, in
/// the file) is taken; if
/// none does, the first whose directory reads; else the first candidate's error.
pub fn read_central(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if data.is_empty() {
        return Err("빈 파일입니다. ZIP이 아닙니다.".to_string());
    }
    if data.len() < 22 {
        return Err("ZIP 데이터가 너무 짧습니다.".to_string());
    }
    let search_start = data.len().saturating_sub(22 + 65_535);
    let mut exact = Vec::new();
    let mut other = Vec::new();
    let mut i = data.len() - 22;
    loop {
        if read_u32_le(data, i) == Some(0x0605_4b50) {
            let comment = read_u16_le(data, i + 20).unwrap_or(0) as usize;
            if (i + 22).checked_add(comment) == Some(data.len()) {
                exact.push(i);
            } else {
                other.push(i);
            }
        }
        if i == search_start {
            break;
        }
        i -= 1;
    }
    exact.reverse();
    let candidates: Vec<usize> = exact.into_iter().chain(other).collect();
    if candidates.is_empty() {
        return Err("ZIP 끝 기록(EOCD)을 찾을 수 없습니다. 잘렸거나 ZIP이 아닙니다.".to_string());
    }
    let mut first_err = None;
    let mut readable = None;
    for &eocd in &candidates {
        match directory_at(data, eocd) {
            Ok(entries) => {
                // fix-5a2 10: a directory whose every local record is there, under the same
                // name, wins over one that only parses (a false end record in a comment)
                if entries.iter().all(|e| e.is_dir() || local_data(data, e).is_ok()) {
                    return Ok(entries);
                }
                readable.get_or_insert(entries);
            }
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    readable.ok_or_else(|| first_err.unwrap_or_default())
}

/// The central directory an end record at `eocd` points to.
fn directory_at(data: &[u8], eocd: usize) -> Result<Vec<ZipEntry>, String> {
    let field16 = |off: usize| read_u16_le(data, eocd + off).ok_or_else(|| "ZIP 끝 기록이 잘렸습니다.".to_string());
    let field32 = |off: usize| read_u32_le(data, eocd + off).ok_or_else(|| "ZIP 끝 기록이 잘렸습니다.".to_string());
    let (disk, cd_disk, here, total) = (field16(4)?, field16(6)?, field16(8)?, field16(10)?);
    let (cd_size, cd_offset) = (field32(12)?, field32(16)?);
    if here == 0xFFFF || total == 0xFFFF || cd_size == u32::MAX || cd_offset == u32::MAX {
        return Err("ZIP64는 지원하지 않음".to_string());
    }
    if disk != 0 || cd_disk != 0 || here != total {
        return Err("여러 조각으로 나뉜 ZIP은 지원하지 않음".to_string());
    }
    let total = total as usize;
    if total > MAX_ENTRIES {
        return Err(format!("ZIP 항목이 {total}개로 한도 {MAX_ENTRIES}개를 넘음"));
    }
    let mut out = Vec::with_capacity(total);
    let mut pos = cd_offset as usize;
    for n in 0..total {
        let bad = |what: &str| format!("ZIP 목록 {}번째 항목: {what}", n + 1);
        if read_u32_le(data, pos) != Some(0x0201_4b50) {
            return Err(bad("목록 시그니처가 없습니다(잘렸거나 위치가 틀림)"));
        }
        let u16_at = |off: usize| read_u16_le(data, pos + off).ok_or_else(|| bad("목록이 잘렸습니다"));
        let u32_at = |off: usize| read_u32_le(data, pos + off).ok_or_else(|| bad("목록이 잘렸습니다"));
        let flags = u16_at(8)?;
        let method = u16_at(10)?;
        let crc = u32_at(16)?;
        let comp_size = u32_at(20)?;
        let size = u32_at(24)?;
        let name_len = u16_at(28)? as usize;
        let extra_len = u16_at(30)? as usize;
        let comment_len = u16_at(32)? as usize;
        let local_offset = u32_at(42)?;
        if comp_size == u32::MAX || size == u32::MAX || local_offset == u32::MAX {
            return Err("ZIP64는 지원하지 않음".to_string());
        }
        let name_start = pos + 46;
        let name_end = name_start.checked_add(name_len).ok_or_else(|| bad("이름 범위가 넘칩니다"))?;
        let name_bytes = data.get(name_start..name_end).ok_or_else(|| bad("이름 범위가 ZIP 크기를 벗어납니다"))?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        out.push(ZipEntry { name, flags, method, crc, comp_size: comp_size as usize, size: size as usize, local_offset: local_offset as usize });
        pos = name_end
            .checked_add(extra_len)
            .and_then(|p| p.checked_add(comment_len))
            .ok_or_else(|| bad("목록 범위가 넘칩니다"))?;
    }
    Ok(out)
}

/// Lists entries in a ZIP archive as `(name, uncompressed_size, crc32)`.
pub fn list_zip_entries(zip_bytes: &[u8]) -> Result<Vec<(String, usize, u32)>, String> {
    Ok(read_central(zip_bytes)?.into_iter().map(|e| (e.name, e.size, e.crc)).collect())
}

/// Where an entry's data lies: after its local record, which must have the local
/// signature and (fix-5a2 10) the same name as the directory.
fn local_data(data: &[u8], e: &ZipEntry) -> Result<(usize, usize), String> {
    let name = &crate::p21::clip(&e.name);
    let lo = e.local_offset;
    if read_u32_le(data, lo) != Some(0x0403_4b50) {
        return Err(format!("잘못된 Local File Header 시그니처: {name}"));
    }
    let lf_name_len = read_u16_le(data, lo + 26).ok_or_else(|| format!("Local 머리말이 잘렸습니다: {name}"))? as usize;
    let lf_extra_len = read_u16_le(data, lo + 28).ok_or_else(|| format!("Local 머리말이 잘렸습니다: {name}"))? as usize;
    let local_name = data.get(lo + 30..lo + 30 + lf_name_len).ok_or_else(|| format!("Local 머리말이 잘렸습니다: {name}"))?;
    if String::from_utf8_lossy(local_name) != e.name {
        return Err(format!("Local 머리말의 이름({})이 목록의 이름과 다름: {name}", crate::p21::clip(&String::from_utf8_lossy(local_name))));
    }
    let data_start = lo
        .checked_add(30 + lf_name_len + lf_extra_len)
        .ok_or_else(|| "ZIP 데이터 범위 오버플로".to_string())?;
    let data_end = data_start
        .checked_add(e.comp_size)
        .ok_or_else(|| "ZIP 데이터 범위 오버플로".to_string())?;
    if data_end > data.len() {
        return Err(format!("데이터 범위가 ZIP 크기를 벗어납니다(잘린 ZIP): {name}"));
    }
    Ok((data_start, data_end))
}

/// fix-5a2 F3: the entries (indexes) whose local record and data start inside the record
/// or data of another entry (the same local record given twice, or two that overlap).
/// The first of the file keeps it.
fn overlapping(data: &[u8], entries: &[ZipEntry]) -> std::collections::HashSet<usize> {
    let mut spans: Vec<(usize, usize, usize)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.is_dir())
        .filter_map(|(i, e)| local_data(data, e).ok().map(|(_, end)| (e.local_offset, end, i)))
        .collect();
    spans.sort();
    let mut out = std::collections::HashSet::new();
    let mut reach = 0usize;
    for (k, &(lo, end, i)) in spans.iter().enumerate() {
        if k > 0 && lo < reach {
            out.insert(i);
        }
        reach = reach.max(end);
    }
    out
}

/// Unpack one entry: Stored or Deflate, never more than the size its header gives plus
/// one byte (fix-5a2 F3: the read stops there, not at [`MAX_ENTRY`]), and the CRC it
/// gives. `inflated` counts the bytes produced, also when the entry fails.
fn extract_entry(data: &[u8], e: &ZipEntry, inflated: &mut usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    // 5A-1 review B8: an entry name is file text; messages show it clipped.
    let name = &crate::p21::clip(&e.name);
    if e.flags & 1 != 0 {
        return Err(format!("암호가 걸린 ZIP 항목은 풀 수 없음: {name}"));
    }
    if e.size > MAX_ENTRY {
        return Err(format!("항목 크기 {}바이트가 한도 {MAX_ENTRY}바이트를 넘음: {name}", e.size));
    }
    let (data_start, data_end) = local_data(data, e)?;
    let compressed = &data[data_start..data_end];

    let extracted = match e.method {
        0 => {
            *inflated += compressed.len();
            compressed.to_vec()
        }
        8 => {
            let mut buf = Vec::with_capacity(e.size);
            let r = flate2::read::DeflateDecoder::new(compressed).take(e.size as u64 + 1).read_to_end(&mut buf);
            *inflated += buf.len();
            r.map_err(|err| format!("Deflate 압축 해제 실패 ({name}): {err}"))?;
            buf
        }
        m => return Err(format!("지원하지 않는 ZIP 압축 방식 ({m}): {name}")),
    };
    if extracted.len() != e.size {
        return Err(if extracted.len() > e.size {
            format!("푼 크기가 머리말의 크기 {}바이트를 넘음: {name}", e.size)
        } else {
            format!("머리말의 크기 {}바이트와 푼 크기 {}바이트가 다름: {name}", e.size, extracted.len())
        });
    }
    let actual_crc = crc32_ieee(&extracted);
    if actual_crc != e.crc {
        return Err(format!(
            "CRC-32 불일치 ({name}): expected {:#010x}, got {actual_crc:#010x}", e.crc
        ));
    }
    Ok(extracted)
}

/// Extracts all non-directory entries from a ZIP archive into `(name, uncompressed_bytes)`.
/// Supports Stored (method=0) and Deflate (method=8) compression with IEEE CRC-32 verification.
/// Stage 5 O11: strict. Any entry it cannot unpack, a name given twice, a name with `..` or
/// an absolute path, or more than [`MAX_TOTAL`] bytes in all is an error.
pub fn extract_zip_entries(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    extract_within(data, MAX_TOTAL)
}

fn extract_within(data: &[u8], max_total: usize) -> Result<Vec<(String, Vec<u8>)>, String> {
    let entries = read_central(data)?;
    let mut seen = std::collections::HashSet::new();
    let mut total = 0usize;
    for e in entries.iter().filter(|e| !e.is_dir()) {
        if unsafe_name(&e.name) {
            return Err(format!("안전하지 않은 경로의 ZIP 항목: {}", crate::p21::clip(&e.name)));
        }
        if !seen.insert(e.name.as_str()) {
            return Err(format!("같은 이름의 ZIP 항목이 두 번 있음: {}", crate::p21::clip(&e.name)));
        }
        total = total.saturating_add(e.size);
        if total > max_total {
            return Err(format!("푼 크기의 합이 한도 {max_total}바이트를 넘음"));
        }
    }
    if let Some(i) = overlapping(data, &entries).into_iter().min() {
        return Err(format!("ZIP 항목이 다른 항목과 같은 자료를 가리키거나 겹침: {}", crate::p21::clip(&entries[i].name)));
    }
    let mut out = Vec::with_capacity(seen.len());
    let mut inflated = 0;
    for e in entries.iter().filter(|e| !e.is_dir()) {
        out.push((e.name.clone(), extract_entry(data, e, &mut inflated)?));
    }
    Ok(out)
}

/// Stage 5 O11: unpack only the entries `want` asks for. An entry that cannot be unpacked,
/// a `..` or absolute name and a second entry of the same name (the first is kept) are
/// left out with a warning; so is whatever would go over [`MAX_TOTAL`]. Only an archive
/// whose directory cannot be read at all is an error.
pub fn extract_zip_lenient(data: &[u8], want: impl Fn(&str) -> bool) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>), String> {
    extract_lenient_counted(data, want, MAX_TOTAL).map(|(out, warnings, _)| (out, warnings))
}

/// [`extract_zip_lenient`] with the total limit given, also returning how many bytes were
/// inflated in all. fix-5a2 F3: the limit is on the bytes actually inflated, entries that
/// failed included; entries sharing or overlapping another one's data are left out (one
/// warning says how many).
pub(crate) fn extract_lenient_counted(data: &[u8], want: impl Fn(&str) -> bool, max_total: usize) -> Result<(Vec<(String, Vec<u8>)>, Vec<String>, usize), String> {
    let entries = read_central(data)?;
    let shared = overlapping(data, &entries);
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut warnings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut inflated = 0usize;
    let mut overlaps: Vec<&str> = Vec::new();
    for (i, e) in entries.iter().enumerate().filter(|(_, e)| !e.is_dir()) {
        if unsafe_name(&e.name) {
            warnings.push(format!("건너뜀(안전하지 않은 경로): {}", crate::p21::clip(&e.name)));
            continue;
        }
        if !want(&e.name) {
            continue;
        }
        if !seen.insert(e.name.clone()) {
            warnings.push(format!("건너뜀(같은 이름이 또 있음, 처음 것만 씀): {}", crate::p21::clip(&e.name)));
            continue;
        }
        if shared.contains(&i) {
            overlaps.push(&e.name);
            continue;
        }
        if inflated.saturating_add(e.size).saturating_add(1) > max_total {
            warnings.push(format!("건너뜀(푼 크기의 합이 한도 {max_total}바이트를 넘음): {}", crate::p21::clip(&e.name)));
            continue;
        }
        match extract_entry(data, e, &mut inflated) {
            Ok(bytes) => out.push((e.name.clone(), bytes)),
            Err(err) => warnings.push(format!("건너뜀: {err}")),
        }
    }
    if !overlaps.is_empty() {
        let first: Vec<String> = overlaps.iter().take(3).map(|n| crate::p21::clip(n)).collect();
        warnings.push(format!("건너뜀(다른 항목과 같은 자료를 가리키거나 겹침) {}개: {}", overlaps.len(), first.join(", ")));
    }
    Ok((out, warnings, inflated))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Deflate ZIP; `lie` replaces the unpacked size in both headers, `flags` the flags.
    fn deflate_zip_with(entries: &[(&str, &[u8])], lie: Option<u32>, flags: u16) -> Vec<u8> {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;
        use std::io::Write;

        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).expect("deflate write");
            let comp = enc.finish().expect("deflate finish");
            let name_bytes = name.as_bytes();
            let crc = crc32_ieee(data);
            let comp_size = comp.len() as u32;
            let uncomp_size = lie.unwrap_or(data.len() as u32);
            let offset = out.len() as u32;

            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes()); // Deflate
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp_size.to_le_bytes());
            out.extend_from_slice(&uncomp_size.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&comp);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes()); // Deflate
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&comp_size.to_le_bytes());
            central.extend_from_slice(&uncomp_size.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn build_deflate_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        deflate_zip_with(entries, None, 0)
    }

    fn stored(entries: &[(&str, &[u8])]) -> Vec<u8> {
        stored_zip_bytes(entries, None).expect("small zip")
    }

    #[test]
    fn extract_stored_zip_roundtrip() {
        let a = b"hello planbom".as_slice();
        let b = b"{\"score\":98.5}".as_slice();
        let zip = stored(&[("readme.txt", a), ("meta/score.json", b)]);
        let extracted = extract_zip_entries(&zip).expect("extract stored zip");
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0], ("readme.txt".to_string(), a.to_vec()));
        assert_eq!(extracted[1], ("meta/score.json".to_string(), b.to_vec()));
    }

    #[test]
    fn extract_deflate_zip_roundtrip() {
        let a = b"BCF 2.1 deflated markup content repeated repeated repeated".as_slice();
        let b = b"{\"cobie\":\"2.4\"}".as_slice();
        let zip = build_deflate_zip(&[("topic/markup.bcf", a), ("cobie.json", b)]);
        let extracted = extract_zip_entries(&zip).expect("extract deflate zip");
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0], ("topic/markup.bcf".to_string(), a.to_vec()));
        assert_eq!(extracted[1], ("cobie.json".to_string(), b.to_vec()));
    }

    #[test]
    fn crc32_matches_known_vector() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
    }

    #[test]
    fn build_and_list_multi_file_zip_roundtrip() {
        let a = b"hello planbom".as_slice();
        let b = b"{\"score\":98.5}".as_slice();
        let c = b"col1,col2\n1,2\n".as_slice();
        let zip = stored(&[
            ("readme.txt", a),
            ("meta/score.json", b),
            ("table.csv", c),
        ]);
        let entries = list_zip_entries(&zip).expect("list zip entries");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0], ("readme.txt".to_string(), a.len(), crc32_ieee(a)));
        assert_eq!(entries[1], ("meta/score.json".to_string(), b.len(), crc32_ieee(b)));
        assert_eq!(entries[2], ("table.csv".to_string(), c.len(), crc32_ieee(c)));
    }

    #[test]
    fn list_zip_rejects_invalid_bytes() {
        assert!(list_zip_entries(b"not a zip").is_err());
        assert!(list_zip_entries(&[0u8; 32]).is_err());
    }

    fn u16_at(z: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([z[at], z[at + 1]])
    }

    /// Rule test 25: the UTF-8 flag and the time in both headers.
    #[test]
    fn o11_names_and_time_are_written_in_both_headers() {
        let t = ZipTime::from_unix(1_798_468_406); // 2026-12-28 14:33:26 UTC
        assert_eq!(t, ZipTime { year: 2026, month: 12, day: 28, hour: 14, minute: 33, second: 26 });
        assert_eq!(ZipTime::from_iso("2026-12-28T14:33:26Z"), Some(t));
        assert_eq!(t.dos(), (23964, 29741));
        let z = build_stored_zip(&[("도면/1층.png", b"x"), ("a.txt", b"y")], Some(t)).unwrap();
        let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        // flags, time, date of the local and the central header of the first entry
        assert_eq!((u16_at(&z, 6), u16_at(&z, 10), u16_at(&z, 12)), (2048, 29741, 23964));
        assert_eq!((u16_at(&z, cd + 8), u16_at(&z, cd + 12), u16_at(&z, cd + 14)), (2048, 29741, 23964));
        let second = 30 + "도면/1층.png".len() + 1;
        assert_eq!(u16_at(&z, second + 6), 0, "an ASCII name has no flag");
        let plain = build_stored_zip(&[("a.txt", b"y")], None).unwrap();
        assert_eq!((u16_at(&plain, 10), u16_at(&plain, 12)), (0, 33), "no time: 1980-01-01");
        assert_eq!(ZipTime::from_unix(0).dos(), (33, 0), "before 1980");
        assert_eq!(list_zip_entries(&z).unwrap()[0].0, "도면/1층.png");
    }

    #[test]
    fn o11_what_the_headers_cannot_hold_is_an_error() {
        let long = "n".repeat(70_000);
        assert!(build_stored_zip(&[(long.as_str(), b"")], None).unwrap_err().contains("이름"));
        let names: Vec<String> = (0..0xFFFF).map(|i| format!("{i}")).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
        assert!(build_stored_zip(&many, None).unwrap_err().contains("ZIP64"));
        assert_eq!(build_stored_zip(&many[..0xFFFE], None).map(|z| list_zip_entries(&z).map(|l| l.len())), Ok(Err(format!("ZIP 항목이 {}개로 한도 {MAX_ENTRIES}개를 넘음", 0xFFFE))));
    }

    /// Rule test 24: 64 MiB + 1 byte of zeros, its header saying 5, beside a good markup.
    #[test]
    fn o11_a_bomb_and_a_false_size_are_caught() {
        let zeros = vec![0u8; MAX_ENTRY + 1];
        assert_eq!(MAX_ENTRY + 1, 67_108_865);
        let mut z = deflate_zip_with(&[("big.bin", &zeros)], Some(5), 0);
        let good = build_deflate_zip(&[("t/markup.bcf", b"<Markup/>")]);
        z = join(&z, &good);
        let strict = extract_zip_entries(&z).unwrap_err();
        assert!(strict.contains("big.bin") && strict.contains("넘음"), "{strict}");
        let (got, warn) = extract_zip_lenient(&z, |_| true).unwrap();
        assert_eq!(got, vec![("t/markup.bcf".to_string(), b"<Markup/>".to_vec())]);
        assert_eq!(warn.len(), 1, "{warn:?}");
        // a false size that is below the limit: the lengths differ
        let lied = deflate_zip_with(&[("a.txt", b"hello hello")], Some(5), 0);
        let e = extract_zip_entries(&lied).unwrap_err();
        assert!(e.contains("5바이트") && e.contains("넘음"), "{e}");
        // the header size itself above the limit
        let huge = deflate_zip_with(&[("a.txt", b"x")], Some(MAX_ENTRY as u32 + 1), 0);
        assert!(extract_zip_entries(&huge).unwrap_err().contains("한도"));
    }

    /// Two archives as one: the entries of both, one directory.
    fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
        let ea = read_central(a).unwrap();
        let eb = read_central(b).unwrap();
        let body = |z: &[u8]| -> Vec<u8> { let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); z[..cd].to_vec() };
        let cdir = |z: &[u8]| -> Vec<u8> { let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); let end = z.len() - 22; z[cd..end].to_vec() };
        let (ba, bb) = (body(a), body(b));
        let mut cb = cdir(b);
        // shift the second archive's local offsets
        let mut p = 0;
        for _ in &eb {
            let off = u32::from_le_bytes(cb[p + 42..p + 46].try_into().unwrap()) + ba.len() as u32;
            cb[p + 42..p + 46].copy_from_slice(&off.to_le_bytes());
            let n = u16_at(&cb, p + 28) as usize + u16_at(&cb, p + 30) as usize + u16_at(&cb, p + 32) as usize;
            p += 46 + n;
        }
        let mut out = [ba.clone(), bb].concat();
        let cd_off = out.len() as u32;
        let central = [cdir(a), cb].concat();
        out.extend_from_slice(&central);
        let count = (ea.len() + eb.len()) as u16;
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn o11_broken_archives_say_why() {
        let good = stored(&[("a.txt", b"hello"), ("b.txt", b"world")]);
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            ("empty", vec![], "빈 파일"),
            ("cut in the directory", good[..good.len() - 30].to_vec(), "EOCD"),
            ("cut in the data", { let mut z = good.clone(); z.drain(20..40); z }, "목록"),
            ("encrypted", deflate_zip_with(&[("a.txt", b"hello")], None, 1), "암호"),
            ("zip64 count", { let mut z = good.clone(); let n = z.len(); z[n - 12..n - 10].copy_from_slice(&0xFFFFu16.to_le_bytes()); z }, "ZIP64"),
            ("zip64 offset", { let mut z = good.clone(); let n = z.len(); z[n - 6..n - 2].copy_from_slice(&u32::MAX.to_le_bytes()); z }, "ZIP64"),
            ("zip64 entry size", { let mut z = good.clone(); let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); z[cd + 24..cd + 28].copy_from_slice(&u32::MAX.to_le_bytes()); z }, "ZIP64"),
            ("too many", { let mut z = good.clone(); let n = z.len(); for k in [n - 14, n - 12] { z[k..k + 2].copy_from_slice(&10_001u16.to_le_bytes()); } z }, "10000"),
            ("same name twice", stored(&[("a.txt", b"1"), ("a.txt", b"2")]), "두 번"),
            ("dot dot", stored(&[("../evil.txt", b"1")]), "안전하지 않은"),
            ("absolute", stored(&[("/etc/x", b"1")]), "안전하지 않은"),
            ("drive", stored(&[("C:\\x", b"1")]), "안전하지 않은"),
            ("bad checksum", { let mut z = good.clone(); let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); z[cd + 16] ^= 0xFF; z }, "CRC"),
            ("in parts", { let mut z = good.clone(); let n = z.len(); z[n - 18..n - 16].copy_from_slice(&1u16.to_le_bytes()); z }, "여러 조각"),
            ("stored size lies", { let mut z = good.clone(); let cd = z.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); z[cd + 24..cd + 28].copy_from_slice(&4u32.to_le_bytes()); z }, "넘음"),
        ];
        for (what, z, why) in cases {
            let e = extract_zip_entries(&z).expect_err(what);
            assert!(e.contains(why), "{what}: {e}");
        }
        // the total limit counts every entry: two of 6 bytes go over 10
        let two = stored(&[("a.txt", b"123456"), ("b.txt", b"123456")]);
        assert!(extract_within(&two, 10).unwrap_err().contains("한도 10바이트"));
        assert_eq!(extract_within(&two, 12).unwrap().len(), 2);
        // lenient: the bad entries are warnings, the good one is kept
        let z = stored(&[("t/markup.bcf", b"1"), ("t/markup.bcf", b"2"), ("../x.bcf", b"3"), ("t/readme.txt", b"4")]);
        let (got, warn) = extract_zip_lenient(&z, |n| n.ends_with(".bcf")).unwrap();
        assert_eq!(got, vec![("t/markup.bcf".to_string(), b"1".to_vec())]);
        assert_eq!(warn.len(), 2, "{warn:?}");
        assert!(extract_zip_lenient(&[], |_| true).is_err());
    }

    /// The end record whose comment reaches the end is the one read, even when the comment
    /// holds the signature of another.
    #[test]
    fn o11_the_end_record_that_fits_is_read() {
        let inner = stored(&[("fake.txt", b"ffffffffffffffff")]);
        let mut z = stored(&[("real.txt", b"r")]);
        let n = z.len();
        // the other record says it has a comment of 5 bytes, so it does not reach the end
        let mut comment = inner[inner.len() - 22..].to_vec();
        comment[20..22].copy_from_slice(&5u16.to_le_bytes());
        z[n - 2..].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        z.extend_from_slice(&comment);
        let names: Vec<String> = list_zip_entries(&z).unwrap().into_iter().map(|e| e.0).collect();
        assert_eq!(names, ["real.txt"]);
    }

    /// An end record: `count` entries, a directory of `size` bytes at `cd`, a comment of
    /// `comment` bytes said.
    fn eocd(count: usize, size: usize, cd: usize, comment: usize) -> Vec<u8> {
        let mut z = 0x0605_4b50u32.to_le_bytes().to_vec();
        z.extend_from_slice(&[0; 4]);
        z.extend_from_slice(&(count as u16).to_le_bytes());
        z.extend_from_slice(&(count as u16).to_le_bytes());
        z.extend_from_slice(&(size as u32).to_le_bytes());
        z.extend_from_slice(&(cd as u32).to_le_bytes());
        z.extend_from_slice(&(comment as u16).to_le_bytes());
        z
    }
    /// A ZIP made here (no comment, no extras) as its local part and its directory records.
    fn parts(z: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let n = z.len();
        let cd = u32::from_le_bytes(z[n - 6..n - 2].try_into().unwrap()) as usize;
        let (mut recs, mut p) = (vec![], cd);
        while p < n - 22 {
            let len = 46 + u16::from_le_bytes([z[p + 28], z[p + 29]]) as usize;
            recs.push(z[p..p + len].to_vec());
            p += len;
        }
        (z[..cd].to_vec(), recs)
    }
    /// The local part, then the directory records, then the end record.
    fn assemble(locals: &[u8], recs: &[Vec<u8>]) -> Vec<u8> {
        let mut z = locals.to_vec();
        let cd = z.len();
        recs.iter().for_each(|r| z.extend_from_slice(r));
        let e = eocd(recs.len(), z.len() - cd, cd, 0);
        z.extend_from_slice(&e);
        z
    }
    fn at_offset(mut rec: Vec<u8>, off: usize) -> Vec<u8> {
        rec[42..46].copy_from_slice(&(off as u32).to_le_bytes());
        rec
    }

    /// fix-5a2 F3 and F4 (M27): a header that says 100 bytes stops the inflating at 101.
    /// 20 entries of 1 MiB of zeros each cost 20 × 101 bytes, counted, not 20 MiB.
    #[test]
    fn f3_a_lying_header_stops_the_inflating_one_byte_past_its_size() {
        let zeros = vec![0u8; 1 << 20];
        let names: Vec<String> = (0..20).map(|i| format!("t{i}/markup.bcf")).collect();
        let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), zeros.as_slice())).collect();
        let z = deflate_zip_with(&entries, Some(100), 0);
        let (got, warn, inflated) = extract_lenient_counted(&z, |_| true, MAX_TOTAL).unwrap();
        assert!(got.is_empty());
        assert_eq!(warn.len(), 20, "{warn:?}");
        assert!(warn.iter().all(|w| w.contains("머리말의 크기 100바이트를 넘음")), "{warn:?}");
        assert_eq!(inflated, 20 * 101);
        assert!(extract_zip_entries(&z).unwrap_err().contains("t0/markup.bcf"));
    }

    /// fix-5a2 F3: the time bomb in small. 2,000 directory records of one local record
    /// (1 MiB of zeros said to be 100 bytes): one is inflated, 101 bytes; the others are the
    /// same name and left out. Well under a second.
    #[test]
    fn f3_one_local_record_listed_many_times_is_inflated_once() {
        let zeros = vec![0u8; 1 << 20];
        let one = deflate_zip_with(&[("t/markup.bcf", &zeros)], Some(100), 0);
        let (locals, recs) = parts(&one);
        let z = assemble(&locals, &vec![recs[0].clone(); 2000]);
        let t = std::time::Instant::now();
        let (got, warn, inflated) = extract_lenient_counted(&z, |_| true, MAX_TOTAL).unwrap();
        assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
        assert!(got.is_empty());
        assert_eq!(inflated, 101);
        assert_eq!(warn.len(), 2000);
        assert!(extract_zip_entries(&z).unwrap_err().contains("두 번"));
    }

    /// fix-5a2 F3: an entry whose local record lies inside another's data is said, not
    /// read twice: the strict reader refuses, the lenient one keeps the first.
    #[test]
    fn f3_an_entry_inside_another_is_said() {
        let inner = stored(&[("b.txt", b"hello")]);
        let (inner_locals, inner_recs) = parts(&inner);
        assert_eq!(inner_locals.len(), 30 + 5 + 5);
        let outer = stored(&[("a.txt", &inner_locals)]);
        let (locals, recs) = parts(&outer);
        let z = assemble(&locals, &[recs[0].clone(), at_offset(inner_recs[0].clone(), 30 + 5)]);
        let e = extract_zip_entries(&z).unwrap_err();
        assert!(e.contains("겹침") && e.contains("b.txt"), "{e}");
        let (got, warn, _) = extract_lenient_counted(&z, |_| true, MAX_TOTAL).unwrap();
        assert_eq!(got, vec![("a.txt".to_string(), inner_locals.clone())]);
        assert_eq!(warn.len(), 1, "{warn:?}");
        assert!(warn[0].contains("겹침) 1개: b.txt"), "{warn:?}");
    }

    /// fix-5a2 F4 (M03, M04): the lenient reader keeps to its total, and a local record
    /// without its signature is refused by both readers.
    #[test]
    fn f4_the_lenient_total_and_the_local_signature_are_kept() {
        let two = stored(&[("a.txt", b"123456"), ("b.txt", b"123456")]);
        let (got, warn, inflated) = extract_lenient_counted(&two, |_| true, 10).unwrap();
        assert_eq!(got, vec![("a.txt".to_string(), b"123456".to_vec())]);
        assert_eq!(inflated, 6);
        assert_eq!(warn.len(), 1);
        assert!(warn[0].contains("한도 10바이트") && warn[0].contains("b.txt"), "{warn:?}");
        let mut bad = two.clone();
        // the second local record starts after the first: 30 + 5 + 6
        assert_eq!(&bad[41..45], &0x0403_4b50u32.to_le_bytes());
        bad[41] = b'X';
        let e = extract_zip_entries(&bad).unwrap_err();
        assert!(e.contains("시그니처") && e.contains("b.txt"), "{e}");
        let (got, warn) = extract_zip_lenient(&bad, |_| true).unwrap();
        assert_eq!(got.len(), 1);
        assert!(warn.len() == 1 && warn[0].contains("시그니처"), "{warn:?}");
    }

    /// fix-5a2 10: a false end record after the real one reaches the end of the file and
    /// points to a directory naming `fake.txt` at the real local record (`real.txt`). The
    /// real one, whose directory reads, is taken.
    #[test]
    fn f10_the_end_record_with_a_readable_directory_is_taken() {
        let mut z = stored(&[("real.txt", b"r")]);
        let (_, recs) = parts(&z);
        let mut fake = recs[0].clone();
        fake[46..54].copy_from_slice(b"fake.txt");
        let at = z.len();
        z.extend_from_slice(&fake);
        let end = eocd(1, fake.len(), at, 0);
        z.extend_from_slice(&end);
        let names: Vec<String> = list_zip_entries(&z).unwrap().into_iter().map(|e| e.0).collect();
        assert_eq!(names, ["real.txt"]);
        assert_eq!(extract_zip_entries(&z).unwrap(), vec![("real.txt".to_string(), b"r".to_vec())]);
    }

    /// fix-5a2 10: the local name must be the directory's name.
    #[test]
    fn f10_a_local_name_other_than_the_directory_is_refused() {
        for local in [b"evil.txt", b"../x.txt"] {
            let mut z = stored(&[("safe.txt", b"1")]);
            z[30..38].copy_from_slice(local);
            let e = extract_zip_entries(&z).unwrap_err();
            assert!(e.contains("목록의 이름과 다름") && e.contains("safe.txt"), "{e}");
            let (got, warn) = extract_zip_lenient(&z, |_| true).unwrap();
            assert!(got.is_empty() && warn.len() == 1 && warn[0].contains("목록의 이름과 다름"), "{warn:?}");
        }
    }

    /// fix-5a2 10: no second 60 and no 31 February; 29 February only in a leap year.
    #[test]
    fn f10_times_that_do_not_exist_are_refused() {
        for bad in ["2027-01-01T00:00:60Z", "2027-02-31T00:00:00Z", "2027-02-29T00:00:00Z", "2100-02-29T00:00:00Z", "2027-04-31T00:00:00Z", "2027-13-01T00:00:00Z", "2027-00-10T00:00:00Z", "2027-01-00T00:00:00Z", "2027-01-01T24:00:00Z", "2027-01-01T00:60:00Z"] {
            assert_eq!(ZipTime::from_iso(bad), None, "{bad}");
        }
        for good in ["2028-02-29T00:00:00Z", "2000-02-29T12:00:00Z", "2027-12-31T23:59:59Z", "2027-01-31T00:00:00Z"] {
            assert!(ZipTime::from_iso(good).is_some(), "{good}");
        }
        let (_, time) = ZipTime::from_iso("2027-12-31T23:59:59Z").unwrap().dos();
        assert_eq!(time & 31, 29, "the two-second field stays within 0 to 29");
    }

    /// fix-5a2 10: the writer refuses what the readers refuse.
    #[test]
    fn f10_the_writer_refuses_a_name_twice_and_a_path_outside() {
        let cases: [(&[&str], &str); 6] = [
            (&["a.txt", "a.txt"], "두 번"),
            (&["d/a.txt", "d\\a.txt"], "두 번"),
            (&["../up.txt"], "쓸 수 없는 이름"),
            (&["C:/abs.txt"], "쓸 수 없는 이름"),
            (&["/abs.txt"], "쓸 수 없는 이름"),
            (&[""], "쓸 수 없는 이름"),
        ];
        for (names, why) in cases {
            let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (*n, &b"1"[..])).collect();
            let e = build_stored_zip(&entries, None).unwrap_err();
            assert!(e.contains(why), "{entries:?}: {e}");
        }
        assert!(build_stored_zip(&[("cobie/Floor.csv", b"1"), ("cobie/Space.csv", b"2")], None).is_ok());
    }

    /// fix-5a2 F3: the review's time bomb file (10,000 records of one local record), when
    /// `F3_ZIP` names it. Finishes within a few seconds; the inflated bytes are printed.
    #[test]
    #[ignore]
    fn f3_time_bomb_file() {
        let Ok(path) = std::env::var("F3_ZIP") else { return };
        let data = std::fs::read(&path).unwrap();
        let t = std::time::Instant::now();
        let r = extract_lenient_counted(&data, |_| true, MAX_TOTAL);
        let ms = t.elapsed().as_millis();
        match r {
            Ok((got, warn, inflated)) => eprintln!("F3 {path}: {ms} ms, kept {}, warnings {}, inflated {inflated}, first {:?}, last {:?}", got.len(), warn.len(), warn.first(), warn.last()),
            Err(e) => eprintln!("F3 {path}: {ms} ms, error {e}"),
        }
        assert!(ms < 5000);
    }

    /// 5A-1 review B8: an entry name in a message is clipped to 40 characters.
    #[test]
    fn b8_entry_names_in_messages_are_clipped() {
        let name = format!("{}\u{1}.txt", "n".repeat(300));
        let z = stored_zip_bytes(&[(&name, b"a"), (&name, b"b")], None).unwrap();
        let e = extract_zip_entries(&z).unwrap_err();
        assert!(e.ends_with(&format!("{}...", "n".repeat(40))), "{e}");
    }
}
