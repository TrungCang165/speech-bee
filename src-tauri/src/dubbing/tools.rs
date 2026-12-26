//! Installs the tools and models for dubbing from inside the app. They are 14 GB, far more than an installer can hold.

use super::{computer, project::Language};
use crate::{
    app_state::SharedState,
    commands::blocking,
    paths::DataRoot,
    pinned_tools::{Progress, Status, Tools},
};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock,
    },
    time::Instant,
};
use tokio::sync::{watch, Mutex};

pub static TOOLS: LazyLock<Tools> = LazyLock::new(|| Tools::new(include_str!("../../../dubbing-components.json")));

/// What Chinese videos need on top. Kept apart, so that nobody has to download it for English ones.
pub static CHINESE_TOOLS: LazyLock<Tools> = LazyLock::new(|| Tools::new(include_str!("../../../dubbing-chinese-components.json")));

fn tools_for(language: Language) -> &'static Tools {
    match language {
        Language::English => &TOOLS,
        Language::Chinese => &CHINESE_TOOLS,
    }
}

/// Fails when the models for this language are not all there.
pub fn check_models(root: &DataRoot, language: Language) -> Result<(), String> {
    if language == Language::Chinese && !CHINESE_TOOLS.status(root.path()).missing.is_empty() {
        return Err("Chưa tải mô hình cho video tiếng Trung. Hãy tải trong màn VietSub và Thuyết Minh rồi thử lại.".into());
    }
    Ok(())
}

const REPORT_EVERY_MS: u64 = 500;

pub struct Installer {
    /// Held while installing.
    busy: Mutex<()>,
    cancelled: watch::Sender<bool>,
}

impl Default for Installer {
    fn default() -> Self {
        Self { busy: Mutex::default(), cancelled: watch::Sender::new(false) }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DubbingTools {
    #[serde(flatten)]
    status: Status,
    /// Why dubbing may not work well on this computer.
    shortcoming: Option<String>,
}

pub async fn dubbing_tools_core(state: SharedState, language: Language) -> Result<DubbingTools, String> {
    blocking(move || Ok(DubbingTools { status: tools_for(language).status(state.root.path()), shortcoming: computer::shortcoming() })).await
}

/// Returns false when cancelled. What has arrived is kept for the next time.
pub async fn install_dubbing_tools_core(
    state: SharedState,
    language: Language,
    on_progress: impl Fn(Progress) + Send + Sync,
) -> Result<bool, String> {
    let _busy = state.installer.busy.try_lock().map_err(|_| "Phần lồng tiếng đang được cài rồi.")?;
    state.installer.cancelled.send_replace(false);
    let runtime = state.program.parent().ok_or("Không rõ ứng dụng đang nằm ở đâu.")?;
    let started = Instant::now();
    let next = AtomicU64::new(0);
    let report = |progress: Progress| {
        let now = started.elapsed().as_millis() as u64;
        if now >= next.load(Ordering::Relaxed) || progress.done_bytes == progress.total_bytes {
            next.store(now + REPORT_EVERY_MS, Ordering::Relaxed);
            on_progress(progress);
        }
    };
    let other = if language == Language::Chinese { &TOOLS } else { &CHINESE_TOOLS };
    tools_for(language).install(other, state.root.path(), runtime, state.installer.cancelled.subscribe(), report).await
}

pub fn cancel_dubbing_tools_core(state: &SharedState) {
    state.installer.cancelled.send_replace(true);
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use tauri::{ipc::Channel, State};

    #[tauri::command]
    pub async fn dubbing_tools(state: State<'_, SharedState>, language: Language) -> Result<DubbingTools, String> {
        dubbing_tools_core(state.inner().clone(), language).await
    }

    #[tauri::command]
    pub async fn install_dubbing_tools(state: State<'_, SharedState>, language: Language, on_progress: Channel<Progress>) -> Result<bool, String> {
        install_dubbing_tools_core(state.inner().clone(), language, move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub fn cancel_dubbing_tools(state: State<SharedState>) {
        cancel_dubbing_tools_core(&state);
    }
}

#[cfg(feature = "desktop")]
pub use desktop::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_models_are_noticed_for_chinese_only() {
        let root = DataRoot::at(std::path::Path::new("nowhere"));
        assert!(check_models(&root, Language::English).is_ok());
        assert!(check_models(&root, Language::Chinese).unwrap_err().contains("tiếng Trung"));
    }
}
