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

/// Wave 4 public alias for `CliKind`.
pub type Wave4CliKind = CliKind;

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
        let arg_prompt = if prompt.len() < 16_000 {
            prompt
        } else {
            let mut end = 16_000;
            while end > 0 && !prompt.is_char_boundary(end) {
                end -= 1;
            }
            &prompt[..end]
        };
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

// ---------------------------------------------------------------------------
// Wave 4: Agentic 3-CLI Runtime
// ---------------------------------------------------------------------------

/// Specification for launching PlanBOM's isolated `--mcp-sandbox` MCP server.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct McpSandboxSpec {
    pub exe_path: String,
    pub snapshot_path: String,
    pub allow_write: bool,
    pub out_path: Option<String>,
    pub allowed_tools: Vec<String>,
}

/// Request payload for an agentic local CLI invocation.
#[derive(Clone, Debug)]
pub struct AgenticRequest {
    pub cli: Wave4CliKind,
    pub system_prompt: String,
    pub user_prompt: String,
    pub json_schema: Option<String>,
    pub image_paths: Vec<String>,
    pub context_files: Vec<(String, String)>,
    pub mcp_sandbox: Option<McpSandboxSpec>,
    pub timeout_secs: u64,
}

/// Parsed streaming event emitted by `stream-json` or JSONL CLI outputs.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AgenticEvent {
    pub kind: String,
    pub tool_name: Option<String>,
    pub text: String,
}

/// Unified response from `run_agentic_cli`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AgenticResponse {
    pub ok: bool,
    pub raw_output: String,
    pub structured_json: Option<String>,
    pub events: Vec<AgenticEvent>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

/// Cooperative cancellation handle shared between UI/orchestrator and CLI runner.
#[derive(Clone)]
pub struct CliCancelHandle(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Default for CliCancelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl CliCancelHandle {
    pub fn new() -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Extract structured JSON from a CLI response: direct JSON parse first,
/// then fallback to fenced ```json ... ``` code block extraction.
pub fn extract_structured_json(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return Some(trimmed.to_string());
    }
    if let Some(block) = extract_json_block(trimmed) {
        if serde_json::from_str::<serde_json::Value>(block).is_ok() {
            return Some(block.to_string());
        }
    }
    None
}

/// Parse `stream-json` (Claude / Agy) or JSONL (`codex --json`) lines into
/// normalized `AgenticEvent` entries and assemble the final assistant text.
pub fn parse_stream_events(raw: &str) -> (Vec<AgenticEvent>, String) {
    let mut events = Vec::new();
    let mut assembled = String::new();
    let mut final_result: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let ty = v
            .get("type")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();

        match ty.as_str() {
            "assistant" => {
                // Claude / Agy stream-json assistant message
                if let Some(content) = v
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_array())
                {
                    for item in content {
                        let it = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
                        if it == "tool_use" {
                            let name = item.get("name").and_then(|x| x.as_str()).map(|s| s.to_string());
                            let input_str = item
                                .get("input")
                                .map(|i| i.to_string())
                                .unwrap_or_default();
                            events.push(AgenticEvent {
                                kind: "tool_use".to_string(),
                                tool_name: name,
                                text: input_str,
                            });
                        } else if let Some(txt) = item.get("text").and_then(|x| x.as_str()) {
                            if !assembled.is_empty() {
                                assembled.push('\n');
                            }
                            assembled.push_str(txt);
                            events.push(AgenticEvent {
                                kind: "assistant".to_string(),
                                tool_name: None,
                                text: txt.to_string(),
                            });
                        }
                    }
                } else if let Some(txt) = v.get("text").and_then(|x| x.as_str()) {
                    if !assembled.is_empty() {
                        assembled.push('\n');
                    }
                    assembled.push_str(txt);
                    events.push(AgenticEvent {
                        kind: "assistant".to_string(),
                        tool_name: None,
                        text: txt.to_string(),
                    });
                }
            }
            "tool_use" => {
                let name = v
                    .get("name")
                    .or_else(|| v.get("tool"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let text = v
                    .get("input")
                    .map(|i| i.to_string())
                    .or_else(|| v.get("text").and_then(|x| x.as_str()).map(|s| s.to_string()))
                    .unwrap_or_default();
                events.push(AgenticEvent {
                    kind: "tool_use".to_string(),
                    tool_name: name,
                    text,
                });
            }
            "tool_result" => {
                let name = v
                    .get("tool_name")
                    .or_else(|| v.get("name"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let text = v
                    .get("content")
                    .map(|c| {
                        c.as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| c.to_string())
                    })
                    .unwrap_or_default();
                events.push(AgenticEvent {
                    kind: "tool_result".to_string(),
                    tool_name: name,
                    text,
                });
            }
            "result" => {
                let res_text = v
                    .get("result")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .or_else(|| v.get("structured_output").map(|x| x.to_string()))
                    .unwrap_or_default();
                if !res_text.is_empty() {
                    final_result = Some(res_text.clone());
                }
                events.push(AgenticEvent {
                    kind: "result".to_string(),
                    tool_name: None,
                    text: res_text,
                });
            }
            "error" => {
                let msg = v
                    .get("message")
                    .or_else(|| v.get("error"))
                    .map(|m| {
                        m.as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| m.to_string())
                    })
                    .unwrap_or_default();
                events.push(AgenticEvent {
                    kind: "error".to_string(),
                    tool_name: None,
                    text: msg,
                });
            }
            "item.completed" => {
                // Codex JSONL event format
                if let Some(item) = v.get("item") {
                    let it = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
                    match it {
                        "agent_message" => {
                            if let Some(txt) = item.get("text").and_then(|x| x.as_str()) {
                                final_result = Some(txt.to_string());
                                events.push(AgenticEvent {
                                    kind: "assistant".to_string(),
                                    tool_name: None,
                                    text: txt.to_string(),
                                });
                            }
                        }
                        "mcp_tool_call" | "command_execution" => {
                            let name = item
                                .get("tool")
                                .or_else(|| item.get("name"))
                                .and_then(|x| x.as_str())
                                .map(|s| s.to_string());
                            let text = item
                                .get("result")
                                .or_else(|| item.get("output"))
                                .map(|x| {
                                    x.as_str()
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| x.to_string())
                                })
                                .unwrap_or_default();
                            events.push(AgenticEvent {
                                kind: "tool_result".to_string(),
                                tool_name: name,
                                text,
                            });
                        }
                        _ => {}
                    }
                }
            }
            other if !other.is_empty() => {
                let text = v
                    .get("text")
                    .or_else(|| v.get("message"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if !text.is_empty() {
                    events.push(AgenticEvent {
                        kind: other.to_string(),
                        tool_name: None,
                        text,
                    });
                }
            }
            _ => {}
        }
    }

    let final_text = final_result.unwrap_or_else(|| {
        if !assembled.is_empty() {
            assembled
        } else {
            raw.trim().to_string()
        }
    });
    (events, final_text)
}

/// Build the MCP sandbox JSON config payload for Claude `--mcp-config` / Agy `--settings`.
pub fn build_mcp_sandbox_json(spec: &McpSandboxSpec) -> String {
    let mut args = vec!["--mcp-sandbox".to_string(), spec.snapshot_path.clone()];
    if spec.allow_write {
        args.push("--allow-write".to_string());
    }
    if let Some(ref out_p) = spec.out_path {
        if !out_p.is_empty() {
            args.push("--out".to_string());
            args.push(out_p.clone());
        }
    }
    let val = serde_json::json!({
        "mcpServers": {
            "planbom": {
                "command": spec.exe_path,
                "args": args,
            }
        }
    });
    val.to_string()
}

/// Build verified CLI arguments for agentic execution.
///
/// Paths to temporary files (MCP config, schema file, last-message file,
/// Agy settings/workspace dir) are supplied by the caller so this function
/// stays pure and directly unit-testable.
pub fn build_agentic_args(
    req: &AgenticRequest,
    mcp_config_path: Option<&str>,
    schema_path: Option<&str>,
    last_msg_path: Option<&str>,
    settings_path: Option<&str>,
    agy_workspace_dir: Option<&str>,
) -> Vec<String> {
    match req.cli {
        CliKind::Claude => {
            let mut args = vec![
                "-p".to_string(),
                "--no-session-persistence".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
                "--tools".to_string(),
                String::new(),
            ];
            if !req.system_prompt.trim().is_empty() {
                args.push("--system-prompt".to_string());
                args.push(req.system_prompt.clone());
            }
            if let Some(ref schema) = req.json_schema {
                if !schema.trim().is_empty() {
                    args.push("--json-schema".to_string());
                    args.push(schema.clone());
                }
            }
            if let Some(mcp_p) = mcp_config_path {
                args.push("--mcp-config".to_string());
                args.push(mcp_p.to_string());
                args.push("--strict-mcp-config".to_string());
            }
            args
        }
        CliKind::Codex => {
            let mut args = vec![
                "exec".to_string(),
                "--ephemeral".to_string(),
                "--skip-git-repo-check".to_string(),
                "-s".to_string(),
                "read-only".to_string(),
                "--json".to_string(),
            ];
            if let Some(sp) = schema_path {
                args.push("--output-schema".to_string());
                args.push(sp.to_string());
            }
            for img in &req.image_paths {
                args.push("-i".to_string());
                args.push(img.clone());
            }
            if let Some(lp) = last_msg_path {
                args.push("-o".to_string());
                args.push(lp.to_string());
            }
            // Note: legacy `-c` MCP override is deprecated in codex-cli 0.180.0;
            // we intentionally omit it on the default path.
            args.push("-".to_string());
            args
        }
        CliKind::Agy => {
            let timeout = req.timeout_secs.max(1);
            let mut args = vec![
                "--disable-slash-commands".to_string(),
                "--print-timeout".to_string(),
                format!("{}s", timeout),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--sandbox".to_string(),
            ];
            if let Some(ref schema) = req.json_schema {
                if !schema.trim().is_empty() {
                    args.push("--json-schema".to_string());
                    args.push(schema.clone());
                }
            }
            if let Some(sp) = settings_path {
                args.push("--settings".to_string());
                args.push(sp.to_string());
            }
            if let Some(ws) = agy_workspace_dir {
                args.push("--add-dir".to_string());
                args.push(ws.to_string());
            }
            args.push("-p".to_string());
            args.push(
                "Read prompt.md and all context files in the added directory (including images under views/), then respond strictly following the requested format."
                    .to_string(),
            );
            args
        }
    }
}

/// RAII guard that removes a temporary session directory on drop.
#[cfg(not(target_arch = "wasm32"))]
struct TempDirGuard(PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl TempDirGuard {
    fn create(prefix: &str) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{}-{}-{}-{}", prefix, pid, ts, seq));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Package `req` context files, prompt, and images into a workspace directory
/// for `agy --add-dir` so `-p` never hits the 16KB Windows command-line limit.
#[cfg(not(target_arch = "wasm32"))]
pub fn package_agy_workspace(req: &AgenticRequest, dir: &std::path::Path) -> std::io::Result<Vec<PathBuf>> {
    let mut created = Vec::new();
    let mut prompt_md = String::new();
    if !req.system_prompt.trim().is_empty() {
        prompt_md.push_str("# System\n\n");
        prompt_md.push_str(&req.system_prompt);
        prompt_md.push_str("\n\n");
    }
    prompt_md.push_str("# Request\n\n");
    prompt_md.push_str(&req.user_prompt);
    let prompt_file = dir.join("prompt.md");
    std::fs::write(&prompt_file, prompt_md)?;
    created.push(prompt_file);

    for (rel_name, content) in &req.context_files {
        let clean = rel_name.trim_start_matches(['/', '\\']).replace("..", "_");
        let target = dir.join(clean);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, content)?;
        created.push(target);
    }

    if !req.image_paths.is_empty() {
        let views_dir = dir.join("views");
        std::fs::create_dir_all(&views_dir)?;
        for img in &req.image_paths {
            let src = std::path::Path::new(img);
            if src.is_file() {
                if let Some(fname) = src.file_name() {
                    let dst = views_dir.join(fname);
                    let _ = std::fs::copy(src, &dst);
                    created.push(dst);
                }
            }
        }
    }
    Ok(created)
}

#[cfg(not(target_arch = "wasm32"))]
fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut kill_cmd = std::process::Command::new("taskkill");
        kill_cmd
            .args(["/PID", &pid, "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        apply_no_window(&mut kill_cmd);
        let _ = kill_cmd.status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run an agentic local CLI session with streaming event parsing, structured
/// JSON extraction, cooperative cancellation, process-tree termination, and
/// automatic temporary directory cleanup.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_agentic_cli(req: &AgenticRequest, cancel: Option<&CliCancelHandle>) -> AgenticResponse {
    use std::io::Write;
    use std::process::Stdio;
    let started = std::time::Instant::now();

    if cancel.is_some_and(|c| c.is_cancelled()) {
        return AgenticResponse {
            ok: false,
            raw_output: String::new(),
            structured_json: None,
            events: Vec::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some(t("취소됨", "Cancelled").to_string()),
        };
    }

    let Some(exe) = resolve_cli_path(req.cli, "") else {
        return AgenticResponse {
            ok: false,
            raw_output: String::new(),
            structured_json: None,
            events: Vec::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some(
                t("실행 파일을 찾지 못했습니다.", "Executable not found.").to_string(),
            ),
        };
    };

    let tmp_guard = match TempDirGuard::create("planbom-agentic") {
        Ok(g) => g,
        Err(e) => {
            return AgenticResponse {
                ok: false,
                raw_output: String::new(),
                structured_json: None,
                events: Vec::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(e.to_string()),
            };
        }
    };
    let tmp_dir = tmp_guard.path();

    let mut mcp_cfg_path: Option<String> = None;
    let mut schema_path: Option<String> = None;
    let mut last_msg_path: Option<String> = None;
    let mut settings_path: Option<String> = None;
    let mut agy_ws_dir: Option<String> = None;

    match req.cli {
        CliKind::Claude => {
            if let Some(ref sbx) = req.mcp_sandbox {
                let p = tmp_dir.join("mcp_sandbox.json");
                let _ = std::fs::write(&p, build_mcp_sandbox_json(sbx));
                mcp_cfg_path = Some(p.to_string_lossy().to_string());
            }
        }
        CliKind::Codex => {
            if let Some(ref schema) = req.json_schema {
                if !schema.trim().is_empty() {
                    let p = tmp_dir.join("output_schema.json");
                    let _ = std::fs::write(&p, schema);
                    schema_path = Some(p.to_string_lossy().to_string());
                }
            }
            let lm = tmp_dir.join("last_message.txt");
            last_msg_path = Some(lm.to_string_lossy().to_string());
        }
        CliKind::Agy => {
            let ws = tmp_dir.join("agy_ws");
            if std::fs::create_dir_all(&ws).is_ok() {
                let _ = package_agy_workspace(req, &ws);
                agy_ws_dir = Some(ws.to_string_lossy().to_string());
            }
            if let Some(ref sbx) = req.mcp_sandbox {
                let p = tmp_dir.join("agy_settings.json");
                let _ = std::fs::write(&p, build_mcp_sandbox_json(sbx));
                settings_path = Some(p.to_string_lossy().to_string());
            }
        }
    }

    let args = build_agentic_args(
        req,
        mcp_cfg_path.as_deref(),
        schema_path.as_deref(),
        last_msg_path.as_deref(),
        settings_path.as_deref(),
        agy_ws_dir.as_deref(),
    );

    let mut cmd = std::process::Command::new(&exe);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_no_window(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return AgenticResponse {
                ok: false,
                raw_output: String::new(),
                structured_json: None,
                events: Vec::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(e.to_string()),
            };
        }
    };

    if req.cli != CliKind::Agy {
        if let Some(mut stdin) = child.stdin.take() {
            let combined_prompt = if req.cli == CliKind::Codex && !req.system_prompt.trim().is_empty() {
                format!("{}\n\n{}", req.system_prompt, req.user_prompt)
            } else {
                req.user_prompt.clone()
            };
            let _ = stdin.write_all(combined_prompt.as_bytes());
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

    let timeout = Duration::from_secs(req.timeout_secs.max(1));
    let mut timed_out = false;
    let mut cancelled = false;
    loop {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            cancelled = true;
            kill_process_tree(&mut child);
            break;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_tree(&mut child);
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

    if cancelled {
        let (events, _) = parse_stream_events(&stdout);
        return AgenticResponse {
            ok: false,
            raw_output: stdout.trim().to_string(),
            structured_json: None,
            events,
            elapsed_ms,
            error: Some(t("취소됨", "Cancelled").to_string()),
        };
    }

    if timed_out {
        let (events, _) = parse_stream_events(&stdout);
        return AgenticResponse {
            ok: false,
            raw_output: stdout.trim().to_string(),
            structured_json: None,
            events,
            elapsed_ms,
            error: Some(format!(
                "{} ({}s)",
                t("시간 초과", "Timed out"),
                timeout.as_secs()
            )),
        };
    }

    let (events, mut final_text) = parse_stream_events(&stdout);
    if req.cli == CliKind::Codex {
        if let Some(ref lp) = last_msg_path {
            if let Ok(lm_text) = std::fs::read_to_string(lp) {
                let t = lm_text.trim();
                if !t.is_empty() {
                    final_text = t.to_string();
                }
            }
        }
    }

    let structured_json = extract_structured_json(&final_text);
    let ok = !final_text.trim().is_empty();
    let error = if ok {
        None
    } else {
        Some(
            stderr
                .trim()
                .lines()
                .last()
                .unwrap_or("No output")
                .to_string(),
        )
    };

    AgenticResponse {
        ok,
        raw_output: final_text,
        structured_json,
        events,
        elapsed_ms,
        error,
    }
}

#[cfg(target_arch = "wasm32")]
pub fn run_agentic_cli(_req: &AgenticRequest, _cancel: Option<&CliCancelHandle>) -> AgenticResponse {
    AgenticResponse {
        ok: false,
        raw_output: String::new(),
        structured_json: None,
        events: Vec::new(),
        elapsed_ms: 0,
        error: Some(
            t(
                "로컬 CLI는 데스크톱 앱 전용입니다.",
                "Local CLIs are available in the desktop app only.",
            )
            .to_string(),
        ),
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

    #[test]
    fn wave4_agentic_args_builder_all_clis() {
        let req_claude = AgenticRequest {
            cli: Wave4CliKind::Claude,
            system_prompt: "You are BIM designer.".to_string(),
            user_prompt: "Design 1F".to_string(),
            json_schema: Some("{\"type\":\"object\"}".to_string()),
            image_paths: Vec::new(),
            context_files: Vec::new(),
            mcp_sandbox: Some(McpSandboxSpec {
                exe_path: "planbom.exe".to_string(),
                snapshot_path: "C:/tmp/sbx".to_string(),
                allow_write: true,
                out_path: Some("C:/tmp/out.planbom".to_string()),
                allowed_tools: vec!["run_planscript".to_string()],
            }),
            timeout_secs: 120,
        };
        let ca = build_agentic_args(&req_claude, Some("C:/tmp/mcp.json"), None, None, None, None);
        assert!(ca.contains(&"-p".to_string()));
        assert!(ca.contains(&"--no-session-persistence".to_string()));
        assert!(ca.contains(&"--strict-mcp-config".to_string()));
        assert!(ca.contains(&"--mcp-config".to_string()));
        assert!(ca.contains(&"--tools".to_string()));
        assert!(ca.contains(&String::new()));
        assert!(ca.contains(&"--json-schema".to_string()));

        let req_codex = AgenticRequest {
            cli: Wave4CliKind::Codex,
            system_prompt: String::new(),
            user_prompt: "Fix clash".to_string(),
            json_schema: Some("{\"type\":\"object\"}".to_string()),
            image_paths: vec!["plan.png".to_string(), "iso.png".to_string()],
            context_files: Vec::new(),
            mcp_sandbox: None,
            timeout_secs: 90,
        };
        let xa = build_agentic_args(
            &req_codex,
            None,
            Some("C:/tmp/schema.json"),
            Some("C:/tmp/last.txt"),
            None,
            None,
        );
        assert_eq!(xa.first().map(|s| s.as_str()), Some("exec"));
        assert!(xa.contains(&"--ephemeral".to_string()));
        assert!(xa.contains(&"--output-schema".to_string()));
        assert!(xa.contains(&"-i".to_string()));
        assert!(xa.contains(&"plan.png".to_string()));
        assert!(xa.contains(&"iso.png".to_string()));
        assert!(xa.contains(&"-o".to_string()));
        assert_eq!(xa.last().map(|s| s.as_str()), Some("-"));

        let req_agy = AgenticRequest {
            cli: Wave4CliKind::Agy,
            system_prompt: "Visual auditor".to_string(),
            user_prompt: "Audit views".to_string(),
            json_schema: Some("{\"type\":\"object\"}".to_string()),
            image_paths: vec!["plan.png".to_string()],
            context_files: Vec::new(),
            mcp_sandbox: None,
            timeout_secs: 180,
        };
        let aa = build_agentic_args(
            &req_agy,
            None,
            None,
            None,
            Some("C:/tmp/settings.json"),
            Some("C:/tmp/agy_ws"),
        );
        assert!(aa.contains(&"--disable-slash-commands".to_string()));
        assert!(aa.contains(&"--sandbox".to_string()));
        assert!(aa.contains(&"--add-dir".to_string()));
        assert!(aa.contains(&"C:/tmp/agy_ws".to_string()));
        assert!(aa.contains(&"--settings".to_string()));
        assert!(aa.contains(&"180s".to_string()));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn agy_large_context_workspace_packaging() {
        let large = "A".repeat(20_000);
        let req = AgenticRequest {
            cli: Wave4CliKind::Agy,
            system_prompt: "sys".to_string(),
            user_prompt: large.clone(),
            json_schema: None,
            image_paths: Vec::new(),
            context_files: vec![("context/model_summary.json".to_string(), "{\"ok\":true}".to_string())],
            mcp_sandbox: None,
            timeout_secs: 60,
        };
        let guard = TempDirGuard::create("planbom-agy-test").unwrap();
        let files = package_agy_workspace(&req, guard.path()).unwrap();
        assert_eq!(files.len(), 2);
        let written_prompt = std::fs::read_to_string(guard.path().join("prompt.md")).unwrap();
        assert!(written_prompt.len() > 20_000);
        assert!(guard.path().join("context/model_summary.json").is_file());
    }

    #[test]
    fn stream_events_and_structured_json_extraction() {
        let stream = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"run_planscript","input":{"script":"ZONE_FLOOR"}}]}}
{"type":"tool_result","tool_name":"run_planscript","content":"applied"}
{"type":"result","result":"```json\n{\"score\":95,\"approved\":true}\n```"}"#;
        let (events, final_text) = parse_stream_events(stream);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, "tool_use");
        assert_eq!(events[0].tool_name.as_deref(), Some("run_planscript"));
        assert_eq!(events[1].kind, "tool_result");
        assert_eq!(events[2].kind, "result");
        let sj = extract_structured_json(&final_text).unwrap();
        let v: serde_json::Value = serde_json::from_str(&sj).unwrap();
        assert_eq!(v["score"], 95);
        assert_eq!(v["approved"], true);

        let direct = "{\"direct\": 1}";
        assert_eq!(extract_structured_json(direct).as_deref(), Some(direct));
    }

    #[test]
    fn cancel_handle_toggles() {
        let h = CliCancelHandle::new();
        assert!(!h.is_cancelled());
        let h2 = h.clone();
        h2.cancel();
        assert!(h.is_cancelled());
    }
}
