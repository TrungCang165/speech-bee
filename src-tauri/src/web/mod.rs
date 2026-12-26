//! Self-hosted Axum HTTP/SSE web server exposing every Speech Bee command, streaming progress,
//! live dubbing queue events, resumable media streaming (HTTP Range), file upload, and server file browsing.

use crate::{
    app_log,
    app_state::SharedState,
    commands,
    dubbing::{
        self,
        edit::{LineChange, Settings as DubbingSettings},
        line_edit::LineEdit,
        look::Look,
        project::{Adds, Language},
        queue_commands::{ForFilm, NewVideo},
        redo::Redo,
        subtitle_file::SubtitleFile,
    },
    pronunciation::WordInput,
    saved::{self, name_sets::NameSetInput, settings::Settings},
    storage,
    stt::SttModel,
    updates,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path as AxumPath, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::mpsc};
use tokio_stream::{wrappers::BroadcastStream, StreamExt};
use tower::ServiceExt;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
};

const AUTH_COOKIE: &str = "speech_bee_token";

#[derive(Clone)]
pub struct WebConfig {
    pub state: SharedState,
    pub web_dir: Option<PathBuf>,
    pub token: Option<Arc<String>>,
}

/// Builds the full Axum router with API routes, media streaming, uploads, server FS browser, and static SPA assets.
pub fn router(config: WebConfig) -> Router {
    let protected = Router::new()
        .route("/api/invoke/{cmd}", post(invoke_command))
        .route("/api/stream/{cmd}", post(stream_command))
        .route("/api/events", get(events_sse))
        .route("/api/upload", post(upload_files).layer(DefaultBodyLimit::disable()))
        .route("/api/media", get(serve_media))
        .route("/api/export/audio", get(export_audio_file))
        .route("/api/dubbing/{id}/video", get(serve_dubbing_video))
        .route("/api/dubbing/{id}/subtitles", get(serve_dubbing_subtitles))
        .route("/api/fs/list", get(list_server_fs))
        .route_layer(middleware::from_fn_with_state(config.clone(), require_auth));

    let public = Router::new()
        .route("/api/health", get(|| async { Json(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })) }))
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout));

    let mut app = Router::new().merge(public).merge(protected).with_state(config.clone()).layer(CorsLayer::permissive());

    if let Some(dir) = config.web_dir.filter(|d| d.is_dir()) {
        let index = dir.join("index.html");
        let service = ServeDir::new(dir).not_found_service(ServeFile::new(index));
        app = app.fallback_service(service);
    }

    app
}

fn token_matches(expected: &str, provided: &str) -> bool {
    if expected.len() != provided.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in expected.bytes().zip(provided.bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn is_authenticated(headers: &HeaderMap, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth.strip_prefix("Bearer ") {
            if token_matches(expected, bearer.trim()) {
                return true;
            }
        }
    }
    if let Some(cookie_header) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_header.split(';') {
            if let Some((name, value)) = part.trim().split_once('=') {
                if name.trim() == AUTH_COOKIE && token_matches(expected, value.trim()) {
                    return true;
                }
            }
        }
    }
    false
}

async fn require_auth(State(cfg): State<WebConfig>, req: Request, next: Next) -> Response {
    if is_authenticated(req.headers(), cfg.token.as_deref().map(String::as_str)) {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Cần nhập mã truy cập để sử dụng Speech Bee." }))).into_response()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    version: &'static str,
    auth_required: bool,
    authenticated: bool,
    server_os: &'static str,
    data_folder: PathBuf,
    settings: Option<Settings>,
}

async fn bootstrap(State(cfg): State<WebConfig>, headers: HeaderMap) -> Json<Bootstrap> {
    let auth_required = cfg.token.is_some();
    let authenticated = is_authenticated(&headers, cfg.token.as_deref().map(String::as_str));
    let settings = if authenticated { Some(cfg.state.store.settings()) } else { None };
    Json(Bootstrap {
        version: env!("CARGO_PKG_VERSION"),
        auth_required,
        authenticated,
        server_os: std::env::consts::OS,
        data_folder: cfg.state.data_dir.clone(),
        settings,
    })
}

#[derive(Deserialize)]
struct LoginRequest {
    token: String,
}

async fn auth_login(State(cfg): State<WebConfig>, Json(body): Json<LoginRequest>) -> Response {
    let Some(expected) = cfg.token.as_deref() else {
        return Json(json!({ "ok": true })).into_response();
    };
    if !token_matches(expected, body.token.trim()) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Mã truy cập không đúng." }))).into_response();
    }
    let cookie = format!("{AUTH_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000", body.token.trim());
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, val);
    }
    response
}

async fn auth_logout() -> Response {
    let cookie = format!("{AUTH_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, val);
    }
    response
}

fn api_error(message: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": message.into() }))).into_response()
}

fn ok_json<T: Serialize>(value: Result<T, String>) -> Response {
    match value {
        Ok(v) => Json(v).into_response(),
        Err(e) => api_error(e),
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(body: Value) -> Result<T, String> {
    let body = if body.is_null() { Value::Object(Default::default()) } else { body };
    serde_json::from_value(body).map_err(|e| format!("Tham số không hợp lệ: {e}"))
}

// ============================================================================
// Non-streaming commands: POST /api/invoke/{cmd}
// ============================================================================

async fn invoke_command(State(cfg): State<WebConfig>, AxumPath(cmd): AxumPath<String>, body: Option<Json<Value>>) -> Response {
    let state = cfg.state;
    let body = body.map(|j| j.0).unwrap_or(Value::Null);

    match cmd.as_str() {
        "log_page_error" => {
            #[derive(Deserialize)]
            struct Args {
                message: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => {
                    app_log::log_page_error(a.message);
                    Json(Value::Null).into_response()
                }
                Err(e) => api_error(e),
            }
        }
        "app_status" => Json(commands::app_status_core(&state)).into_response(),
        "list_voices" => ok_json(commands::list_voices_core(state).await),
        "cancel_speech" => {
            commands::cancel_speech_core(&state);
            Json(Value::Null).into_response()
        }
        "prepare_reference" => {
            #[derive(Deserialize)]
            struct Args {
                path: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::prepare_reference_core(state, a.path).await),
                Err(e) => api_error(e),
            }
        }
        "clone_voice" => {
            #[derive(Deserialize)]
            struct Args {
                name: String,
                clip: PathBuf,
                start: f64,
                end: f64,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::clone_voice_core(state, a.name, a.clip, a.start, a.end).await),
                Err(e) => api_error(e),
            }
        }
        "rename_voice" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                name: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::rename_voice_core(state, a.id, a.name).await),
                Err(e) => api_error(e),
            }
        }
        "delete_voice" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::delete_voice_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "read_document" => {
            #[derive(Deserialize)]
            struct Args {
                path: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::read_document_core(a.path).await),
                Err(e) => api_error(e),
            }
        }
        "preview_word" => {
            #[derive(Deserialize)]
            struct Args {
                voice: String,
                text: String,
                english: bool,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(commands::preview_word_core(state, a.voice, a.text, a.english).await),
                Err(e) => api_error(e),
            }
        }

        // Saved readings, transcripts, words, name sets, settings
        "list_readings" => {
            #[derive(Deserialize)]
            struct Args {
                limit: u32,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::list_readings_core(state, a.limit).await),
                Err(e) => api_error(e),
            }
        }
        "open_reading" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::open_reading_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "delete_readings" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::delete_readings_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "restore_readings" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::restore_readings_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "purge_readings" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::purge_readings_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "list_transcripts" => {
            #[derive(Deserialize)]
            struct Args {
                limit: u32,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::list_transcripts_core(state, a.limit).await),
                Err(e) => api_error(e),
            }
        }
        "open_transcript" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::open_transcript_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "delete_transcripts" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::delete_transcripts_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "restore_transcripts" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::restore_transcripts_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "purge_transcripts" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::purge_transcripts_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "rename_reading" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                name: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::rename_reading_core(state, a.id, a.name).await),
                Err(e) => api_error(e),
            }
        }
        "rename_transcript" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                name: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::rename_transcript_core(state, a.id, a.name).await),
                Err(e) => api_error(e),
            }
        }
        "change_transcript" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                index: usize,
                text: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::change_transcript_core(state, a.id, a.index, a.text).await),
                Err(e) => api_error(e),
            }
        }
        "list_words" => ok_json(saved::commands::list_words_core(state).await),
        "save_word" => {
            #[derive(Deserialize)]
            struct Args {
                word: WordInput,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::save_word_core(state, a.word).await),
                Err(e) => api_error(e),
            }
        }
        "delete_word" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::delete_word_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "list_name_sets" => ok_json(saved::commands::list_name_sets_core(state).await),
        "save_name_set" => {
            #[derive(Deserialize)]
            struct Args {
                set: NameSetInput,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::save_name_set_core(state, a.set).await),
                Err(e) => api_error(e),
            }
        }
        "delete_name_set" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::delete_name_set_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "mark_voice" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                #[serde(default)]
                favorite: Option<bool>,
                #[serde(default)]
                hidden: Option<bool>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::mark_voice_core(state, a.id, a.favorite, a.hidden).await),
                Err(e) => api_error(e),
            }
        }
        "save_settings" => {
            #[derive(Deserialize)]
            struct Args {
                settings: Settings,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(saved::commands::save_settings_core(state, a.settings).await),
                Err(e) => api_error(e),
            }
        }

        // Dubbing tools & studio
        "dubbing_tools" => {
            #[derive(Deserialize)]
            struct Args {
                language: Language,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::tools::dubbing_tools_core(state, a.language).await),
                Err(e) => api_error(e),
            }
        }
        "cancel_dubbing_tools" => {
            dubbing::tools::cancel_dubbing_tools_core(&state);
            Json(Value::Null).into_response()
        }
        "list_dubbings" => ok_json(dubbing::commands::list_dubbings_core(state).await),
        "look_at_video" => {
            #[derive(Deserialize)]
            struct Args {
                video: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::look_at_video_core(state, a.video).await),
                Err(e) => api_error(e),
            }
        }
        "create_dubbing" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                video: PathBuf,
                name: Option<String>,
                language: Language,
                settings: DubbingSettings,
                stop_for_review: bool,
                subtitles: Option<SubtitleFile>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::create_dubbing_core(state, a.video, a.name, a.language, a.settings, a.stop_for_review, a.subtitles).await),
                Err(e) => api_error(e),
            }
        }
        "open_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::open_dubbing_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "read_dubbing_again" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::read_dubbing_again_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "change_dubbing_lines" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                changes: Vec<LineChange>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::change_dubbing_lines_core(state, a.id, a.changes).await),
                Err(e) => api_error(e),
            }
        }
        "edit_dubbing_line" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                edit: LineEdit,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::edit_dubbing_line_core(state, a.id, a.edit).await),
                Err(e) => api_error(e),
            }
        }
        "change_dubbing_settings" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                settings: DubbingSettings,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::change_dubbing_settings_core(state, a.id, a.settings).await),
                Err(e) => api_error(e),
            }
        }
        "redo_dubbing" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                id: String,
                settings: DubbingSettings,
                redo: Redo,
                stop_for_review: bool,
                replace: bool,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::redo_dubbing_core(state, a.id, a.settings, a.redo, a.stop_for_review, a.replace).await),
                Err(e) => api_error(e),
            }
        }
        "approve_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::approve_dubbing_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "move_dubbing_video" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                video: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::move_dubbing_video_core(state, a.id, a.video).await),
                Err(e) => api_error(e),
            }
        }
        "delete_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::delete_dubbing_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "rename_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                name: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::rename_dubbing_core(state, a.id, a.name).await),
                Err(e) => api_error(e),
            }
        }
        "finished_videos" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::finished_videos_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "delete_dubbing_and_videos" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::delete_dubbing_and_videos_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "trim_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::trim_dubbing_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "draw_subtitle_sample" => {
            #[derive(Deserialize)]
            struct Args {
                video: PathBuf,
                look: Look,
                seconds: f64,
                text: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::draw_subtitle_sample_core(state, a.video, a.look, a.seconds, a.text).await),
                Err(e) => api_error(e),
            }
        }
        "subtitles_beside" => {
            #[derive(Deserialize)]
            struct Args {
                video: PathBuf,
                language: Language,
                vietnamese: bool,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::subtitles_beside_core(a.video, a.language, a.vietnamese).await),
                Err(e) => api_error(e),
            }
        }
        "subtitles_are_vietnamese" => {
            #[derive(Deserialize)]
            struct Args {
                path: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::subtitles_are_vietnamese_core(a.path).await),
                Err(e) => api_error(e),
            }
        }
        "cancel_dubbing" => {
            dubbing::commands::cancel_dubbing_core(&state);
            Json(Value::Null).into_response()
        }
        "preview_dubbing_line" => {
            #[derive(Deserialize)]
            struct Args {
                text: String,
                voice: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::preview_dubbing_line_core(state, a.text, a.voice).await),
                Err(e) => api_error(e),
            }
        }
        "show_dubbed_video" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::show_dubbed_video_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "play_dubbed_video" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::commands::play_dubbed_video_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }

        // Dubbing queue
        "dubbing_queue" => ok_json(dubbing::queue_commands::dubbing_queue_core(state).await),
        "videos_in" => {
            #[derive(Deserialize)]
            struct Args {
                paths: Vec<PathBuf>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::videos_in_core(a.paths).await),
                Err(e) => api_error(e),
            }
        }
        "count_without_names" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::count_without_names_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "share_names" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::share_names_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "add_to_dubbing_queue" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                videos: Vec<NewVideo>,
                film: Option<ForFilm>,
                language: Language,
                settings: DubbingSettings,
                stop_for_review: bool,
                after_first: bool,
                subtitles: Option<SubtitleFile>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(
                    dubbing::queue_commands::add_to_dubbing_queue_core(
                        state,
                        a.videos,
                        a.film,
                        a.language,
                        a.settings,
                        a.stop_for_review,
                        a.after_first,
                        a.subtitles,
                    )
                    .await,
                ),
                Err(e) => api_error(e),
            }
        }
        "start_dubbing_queue" => {
            dubbing::queue_commands::start_dubbing_queue_core(&state);
            Json(Value::Null).into_response()
        }
        "pause_dubbing_queue" => {
            dubbing::queue_commands::pause_dubbing_queue_core(&state);
            Json(Value::Null).into_response()
        }
        "order_dubbing_queue" => {
            #[derive(Deserialize)]
            struct Args {
                ids: Vec<String>,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::order_dubbing_queue_core(state, a.ids).await),
                Err(e) => api_error(e),
            }
        }
        "remove_from_dubbing_queue" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::remove_from_dubbing_queue_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "retry_in_dubbing_queue" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::queue_commands::retry_in_dubbing_queue_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }

        // Films
        "list_films" => ok_json(dubbing::film_commands::list_films_core(state).await),
        "rename_dubbing_film" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                name: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::rename_dubbing_film_core(state, a.id, a.name).await),
                Err(e) => api_error(e),
            }
        }
        "change_film_folder" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                folder: PathBuf,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::change_film_folder_core(state, a.id, a.folder).await),
                Err(e) => api_error(e),
            }
        }
        "change_film_settings" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                settings: DubbingSettings,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::change_film_settings_core(state, a.id, a.settings).await),
                Err(e) => api_error(e),
            }
        }
        "count_without_film_names" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::count_without_film_names_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "share_film_names" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::share_film_names_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "set_dubbing_episode" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                episode: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::set_dubbing_episode_core(state, a.id, a.episode).await),
                Err(e) => api_error(e),
            }
        }
        "ungroup_film" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::ungroup_film_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }
        "delete_dubbing_film" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                id: String,
                with_videos: bool,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::delete_dubbing_film_core(state, a.id, a.with_videos).await),
                Err(e) => api_error(e),
            }
        }
        "show_film_folder" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            match parse_args::<Args>(body) {
                Ok(a) => ok_json(dubbing::film_commands::show_film_folder_core(state, a.id).await),
                Err(e) => api_error(e),
            }
        }

        // Storage & updates
        "storage_usage" => ok_json(storage::storage_usage_core(state).await),
        "show_data_folder" => ok_json(storage::show_data_folder_core(state).await),
        "ai_component_status" => ok_json(updates::ai_component_status_core(state).await),
        "cancel_download" => {
            updates::cancel_download_core(&state);
            Json(Value::Null).into_response()
        }
        "check_app_update" => Json(Option::<updates::AppUpdate>::None).into_response(),
        "install_app_update" => api_error("Bản web tự host không dùng bộ cài tự cập nhật. Hãy cập nhật mã nguồn trên máy chủ."),

        _ => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("Không có lệnh: {cmd}") }))).into_response(),
    }
}

// ============================================================================
// Streaming commands (NDJSON with heartbeat): POST /api/stream/{cmd}
// ============================================================================

fn ndjson_line(value: Value) -> String {
    let mut line = serde_json::to_string(&value).unwrap_or_else(|_| r#"{"error":"serialize error"}"#.to_owned());
    line.push('\n');
    line
}

fn stream_response<F, Fut, R>(work: F) -> Response
where
    F: FnOnce(mpsc::UnboundedSender<Value>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<R, String>> + Send + 'static,
    R: Serialize + Send + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel::<Value>();
    let work_tx = tx.clone();
    tokio::spawn(async move {
        let outcome = work(work_tx.clone()).await;
        match outcome {
            Ok(result) => {
                let value = serde_json::to_value(result).unwrap_or(Value::Null);
                let _ = work_tx.send(json!({ "result": value }));
            }
            Err(error) => {
                let _ = work_tx.send(json!({ "error": error }));
            }
        }
    });

    let body_stream = stream::unfold(
        (rx, tokio::time::interval(Duration::from_secs(15))),
        |(mut rx, mut ping)| async move {
            loop {
                tokio::select! {
                    msg = rx.recv() => {
                        return msg.map(|val| (Ok::<_, Infallible>(ndjson_line(val)), (rx, ping)));
                    }
                    _ = ping.tick() => {
                        return Some((Ok::<_, Infallible>(ndjson_line(json!({ "ping": true }))), (rx, ping)));
                    }
                }
            }
        },
    );

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn send_progress<T: Serialize>(tx: &mpsc::UnboundedSender<Value>, progress: T) {
    if let Ok(value) = serde_json::to_value(progress) {
        let _ = tx.send(json!({ "progress": value }));
    }
}

async fn stream_command(State(cfg): State<WebConfig>, AxumPath(cmd): AxumPath<String>, body: Option<Json<Value>>) -> Response {
    let state = cfg.state;
    let body = body.map(|j| j.0).unwrap_or(Value::Null);

    match cmd.as_str() {
        "synthesize" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                text: String,
                voice: String,
                speed: f64,
                save_as: Option<String>,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                commands::synthesize_core(state, args.text, args.voice, args.speed, args.save_as, move |p| send_progress(&tx, p)).await
            })
        }
        "transcribe" => {
            #[derive(Deserialize)]
            struct Args {
                path: PathBuf,
                model: SttModel,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                commands::transcribe_core(state, args.path, args.model, move |p| send_progress(&tx, p)).await
            })
        }
        "install_ai_components" => {
            stream_response(move |tx| async move {
                updates::install_ai_components_core(state, move |p| send_progress(&tx, p)).await
            })
        }
        "install_dubbing_tools" => {
            #[derive(Deserialize)]
            struct Args {
                language: Language,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                dubbing::tools::install_dubbing_tools_core(state, args.language, move |p| send_progress(&tx, p)).await
            })
        }
        "run_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                write: bool,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                dubbing::commands::run_dubbing_core(state, args.id, args.write, move |p| send_progress(&tx, p)).await
            })
        }
        "read_dubbing_ahead" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                dubbing::commands::read_dubbing_ahead_core(state, args.id, move |p| send_progress(&tx, p)).await
            })
        }
        "remake_dubbing" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                replace: bool,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                dubbing::commands::remake_dubbing_core(state, args.id, args.replace, move |p| send_progress(&tx, p)).await
            })
        }
        "export_dubbing" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                id: String,
                adds: Adds,
                burn_subtitles: bool,
            }
            let args = match parse_args::<Args>(body) {
                Ok(a) => a,
                Err(e) => return api_error(e),
            };
            stream_response(move |tx| async move {
                dubbing::commands::export_dubbing_core(state, args.id, args.adds, args.burn_subtitles, None, move |p| send_progress(&tx, p)).await
            })
        }
        "download_app_update" => api_error("Bản web tự host không dùng bộ cài tự cập nhật."),
        _ => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("Không có lệnh stream: {cmd}") }))).into_response(),
    }
}

// ============================================================================
// Live Events (SSE): GET /api/events
// ============================================================================

async fn events_sse(State(cfg): State<WebConfig>) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let rx = cfg.state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => {
            let data = serde_json::to_string(&ev.payload).unwrap_or_else(|_| "null".to_owned());
            Some(Ok(Event::default().event(ev.event).data(data)))
        }
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("ping"))
}

// ============================================================================
// Streaming File Upload: POST /api/upload
// ============================================================================

#[derive(Serialize)]
struct UploadedFile {
    path: PathBuf,
    name: String,
    size: u64,
}

fn sanitize_upload_name(raw: &str) -> String {
    let base = Path::new(raw).file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let cleaned: String = base
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "file".to_owned()
    } else {
        trimmed.to_owned()
    }
}

async fn upload_files(State(cfg): State<WebConfig>, mut multipart: Multipart) -> Response {
    let batch_dir = cfg.state.uploads_dir.join(uuid::Uuid::new_v4().simple().to_string());
    if let Err(e) = tokio::fs::create_dir_all(&batch_dir).await {
        return api_error(format!("Không tạo được thư mục tải lên: {e}"));
    }

    let mut uploaded = Vec::new();
    while let Ok(Some(mut field)) = multipart.next_field().await {
        let name = sanitize_upload_name(field.file_name().unwrap_or("upload.bin"));
        let mut dest = batch_dir.join(&name);
        if dest.exists() {
            let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_owned();
            let ext = dest.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
            dest = batch_dir.join(format!("{stem}_{}{ext}", &uuid::Uuid::new_v4().simple().to_string()[..6]));
        }
        let mut file = match tokio::fs::File::create(&dest).await {
            Ok(f) => f,
            Err(e) => return api_error(format!("Không ghi được tệp tải lên: {e}")),
        };
        let mut size = 0u64;
        while let Ok(Some(chunk)) = field.chunk().await {
            if let Err(e) = file.write_all(&chunk).await {
                let _ = tokio::fs::remove_file(&dest).await;
                return api_error(format!("Lỗi khi lưu tệp tải lên: {e}"));
            }
            size += chunk.len() as u64;
        }
        if let Err(e) = file.flush().await {
            return api_error(format!("Không hoàn tất được tệp tải lên: {e}"));
        }
        cfg.state.allow_file(&dest);
        uploaded.push(UploadedFile { path: dest, name, size });
    }

    if uploaded.is_empty() {
        let _ = tokio::fs::remove_dir_all(&batch_dir).await;
        return api_error("Không có tệp nào được gửi lên.");
    }
    Json(json!({ "files": uploaded })).into_response()
}

// ============================================================================
// Media Range Streaming & Exports
// ============================================================================

#[derive(Deserialize)]
struct MediaQuery {
    path: String,
}

async fn serve_file_with_range(path: PathBuf, req: Request, download_name: Option<String>) -> Response {
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    match ServeFile::new_with_mime(&path, &mime).oneshot(req).await {
        Ok(mut res) => {
            if let Some(name) = download_name {
                let safe = sanitize_upload_name(&name);
                if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\"")) {
                    res.headers_mut().insert(header::CONTENT_DISPOSITION, val);
                }
            }
            res.into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "Không tìm thấy tệp.").into_response(),
    }
}

async fn serve_media(State(cfg): State<WebConfig>, Query(q): Query<MediaQuery>, req: Request) -> Response {
    let path = PathBuf::from(&q.path);
    if !cfg.state.is_file_allowed(&path) {
        return (StatusCode::FORBIDDEN, "Không được phép truy cập tệp này.").into_response();
    }
    serve_file_with_range(path, req, None).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportAudioQuery {
    clip: String,
    file_name: Option<String>,
}

async fn export_audio_file(State(cfg): State<WebConfig>, Query(q): Query<ExportAudioQuery>, req: Request) -> Response {
    let source = match commands::resolve_export_audio(&cfg.state, Path::new(&q.clip)) {
        Ok(p) => p,
        Err(e) => return api_error(e),
    };
    let name = q.file_name.unwrap_or_else(|| "speech-bee.wav".to_owned());
    let name = if name.to_lowercase().ends_with(".wav") { name } else { format!("{name}.wav") };
    serve_file_with_range(source, req, Some(name)).await
}

#[derive(Deserialize)]
struct VideoDownloadQuery {
    #[serde(default)]
    download: bool,
}

async fn serve_dubbing_video(
    State(cfg): State<WebConfig>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<VideoDownloadQuery>,
    req: Request,
) -> Response {
    let path = match dubbing::commands::exported_video_path(&cfg.state, &id) {
        Ok(p) => p,
        Err(e) => return api_error(e),
    };
    let download_name = if q.download {
        Some(path.file_name().and_then(|n| n.to_str()).unwrap_or("video.mp4").to_owned())
    } else {
        None
    };
    serve_file_with_range(path, req, download_name).await
}

async fn serve_dubbing_subtitles(State(cfg): State<WebConfig>, AxumPath(id): AxumPath<String>, req: Request) -> Response {
    let video = match dubbing::commands::exported_video_path(&cfg.state, &id) {
        Ok(p) => p,
        Err(e) => return api_error(e),
    };
    let srt = video.with_extension("srt");
    if !srt.is_file() {
        return api_error("Video này không có tệp phụ đề .srt rời.");
    }
    let name = srt.file_name().and_then(|n| n.to_str()).unwrap_or("subtitles.srt").to_owned();
    serve_file_with_range(srt, req, Some(name)).await
}

// ============================================================================
// Server File & Folder Browser: GET /api/fs/list?path=...&extensions=...
// ============================================================================

#[derive(Deserialize)]
struct FsListQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    extensions: String,
    #[serde(default)]
    dirs_only: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FsEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FsListResponse {
    path: String,
    parent: Option<String>,
    roots: Vec<String>,
    entries: Vec<FsEntry>,
}

fn available_roots() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).exists() {
                roots.push(root);
            }
        }
        roots
    }
    #[cfg(not(windows))]
    {
        let mut roots = vec!["/".to_owned()];
        if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok()) {
            roots.push(home);
        }
        roots
    }
}

fn default_browse_dir(state: &SharedState) -> PathBuf {
    #[cfg(windows)]
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(profile);
        if p.is_dir() {
            return p;
        }
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        if p.is_dir() {
            return p;
        }
    }
    state.data_dir.clone()
}

async fn list_server_fs(State(cfg): State<WebConfig>, Query(q): Query<FsListQuery>) -> Response {
    let state = cfg.state;
    let res = commands::blocking(move || {
        let roots = available_roots();
        let target = if q.path.trim().is_empty() {
            default_browse_dir(&state)
        } else {
            PathBuf::from(q.path.trim())
        };
        if !target.is_dir() {
            return Err(format!("Không tìm thấy thư mục: {}", target.display()));
        }
        let exts: Vec<String> = q
            .extensions
            .split(',')
            .map(|s| s.trim().trim_start_matches('.').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let read = fs::read_dir(&target).map_err(|e| format!("Không đọc được thư mục {}: {e}", target.display()))?;
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                dirs.push(FsEntry { name, path, is_dir: true, size: 0 });
            } else if !q.dirs_only && meta.is_file() {
                if !exts.is_empty() {
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                    if !exts.contains(&ext) {
                        continue;
                    }
                }
                files.push(FsEntry { name, path, is_dir: false, size: meta.len() });
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        dirs.extend(files);

        let parent = target.parent().map(|p| p.to_string_lossy().into_owned());
        Ok(FsListResponse {
            path: target.to_string_lossy().into_owned(),
            parent,
            roots,
            entries: dirs,
        })
    })
    .await;
    ok_json(res)
}
