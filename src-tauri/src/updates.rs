//! Commands of the update screen: new versions of the app, and the engine and models that go with it.

use crate::{
    ai_components::{self, ComponentStatus, InstallProgress},
    app_state::SharedState,
    commands::blocking,
};
use serde::Serialize;
use std::sync::atomic::{AtomicI32, Ordering};

#[derive(Serialize)]
pub struct AppUpdate {
    pub version: String,
    pub notes: String,
}

pub async fn ai_component_status_core(state: SharedState) -> Result<Vec<ComponentStatus>, String> {
    let _busy = state.activity.begin().await;
    let shared = state.clone();
    blocking(move || Ok(ai_components::status(&shared.root))).await
}

/// Downloads and installs the engine and models this version needs. Returns false when cancelled.
pub async fn install_ai_components_core(
    state: SharedState,
    on_progress: impl Fn(InstallProgress) + Send + Sync,
) -> Result<bool, String> {
    let refuse_while_dubbing = || match state.library.is_running() {
        true => Err("Đang lồng tiếng video. Hãy cài khi việc đó xong hoặc đã dừng.".to_owned()),
        false => Ok(()),
    };
    refuse_while_dubbing()?;
    let last_percent = AtomicI32::new(-1);
    let report = |progress: InstallProgress| {
        if let InstallProgress::Download { share } = progress {
            let percent = (share * 100.0) as i32;
            if last_percent.swap(percent, Ordering::Relaxed) == percent {
                return;
            }
        }
        on_progress(progress);
    };
    let prepared = tokio::select! {
        prepared = ai_components::prepare(&state.root, &report) => prepared?,
        () = state.download_cancel.notified() => return Ok(false),
    };
    if let Some(prepared) = prepared {
        refuse_while_dubbing()?;
        report(InstallProgress::Apply);
        state.library.stop_ahead();
        let _paused = state.activity.pause().await;
        prepared.apply(&state.root, &state.tts, &state.stt).await?;
    }
    Ok(true)
}

pub fn cancel_download_core(state: &SharedState) {
    state.download_cancel.notify_waiters();
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use crate::app_log;
    use std::time::Duration;
    use tauri::{ipc::Channel, AppHandle, State};
    use tauri_plugin_updater::{Error, Update, UpdaterExt};
    use tokio::sync::Mutex;

    #[derive(Default)]
    pub struct Updates {
        /// The newest version found, and its installer once downloaded.
        app: Mutex<Option<(Update, Option<Vec<u8>>)>>,
    }

    #[tauri::command]
    pub async fn ai_component_status(state: State<'_, SharedState>) -> Result<Vec<ComponentStatus>, String> {
        ai_component_status_core(state.inner().clone()).await
    }

    #[tauri::command]
    pub async fn install_ai_components(state: State<'_, SharedState>, on_progress: Channel<InstallProgress>) -> Result<bool, String> {
        install_ai_components_core(state.inner().clone(), move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub async fn check_app_update(app: AppHandle, updates: State<'_, Updates>) -> Result<Option<AppUpdate>, String> {
        let updater = app.updater_builder().timeout(Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
        let found = updater.check().await.map_err(|e| match e {
            Error::ReleaseNotFound => "Không tìm thấy thông tin phát hành trên GitHub.".to_owned(),
            Error::Reqwest(_) => "Không kết nối được tới GitHub, hãy kiểm tra mạng.".to_owned(),
            other => format!("Không kiểm tra được bản mới: {other}"),
        })?;
        let mut slot = updates.app.lock().await;
        let current = slot.take().filter(|(known, _)| found.as_ref().is_some_and(|new| new.version == known.version));
        *slot = current.or(found.map(|update| (update, None)));
        Ok(slot.as_ref().map(|(update, _)| AppUpdate { version: update.version.clone(), notes: update.body.clone().unwrap_or_default() }))
    }

    #[tauri::command]
    pub async fn download_app_update(state: State<'_, SharedState>, updates: State<'_, Updates>, on_progress: Channel<f64>) -> Result<bool, String> {
        let mut slot = updates.app.lock().await;
        let (update, installer) = slot.as_mut().ok_or("Hãy kiểm tra bản mới trước.")?;
        if installer.is_none() {
            let mut received = 0;
            let on_chunk = |bytes: usize, total: Option<u64>| {
                received += bytes;
                if let Some(total) = total {
                    let _ = on_progress.send(received as f64 / total as f64);
                }
            };
            let bytes = tokio::select! {
                bytes = update.download(on_chunk, || {}) => bytes.map_err(|e| match e {
                    Error::Reqwest(_) | Error::Network(_) => "Không tải được bản mới, hãy kiểm tra mạng.".to_owned(),
                    other => format!("Bản tải về không hợp lệ nên không được cài: {other}"),
                })?,
                () = state.download_cancel.notified() => return Ok(false),
            };
            *installer = Some(bytes);
        }
        Ok(true)
    }

    #[tauri::command]
    pub async fn install_app_update(state: State<'_, SharedState>, updates: State<'_, Updates>) -> Result<(), String> {
        state.library.stop_ahead();
        let _paused = state.activity.try_pause().ok_or("Hãy đợi việc đọc, tạo giọng hoặc chép lời xong rồi cập nhật.")?;
        let slot = updates.app.lock().await;
        let Some((update, Some(installer))) = slot.as_ref() else {
            return Err("Hãy tải bản mới trước.".into());
        };
        state.tts.stop().await;
        app_log::close();
        update.install(installer).map_err(|e| {
            app_log::note("update", &e.to_string());
            format!("Không mở được bộ cài: {e}")
        })
    }

    #[tauri::command]
    pub fn cancel_download(state: State<SharedState>) {
        cancel_download_core(&state);
    }
}

#[cfg(feature = "desktop")]
pub use desktop::*;
