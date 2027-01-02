use super::*;
use std::fs;
use std::path::{Path, PathBuf};

const MODEL: &str = "model.ifc";
const OLD: &str = "model.ifc.planbom-old";
const TMP: &str = "model.ifc.planbom-tmp";
const OTHER: &str = "model.planbom";
const EXTRA: &str = "issues.bcfzip";

fn batch() -> Vec<(String, Vec<u8>)> {
    [MODEL, OTHER, EXTRA].map(|s| (s.to_owned(), b"new".to_vec())).to_vec()
}

fn fixture(tag: &str, step: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pb-recovery-{}-{tag}-{step}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for n in [MODEL, OTHER] {
        fs::write(dir.join(n), "old").unwrap();
    }
    STOP_WRITE_AT.with(|s| s.set(Some(step)));
    let first = write_files_all_or_nothing(&dir, &batch());
    STOP_WRITE_AT.with(|s| s.set(None));
    assert!(first.unwrap_err().contains(&format!("쓰기 {step}단계에서 멈춤")));
    assert!(dir.join(WRITE_LOG).exists());
    dir
}

fn state(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file())
        .map(|e| (e.file_name().into_string().unwrap(), fs::read(e.path()).unwrap())).collect()
}

#[test]
fn changes_between_recovery_check_and_move_survive_failed_retries() {
    let mut failures = Vec::new();
    for step in [5, 6] {
        let dir = fixture("race", step);
        let live = dir.join(MODEL);
        assert_eq!(live.exists(), step == 6);
        assert_eq!(dir.join(TMP).exists(), step == 5);
        let mut expected = state(&dir);
        expected.insert(MODEL.to_string(), b"B_CHANGED".to_vec());
        // A separate obstacle makes the retry fail even if recovery incorrectly succeeds.
        fs::create_dir(dir.join("drawings.pdf")).unwrap();
        let mut next = batch();
        next.push(("drawings.pdf".into(), vec![1]));
        AFTER_CHECK.with(|s| *s.borrow_mut() = Some(Box::new(move || {
            fs::write(&live, "B_CHANGED").unwrap();
            assert_eq!(fs::read(live).unwrap(), b"B_CHANGED");
        })));
        for retry in 1..=2 {
            let result = write_files_all_or_nothing(&dir, &next);
            assert!(AFTER_CHECK.with(|s| s.borrow().is_none()));
            let after = state(&dir);
            let err = result.unwrap_err();
            eprintln!("S1 step={step} retry={retry} live={:?} backup={} tmp={} log={} err={err}",
                after.get(MODEL).map(|v| String::from_utf8_lossy(v)), after.contains_key(OLD),
                after.contains_key(TMP), after.contains_key(WRITE_LOG));
            if after != expected || !err.contains(MODEL) || !err.contains(OLD) || !err.contains(WRITE_LOG) {
                failures.push((step, retry, err));
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn retry_without_a_blocker_preserves_the_user_at_all_twelve_steps() {
    let mut failures = Vec::new();
    for step in 1..=12 {
        for mode in ["edit", "new", "ro", "lock"] {
            let dir = fixture(mode, step);
            let name = if mode == "new" { EXTRA } else { MODEL };
            let file = dir.join(name);
            fs::write(&file, "usr").unwrap();
            let expected = state(&dir);
            let original = file.metadata().unwrap().permissions();
            if mode == "ro" {
                let mut p = original.clone();
                p.set_readonly(true);
                fs::set_permissions(&file, p).unwrap();
            }
            #[cfg(windows)]
            let held = (mode == "lock").then(|| {
                use std::os::windows::fs::OpenOptionsExt;
                fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap()
            });
            let first = write_files_all_or_nothing(&dir, &batch());
            #[cfg(windows)]
            drop(held);
            if mode == "ro" && file.exists() {
                assert!(file.metadata().unwrap().permissions().readonly());
                fs::set_permissions(&file, original).unwrap();
            }
            let mut first = Some(first);
            for attempt in 0..2 {
                let result = first.take().unwrap_or_else(|| write_files_all_or_nothing(&dir, &batch()));
                let after = state(&dir);
                let same = after == expected;
                let error = result.as_ref().err().cloned().unwrap_or_default();
                eprintln!("MATRIX {step} {mode} {} err={} kept={} same={} log={} old={} message={error}",
                    attempt+1, result.is_err(), after.get(name).is_some_and(|v| v == b"usr"), same,
                    after.contains_key(WRITE_LOG), after.contains_key(OLD));
                if !same || !error.contains(name) || !error.contains(WRITE_LOG) {
                    failures.push((step, mode, attempt+1));
                }
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

fn unchanged_on_retries(dir: &Path, name: &str) {
    let before = state(dir);
    assert!(before.contains_key(WRITE_LOG));
    for _ in 0..2 {
        let err = write_files_all_or_nothing(dir, &batch()).unwrap_err();
        assert!(err.contains(name) && err.contains(WRITE_LOG) && err.contains("보존"), "{err}");
        assert_eq!(state(dir), before, "{err}");
    }
}

#[test]
fn no_replace_even_after_the_final_check() {
    // The name was empty when recovery acquired all its handles.
    let dir = fixture("last-gap", 5);
    let live = dir.join(MODEL);
    BEFORE_RECOVERY_MOVE.with(|s| *s.borrow_mut() = Some(Box::new(move || {
        fs::write(&live, "late arrival").unwrap();
    })));
    let err = write_files_all_or_nothing(&dir, &batch()).unwrap_err();
    assert!(err.contains(WRITE_LOG) && err.contains(MODEL) && err.contains(OLD), "{err}");
    assert_eq!(fs::read(dir.join(MODEL)).unwrap(), b"late arrival");
    assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"old");
    assert_eq!(fs::read(dir.join(TMP)).unwrap(), b"new");
    unchanged_on_retries(&dir, MODEL);
    fs::remove_dir_all(dir).unwrap();

    // Also race an ordinary installation after the original was set aside.
    let dir = fixture("install-gap", 1);
    let live = dir.join(MODEL);
    BEFORE_INSTALL.with(|s| *s.borrow_mut() = Some(Box::new(move || {
        assert!(!live.exists());
        fs::write(&live, "other writer").unwrap();
    })));
    let err = write_files_all_or_nothing(&dir, &batch()).unwrap_err();
    assert!(err.contains(WRITE_LOG) && err.contains(MODEL) && err.contains(OLD), "{err}");
    assert_eq!(fs::read(dir.join(MODEL)).unwrap(), b"other writer");
    assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"old");
    assert_eq!(fs::read(dir.join(TMP)).unwrap(), b"new");
    unchanged_on_retries(&dir, MODEL);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn recovery_keeps_delete_and_write_exclusion_until_the_move() {
    let dir = fixture("guard", 6);
    let target = dir.clone();
    BEFORE_RECOVERY_MOVE.with(|s| *s.borrow_mut() = Some(Box::new(move || {
        for name in [MODEL, OLD, "model.planbom.planbom-tmp"] {
            let p = target.join(name);
            assert_eq!(fs::write(&p, "late edit").unwrap_err().raw_os_error(), Some(32));
            assert!(fs::rename(&p, target.join("replacement")).is_err());
            assert!(fs::remove_file(&p).is_err());
        }
    })));
    let result = write_files_all_or_nothing(&dir, &batch()).unwrap();
    assert!(BEFORE_RECOVERY_MOVE.with(|s| s.borrow().is_none()));
    assert_eq!(result.files.len(), 3);
    assert_eq!(state(&dir), batch().into_iter().collect());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edits_replacements_and_unowned_sidecars_are_never_cleaned() {
    for (step, name) in [(1, MODEL), (1, TMP), (4, OLD), (4, TMP), (6, MODEL), (6, OLD),
                         (9, EXTRA), (10, OLD), (10, MODEL), (11, OLD)] {
        let dir = fixture(&format!("replace-{name}"), step);
        let path = dir.join(name);
        // Keep the first identity allocated and replace it with exactly the same bytes.
        let bytes = fs::read(&path).unwrap_or_else(|_| b"new".to_vec());
        if path.exists() {
            fs::rename(&path, dir.join("displaced")).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        unchanged_on_retries(&dir, name);
        fs::remove_dir_all(dir).unwrap();
    }
    for (step, name) in [(4, TMP), (5, OLD), (6, OLD), (10, OLD), (11, "model.planbom.planbom-old")] {
        let dir = fixture(&format!("edit-{name}"), step);
        let file = dir.join(name);
        let modified = file.metadata().unwrap().modified().unwrap();
        fs::write(&file, "usr").unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(modified).unwrap();
        unchanged_on_retries(&dir, name);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn interrupted_recovery_preserves_both_sides_across_further_retries() {
    for action in ["none", "new", "backup", "waiting", "restored", "done"] {
        let dir = fixture(action, if action == "done" { 10 } else { 9 });
        let between_moves = !matches!(action, "restored" | "done");
        STOP_AFTER_VACATE.with(|s| s.set(between_moves));
        STOP_RECOVERY_AT.with(|s| *s.borrow_mut() = Some(MODEL.into()));
        let result = write_files_all_or_nothing(&dir, &batch());
        STOP_AFTER_VACATE.with(|s| s.set(false));
        STOP_RECOVERY_AT.with(|s| *s.borrow_mut() = None);
        assert!(result.unwrap_err().contains(WRITE_LOG));
        if between_moves {
            assert!(!dir.join(MODEL).exists());
            assert_eq!(fs::read(dir.join(OLD)).unwrap(), b"old");
            assert_eq!(fs::read(dir.join(TMP)).unwrap(), b"new");
        } else {
            let expected = if action == "done" { b"new" } else { b"old" };
            assert_eq!(fs::read(dir.join(MODEL)).unwrap(), expected);
            assert!(!dir.join(OLD).exists());
            assert!(!dir.join(TMP).exists());
        }
        if action == "none" {
            write_files_all_or_nothing(&dir, &batch()).unwrap();
            assert_eq!(state(&dir), batch().into_iter().collect());
        } else {
            let file = match action { "backup" => OLD, "waiting" => TMP, _ => MODEL };
            fs::write(dir.join(file), "B_CHANGED").unwrap();
            unchanged_on_retries(&dir, file);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn old_logs_restore_unambiguous_files_and_keep_unverified_copies() {
    for (i, done, installed) in [(0,false,false), (1,false,true), (2,true,true), (3,true,true)] {
        let dir = std::env::temp_dir().join(format!("pb-legacy-{}-{i}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let entry = serde_json::json!({"name":MODEL, "old":OLD, "tmp":TMP, "size":5, "crc":853165773u32});
        let mut log = serde_json::json!({"done": i == 2, "files":[entry]}).to_string();
        if i == 3 { log.push_str(DONE_MARK); }
        fs::write(dir.join(WRITE_LOG), log).unwrap();
        fs::write(dir.join(OLD), "A_OLD").unwrap();
        fs::write(dir.join(if installed { MODEL } else { TMP }), "A_NEW").unwrap();
        fs::create_dir(dir.join("drawings.pdf")).unwrap();
        let err = write_files_all_or_nothing(&dir, &[("drawings.pdf".into(), vec![])]).unwrap_err();
        assert!(err.contains("같은 이름의 폴더") && err.contains("planbom-saved"), "{err}");
        assert_eq!(fs::read(dir.join(MODEL)).unwrap(), if done { b"A_NEW" } else { b"A_OLD" });
        assert_eq!(fs::read(dir.join(format!("{OLD}.planbom-saved0"))).unwrap(), b"A_OLD");
        assert!(!dir.join(WRITE_LOG).exists() && !dir.join(OLD).exists() && !dir.join(TMP).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

fn fresh_scan(tag: &str, existing: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pb-start-{}-{tag}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(MODEL), vec![7u8; 32 * 1024]).unwrap();
    if existing { fs::write(dir.join(OTHER), "A").unwrap(); }
    dir
}

fn on_scan(phase: &'static str, name: &'static str, f: impl FnOnce() + 'static) {
    let mut action = Some(f);
    ON_SCAN.with(|s| *s.borrow_mut() = Some(Box::new(move |at, item| {
        if at == phase && item == name {
            action.take().unwrap()();
        }
    })));
}

#[test]
fn initial_changes_do_not_become_authorized_originals() {
    // During the tally (even before the affected name), before reserving the set,
    // and after the first lock but before a later one. No sleeps or large input.
    for (phase, item) in [("observe", MODEL), ("observe", OTHER), ("journal", WRITE_LOG),
                           ("acquire", MODEL), ("acquire", OTHER)] {
        if phase == "observe" && !cfg!(windows) { continue; }
        for mode in ["create", "edit", "replace", "restamp"] {
            if mode == "restamp" && !cfg!(windows) { continue; }
            let dir = fresh_scan(&format!("{phase}-{item}-{mode}"), mode != "create");
            let file = dir.join(OTHER);
            let expected = if mode == "restamp" { "B" } else { "B_AFTER_START" };
            on_scan(phase, item, move || {
                if mode == "replace" {
                    let other = file.with_extension("incoming");
                    fs::write(&other, "B_AFTER_START").unwrap();
                    fs::rename(other, &file).unwrap();
                } else {
                    let time = file.metadata().ok().and_then(|m| m.modified().ok());
                    fs::write(&file, expected).unwrap();
                    if mode == "restamp" {
                        let old = time.unwrap();
                        let f = fs::OpenOptions::new().write(true).open(&file).unwrap();
                        f.set_modified(old).unwrap();
                        drop(f);
                        assert_eq!(file.metadata().unwrap().modified().unwrap(), old);
                    }
                }
                assert_eq!(fs::read(&file).unwrap(), expected.as_bytes());
            });
            let result = write_files_all_or_nothing(&dir, &batch());
            ON_SCAN.with(|s| s.take());
            let err = result.unwrap_err();
            assert!(err.contains(OTHER) && err.contains(WRITE_LOG) && err.contains("보존"), "{err}");
            assert_eq!(fs::read(dir.join(OTHER)).unwrap(), expected.as_bytes());
            assert_eq!(fs::read(dir.join(MODEL)).unwrap(), vec![7; 32 * 1024]);
            assert!(!dir.join(EXTRA).exists());
            unchanged_on_retries(&dir, OTHER);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn all_initial_handles_and_absences_precede_the_first_content_read() {
    for reverse in [false, true] {
        for stop in [None, Some(1), Some(4)] {
            let dir = fresh_scan(&format!("read-{reverse}-{stop:?}"), true);
            let mut files = batch();
            if reverse { files.swap(0, 1); }
            let (first, other) = if reverse { (OTHER, MODEL) } else { (MODEL, OTHER) };
            let target = dir.clone();
            on_scan("read", first, move || {
                #[cfg(windows)]
                {
                    let known = target.join(other);
                    assert_eq!(fs::write(&known, "not saved").unwrap_err().raw_os_error(), Some(32));
                    assert!(fs::rename(&known, target.join("moved")).is_err());
                }
                #[cfg(not(windows))]
                let _ = other;
                fs::write(target.join(EXTRA), "B_AFTER_START").unwrap();
            });
            STOP_WRITE_AT.with(|s| s.set(stop));
            let result = write_files_all_or_nothing(&dir, &files);
            STOP_WRITE_AT.with(|s| s.set(None));
            ON_SCAN.with(|s| s.take());
            let err = result.unwrap_err();
            assert!(stop.is_some() || err.contains(EXTRA), "{err}");
            assert_eq!(fs::read(dir.join(OTHER)).unwrap(), b"A");
            assert_eq!(fs::read(dir.join(EXTRA)).unwrap(), b"B_AFTER_START");
            let log = fs::read_to_string(dir.join(WRITE_LOG)).unwrap();
            let initial: WriteLog = serde_json::from_str(log.split(FILE_MARK).next().unwrap()).unwrap();
            let e = initial.files.iter().find(|e| e.name == EXTRA).unwrap();
            assert!(e.old.is_none() && e.before.is_none());
            unchanged_on_retries(&dir, EXTRA);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn files_outside_a_previous_journal_are_protected_during_recovery() {
    for step in [1, 6, 10] {
        let dir = fixture("extra-during-replay", step);
        let newcomer = dir.join("drawings.pdf");
        AFTER_CHECK.with(|s| *s.borrow_mut() = Some(Box::new(move || {
            fs::write(&newcomer, "B_AFTER_START").unwrap();
        })));
        let mut items = batch();
        items.push(("drawings.pdf".into(), vec![42]));
        STOP_RECOVERY_AT.with(|s| *s.borrow_mut() = Some(MODEL.into()));
        let first = write_files_all_or_nothing(&dir, &items);
        STOP_RECOVERY_AT.with(|s| *s.borrow_mut() = None);
        assert!(first.unwrap_err().contains("drawings.pdf"));
        let before = state(&dir);
        assert_eq!(before["drawings.pdf"], b"B_AFTER_START");
        for _ in 0..2 {
            let err = write_files_all_or_nothing(&dir, &items).unwrap_err();
            assert!(err.contains("drawings.pdf") && err.contains("보존"), "{err}");
            assert_eq!(state(&dir), before);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn restart_must_not_adopt_an_unrecorded_extra() {
    let mut lost = Vec::new();
    for version in [0,1] {
        let (dir, files) = short_recovery("initial-gap", version==0);
        STOP_WRITE_AT.with(|s| s.set(Some(0)));
        write_files_all_or_nothing(&dir, &files).unwrap_err();
        STOP_WRITE_AT.with(|s| s.set(None));
        assert!(!dir.join(START_FILE).exists());
        fs::write(dir.join(MODEL), "EDIT-B-FAST").unwrap();
        let initial = state(&dir);
        for n in 1..=2 {
            let result = write_files_all_or_nothing(&dir, &files);
            let current = state(&dir);
            eprintln!("D2 {version} retry {n} err={} model={:?} identical={}",result.is_err(),String::from_utf8_lossy(&current[MODEL]),initial==current);
            if initial!=current || !result.is_err_and(|s|s.contains("보존") && s.contains(WRITE_LOG)) { lost.push((version,n)); }
        }
        fs::remove_dir_all(dir).unwrap();
    }
    assert!(lost.is_empty(),"{lost:?}");
}


fn short_recovery(tag: &str, legacy: bool) -> (PathBuf, Vec<(String, Vec<u8>)>) {
    let root = std::env::temp_dir().join(format!("pb-d2-{}-{tag}-{legacy}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut next = vec![("bim-verification-report.md".to_string(), vec![65;640]),
                        ("agent-trace.jsonl".to_string(), vec![66;180])];
    STOP_WRITE_AT.with(|s| s.set(Some(1)));
    write_files_all_or_nothing(&root, &next).unwrap_err();
    STOP_WRITE_AT.with(|s| s.set(None));
    if legacy {
        let log = root.join(WRITE_LOG);
        let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&log).unwrap()).unwrap();
        data.as_object_mut().unwrap().remove("version");
        for row in data["files"].as_array_mut().unwrap() { row.as_object_mut().unwrap().remove("before"); }
        fs::write(&log,serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    }
    next.push((MODEL.into(), b"generated".to_vec()));
    (root, next)
}

#[test]
fn interrupted_handoff_never_reclassifies_a_user_file() {
    // Abort without running any normal error cleanup. At every point either
    // intent, a witness, or the new main log must survive to prevent adoption.
    for legacy in [false, true] {
        for (phase, item) in [
            ("begin-empty", BEGIN_FILE), ("begin-partial", BEGIN_FILE), ("begin-sync", BEGIN_FILE),
            ("observe", MODEL), ("journal-held", WRITE_LOG), ("before-witness", START_FILE),
            ("witness-empty", START_FILE), ("witness-partial", START_FILE), ("witness-sync", START_FILE),
            ("begin-cleanup", BEGIN_FILE), ("begin-gone", BEGIN_FILE), ("journal-empty", WRITE_LOG),
            ("journal-partial", WRITE_LOG), ("journal-sync", WRITE_LOG), ("witness-cleanup", START_FILE),
            ("witness-gone", START_FILE), ("done-cleanup", WRITE_LOG),
        ] {
            let (dir, next) = short_recovery(phase, legacy);
            on_scan(phase, item, move || std::panic::resume_unwind(Box::new(phase)));
            let interrupted = std::panic::catch_unwind(|| write_files_all_or_nothing(&dir, &next));
            ON_SCAN.with(|s| s.take());
            assert_eq!(interrupted.unwrap_err().downcast_ref::<&str>(), Some(&phase));
            fs::write(dir.join(MODEL), b"EDIT-B-FAST").unwrap();
            let before = state(&dir);
            let size = |name:&str| before.get(name).map(Vec::len);
            eprintln!("HANDOFF legacy={legacy} phase={phase} begin={:?} witness={:?} journal={:?}",
                size(BEGIN_FILE), size(START_FILE), size(WRITE_LOG));
            assert!(before.contains_key(WRITE_LOG));
            assert!(before.contains_key(BEGIN_FILE) || before.contains_key(START_FILE)
                || matches!(phase, "witness-gone" | "done-cleanup"));
            for _ in 0..2 {
                let msg = write_files_all_or_nothing(&dir, &next).unwrap_err();
                assert!(msg.contains(WRITE_LOG) && msg.contains("보존") && msg.contains("--out"), "{phase} {msg}");
                assert_eq!(state(&dir), before, "{phase}");
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn unclaimed_paths_and_foreign_control_files_stay_put() {
    for legacy in [false,true] {
        let (dir,next) = short_recovery("unclaimed", legacy);
        fs::write(dir.join(MODEL), b"EDIT-B-FAST").unwrap();
        let before = state(&dir);
        for _ in 0..2 {
            let msg = write_files_all_or_nothing(&dir, &next).unwrap_err();
            assert!(msg.contains(MODEL) && msg.contains("보존"));
            assert_eq!(state(&dir),before);
        }
        fs::remove_dir_all(dir).unwrap();
    }
    for name in [BEGIN_FILE, START_FILE] {
        let dir = fresh_scan(name, true);
        fs::write(dir.join(name), b"unrelated").unwrap();
        let before = state(&dir);
        for _ in 0..2 {
            assert!(write_files_all_or_nothing(&dir,&batch()).unwrap_err().contains(name));
            assert_eq!(state(&dir),before);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_quiet_handoff_can_resume_without_an_extra_original() {
    for legacy in [false,true] {
        for (phase, name) in [("begin-gone",BEGIN_FILE), ("witness-gone",START_FILE), ("done-cleanup", WRITE_LOG)] {
            let (dir,next) = short_recovery(&format!("resume-{phase}"),legacy);
            on_scan(phase, name, move || std::panic::resume_unwind(Box::new(phase)));
            let stopped = std::panic::catch_unwind(|| write_files_all_or_nothing(&dir,&next));
            ON_SCAN.with(|s| s.take());
            assert_eq!(stopped.unwrap_err().downcast_ref::<&str>(), Some(&phase));
            for _ in 0..2 {
                write_files_all_or_nothing(&dir,&next).unwrap();
                assert_eq!(state(&dir),next.clone().into_iter().collect());
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(windows)]
#[test]
fn unrelated_notes_do_not_mask_a_later_delivery_edit() {
    for (phase, item) in [("observe",MODEL), ("observe",OTHER), ("journal",WRITE_LOG),
                          ("acquire",MODEL), ("acquire",OTHER)] {
        for edit in [false,true] {
            let dir = fresh_scan(&format!("notes-{phase}-{item}-{edit}"), true);
            let memo = dir.join("notes.md");
            let victim = dir.join(OTHER);
            on_scan(phase, item, move || {
                fs::write(&memo,"not a delivery").unwrap();
                if edit {
                    let time = victim.metadata().unwrap().modified().unwrap();
                    fs::write(&victim, "B").unwrap();
                    fs::OpenOptions::new().write(true).open(&victim).unwrap().set_modified(time).unwrap();
                }
            });
            let result = write_files_all_or_nothing(&dir,&batch());
            ON_SCAN.with(|s| s.take());
            if edit {
                assert!(result.unwrap_err().contains("보존"));
                assert_eq!(fs::read(dir.join(OTHER)).unwrap(), b"B");
                unchanged_on_retries(&dir,OTHER);
            } else {
                result.unwrap();
                for _ in 0..2 { write_files_all_or_nothing(&dir,&batch()).unwrap(); }
                assert!(!dir.join(WRITE_LOG).exists());
                assert!(!dir.join(BEGIN_FILE).exists());
            }
            assert_eq!(fs::read(dir.join("notes.md")).unwrap(), b"not a delivery");
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
