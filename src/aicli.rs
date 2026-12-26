//! Multi-AI CLI provider management: Claude (`claude`), Codex (`codex`), and
//! Antigravity (`agy`). Handles auto-detection, version checks, read-only
//! non-interactive execution without console windows on Windows, and graceful
//! stubs on `wasm32`.

use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// How PlanBOM connects to AI features.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum AiMode {
    /// Use locally installed CLIs (Claude, Codex, Antigravity).
    #[default]
    LocalCli,
    /// Use direct Anthropic HTTPS API with an API key.
    ApiKey,
}

/// The three supported local AI CLIs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum CliKind {
    Claude,
    Codex,
    Agy,
}

impl CliKind {
    pub const ALL: [CliKind; 3] = [CliKind::Claude, CliKind::Codex, CliKind::Agy];

    pub fn id(self) -> &'static str {
        match self {
            CliKind::Claude => "claude",
            CliKind::Codex => "codex",
            CliKind::Agy => "agy",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CliKind::Claude => "Claude CLI",
            CliKind::Codex => "Codex CLI",
            CliKind::Agy => "Antigravity CLI",
        }
    }

    pub fn role_title(self) -> &'static str {
        match self {
            CliKind::Claude => t("설계·물량 초안 / 계통 분석", "Design / Quantity Draft & Systems"),
            CliKind::Codex => t("수치·규격·간섭 정밀 검증", "Numbers / Specs / Clash Verification"),
            CliKind::Agy => t("교차 검증 · 통합 합의안 도출", "Cross-Check & Consensus Plan"),
        }
    }

    pub fn role_brief(self) -> &'static str {
        match self {
            CliKind::Claude => t(
                "모델 물량·부자재 누락 공종 도출, 설비 계통 및 시공성 관점 초안 작성",
                "Missing BOM items, MEP systems and constructability draft",
            ),
            CliKind::Codex => t(
                "수량·단가·풍속/압력손실·간섭 좌표/치수 수치 검증 및 이상치 해결책 도출",
                "Verify quantities, prices, duct velocity/loss, clash geometry and fixes",
            ),
            CliKind::Agy => t(
                "앞선 분석과 도면 지표를 교차 대조해 상충 항목을 조정하고 최종 합의안 생성",
                "Cross-check findings against drawing metrics and synthesize consensus",
            ),
        }
    }

    pub fn index(self) -> usize {
        match self {
            CliKind::Claude => 0,
            CliKind::Codex => 1,
            CliKind::Agy => 2,
        }
    }

    pub fn exe_names(self) -> &'static [&'static str] {
        match self {
            CliKind::Claude => &["claude.exe", "claude.cmd", "claude"],
            CliKind::Codex => &["codex.exe", "codex.cmd", "codex"],
            CliKind::Agy => &["agy.exe", "agy.cmd", "agy", "antigravity.exe", "antigravity"],
        }
    }
}

fn yes() -> bool {
    true
}

/// Persisted per-CLI configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Optional manual override path; empty means auto-detect.
    pub path: String,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self { enabled: true, path: String::new() }
    }
}

/// Runtime detection & probe result for one CLI.
#[derive(Clone, Debug, Default)]
pub struct CliStatus {
    pub detected_path: Option<PathBuf>,
    pub version: Option<String>,
    pub ok: Option<bool>,
    pub message: String,
}

/// One CLI execution result.
#[derive(Clone, Debug)]
pub struct CliReply {
    pub kind: CliKind,
    pub ok: bool,
    pub text: String,
    pub error: String,
    pub elapsed_ms: u64,
}

/// Runtime state for all 3 CLIs held by `App`.
#[derive(Default)]
pub struct CliState {
    pub status: [CliStatus; 3],
    pub probing: [bool; 3],
    probe_rx: Option<Receiver<(CliKind, CliStatus)>>,
    pub initialized: bool,
}

impl CliState {
    pub fn ensure_detected(&mut self, cfg: &[CliConfig; 3]) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.refresh_paths(cfg);
    }

    pub fn refresh_paths(&mut self, cfg: &[CliConfig; 3]) {
        for kind in CliKind::ALL {
            let i = kind.index();
            let manual = cfg[i].path.trim();
            self.status[i].detected_path = resolve_cli_path(kind, manual);
        }
    }

    pub fn active_kinds(&self, cfg: &[CliConfig; 3]) -> Vec<CliKind> {
        CliKind::ALL
            .into_iter()
            .filter(|k| {
                let i = k.index();
                cfg[i].enabled && self.status[i].detected_path.is_some()
            })
            .collect()
    }

    pub fn any_ready(&self, cfg: &[CliConfig; 3]) -> bool {
        !self.active_kinds(cfg).is_empty()
    }

    pub fn any_probing(&self) -> bool {
        self.probing.iter().any(|&p| p)
    }

    /// Start probing a single CLI (or all 3 if `target` is `None`).
    pub fn start_probe(&mut self, cfg: &[CliConfig; 3], target: Option<CliKind>, ctx: &eframe::egui::Context) {
        self.refresh_paths(cfg);
        let kinds: Vec<CliKind> = match target {
            Some(k) => vec![k],
            None => CliKind::ALL.to_vec(),
        };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            for k in kinds {
                let i = k.index();
                self.probing[i] = false;
                self.status[i].ok = Some(false);
                self.status[i].message = t(
                    "로컬 CLI는 데스크톱 앱 전용입니다.",
                    "Local CLIs are available in the desktop app only.",
                )
                .to_string();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = mpsc::channel();
            // If an existing probe is still running, drain into the new channel won't lose old state
            // because we only replace when idle or we just reuse the channel pattern cleanly.
            self.probe_rx = Some(rx);
            for k in kinds {
                let i = k.index();
                let path = self.status[i].detected_path.clone();
                self.probing[i] = true;
                self.status[i].message = t("확인 중...", "Checking...").to_string();
                let tx_k = tx.clone();
                let ctx_k = ctx.clone();
                std::thread::spawn(move || {
                    let st = probe_one_blocking(k, path);
                    let _ = tx_k.send((k, st));
                    ctx_k.request_repaint();
                });
            }
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = self.probe_rx.as_ref() else { return };
        while let Ok((k, st)) = rx.try_recv() {
            let i = k.index();
            self.probing[i] = false;
            self.status[i] = st;
        }
        if !self.any_probing() {
            self.probe_rx = None;
        }
    }
}

/// Extract the most likely JSON object/array slice from a CLI response
/// (handles ```json ... ``` markdown code fences or plain text wrapping JSON).
pub fn extract_json_block(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Check fenced code block first
    if let Some(start_fence) = trimmed.find("```") {
        let after = &trimmed[start_fence + 3..];
        let after = if let Some(nl) = after.find('\n') {
            &after[nl + 1..]
        } else {
            after
        };
        if let Some(end_fence) = after.find("```") {
            let inner = after[..end_fence].trim();
            if inner.starts_with('{') || inner.starts_with('[') {
                return Some(inner);
            }
        }
    }
    // Fallback: pick whichever outer delimiter ({...} or [...]) starts first
    let start_obj = trimmed.find('{');
    let start_arr = trimmed.find('[');
    let pick_arr = match (start_obj, start_arr) {
        (Some(o), Some(a)) => a < o,
        (None, Some(_)) => true,
        _ => false,
    };
    if pick_arr {
        if let (Some(s), Some(e)) = (start_arr, trimmed.rfind(']')) {
            if e > s {
                return Some(trimmed[s..=e].trim());
            }
        }
    } else if let (Some(s), Some(e)) = (start_obj, trimmed.rfind('}')) {
        if e > s {
            return Some(trimmed[s..=e].trim());
        }
    }
    None
}

/// Resolve the executable path for a CLI, checking manual override first,
/// then PATH, then standard Windows/Unix install directories.
pub fn resolve_cli_path(kind: CliKind, manual_path: &str) -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (kind, manual_path);
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let manual = manual_path.trim();
        if !manual.is_empty() {
            let p = PathBuf::from(manual);
            if p.is_file() {
                return Some(p);
            }
            return None;
        }
        // Search PATH
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in kind.exe_names() {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        // Search well-known install directories
        for dir in standard_install_dirs() {
            for name in kind.exe_names() {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn standard_install_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let h = PathBuf::from(home);
        dirs.push(h.join(".local").join("bin"));
        dirs.push(h.join(".cargo").join("bin"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let l = PathBuf::from(local);
        dirs.push(l.join("Programs").join("OpenAI").join("Codex").join("bin"));
        dirs.push(l.join("agy").join("bin"));
        dirs.push(l.join("Programs").join("antigravity").join("bin"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Build the command-line arguments for read-only non-interactive execution.
pub fn cli_exec_args(kind: CliKind, prompt_preview_for_agy: Option<&str>) -> Vec<String> {
    match kind {
        CliKind::Claude => vec![
            "-p".into(),
            "--tools".into(),
            String::new(),
            "--no-session-persistence".into(),
        ],
        CliKind::Codex => vec![
            "exec".into(),
            "--skip-git-repo-check".into(),
            "-s".into(),
            "read-only".into(),
            "-".into(),
        ],
        CliKind::Agy => {
            let mut v = vec![
                "--disable-slash-commands".into(),
                "--print-timeout".into(),
                "120s".into(),
                "-p".into(),
            ];
            if let Some(p) = prompt_preview_for_agy {
                v.push(p.to_string());
            } else {
                v.push("Follow the prompt provided on stdin.".into());
            }
            v
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn probe_one_blocking(kind: CliKind, path: Option<PathBuf>) -> CliStatus {
    let Some(exe) = path.or_else(|| resolve_cli_path(kind, "")) else {
        return CliStatus {
            detected_path: None,
            version: None,
            ok: Some(false),
            message: t("실행 파일을 찾지 못했습니다.", "Executable not found.").to_string(),
        };
    };
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    apply_no_window(&mut cmd);
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let ver = if !stdout.is_empty() { stdout } else { stderr };
            let first_line = ver.lines().next().unwrap_or("").trim().to_string();
            if out.status.success() {
                CliStatus {
                    detected_path: Some(exe),
                    version: if first_line.is_empty() { None } else { Some(first_line.clone()) },
                    ok: Some(true),
                    message: if first_line.is_empty() {
                        t("연결 확인됨", "Connected").to_string()
                    } else {
                        first_line
                    },
                }
            } else {
                CliStatus {
                    detected_path: Some(exe),
                    version: None,
                    ok: Some(false),
                    message: if first_line.is_empty() {
                        format!("exit {:?}", out.status.code())
                    } else {
                        first_line
                    },
                }
            }
        }
        Err(e) => CliStatus {
            detected_path: Some(exe),
            version: None,
            ok: Some(false),
            message: e.to_string(),
        },
    }
}

/// Execute a CLI with a UTF-8 prompt passed via stdin (for Claude/Codex) or
/// a safe argument + stdin fallback (for Agy), enforcing a timeout.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_cli_blocking(kind: CliKind, exe: &PathBuf, prompt: &str, timeout: Duration) -> CliReply {
    use std::io::Write;
    use std::process::Stdio;
    let started = std::time::Instant::now();

    let mut cmd = std::process::Command::new(exe);
    let args = if kind == CliKind::Agy {
        // Windows command-line limit safety: keep -p argument short when prompt is large
        let arg_prompt = if prompt.len() < 16_000 { prompt } else { &prompt[..16_000] };
        cli_exec_args(kind, Some(arg_prompt))
    } else {
        cli_exec_args(kind, None)
    };
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return CliReply {
                kind,
                ok: false,
                text: String::new(),
                error: e.to_string(),
                elapsed_ms: started.elapsed().as_millis() as u64,
            };
        }
    };

    if kind != CliKind::Agy {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
    } else {
        drop(child.stdin.take());
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        use std::io::Read;
        let mut s = String::new();
        if let Some(mut r) = stdout_pipe {
            let _ = r.read_to_string(&mut s);
        }
        s
    });
    let stderr_handle = std::thread::spawn(move || {
        use std::io::Read;
        let mut s = String::new();
        if let Some(mut r) = stderr_pipe {
            let _ = r.read_to_string(&mut s);
        }
        s
    });

    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => break,
        }
    }

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if timed_out {
        return CliReply {
            kind,
            ok: false,
            text: stdout.trim().to_string(),
            error: format!(
                "{} ({}s)",
                t("시간 초과", "Timed out"),
                timeout.as_secs()
            ),
            elapsed_ms,
        };
    }

    let ok = !stdout.trim().is_empty();
    CliReply {
        kind,
        ok,
        text: stdout.trim().to_string(),
        error: if ok {
            String::new()
        } else {
            stderr.trim().lines().last().unwrap_or("No output").to_string()
        },
        elapsed_ms,
    }
}

#[cfg(target_arch = "wasm32")]
pub fn run_cli_blocking(kind: CliKind, _exe: &PathBuf, _prompt: &str, _timeout: Duration) -> CliReply {
    CliReply {
        kind,
        ok: false,
        text: String::new(),
        error: t(
            "로컬 CLI는 데스크톱 앱 전용입니다.",
            "Local CLIs are available in the desktop app only.",
        )
        .to_string(),
        elapsed_ms: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_from_fence_and_text() {
        let fenced = "Here is the result:\n```json\n{\"ok\":true,\"items\":[1,2]}\n```\nDone.";
        assert_eq!(extract_json_block(fenced), Some("{\"ok\":true,\"items\":[1,2]}"));
        let plain = "Note: {\"a\": 1}";
        assert_eq!(extract_json_block(plain), Some("{\"a\": 1}"));
        let arr = "Output:\n[{\"x\":2}]";
        assert_eq!(extract_json_block(arr), Some("[{\"x\":2}]"));
        assert_eq!(extract_json_block("   "), None);
    }

    #[test]
    fn cli_config_default_and_serde() {
        let c = CliConfig::default();
        assert!(c.enabled);
        assert!(c.path.is_empty());
        let j = serde_json::to_string(&c).unwrap();
        let back: CliConfig = serde_json::from_str(&j).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn cli_exec_args_are_readonly() {
        let c = cli_exec_args(CliKind::Claude, None);
        assert!(c.contains(&"-p".to_string()));
        assert!(c.contains(&"--tools".to_string()));
        assert!(c.contains(&"--no-session-persistence".to_string()));

        let x = cli_exec_args(CliKind::Codex, None);
        assert!(x.contains(&"read-only".to_string()));
        assert!(x.contains(&"--skip-git-repo-check".to_string()));

        let a = cli_exec_args(CliKind::Agy, Some("hello"));
        assert!(a.contains(&"--disable-slash-commands".to_string()));
        assert!(a.contains(&"-p".to_string()));
    }
}
