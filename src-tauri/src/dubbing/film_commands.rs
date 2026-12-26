//! Commands for films with several episodes. New episodes come in through `add_to_dubbing_queue`.

use super::{
    commands::{shown, Dubbing},
    edit::Settings,
    exports::{to_recycle_bin, Deleted},
    film::{delete_film, episodes, move_film, rename_film, set_episode, ungroup},
    queue_commands::{leave_queue, Sharing},
    queue_worker::tell,
};
use crate::{
    app_state::SharedState,
    commands::{blocking, explore},
    saved::films::Film,
};
use std::path::PathBuf;

pub async fn list_films_core(state: SharedState) -> Result<Vec<Film>, String> {
    blocking(move || state.store.films()).await
}

pub async fn rename_dubbing_film_core(state: SharedState, id: String, name: String) -> Result<Film, String> {
    blocking(move || {
        let film = rename_film(&state.store, &state.library, &id, &name)?;
        tell(&state);
        Ok(film)
    })
    .await
}

pub async fn change_film_folder_core(state: SharedState, id: String, folder: PathBuf) -> Result<Film, String> {
    blocking(move || move_film(&state.store, &state.library, &id, folder)).await
}

pub async fn change_film_settings_core(state: SharedState, id: String, settings: Settings) -> Result<(), String> {
    blocking(move || state.store.set_film_settings(&id, &settings)).await
}

fn with_film_names<T>(state: &SharedState, id: &str, act: impl FnOnce(Sharing) -> T) -> Result<T, String> {
    let film = state.store.film(id)?;
    let settings = film.settings.ok_or("Không đọc được tùy chọn của phim này. Hãy chọn lại rồi lưu.")?;
    Ok(act(Sharing { film: Some(id), language: film.language, names: &settings.names, notes: &settings.notes }))
}

pub async fn count_without_film_names_core(state: SharedState, id: String) -> Result<usize, String> {
    blocking(move || with_film_names(&state, &id, |sharing| sharing.count(&state))).await
}

pub async fn share_film_names_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || with_film_names(&state, &id, |sharing| sharing.give(&state))).await
}

pub async fn set_dubbing_episode_core(state: SharedState, id: String, episode: String) -> Result<Dubbing, String> {
    blocking(move || {
        let project = set_episode(&state.library, &id, episode.parse()?)?;
        tell(&state);
        Ok(shown(&state, project))
    })
    .await
}

pub async fn ungroup_film_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || {
        let done = ungroup(&state.store, &state.library, &id);
        tell(&state);
        done
    })
    .await
}

pub async fn delete_dubbing_film_core(state: SharedState, id: String, with_videos: bool) -> Result<Deleted, String> {
    blocking(move || {
        let mut result = Deleted { deleted: false, trashed: Vec::new(), kept: Vec::new() };
        let delete = |episode: &str| {
            let is_gone = if with_videos {
                let mut one = state.library.delete_with_videos(episode, to_recycle_bin)?;
                result.trashed.append(&mut one.trashed);
                result.kept.append(&mut one.kept);
                one.deleted
            } else {
                state.library.delete(episode).map(|()| true)?
            };
            if is_gone {
                let _ = leave_queue(&state, episode);
            }
            Ok(is_gone)
        };
        let all = delete_film(&state.store, &state.library, &id, delete)?;
        result.deleted = all;
        Ok(result)
    })
    .await
}

pub async fn show_film_folder_core(state: SharedState, id: String) -> Result<(), String> {
    blocking(move || {
        let film = state.store.film(&id)?;
        let last = episodes(&state.library, &id).into_iter().find_map(|episode| super::remake::last_video(&episode).map(ToOwned::to_owned));
        match last {
            _ if film.folder.is_dir() => explore(&film.folder, ""),
            Some(video) => explore(&video, "/select,"),
            None => Err("Phim này chưa có video nào được ghi ra.".into()),
        }
    })
    .await
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use tauri::State;

    #[tauri::command]
    pub async fn list_films(state: State<'_, SharedState>) -> Result<Vec<Film>, String> {
        list_films_core(state.inner().clone()).await
    }

    #[tauri::command]
    pub async fn rename_dubbing_film(state: State<'_, SharedState>, id: String, name: String) -> Result<Film, String> {
        rename_dubbing_film_core(state.inner().clone(), id, name).await
    }

    #[tauri::command]
    pub async fn change_film_folder(state: State<'_, SharedState>, id: String, folder: PathBuf) -> Result<Film, String> {
        change_film_folder_core(state.inner().clone(), id, folder).await
    }

    #[tauri::command]
    pub async fn change_film_settings(state: State<'_, SharedState>, id: String, settings: Settings) -> Result<(), String> {
        change_film_settings_core(state.inner().clone(), id, settings).await
    }

    #[tauri::command]
    pub async fn count_without_film_names(state: State<'_, SharedState>, id: String) -> Result<usize, String> {
        count_without_film_names_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn share_film_names(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        share_film_names_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn set_dubbing_episode(state: State<'_, SharedState>, id: String, episode: String) -> Result<Dubbing, String> {
        set_dubbing_episode_core(state.inner().clone(), id, episode).await
    }

    #[tauri::command]
    pub async fn ungroup_film(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        ungroup_film_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn delete_dubbing_film(state: State<'_, SharedState>, id: String, with_videos: bool) -> Result<Deleted, String> {
        delete_dubbing_film_core(state.inner().clone(), id, with_videos).await
    }

    #[tauri::command]
    pub async fn show_film_folder(state: State<'_, SharedState>, id: String) -> Result<(), String> {
        show_film_folder_core(state.inner().clone(), id).await
    }
}

#[cfg(feature = "desktop")]
pub use desktop::*;
