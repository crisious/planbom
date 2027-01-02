//! The release command line, run as a program (cli-6, cli-8, cli-10, cli-3, cli-13).
//! Every run has `--auto-bim` (or an MCP mode), so no window opens.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_bom_like_plan");

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(tag: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("planbom-it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// (exit code, stdout, stderr)
fn run(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(EXE).args(args).current_dir(cwd).stdin(Stdio::null()).output().expect("run the exe");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

#[test]
fn bad_command_lines_write_nothing() {
    let d = dir("args");
    std::fs::write(d.0.join("ok.json"), "{}").unwrap();
    // --out without a folder: 1, and no autobim-out
    let (c, _, e) = run(&d.0, &["--auto-bim", "ok.json", "--out"]);
    assert_eq!(c, 1, "{e}");
    assert!(e.contains("--out 뒤에 출력 폴더가 없습니다."), "{e}");
    assert!(!d.0.join("autobim-out").exists());
    // an option where the folder goes
    let (c, _, e) = run(&d.0, &["--auto-bim", "ok.json", "--out", "--verbose"]);
    assert_eq!(c, 1);
    assert!(e.contains("--out 뒤에 출력 폴더가 아니라 --verbose이 있습니다."), "{e}");
    // an option given twice: usage and 1, nothing written
    let (c, _, e) = run(&d.0, &["--auto-bim", "ok.json", "--out", "dA", "--out", "dB"]);
    assert_eq!(c, 1);
    assert!(e.contains("같은 옵션을 두 번 주었습니다: --out") && e.contains("사용법:"), "{e}");
    assert!(!d.0.join("dA").exists() && !d.0.join("dB").exists());
    let (c, _, _) = run(&d.0, &["--auto-bim", "bad.json", "--auto-bim", "ok.json", "--out", "dC"]);
    assert_eq!(c, 1);
    assert!(!d.0.join("dC").exists());
    // --mcp-sandbox without a file: 1, not a window
    let (c, _, e) = run(&d.0, &["--mcp-sandbox"]);
    assert_eq!(c, 1);
    assert!(e.contains("--mcp-sandbox 뒤에 프로젝트 파일이 없습니다."), "{e}");
}

/// A run that must end by itself: a window that opened instead is killed and fails the test.
fn run_os(cwd: &Path, args: &[std::ffi::OsString]) -> (i32, String) {
    let mut child = Command::new(EXE).args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().expect("run the exe");
    let start = std::time::Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            let mut e = String::new();
            std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut e).unwrap();
            return (s.code().unwrap_or(-1), e);
        }
        if start.elapsed() > std::time::Duration::from_secs(60) {
            let _ = child.kill();
            panic!("{args:?} did not end (a window opened?)");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// 3.3 (files-2, files-5, files-6): a value option never takes the next option; a console
/// option never lets a wrong command open the window; an argument that is not valid text
/// is a Korean message and 1; an empty brief path and a repeated MCP option say the right
/// thing.
#[test]
fn wrong_console_commands_end_with_a_message() {
    let d = dir("opts");
    std::fs::write(d.0.join("ok.json"), "{}").unwrap();
    let os = |a: &[&str]| -> Vec<std::ffi::OsString> { a.iter().map(Into::into).collect() };
    let (c, e) = run_os(&d.0, &os(&["--out", "--auto-bim", "ok.json"]));
    assert_eq!(c, 1, "{e}");
    assert!(e.contains("--out 뒤에 출력 폴더가 아니라 --auto-bim이 있습니다."), "{e}");
    assert!(!d.0.join("autobim-out").exists());
    let (c, e) = run_os(&d.0, &os(&["--screenshot", "--auto-bim", "ok.json", "--out", "s"]));
    assert_eq!(c, 3, "--auto-bim is read: {e}");
    let (c, e) = run_os(&d.0, &os(&["--out", "--mcp-sandbox", "p.planbom"]));
    assert_eq!(c, 1);
    assert!(e.contains("--out 뒤에 출력 폴더가 아니라 --mcp-sandbox이 있습니다."), "{e}");
    let (c, e) = run_os(&d.0, &os(&["--out", "x"]));
    assert_eq!(c, 1);
    assert!(e.contains("--out은 --auto-bim이나 --mcp-sandbox와 함께 씁니다."), "{e}");
    let (c, e) = run_os(&d.0, &os(&["--auto-bim", ""]));
    assert_eq!(c, 1);
    assert!(e.contains("--auto-bim 뒤에 브리프 파일이 없습니다."), "{e}");
    let (c, e) = run_os(&d.0, &os(&["--mcp-sandbox", "p.planbom", "--mcp-sandbox", "p.planbom"]));
    assert_eq!(c, 1);
    assert!(e.contains("같은 옵션을 두 번 주었습니다: --mcp-sandbox") && e.contains("사용법: bom_like_plan --mcp") && !e.contains("--auto-bim <"), "{e}");
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let bad = |s: &str| {
            let mut w: Vec<u16> = s.encode_utf16().collect();
            w.push(0xD800);
            std::ffi::OsString::from_wide(&w)
        };
        for args in [vec!["--auto-bim".into(), "ok.json".into(), "--out".into(), bad("x")], vec!["--auto-bim".into(), bad("b"), "--out".into(), "y".into()], vec!["--auto-bim".into(), "ok.json".into(), bad("z"), "--out".into(), "w".into()]] {
            let (c, e) = run_os(&d.0, &args);
            assert_eq!(c, 1, "{e}");
            assert!(e.contains("읽을 수 없는 글자가 든 인자가 있습니다") && !e.contains("panicked"), "{e}");
        }
        assert!(!d.0.join("y").exists() && !d.0.join("w").exists());
    }
}

#[test]
fn runs_tell_what_was_left_and_keep_their_exit_code() {
    let d = dir("run");
    std::fs::write(d.0.join("ok.json"), "{}").unwrap();
    std::fs::write(d.0.join("bad.json"), r#"{"widht_mm":30000}"#).unwrap();
    // a left-over argument is named; the default office is conditional (3)
    let (c, out, e) = run(&d.0, &["--auto-bim", "ok.json", "--out", "o", "x"]);
    assert_eq!(c, 3, "{out}{e}");
    assert!(e.contains("남는 인자 x은 무시했습니다."), "{e}");
    assert!(out.contains("27 files written to o"), "{out}");
    // an input error with an earlier delivery in the folder
    let (c, _, e) = run(&d.0, &["--auto-bim", "bad.json", "--out", "o"]);
    assert_eq!(c, 1);
    assert!(e.contains("이전 실행의 납품 파일 27개가 그대로 있습니다") && e.contains("이번 실행의 결과가 아닙니다."), "{e}");
    // cli-13: the reader closes stdout at once; the exit code is still the verdict's
    let mut child = Command::new(EXE).args(["--auto-bim", "ok.json", "--out", "o2"]).current_dir(&d.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    drop(child.stdout.take());
    assert_eq!(child.wait().unwrap().code(), Some(3));
    // 3.1 (was cli-12): a temporary file an earlier version left is not in a write log,
    // so it is named and left alone
    std::fs::write(d.0.join("o").join("drawings.pdf.planbom-tmp-4294967290"), b"x").unwrap();
    let (c, _, e) = run(&d.0, &["--auto-bim", "ok.json", "--out", "o"]);
    assert_eq!(c, 3);
    assert!(e.contains("전 판이 남긴 임시 파일 1개(drawings.pdf.planbom-tmp-4294967290)는 건드리지 않음"), "{e}");
    assert_eq!(std::fs::read(d.0.join("o").join("drawings.pdf.planbom-tmp-4294967290")).unwrap(), b"x");
}

/// cli-3: the output folder holds a file the brief reads.
#[test]
fn inputs_of_the_brief_are_not_overwritten() {
    let d = dir("inputs");
    std::fs::write(d.0.join("ok.json"), "{}").unwrap();
    assert_eq!(run(&d.0, &["--auto-bim", "ok.json", "--out", "made"]).0, 3);
    let work = d.0.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::copy(d.0.join("made").join("model.ifc"), work.join("model.ifc")).unwrap();
    let ifc = std::fs::read(work.join("model.ifc")).unwrap();
    std::fs::write(work.join("brief.json"), r#"{"ref_ifc_path":"model.ifc","project_name":"X"}"#).unwrap();
    let (c, _, e) = run(&work, &["--auto-bim", "brief.json", "--out", "."]);
    assert_eq!(c, 1, "{e}");
    assert!(e.contains("출력 폴더의 model.ifc는 브리프가 쓰는 입력 파일입니다. 다른 --out을 주세요"), "{e}");
    assert_eq!(std::fs::read(work.join("model.ifc")).unwrap(), ifc, "the reference is kept");
    assert!(!work.join("model.planbom").exists(), "nothing written");
    let (code,_,err)=run(&d.0,&["--auto-bim","work/brief.json","--out","work"]);
    assert_eq!(code,1,"{err}");
    assert_eq!(std::fs::read(work.join("model.ifc")).unwrap(),ifc);
    // 3.2 (files-4): the same brief by \\localhost\c$: the paths differ, the file does not
    #[cfg(windows)]
    {
        let full = work.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if let Some(rest) = full.strip_prefix("C:\\").or_else(|| full.strip_prefix("c:\\")) {
            let unc = format!(r"\\localhost\c$\{rest}\brief.json");
            assert!(std::path::Path::new(&unc).is_file(), "{unc}");
            let (c, _, e) = run(&work, &["--auto-bim", &unc, "--out", "."]);
            assert_eq!(c, 1, "{e}");
            assert!(e.contains("출력 폴더의 model.ifc는 브리프가 쓰는 입력 파일입니다"), "{e}");
            assert_eq!(std::fs::read(work.join("model.ifc")).unwrap(), ifc);
            assert!(!work.join("model.planbom").exists());
        }
    }
    // the brief itself under a delivery name
    std::fs::write(work.join("cobie-2.4.json"), "{}").unwrap();
    let (c, _, e) = run(&work, &["--auto-bim", "cobie-2.4.json", "--out", "."]);
    assert_eq!(c, 1);
    assert!(e.contains("출력 폴더의 cobie-2.4.json는 브리프가 쓰는 입력 파일입니다"), "{e}");
    assert_eq!(std::fs::read_to_string(work.join("cobie-2.4.json")).unwrap(), "{}");
}

#[test]
fn interrupted_delivery_messages_and_distinct_hard_links() {
    let d=dir("recovery");
    let out=d.0.join("o");
    std::fs::create_dir(&out).unwrap();
    let input=d.0.join("ok.json");
    std::fs::write(&input,b"{}").unwrap();
    std::fs::hard_link(&input,out.join("cobie-2.4.json")).unwrap();
    let deliver=||run(&d.0,&["--auto-bim","ok.json","--out","o"]);
    let (code,_,err)=deliver();
    assert_eq!(code,3,"{err}");
    assert_eq!(std::fs::read(&input).unwrap(),b"{}");
    assert_ne!(std::fs::read(out.join("cobie-2.4.json")).unwrap(),b"{}");
    let log=out.join(".planbom-write.json");
    let backup=out.join("model.ifc.planbom-old");
    std::fs::rename(out.join("model.ifc"),&backup).unwrap();
    std::fs::write(&log,b"").unwrap();
    let (code,_,err)=deliver();
    assert_eq!(code,1);
    assert!(err.contains("model.ifc.planbom-old") && err.contains("옛 파일을 확인한 뒤 이 기록을 지우고 다시 실행하세요"),"{err}");
    let (code,_,err)=run(&d.0,&["--auto-bim","missing.json","--out","o"]);
    assert_eq!(code,1);
    assert!(err.contains("멈춘 실행의 기록이 있어 결과가 섞여 있을 수 있음"),"{err}");
    std::fs::write(&log,r#"{"files":[{"name":"model.ifc","old":"model.ifc.planbom-old","tmp":"model.ifc.planbom-tmp"}]}"#).unwrap();
    let (code,stdout,err)=deliver();
    assert_eq!(code,3,"{err}");
    assert!(format!("{stdout}{err}").contains("덮어쓴 파일 27개"),"{stdout} {err}");
    assert!(std::fs::read_to_string(out.join("bim-verification-report.md")).unwrap().contains("덮어쓴 파일 27개"));
    assert!(!backup.exists() && !log.exists());
}

#[test]
fn options_name_the_required_mode() {
    let d=dir("partners");
    for (args,partner) in [
        (vec!["--live-cli"],"--auto-bim"),
        (vec!["--allow-write"],"--mcp-sandbox"),
        (vec!["--auto-bim","bad","--allow-write"],"--mcp-sandbox"),
        (vec!["--mcp-sandbox","bad","--live-cli"],"--auto-bim"),
        (vec!["--autobim","--live-cli"],"--auto-bim"),
    ] {
        let (code,err)=run_os(&d.0,&args.iter().map(Into::into).collect::<Vec<_>>());
        assert_eq!(code,1,"{args:?} {err}");
        assert!(err.contains(partner) && err.contains("함께 씁니다"),"{args:?} {err}");
        if args[0]=="--autobim" {assert!(err.lines().next().unwrap().contains("모르는 옵션 --autobim"),"{err}");}
    }
}

#[test]
fn repeated_sandbox_does_not_write() {
    let d = dir("sandbox-repeat");
    for f in ["a.json","b.json"] {
        std::fs::write(d.0.join(f), "{}").unwrap();
    }
    for args in [vec!["--mcp-sandbox","a.json","--mcp-sandbox","b.json","--out","r.json"], vec!["--mcp-sandbox=a.json","--mcp-sandbox=b.json","--out","r.json"]] {
        let (code,_,err) = run(&d.0,&args);
        assert_eq!(code,1,"{err}");
        assert!(!d.0.join("r.json").exists());
    }
}

#[test]
fn blocked_upper_storey_is_counted_in_both_checks() {
    let d = dir("riser-upper-storey");
    let input = r#"{"levels":3,"ref_obstacles":[[[600,5900,7600],[1700,6700,7750]]]}"#;
    std::fs::write(d.0.join("upper.json"), input).unwrap();
    let (code, _, err) = run(&d.0, &["--auto-bim", "upper.json", "--out", "delivery"]);
    assert_eq!(code, 2, "{err}");
    let md = std::fs::read_to_string(d.0.join("delivery/bim-verification-report.md")).unwrap();
    let blocked: Vec<_> = md.lines().filter(|line| {
        line.contains("[CRITICAL][G3_CLASH/CLASH]") && line.contains("2F 배관")
            && line.contains("층간 자리를 막습니다")
    }).collect();
    for system in ["냉온수 공급", "냉온수 환수", "오수"] {
        assert_eq!(blocked.iter().filter(|s| s.contains(system)).count(), 1, "{blocked:?}");
    }
    // The two hydronic sections were already counted. The blocked sanitary
    // section adds one to the denominator even though it has no size rule.
    let conn = md.lines().find(|line| line.starts_with("| G2_CONN |")).unwrap();
    assert!(conn.contains("입상 10구간 중 끊김 3개, 연결 분모 934개, 미연결 합계 3개"), "{conn}");
    let ratio = conn.split('|').nth(5).unwrap().trim();
    assert_eq!(ratio, format!("{:.3}", 1.0 - 3.0 / 934.0));
}

#[test]
fn recovery_protects_input_sidecars_and_ambiguous_legacy_files() {
    let d = dir("protected");
    let out = d.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let log = out.join(".planbom-write.json");
    let tmp = out.join("model.ifc.planbom-tmp");
    let backup = out.join("model.ifc.planbom-old");
    let model = out.join("model.ifc");
    let journal = r#"{"files":[{"name":"model.ifc","old":"model.ifc.planbom-old","tmp":"model.ifc.planbom-tmp","size":5,"crc":853165773}]}"#;
    std::fs::write(&log, journal).unwrap();
    std::fs::write(&tmp, "{}").unwrap();
    std::fs::write(&backup, "A_OLD").unwrap();
    let (code, _, err) = run(&d.0, &["--auto-bim", "out/model.ifc.planbom-tmp", "--out", "out"]);
    assert_eq!(code, 1);
    assert!(err.contains("model.ifc.planbom-tmp") && err.contains("입력 파일"), "{err}");
    assert_eq!(std::fs::read(&tmp).unwrap(), b"{}");
    assert_eq!(std::fs::read(&backup).unwrap(), b"A_OLD");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), journal);
    assert!(!model.exists());

    std::fs::remove_file(&backup).unwrap();
    std::fs::write(d.0.join("brief.json"), "{}").unwrap();
    std::fs::write(&tmp, "A_NEW").unwrap();
    std::fs::write(&model, "B_CHANGED").unwrap();
    let save = || run(&d.0, &["--auto-bim", "brief.json", "--out", "out"]);
    for _ in 0..2 {
        let (code, _, err) = save();
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("model.ifc") && err.contains(".planbom-write.json") && err.contains("보존"), "{err}");
        assert_eq!(std::fs::read(&tmp).unwrap(), b"A_NEW");
        assert_eq!(std::fs::read(&model).unwrap(), b"B_CHANGED");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), journal);
    }
    // Removing the resolved journal deliberately starts a fresh, explicit save.
    std::fs::remove_file(&log).unwrap();
    let (code, _, err) = save();
    assert_eq!(code, 3, "{err}");
    assert_ne!(std::fs::read(&model).unwrap(), b"B_CHANGED");
    assert_eq!(std::fs::read(&tmp).unwrap(), b"A_NEW");
    assert!(!log.exists());
}

/// brief3 v8, v8c: a phrase the sentence reader does not read is an input error that says
/// both ways to write it; nothing is written.
#[test]
fn unread_phrases_say_what_to_write() {
    let d = dir("unread");
    std::fs::write(d.0.join("s.txt"), "사무실 28m x 18m 덕트 제외 안 함, 3개층, 배관 필요 없음").unwrap();
    let (c, _, e) = run(&d.0, &["--auto-bim", "s.txt", "--out", "o"]);
    assert_eq!(c, 1, "{e}");
    assert!(!d.0.join("o").exists());
    for m in [
        "[autobim] 입력 오류 3건 (출력 폴더를 만들지 않음):",
        "  - \"덕트 제외 안 함\"은 읽지 않습니다. 덕트를 빼려면 \"덕트 제외\"로 적고, 넣으려면 이 말을 지워 주세요.",
        "  - \"3개층\"은 읽지 않습니다. 층수는 \"지상 3층\"으로 적어 주세요.",
        "  - \"배관 필요 없음\"은 읽지 않습니다. 배관을 빼려면 \"배관 제외\"로 적고, 넣으려면 이 말을 지워 주세요.",
    ] {
        assert!(e.contains(m), "{m}\n{e}");
    }
}
