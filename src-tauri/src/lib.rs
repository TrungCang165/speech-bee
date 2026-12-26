mod activity;
mod ai_components;
mod app_log;
pub mod app_state;
mod audio;
mod commands;
mod document;
pub mod dubbing;
mod ffmpeg;
mod http;
mod paths;
mod pinned_tools;
mod pronunciation;
pub mod runtime;
mod saved;
mod sidecar;
mod speech;
mod stay_awake;
mod storage;
mod stt;
mod text_chunks;
mod tts;
mod updates;
mod vietnote_text;
#[cfg(feature = "web")]
pub mod web;

#[cfg(feature = "desktop")]
pub fn run() -> std::process::ExitCode {
    use app_state::{AppState, SharedState};
    use std::process::ExitCode;
    use tauri::{webview::PageLoadEvent, Manager, RunEvent, WebviewWindowBuilder};

    // The app also starts itself as a helper without a window.
    if let Some(done) = dubbing::remove_voice::run_as_helper() {
        return done;
    }
    tauri::Builder::default()
        // First, so that a second start ends before it touches any file: it would delete the audio of the running app.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle();
            let data_dir = app.path().app_local_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let log_dir = app.path().app_log_dir()?;
            let program = tauri::process::current_binary(&app.env())?;
            let state = AppState::init(data_dir, cache_dir, log_dir, program).map_err(std::io::Error::other)?;
            state.attach_tauri(handle.clone());
            dubbing::queue_worker::start(&state);
            app.manage(state.clone());
            app.manage(updates::Updates::default());

            // Windows made from the configuration alone ask for permission on every paste button click.
            let window = app.config().app.windows.first().ok_or("no window configured")?.clone();
            // There before the page is drawn, or it would show up in the wrong theme for a moment.
            let settings = serde_json::to_string(&state.store.settings())?;
            WebviewWindowBuilder::from_config(handle, &window)?
                .enable_clipboard_access()
                .initialization_script(format!("window.__SPEECH_BEE_SETTINGS__ = {settings};"))
                // F5 and the like would lose typed text and the sight of running work.
                .browser_accelerator_keys(false)
                .build()?;
            Ok(())
        })
        .on_page_load(|webview, page| {
            // A page that starts anew knows nothing about running work, so it could neither show nor stop it.
            // What is done stays saved.
            if let (PageLoadEvent::Started, Some(state)) = (page.event(), webview.try_state::<SharedState>()) {
                state.library.cancel();
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_log::log_page_error,
            commands::app_status,
            commands::list_voices,
            commands::synthesize,
            commands::cancel_speech,
            commands::prepare_reference,
            commands::clone_voice,
            commands::rename_voice,
            commands::delete_voice,
            commands::transcribe,
            commands::export_audio,
            commands::export_text,
            commands::read_document,
            saved::commands::list_readings,
            saved::commands::open_reading,
            saved::commands::delete_readings,
            saved::commands::restore_readings,
            saved::commands::purge_readings,
            saved::commands::list_transcripts,
            saved::commands::open_transcript,
            saved::commands::delete_transcripts,
            saved::commands::restore_transcripts,
            saved::commands::purge_transcripts,
            saved::commands::rename_reading,
            saved::commands::rename_transcript,
            saved::commands::change_transcript,
            saved::commands::list_words,
            saved::commands::save_word,
            saved::commands::delete_word,
            saved::commands::list_name_sets,
            saved::commands::save_name_set,
            saved::commands::delete_name_set,
            saved::commands::mark_voice,
            saved::commands::save_settings,
            commands::preview_word,
            dubbing::tools::dubbing_tools,
            dubbing::tools::install_dubbing_tools,
            dubbing::tools::cancel_dubbing_tools,
            dubbing::commands::list_dubbings,
            dubbing::commands::look_at_video,
            dubbing::commands::create_dubbing,
            dubbing::commands::open_dubbing,
            dubbing::commands::read_dubbing_again,
            dubbing::commands::change_dubbing_lines,
            dubbing::commands::edit_dubbing_line,
            dubbing::commands::change_dubbing_settings,
            dubbing::commands::redo_dubbing,
            dubbing::commands::approve_dubbing,
            dubbing::commands::move_dubbing_video,
            dubbing::commands::delete_dubbing,
            dubbing::commands::rename_dubbing,
            dubbing::commands::finished_videos,
            dubbing::commands::delete_dubbing_and_videos,
            dubbing::commands::trim_dubbing,
            dubbing::commands::run_dubbing,
            dubbing::commands::read_dubbing_ahead,
            dubbing::commands::draw_subtitle_sample,
            dubbing::commands::subtitles_beside,
            dubbing::commands::subtitles_are_vietnamese,
            dubbing::queue_commands::dubbing_queue,
            dubbing::queue_commands::videos_in,
            dubbing::queue_commands::count_without_names,
            dubbing::queue_commands::share_names,
            dubbing::queue_commands::add_to_dubbing_queue,
            dubbing::queue_commands::start_dubbing_queue,
            dubbing::queue_commands::pause_dubbing_queue,
            dubbing::queue_commands::order_dubbing_queue,
            dubbing::queue_commands::remove_from_dubbing_queue,
            dubbing::queue_commands::retry_in_dubbing_queue,
            dubbing::film_commands::list_films,
            dubbing::film_commands::rename_dubbing_film,
            dubbing::film_commands::change_film_folder,
            dubbing::film_commands::change_film_settings,
            dubbing::film_commands::count_without_film_names,
            dubbing::film_commands::share_film_names,
            dubbing::film_commands::set_dubbing_episode,
            dubbing::film_commands::ungroup_film,
            dubbing::film_commands::delete_dubbing_film,
            dubbing::film_commands::show_film_folder,
            dubbing::commands::export_dubbing,
            dubbing::commands::remake_dubbing,
            dubbing::commands::cancel_dubbing,
            dubbing::commands::preview_dubbing_line,
            dubbing::commands::show_dubbed_video,
            dubbing::commands::play_dubbed_video,
            storage::storage_usage,
            storage::show_data_folder,
            updates::ai_component_status,
            updates::install_ai_components,
            updates::check_app_update,
            updates::download_app_update,
            updates::install_app_update,
            updates::cancel_download,
        ])
        .build(tauri::generate_context!())
        .expect("cannot start Speech Bee")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                app.state::<SharedState>().shutdown();
            }
        });
    ExitCode::SUCCESS
}
