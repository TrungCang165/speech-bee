//! Commands of the dubbing screen.

use super::{
    edit::{LineChange, Settings},
    film::InFilm,
    exports::{to_recycle_bin, Deleted, FinishedVideos},
    job::Job,
    library::Summary,
    line_edit::LineEdit,
    look::Look,
    project::{Adds, Language, Project, Step},
    queue_commands::leave_queue,
    read_lines::reads_other_words,
    redo::{self, Given, Redo},
    remake::{is_same_kind, last_video, new_place, same_place},
    run::{call_the_user, rest_later, work, DubbingProgress, Run},
    studio::{DUBBED, PICTURE},
    subtitle_file::{is_vietnamese_file, SubtitleFile},
    tools::check_models,
    write_video::is_same_file,
};
use crate::{
    app_state::SharedState,
    commands::{blocking, explore, keep_clip, words_now, Clip},
    runtime::block_on,
};
use serde::Serialize;
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::SystemTime,
};

/// A project as the screen shows it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dubbing {
    #[serde(flatten)]
    project: Project,
    next_step: Option<Step>,
    /// The translation is finished and has to be approved before it is read.
    waits_for_review: bool,
    title: String,
    /// The video was written, and nothing was changed since.
    exported: bool,
    video_found: bool,
    /// The finished sound, also while lines were changed after it was made.
    sound: Option<Sound>,
    /// A frame of the video.
    picture: Option<PathBuf>,
    /// Size of the exported video. `None` before the export and when the file is gone.
    output_bytes: Option<u64>,
    /// The newest finished video that is still there. `output` may already name the next one.
    last_video: Option<PathBuf>,
    /// It is of the kind that would be made now, so that the new one may take its place.
    last_video_fits: bool,
    /// Some lines were read before the user changed how their words are read.
    outdated_words: bool,
}

#[derive(Serialize)]
struct Sound {
    path: PathBuf,
    /// Another number whenever the file is another one, because the window remembers files by their name.
    version: u128,
}

/// What the screen shows of a video before it is dubbed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoLook {
    seconds: f64,
    bytes: u64,
    picture: Option<PathBuf>,
    is_hdr: bool,
}

pub fn shown(state: &SharedState, project: Project) -> Dubbing {
    let video_found = project.video.is_file();
    if video_found {
        state.allow_file(&project.video);
    }
    let folder = state.library.projects.join(&project.id);
    let picture = Some(folder.join(PICTURE)).filter(|path| path.is_file());
    if let Some(picture) = &picture {
        state.allow_file(picture);
    }
    let path = folder.join(DUBBED);
    let modified = fs::metadata(&path).and_then(|file| file.modified()).ok();
    let sound = modified.map(|time| {
        state.allow_file(&path);
        Sound { path, version: time.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis() }
    });
    let output = project.output.as_ref().and_then(|path| fs::metadata(path).ok());
    let output_bytes = output.filter(|file| file.is_file()).map(|file| file.len());
    let outdated_words = reads_other_words(&folder, &project, &state.store.words());
    Dubbing {
        title: project.title(),
        next_step: project.next_step(),
        waits_for_review: project.waits_for_review(),
        exported: project.is_finished(Step::Write),
        video_found,
        sound,
        picture,
        output_bytes,
        last_video: last_video(&project).map(Into::into),
        last_video_fits: is_same_kind(&project),
        outdated_words,
        project,
    }
}

pub async fn list_dubbings_core(state: SharedState) -> Result<Vec<Summary>, String> {
    blocking(move || {
        let list = state.library.list();
        for picture in list.iter().filter_map(|summary| summary.picture.as_ref()) {
            state.allow_file(picture);
        }
        Ok(list)
    })
    .await
}

/// Checks a video the user chose and shows what is in it.
pub async fn look_at_video_core(state: SharedState, video: PathBuf) -> Result<VideoLook, String> {
    blocking(move || {
        let picture = state.new_cache_file()?.with_extension("jpg");
        let look = state.studio.look_at(&video, &picture)?;
        state.allow_file(&video);
        state.allow_file(&picture);
        let bytes = fs::metadata(&video).map(|file| file.len()).unwrap_or(0);
        Ok(VideoLook { seconds: look.seconds, bytes, is_hdr: look.is_hdr, picture: Some(picture).filter(|path| path.is_file()) })
    })
    .await
}

/// Checks the video and makes a project for it. Nothing is done yet.
pub async fn create_dubbing_core(
    state: SharedState,
    video: PathBuf,
    name: Option<String>,
    language: Language,
    settings: Settings,
    stop_for_review: bool,
    subtitles: Option<SubtitleFile>,
) -> Result<Dubbing, String> {
    blocking(move || {
        check_models(&state.root, language)?;
        make_project(&state, video, Called::Name(name.as_deref()), language, settings, stop_for_review, subtitles).map(|project| shown(&state, project))
    })
    .await
}

/// How a new dubbing is called.
pub enum Called<'a> {
    /// Without one it is called like the video.
    Name(Option<&'a str>),
    /// Checked before.
    Episode(InFilm),
}

/// Leaves nothing behind when the video cannot be dubbed.
pub fn make_project(
    state: &SharedState,
    video: PathBuf,
    called: Called,
    language: Language,
    settings: Settings,
    stop_for_review: bool,
    subtitles: Option<SubtitleFile>,
) -> Result<Project, String> {
    let (studio, projects) = (&state.studio, &state.library.projects);
    let mut project = Project::new(video, settings.kind, settings.voice.clone());
    match called {
        Called::Name(name) => project.name = project.name_from(name.unwrap_or_default())?,
        Called::Episode(film) => project.film = Some(film),
    }
    project.language = language;
    project.approved = !stop_for_review;
    let folder = Project::folder(projects, &project.id)?;
    fs::create_dir_all(&folder).map_err(|e| format!("Không tạo được thư mục {}: {e}", folder.display()))?;
    let made = studio.look_at(&project.video, &folder.join(PICTURE)).and_then(|_| {
        project.change_settings(settings, false);
        studio.check_drawing(&project, Step::Write, &Job::default())?;
        studio.check_source(&mut project)?;
        if let Some(given) = Given::find(subtitles.as_ref(), &project, language)? {
            given.put_into(&mut project);
        }
        project.save(projects)
    });
    if made.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    made.map(|()| project)
}

pub async fn open_dubbing_core(state: SharedState, id: String) -> Result<Dubbing, String> {
    blocking(move || Project::open(&state.library.projects, &id).map(|project| shown(&state, project))).await
}

pub async fn change_dubbing_lines_core(state: SharedState, id: String, changes: Vec<LineChange>) -> Result<Dubbing, String> {
    blocking(move || state.library.change(&id, |p| p.change_lines(changes)).map(|project| shown(&state, project))).await
}

pub async fn edit_dubbing_line_core(state: SharedState, id: String, edit: LineEdit) -> Result<Dubbing, String> {
    blocking(move || state.library.change(&id, |p| p.edit_line(edit)).map(|project| shown(&state, project))).await
}

pub async fn change_dubbing_settings_core(state: SharedState, id: String, settings: Settings) -> Result<Dubbing, String> {
    let change = move |p: &mut Project| {
        p.change_settings(settings, false);
        Ok(())
    };
    blocking(move || state.library.change(&id, change).map(|project| shown(&state, project))).await
}

pub async fn redo_dubbing_core(
    state: SharedState,
    id: String,
    settings: Settings,
    redo: Redo,
    stop_for_review: bool,
    replace: bool,
) -> Result<Dubbing, String> {
    blocking(move || {
        let (library, studio) = (&state.library, &state.studio);
        let given = |project: &Project| match &redo {
            Redo::Words { language, subtitles } => Given::find(subtitles.as_ref(), project, *language),
            _ => Ok(None),
        };
        let apply = |project: &mut Project| {
            let given = given(project)?;
            redo.apply(project, settings.clone(), stop_for_review, given)
        };
        let mut trial = Project::open(&library.projects, &id)?;
        if let Redo::Words { language, .. } = &redo {
            check_models(&state.root, *language)?;
        }
        apply(&mut trial)?;
        redo::check(studio, &trial, &Job::default())?;
        if replace {
            same_place(&library.projects, &trial, &studio.probe(&trial.video)?)?;
        }
        let project = if redo.needs_new_sounds() { library.start_over(&id, apply)? } else { library.change(&id, apply)? };
        Ok(shown(&state, project))
    })
    .await
}

pub async fn approve_dubbing_core(state: SharedState, id: String) -> Result<Dubbing, String> {
    blocking(move || {
        let project = state.library.change(&id, Project::approve)?;
        state.queue.look();
        Ok(shown(&state, project))
    })
    .await
}

pub async fn read_dubbing_again_core(state: SharedState, id: String) -> Result<Dubbing, String> {
    blocking(move || state.library.change(&id, Project::read_again).map(|project| shown(&state, project))).await
}

pub async fn move_dubbing_video_core(state: SharedState, id: String, video: PathBuf) -> Result<Dubbing, String> {
    blocking(move || {
        let project = state.library.change_files(&id, |p| {
            p.video = video;
            state.studio.check_source(p)
        })?;
        Ok(shown(&state, project))
    })
    .await
}

pub async fn delete_dubbing_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || {
        state.library.delete(&id)?;
        let _ = leave_queue(&state, &id);
        Ok(())
    })
    .await
}

pub async fn rename_dubbing_core(state: SharedState, id: String, name: String) -> Result<Dubbing, String> {
    let change = move |p: &mut Project| {
        if p.film.is_some() {
            return Err("Đây là một tập phim. Hãy đổi tên phim hoặc đổi số tập.".into());
        }
        let name = p.name_from(&name)?;
        p.rename(name);
        Ok(())
    };
    blocking(move || state.library.change(&id, change).map(|project| shown(&state, project))).await
}

pub async fn finished_videos_core(state: SharedState, id: String) -> Result<FinishedVideos, String> {
    blocking(move || state.library.videos(&id)).await
}

pub async fn delete_dubbing_and_videos_core(state: SharedState, id: String) -> Result<Deleted, String> {
    blocking(move || {
        let result = state.library.delete_with_videos(&id, to_recycle_bin)?;
        if result.deleted {
            let _ = leave_queue(&state, &id);
        }
        Ok(result)
    })
    .await
}

pub async fn trim_dubbing_core(state: SharedState, id: String) -> Result<u64, String> {
    blocking(move || state.library.trim(&id)).await
}

pub async fn run_dubbing_core(
    state: SharedState,
    id: String,
    write: bool,
    on_progress: impl Fn(DubbingProgress) + Send + Sync + 'static,
) -> Result<Option<Dubbing>, String> {
    let Some(running) = state.library.begin(&id).await? else { return Ok(None) };
    let job = Arc::clone(&running.job);
    let Ok(_busy) = job.unless_cancelled(async { Ok(state.activity.begin().await) }).await else { return Ok(None) };
    let shared = state.clone();
    blocking(move || {
        let last = if write { Step::Write } else { Step::Mix };
        let prepare = |project: &mut Project| {
            if write && project.approved && !project.is_finished(Step::Write) {
                project.leave_written_output();
            }
        };
        work_and_show(&shared, Run { id: &id, last, counts_all: false, job: &job, before_writing: None }, on_progress, prepare)
    })
    .await
}

/// How many lines were read before the approval.
#[derive(Clone, Serialize)]
pub struct ReadAhead {
    done: usize,
    total: usize,
}

pub async fn read_dubbing_ahead_core(
    state: SharedState,
    id: String,
    on_progress: impl Fn(ReadAhead) + Send + Sync + 'static,
) -> Result<bool, String> {
    blocking(move || {
        let running = state.library.begin_ahead(&id)?;
        let Ok(_busy) = block_on(running.job.unless_cancelled(async { Ok(state.activity.begin().await) })) else { return Ok(false) };
        let project = Project::open(&state.library.projects, &id)?;
        let total = project.lines.len();
        let words = state.store.words();
        let read = state.studio.read_ahead(project, &state.tts, &words, &running.job, |done| {
            on_progress(ReadAhead { done, total });
        });
        if running.job.is_cancelled() {
            rest_later(&state);
            return Ok(false);
        }
        read.map(|()| true)
    })
    .await
}

/// Exports the video to a specific path (desktop save dialog) or to the next free suggested path beside the original (web mode).
pub async fn export_dubbing_core(
    state: SharedState,
    id: String,
    adds: Adds,
    burn_subtitles: bool,
    chosen_output: Option<PathBuf>,
    on_progress: impl Fn(DubbingProgress) + Send + Sync + 'static,
) -> Result<Option<Dubbing>, String> {
    let Some(running) = state.library.begin(&id).await? else { return Ok(None) };
    let job = Arc::clone(&running.job);
    let Ok(_busy) = job.unless_cancelled(async { Ok(state.activity.begin().await) }).await else { return Ok(None) };
    let shared = state.clone();
    blocking(move || {
        let project = Project::open(&shared.library.projects, &id)?;
        project.check_approved()?;
        let video = shared.studio.probe(&project.video)?;
        let extension = video.container.extension();
        let output = match chosen_output {
            Some(chosen) => {
                let output = chosen.with_extension(extension);
                if output != chosen && output.exists() {
                    return Err(format!("Đã có tệp {}. Hãy chọn tên khác.", output.display()));
                }
                if is_same_file(&output, &project.video) {
                    return Err("Không ghi đè lên video gốc. Hãy chọn tên khác.".into());
                }
                output
            }
            None => {
                let mut temp = project.clone();
                temp.change_result(adds, burn_subtitles);
                new_place(&temp, &video)
            }
        };
        let run = Run { id: &id, last: Step::Write, counts_all: false, job: &job, before_writing: None };
        work_and_show(&shared, run, on_progress, |project| {
            project.output = Some(output);
            project.change_result(adds, burn_subtitles);
            project.undo(&[Step::Write]);
        })
    })
    .await
}

pub async fn remake_dubbing_core(
    state: SharedState,
    id: String,
    replace: bool,
    on_progress: impl Fn(DubbingProgress) + Send + Sync + 'static,
) -> Result<Option<Dubbing>, String> {
    let Some(running) = state.library.begin(&id).await? else { return Ok(None) };
    let job = Arc::clone(&running.job);
    let Ok(_busy) = job.unless_cancelled(async { Ok(state.activity.begin().await) }).await else { return Ok(None) };
    let shared = state.clone();
    blocking(move || {
        let projects = &shared.library.projects;
        let mut project = Project::open(projects, &id)?;
        project.check_approved()?;
        let video = shared.studio.probe(&project.video)?;
        let output = if replace { same_place(projects, &project, &video)? } else { new_place(&project, &video) };
        let earlier = last_video(&project).map(PathBuf::from);
        project.output = Some(output.clone());
        shared.studio.check_space(&project, Step::Write)?;
        let look_again = |project: &mut Project| {
            if project.output.as_ref().is_none_or(|output| output.exists()) {
                project.output = Some(if replace { same_place(projects, project, &video)? } else { new_place(project, &video) });
            }
            Ok(())
        };
        let run = Run { id: &id, last: Step::Write, counts_all: false, job: &job, before_writing: Some(&look_again) };
        let made = work_and_show(&shared, run, on_progress, |project| {
            project.output = Some(output);
            project.undo(&[Step::Write]);
        });
        if !matches!(made, Ok(Some(_))) {
            if let Ok(mut project) = Project::open(projects, &id) {
                if !project.is_finished(Step::Write) && project.output.as_ref().is_none_or(|output| !output.is_file()) {
                    project.output = earlier;
                    let _ = project.save(projects);
                }
            }
        }
        made
    })
    .await
}

fn work_and_show(
    state: &SharedState,
    run: Run,
    on_progress: impl Fn(DubbingProgress),
    prepare: impl FnOnce(&mut Project),
) -> Result<Option<Dubbing>, String> {
    let worked = work(state, &run, on_progress, prepare);
    state.queue.look();
    let Some(project) = worked? else { return Ok(None) };
    if project.waits_for_review() {
        call_the_user(state);
    }
    Ok(Some(shown(state, project)))
}

pub async fn draw_subtitle_sample_core(state: SharedState, video: PathBuf, look: Look, seconds: f64, text: String) -> Result<PathBuf, String> {
    blocking(move || {
        let out = state.new_cache_file()?.with_extension("jpg");
        state.studio.draw_sample(&video, &look, seconds, &text, &out)?;
        state.allow_file(&out);
        Ok(out)
    })
    .await
}

pub async fn subtitles_beside_core(video: PathBuf, language: Language, vietnamese: bool) -> Result<Option<PathBuf>, String> {
    blocking(move || Ok(SubtitleFile { path: None, vietnamese }.find(&video, language))).await
}

pub async fn subtitles_are_vietnamese_core(path: PathBuf) -> Result<bool, String> {
    blocking(move || is_vietnamese_file(&path)).await
}

pub fn cancel_dubbing_core(state: &SharedState) {
    state.library.cancel();
}

pub async fn preview_dubbing_line_core(state: SharedState, text: String, voice: String) -> Result<Clip, String> {
    let _busy = state.activity.begin().await;
    let words = words_now(&state).await?;
    let wav = state.tts.read_steadily(&words.spoken_form(&text), &voice).await?;
    let path = state.new_cache_file()?;
    blocking(move || keep_clip(path, &wav)).await
}

pub fn exported_video_path(state: &SharedState, id: &str) -> Result<PathBuf, String> {
    let project = Project::open(&state.library.projects, id)?;
    project.output.filter(|path| path.is_file()).ok_or_else(|| "Không còn tệp video này nữa.".into())
}

pub async fn show_dubbed_video_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || explore(&exported_video_path(&state, &id)?, "/select,")).await
}

pub async fn play_dubbed_video_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || explore(&exported_video_path(&state, &id)?, "")).await
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::super::remake::suggested_place;
    use super::*;
    use tauri::{ipc::Channel, AppHandle, Manager, State};
    use tauri_plugin_dialog::DialogExt;

    #[tauri::command]
    pub async fn list_dubbings(state: State<'_, SharedState>) -> Result<Vec<Summary>, String> {
        list_dubbings_core(state.inner().clone()).await
    }

    #[tauri::command]
    pub async fn look_at_video(state: State<'_, SharedState>, video: PathBuf) -> Result<VideoLook, String> {
        look_at_video_core(state.inner().clone(), video).await
    }

    #[tauri::command]
    pub async fn create_dubbing(
        state: State<'_, SharedState>,
        video: PathBuf,
        name: Option<String>,
        language: Language,
        settings: Settings,
        stop_for_review: bool,
        subtitles: Option<SubtitleFile>,
    ) -> Result<Dubbing, String> {
        create_dubbing_core(state.inner().clone(), video, name, language, settings, stop_for_review, subtitles).await
    }

    #[tauri::command]
    pub async fn open_dubbing(state: State<'_, SharedState>, id: String) -> Result<Dubbing, String> {
        open_dubbing_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn change_dubbing_lines(state: State<'_, SharedState>, id: String, changes: Vec<LineChange>) -> Result<Dubbing, String> {
        change_dubbing_lines_core(state.inner().clone(), id, changes).await
    }

    #[tauri::command]
    pub async fn edit_dubbing_line(state: State<'_, SharedState>, id: String, edit: LineEdit) -> Result<Dubbing, String> {
        edit_dubbing_line_core(state.inner().clone(), id, edit).await
    }

    #[tauri::command]
    pub async fn change_dubbing_settings(state: State<'_, SharedState>, id: String, settings: Settings) -> Result<Dubbing, String> {
        change_dubbing_settings_core(state.inner().clone(), id, settings).await
    }

    #[tauri::command]
    pub async fn redo_dubbing(
        state: State<'_, SharedState>,
        id: String,
        settings: Settings,
        redo: Redo,
        stop_for_review: bool,
        replace: bool,
    ) -> Result<Dubbing, String> {
        redo_dubbing_core(state.inner().clone(), id, settings, redo, stop_for_review, replace).await
    }

    #[tauri::command]
    pub async fn approve_dubbing(state: State<'_, SharedState>, id: String) -> Result<Dubbing, String> {
        approve_dubbing_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn read_dubbing_again(state: State<'_, SharedState>, id: String) -> Result<Dubbing, String> {
        read_dubbing_again_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn move_dubbing_video(state: State<'_, SharedState>, id: String, video: PathBuf) -> Result<Dubbing, String> {
        move_dubbing_video_core(state.inner().clone(), id, video).await
    }

    #[tauri::command]
    pub async fn delete_dubbing(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        delete_dubbing_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn rename_dubbing(state: State<'_, SharedState>, id: String, name: String) -> Result<Dubbing, String> {
        rename_dubbing_core(state.inner().clone(), id, name).await
    }

    #[tauri::command]
    pub async fn finished_videos(state: State<'_, SharedState>, id: String) -> Result<FinishedVideos, String> {
        finished_videos_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn delete_dubbing_and_videos(state: State<'_, SharedState>, id: String) -> Result<Deleted, String> {
        delete_dubbing_and_videos_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn trim_dubbing(state: State<'_, SharedState>, id: String) -> Result<u64, String> {
        trim_dubbing_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn run_dubbing(
        state: State<'_, SharedState>,
        id: String,
        write: bool,
        on_progress: Channel<DubbingProgress>,
    ) -> Result<Option<Dubbing>, String> {
        run_dubbing_core(state.inner().clone(), id, write, move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub async fn read_dubbing_ahead(state: State<'_, SharedState>, id: String, on_progress: Channel<ReadAhead>) -> Result<bool, String> {
        read_dubbing_ahead_core(state.inner().clone(), id, move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub async fn export_dubbing(
        app: AppHandle,
        state: State<'_, SharedState>,
        id: String,
        adds: Adds,
        burn_subtitles: bool,
        on_progress: Channel<DubbingProgress>,
    ) -> Result<Option<Dubbing>, String> {
        let shared = state.inner().clone();
        let chosen = {
            let shared = shared.clone();
            let id = id.clone();
            blocking(move || {
                let project = Project::open(&shared.library.projects, &id)?;
                project.check_approved()?;
                let video = shared.studio.probe(&project.video)?;
                let earlier = suggested_place(&project, &video, adds);
                let extension = video.container.extension();
                let mut dialog = app.dialog().file().add_filter("Video", &[extension]);
                if let Some(window) = app.get_webview_window("main") {
                    dialog = dialog.set_parent(&window);
                }
                if let (Some(folder), Some(name)) = (earlier.parent(), earlier.file_name()) {
                    let there = folder.ancestors().find(|folder| folder.is_dir()).unwrap_or(folder);
                    dialog = dialog.set_directory(there).set_file_name(name.to_string_lossy());
                }
                let Some(chosen) = dialog.blocking_save_file() else { return Ok(None) };
                chosen.into_path().map(Some).map_err(|e| format!("Đường dẫn không hợp lệ: {e}"))
            })
            .await?
        };
        let Some(chosen) = chosen else { return Ok(None) };
        export_dubbing_core(shared, id, adds, burn_subtitles, Some(chosen), move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub async fn remake_dubbing(
        state: State<'_, SharedState>,
        id: String,
        replace: bool,
        on_progress: Channel<DubbingProgress>,
    ) -> Result<Option<Dubbing>, String> {
        remake_dubbing_core(state.inner().clone(), id, replace, move |p| {
            let _ = on_progress.send(p);
        })
        .await
    }

    #[tauri::command]
    pub async fn draw_subtitle_sample(
        state: State<'_, SharedState>,
        video: PathBuf,
        look: Look,
        seconds: f64,
        text: String,
    ) -> Result<PathBuf, String> {
        draw_subtitle_sample_core(state.inner().clone(), video, look, seconds, text).await
    }

    #[tauri::command]
    pub async fn subtitles_beside(video: PathBuf, language: Language, vietnamese: bool) -> Result<Option<PathBuf>, String> {
        subtitles_beside_core(video, language, vietnamese).await
    }

    #[tauri::command]
    pub async fn subtitles_are_vietnamese(path: PathBuf) -> Result<bool, String> {
        subtitles_are_vietnamese_core(path).await
    }

    #[tauri::command]
    pub fn cancel_dubbing(state: State<SharedState>) {
        cancel_dubbing_core(&state);
    }

    #[tauri::command]
    pub async fn preview_dubbing_line(state: State<'_, SharedState>, text: String, voice: String) -> Result<Clip, String> {
        preview_dubbing_line_core(state.inner().clone(), text, voice).await
    }

    #[tauri::command]
    pub async fn show_dubbed_video(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        show_dubbed_video_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn play_dubbed_video(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        play_dubbed_video_core(state.inner().clone(), id).await
    }
}

#[cfg(feature = "desktop")]
pub use desktop::*;
