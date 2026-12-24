//! Lets the program be built while an older build of it is still running (an open preview).
//!
//! Windows does not let the file of a running program be removed, so cargo could not put the
//! new build in its place: "failed to remove file target\debug\bom_like_plan.exe (os error 5)".
//! The file can be renamed, though, and the program goes on running from it. So a program file
//! that is in use is moved aside here, before cargo needs its place, and the files moved aside
//! by earlier builds are cleared away once nothing runs them any more.

use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else { return };
    // OUT_DIR lies in <target>/<profile>/build/...: the program is put in <target>/<profile>
    let Some(dir) = out.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build")).and_then(Path::parent) else { return };
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    for name in ["bom_like_plan.exe", "bom_like_plan.pdb"] {
        let old = format!("{name}.old-");
        if let Ok(list) = fs::read_dir(dir) {
            for e in list.flatten() {
                if e.file_name().to_string_lossy().starts_with(&old) {
                    // still running: it stays until a later build
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        let file = dir.join(name);
        if file.exists() && in_use(&file) {
            match fs::rename(&file, dir.join(format!("{old}{stamp}"))) {
                Ok(()) => println!("cargo:warning={name} is in use by an open copy of the program: moved aside so that the new build can take its place"),
                Err(e) => println!("cargo:warning={name} is in use by an open copy of the program and could not be moved aside ({e}): close it and build again"),
            }
        }
    }
}

/// Nothing can write to the file: a program runs from it.
fn in_use(file: &Path) -> bool {
    fs::OpenOptions::new().write(true).open(file).is_err()
}
