//! What differs between the desktop program and the web page: picking files,
//! saving files and yes/no questions.
//!
//! On the desktop a picked file is read at once. In a browser the file chooser
//! answers later, so picked files are queued and handed to the app on the next
//! frame (`take_picked`). Saving in a browser downloads the file.

use std::path::PathBuf;

/// Running as a web page (WebAssembly).
pub const WEB: bool = cfg!(target_arch = "wasm32");

/// What a picked file is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
    Project,
    Cad,
    /// Asynchronous chooser replies carry a single-use request number, never a list index.
    OpenProject(usize),
    ImportCad(usize),
    CadRelink(usize),
    /// part definitions (.json) to add to the part library
    Parts,
    /// a Navisworks model to link
    Nwd,
    /// pick the file of linked model `i` again
    NwdRelink(usize),
    /// stage 5 O10: a BCF file to read and list
    Bcf,
    /// stage 5 O10: an IFC file to open as the project
    Ifc,
}

/// A file the person picked.
pub struct Picked {
    pub purpose: Purpose,
    pub name: String,
    /// where it lives (desktop only)
    pub path: Option<PathBuf>,
    pub bytes: Vec<u8>,
}

/// File type filter: (description, extensions without dots).
pub type Filter<'a> = (&'a str, &'a [&'a str]);

pub use imp::*;

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    pub fn set_ctx(_ctx: &eframe::egui::Context) {}

    /// The window asks itself before it closes (`App::handle_close`).
    pub fn set_unsaved(_on: bool) {}

    /// Milliseconds on a clock that only moves forward, for measuring how long something takes.
    pub fn millis() -> f64 {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e3
    }

    /// Seconds since 1970-01-01 UTC by the system clock, or `None` if the clock is before 1970.
    pub fn unix_time_secs() -> Option<i64> {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64)
    }

    /// Ask for a file to open. On the desktop it is returned at once.
    pub fn pick(purpose: Purpose, title: &str, filter: Filter) -> Option<Result<Picked, String>> {
        let path = rfd::FileDialog::new().add_filter(filter.0, filter.1).set_title(title).pick_file()?;
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        Some(std::fs::read(&path).map(|bytes| Picked { purpose, name, path: Some(path.clone()), bytes }).map_err(|e| format!("{}: {e}", path.display())))
    }

    /// Files picked in an earlier frame (only used in the browser).
    pub fn take_picked() -> Vec<Picked> {
        vec![]
    }

    /// Save bytes: ask where (or use `known`), then write. Returns where it went.
    pub fn save(title: &str, default_name: &str, filter: Filter, known: Option<&std::path::Path>, bytes: &[u8]) -> Result<Option<String>, String> {
        let path = match known {
            Some(p) => p.to_path_buf(),
            None => match rfd::FileDialog::new().add_filter(filter.0, filter.1).set_file_name(default_name).set_title(title).save_file() {
                Some(p) => p,
                None => return Ok(None),
            },
        };
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(Some(path.display().to_string()))
    }

    /// Where the last `save` wrote (desktop: the chosen path).
    pub fn saved_path(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    pub fn confirm(msg: &str) -> bool {
        let r = rfd::MessageDialog::new().set_title("PlanBOM").set_description(msg).set_buttons(rfd::MessageButtons::YesNo).show();
        matches!(r, rfd::MessageDialogResult::Yes)
    }

    /// Yes / No / Cancel. None = cancel.
    pub fn ask_yes_no_cancel(msg: &str) -> Option<bool> {
        let r = rfd::MessageDialog::new().set_title("PlanBOM").set_description(msg).set_buttons(rfd::MessageButtons::YesNoCancel).show();
        match r {
            rfd::MessageDialogResult::Yes => Some(true),
            rfd::MessageDialogResult::No => Some(false),
            _ => None,
        }
    }

    /// Where the program keeps its settings between runs.
    fn settings_file() -> Option<PathBuf> {
        let dir = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)?.join("PlanBOM")
        } else if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            PathBuf::from(x).join("planbom")
        } else {
            std::env::var_os("HOME").map(PathBuf::from)?.join(".config").join("planbom")
        };
        Some(dir.join("settings.json"))
    }

    pub fn load_settings() -> Option<String> {
        std::fs::read_to_string(settings_file()?).ok()
    }

    pub fn save_settings(s: &str) {
        let Some(f) = settings_file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, s);
    }

    /// Work that may take a while, done beside the window so that it stays usable.
    pub struct Job<T>(std::sync::mpsc::Receiver<T>);

    impl<T: Send + 'static> Job<T> {
        pub fn new(f: impl FnOnce() -> T + Send + 'static) -> Job<T> {
            let (tx, rx) = std::sync::mpsc::channel();
            // when no thread can be had, `tx` is gone and `poll` says so
            let _ = std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
                let _ = tx.send(f());
            });
            Job(rx)
        }

        #[cfg(test)]
        pub fn disconnected() -> Self {
            let (_tx,rx)=std::sync::mpsc::channel();
            Self(rx)
        }

        /// None while it runs, `Some(None)` when it broke off.
        pub fn poll(&mut self) -> Option<Option<T>> {
            match self.0.try_recv() {
                Ok(v) => Some(Some(v)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            }
        }
    }

    /// A web request running in the background.
    pub struct HttpJob {
        rx: std::sync::mpsc::Receiver<HttpResult>,
    }

    impl HttpJob {
        /// The answer, once it has arrived.
        pub fn poll(&mut self) -> Option<HttpResult> {
            match self.rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("stopped".into())),
            }
        }
    }

    /// Send a request (GET, or POST with `body`) on a background thread
    /// (HTTPS through the system's TLS).
    pub fn http_request(method: &str, url: &str, headers: Vec<(String, String)>, body: Option<String>) -> HttpJob {
        let (tx, rx) = std::sync::mpsc::channel();
        let (method, url) = (method.to_string(), url.to_string());
        std::thread::spawn(move || {
            let r = (|| -> HttpResult {
                let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
                let agent = ureq::AgentBuilder::new()
                    .tls_connector(std::sync::Arc::new(tls))
                    .timeout_connect(std::time::Duration::from_secs(20))
                    .timeout(std::time::Duration::from_secs(600))
                    .user_agent("PlanBOM")
                    .build();
                let mut req = agent.request(&method, &url);
                for (k, v) in &headers {
                    req = req.set(k, v);
                }
                let sent = match &body {
                    Some(b) => req.send_string(b),
                    None => req.call(),
                };
                match sent {
                    Ok(resp) => {
                        let status = resp.status();
                        resp.into_string().map(|b| (status, b)).map_err(|e| e.to_string())
                    }
                    Err(ureq::Error::Status(status, resp)) => Ok((status, resp.into_string().unwrap_or_default())),
                    Err(ureq::Error::Transport(t)) => Err(t.to_string()),
                }
            })();
            let _ = tx.send(r);
        });
        HttpJob { rx }
    }
}

/// HTTP status and body, or why the request could not be made.
pub type HttpResult = Result<(u16, String), String>;

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};
    use wasm_bindgen::prelude::*;
    use wasm_bindgen::JsCast;

    thread_local! {
        static INBOX: RefCell<Vec<Picked>> = const { RefCell::new(Vec::new()) };
        static CTX: RefCell<Option<eframe::egui::Context>> = const { RefCell::new(None) };
        static UNSAVED: Cell<bool> = const { Cell::new(false) };
    }

    /// Something in the project is not saved: `ask_before_leaving` asks while it is so.
    pub fn set_unsaved(on: bool) {
        UNSAVED.with(|u| u.set(on));
    }

    /// Make the browser ask before the page is closed or loaded again with something not
    /// saved (undo-6). Called once, when the page starts.
    pub fn ask_before_leaving() {
        let Some(w) = web_sys::window() else { return };
        let ask = Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(|e: web_sys::BeforeUnloadEvent| {
            if UNSAVED.with(Cell::get) {
                // the browser asks in its own words; older ones only with a text here
                e.prevent_default();
                e.set_return_value(crate::i18n::t("저장하지 않은 변경이 있습니다.", "There are unsaved changes."));
            }
        });
        w.set_onbeforeunload(Some(ask.as_ref().unchecked_ref()));
        ask.forget();
    }

    /// Remember the UI context so a file that arrives later can wake it up.
    pub fn set_ctx(ctx: &eframe::egui::Context) {
        CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    }

    /// Milliseconds on the browser's clock, for measuring how long something takes.
    pub fn millis() -> f64 {
        js_sys::Date::now()
    }

    /// Seconds since 1970-01-01 UTC by the browser clock. `std::time::SystemTime`
    /// panics on wasm32-unknown-unknown, so the JavaScript clock is used.
    pub fn unix_time_secs() -> Option<i64> {
        let ms = js_sys::Date::now();
        (ms.is_finite() && ms >= 0.0).then(|| (ms / 1000.0) as i64)
    }

    fn doc() -> Option<web_sys::Document> {
        web_sys::window()?.document()
    }

    /// Open the browser's file chooser. The file arrives later through `take_picked`.
    pub fn pick(purpose: Purpose, _title: &str, filter: Filter) -> Option<Result<Picked, String>> {
        let doc = doc()?;
        let input: web_sys::HtmlInputElement = doc.create_element("input").ok()?.dyn_into().ok()?;
        input.set_type("file");
        input.set_accept(&filter.1.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(","));
        let inp = input.clone();
        let on_change = Closure::<dyn FnMut()>::new(move || {
            let Some(file) = inp.files().and_then(|f| f.get(0)) else { return };
            let name = file.name();
            let promise = file.array_buffer();
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(buf) = wasm_bindgen_futures::JsFuture::from(promise).await {
                    let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                    INBOX.with(|q| q.borrow_mut().push(Picked { purpose, name, path: None, bytes }));
                    CTX.with(|c| {
                        if let Some(ctx) = c.borrow().as_ref() {
                            ctx.request_repaint();
                        }
                    });
                }
            });
        });
        input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
        on_change.forget();
        input.click();
        None
    }

    pub fn take_picked() -> Vec<Picked> {
        INBOX.with(|q| std::mem::take(&mut *q.borrow_mut()))
    }

    /// Download the bytes as a file.
    pub fn save(_title: &str, default_name: &str, _filter: Filter, _known: Option<&std::path::Path>, bytes: &[u8]) -> Result<Option<String>, String> {
        let err = |e: JsValue| format!("{e:?}");
        let doc = doc().ok_or("no document")?;
        let arr = js_sys::Uint8Array::from(bytes);
        let parts = js_sys::Array::of1(&arr);
        let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(err)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(err)?;
        let a: web_sys::HtmlAnchorElement = doc.create_element("a").map_err(err)?.dyn_into().map_err(|_| "anchor".to_string())?;
        a.set_href(&url);
        a.set_download(default_name);
        a.click();
        // free the object URL a little later, after the download has started
        let revoke = Closure::<dyn FnMut()>::new(move || {
            let _ = web_sys::Url::revoke_object_url(&url);
        });
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.as_ref().unchecked_ref(), 60_000);
        }
        revoke.forget();
        Ok(Some(default_name.to_string()))
    }

    /// A browser download has no path to save to again.
    pub fn saved_path(_s: &str) -> Option<PathBuf> {
        None
    }

    pub fn confirm(msg: &str) -> bool {
        web_sys::window().and_then(|w| w.confirm_with_message(msg).ok()).unwrap_or(false)
    }

    pub fn ask_yes_no_cancel(msg: &str) -> Option<bool> {
        Some(confirm(msg))
    }

    const SETTINGS_KEY: &str = "planbom.settings";

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    /// Settings are kept in the browser's storage for this page.
    pub fn load_settings() -> Option<String> {
        storage()?.get_item(SETTINGS_KEY).ok()?
    }

    pub fn save_settings(s: &str) {
        if let Some(st) = storage() {
            let _ = st.set_item(SETTINGS_KEY, s);
        }
    }

    /// Work that may take a while. A page has one thread: the work waits for a few frames, so
    /// that the message about it can be seen, and is then done at once.
    pub struct Job<T> {
        f: Option<Box<dyn FnOnce() -> T>>,
        wait: u8,
    }

    impl<T: Send + 'static> Job<T> {
        pub fn new(f: impl FnOnce() -> T + Send + 'static) -> Job<T> {
            Job { f: Some(Box::new(f)), wait: 3 }
        }

        /// None while it waits, then the result.
        pub fn poll(&mut self) -> Option<Option<T>> {
            if self.wait > 0 {
                self.wait -= 1;
                return None;
            }
            Some(self.f.take().map(|f| f()))
        }
    }

    /// A web request running in the background.
    pub struct HttpJob {
        slot: std::rc::Rc<RefCell<Option<HttpResult>>>,
    }

    impl HttpJob {
        /// The answer, once it has arrived.
        pub fn poll(&mut self) -> Option<HttpResult> {
            self.slot.borrow_mut().take()
        }
    }

    async fn fetch(method: &str, url: &str, headers: &[(String, String)], body: Option<&str>) -> HttpResult {
        let err = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
        let init = web_sys::RequestInit::new();
        init.set_method(method);
        if let Some(b) = body {
            init.set_body(&JsValue::from_str(b));
        }
        let h = web_sys::Headers::new().map_err(err)?;
        for (k, v) in headers {
            h.set(k, v).map_err(err)?;
        }
        init.set_headers(&h);
        let req = web_sys::Request::new_with_str_and_init(url, &init).map_err(err)?;
        let win = web_sys::window().ok_or_else(|| "no window".to_string())?;
        let resp: web_sys::Response = wasm_bindgen_futures::JsFuture::from(win.fetch_with_request(&req)).await.map_err(err)?.dyn_into().map_err(|_| "no response".to_string())?;
        let status = resp.status();
        let text = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(err)?).await.map_err(err)?;
        Ok((status, text.as_string().unwrap_or_default()))
    }

    /// Send a request (GET, or POST with `body`) with the browser's fetch; the answer wakes the UI.
    pub fn http_request(method: &str, url: &str, headers: Vec<(String, String)>, body: Option<String>) -> HttpJob {
        let slot = std::rc::Rc::new(RefCell::new(None));
        let s2 = slot.clone();
        let (method, url) = (method.to_string(), url.to_string());
        wasm_bindgen_futures::spawn_local(async move {
            let r = fetch(&method, &url, &headers, body.as_deref()).await;
            *s2.borrow_mut() = Some(r);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    ctx.request_repaint();
                }
            });
        });
        HttpJob { slot }
    }
}
