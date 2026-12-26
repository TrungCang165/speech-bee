//! Shared application state used by both the Tauri desktop app and the self-hosted web server.

use crate::{
    activity::Activity,
    ai_components,
    app_log,
    commands::SpeechCancels,
    dubbing::{
        library::Library,
        queue_worker::Queue,
        studio::Studio,
        tools::Installer,
    },
    paths::{self, DataRoot},
    saved::Store,
    stt::SttEngine,
    tts::TtsEngine,
};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use tokio::sync::{broadcast, Notify};

/// Server-pushed event delivered over SSE in web mode and `app.emit` in desktop mode.
#[derive(Clone, Debug, Serialize)]
pub struct ServerEvent {
    pub event: String,
    pub payload: serde_json::Value,
}

pub type SharedState = Arc<AppState>;

pub struct AppState {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub log_dir: PathBuf,
    pub uploads_dir: PathBuf,
    pub program: PathBuf,
    pub root: DataRoot,
    pub store: Store,
    pub activity: Activity,
    pub tts: TtsEngine,
    pub cancels: SpeechCancels,
    pub stt: SttEngine,
    pub studio: Studio,
    pub library: Library,
    pub installer: Installer,
    pub queue: Queue,
    pub download_cancel: Notify,
    allowed_files: RwLock<HashSet<PathBuf>>,
    pub events: broadcast::Sender<ServerEvent>,
    #[cfg(feature = "desktop")]
    pub tauri_app: RwLock<Option<tauri::AppHandle>>,
}

impl AppState {
    /// Initializes every service, log file, database, and cache folder.
    pub fn init(data_dir: PathBuf, cache_dir: PathBuf, log_dir: PathBuf, program: PathBuf) -> Result<SharedState, String> {
        fs::create_dir_all(&data_dir).map_err(|e| format!("Không tạo được thư mục dữ liệu {}: {e}", data_dir.display()))?;
        fs::create_dir_all(&log_dir).map_err(|e| format!("Không tạo được thư mục nhật ký {}: {e}", log_dir.display()))?;
        app_log::start(&log_dir);

        // Clips are temporary. Readings move from here to the saved ones as soon as they are finished.
        let audio_cache = cache_dir.join("audio");
        let _ = fs::remove_dir_all(&audio_cache);
        fs::create_dir_all(&audio_cache).map_err(|e| format!("Không tạo được thư mục tạm {}: {e}", audio_cache.display()))?;

        let uploads_dir = data_dir.join("uploads");
        fs::create_dir_all(&uploads_dir).map_err(|e| format!("Không tạo được thư mục tải lên {}: {e}", uploads_dir.display()))?;

        let root = DataRoot::locate_from(&program, &data_dir);
        // Before the engine starts: undo a replacement that was cut off, by a power failure for example.
        ai_components::recover(&root);

        let store = Store::open(&data_dir);
        let tts = TtsEngine::new(root.clone(), log_dir.join("tts-engine.log"));
        // Before the engine starts and while no command runs, so that no voice is being made or deleted.
        let _ = store.match_own_voices(&tts.own_voices());

        let projects = data_dir.join("dubbing");
        let studio = Studio::new(root.clone(), projects.clone(), &log_dir, program.clone());
        let library = Library::new(projects);
        let _ = crate::dubbing::film::match_films(&store, &library);

        let (events, _) = broadcast::channel(256);

        Ok(Arc::new(Self {
            data_dir,
            cache_dir,
            log_dir,
            uploads_dir,
            program,
            root,
            store,
            activity: Activity::default(),
            tts,
            cancels: SpeechCancels::default(),
            stt: SttEngine::default(),
            studio,
            library,
            installer: Installer::default(),
            queue: Queue::default(),
            download_cancel: Notify::new(),
            allowed_files: RwLock::new(HashSet::new()),
            events,
            #[cfg(feature = "desktop")]
            tauri_app: RwLock::new(None),
        }))
    }

    /// Resolves default OS directories when running as a standalone web server.
    pub fn init_standalone() -> Result<SharedState, String> {
        let program = std::env::current_exe().map_err(|e| format!("Không xác định được tệp chương trình: {e}"))?;
        let data_dir = paths::default_data_dir();
        let cache_dir = data_dir.join("cache");
        let log_dir = data_dir.join("logs");
        Self::init(data_dir, cache_dir, log_dir, program)
    }

    #[cfg(feature = "desktop")]
    pub fn attach_tauri(&self, app: tauri::AppHandle) {
        if let Ok(mut slot) = self.tauri_app.write() {
            *slot = Some(app);
        }
    }

    pub fn audio_cache(&self) -> PathBuf {
        self.cache_dir.join("audio")
    }

    pub fn new_cache_file(&self) -> Result<PathBuf, String> {
        let dir = self.audio_cache();
        fs::create_dir_all(&dir).map_err(|e| format!("Không tạo được thư mục tạm: {e}"))?;
        Ok(dir.join(format!("{}.wav", uuid::Uuid::new_v4())))
    }

    /// Marks a file as readable by the UI (asset protocol on desktop, `/api/media` on web).
    pub fn allow_file(&self, path: &Path) {
        let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(mut set) = self.allowed_files.write() {
            set.insert(key);
        }
        #[cfg(feature = "desktop")]
        {
            use tauri::Manager;
            if let Ok(slot) = self.tauri_app.read() {
                if let Some(app) = slot.as_ref() {
                    let _ = app.asset_protocol_scope().allow_file(path);
                }
            }
        }
    }

    /// Checks whether `/api/media` may stream this path.
    pub fn is_file_allowed(&self, path: &Path) -> bool {
        let Ok(canon) = fs::canonicalize(path) else {
            return false;
        };
        if !canon.is_file() {
            return false;
        }
        let roots = [
            self.audio_cache(),
            self.store.sounds(),
            self.library.projects.clone(),
            self.uploads_dir.clone(),
        ];
        for root in roots {
            if let Ok(canon_root) = fs::canonicalize(&root) {
                if canon.starts_with(&canon_root) {
                    return true;
                }
            }
        }
        self.allowed_files.read().map(|set| set.contains(&canon)).unwrap_or(false)
    }

    /// Pushes a live event to connected web clients (SSE) and desktop webview (`app.emit`).
    pub fn emit_event<T: Serialize>(&self, event: &str, payload: &T) {
        if let Ok(value) = serde_json::to_value(payload) {
            let _ = self.events.send(ServerEvent { event: event.to_owned(), payload: value });
        }
        #[cfg(feature = "desktop")]
        {
            use tauri::Emitter;
            if let Ok(slot) = self.tauri_app.read() {
                if let Some(app) = slot.as_ref() {
                    let _ = app.emit(event, payload);
                }
            }
        }
    }

    /// Requests user attention on the desktop window (no-op in headless web server mode).
    pub fn call_the_user(&self) {
        #[cfg(feature = "desktop")]
        {
            use tauri::{Manager, UserAttentionType};
            if let Ok(slot) = self.tauri_app.read() {
                if let Some(app) = slot.as_ref() {
                    if let Some(window) = app.get_webview_window("main").filter(|window| !window.is_focused().unwrap_or(false)) {
                        let _ = window.request_user_attention(Some(UserAttentionType::Informational));
                    }
                }
            }
        }
    }

    /// Updates taskbar progress on the desktop window (no-op in headless web server mode).
    pub fn set_taskbar_progress(&self, progress: Option<u64>) {
        #[cfg(feature = "desktop")]
        {
            use tauri::{
                window::{ProgressBarState, ProgressBarStatus},
                Manager,
            };
            if let Ok(slot) = self.tauri_app.read() {
                if let Some(app) = slot.as_ref() {
                    if let Some(window) = app.get_webview_window("main") {
                        let status = if progress.is_some() { ProgressBarStatus::Normal } else { ProgressBarStatus::None };
                        let _ = window.set_progress_bar(ProgressBarState { status: Some(status), progress });
                    }
                }
            }
        }
        #[cfg(not(feature = "desktop"))]
        let _ = progress;
    }

    pub fn shutdown(&self) {
        self.tts.shutdown();
        self.store.close();
        app_log::close();
    }
}
