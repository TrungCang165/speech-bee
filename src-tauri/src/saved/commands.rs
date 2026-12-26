//! Commands the UI can call.

use super::{
    name_sets::{NameSet, NameSetInput},
    readings::{ReadingDetails, ReadingList},
    settings::Settings,
    transcripts::{SavedTranscript, TranscriptList},
    words::WordList,
    Kind,
};
use crate::{app_state::SharedState, commands::blocking, pronunciation::WordInput};

pub async fn list_readings_core(state: SharedState, limit: u32) -> Result<ReadingList, String> {
    blocking(move || Ok(state.store.readings(limit))).await
}

pub async fn open_reading_core(state: SharedState, id: String) -> Result<ReadingDetails, String> {
    blocking(move || state.store.reading(&id)).await
}

pub async fn delete_readings_core(state: SharedState, ids: Vec<String>) -> Result<(), String> {
    blocking(move || state.store.mark_deleted(Kind::Reading, &ids)).await
}

pub async fn restore_readings_core(state: SharedState, ids: Vec<String>) -> Result<(), String> {
    blocking(move || state.store.restore(Kind::Reading, &ids)).await
}

pub async fn purge_readings_core(state: SharedState, ids: Vec<String>) -> Result<usize, String> {
    blocking(move || state.store.purge(Kind::Reading, &ids)).await
}

pub async fn list_transcripts_core(state: SharedState, limit: u32) -> Result<TranscriptList, String> {
    blocking(move || Ok(state.store.transcripts(limit))).await
}

pub async fn open_transcript_core(state: SharedState, id: String) -> Result<SavedTranscript, String> {
    blocking(move || state.store.transcript(&id)).await
}

pub async fn delete_transcripts_core(state: SharedState, ids: Vec<String>) -> Result<(), String> {
    blocking(move || state.store.mark_deleted(Kind::Transcript, &ids)).await
}

pub async fn restore_transcripts_core(state: SharedState, ids: Vec<String>) -> Result<(), String> {
    blocking(move || state.store.restore(Kind::Transcript, &ids)).await
}

pub async fn purge_transcripts_core(state: SharedState, ids: Vec<String>) -> Result<usize, String> {
    blocking(move || state.store.purge(Kind::Transcript, &ids)).await
}

pub async fn rename_reading_core(state: SharedState, id: String, name: String) -> Result<(), String> {
    blocking(move || state.store.rename(Kind::Reading, &id, &name)).await
}

pub async fn rename_transcript_core(state: SharedState, id: String, name: String) -> Result<(), String> {
    blocking(move || state.store.rename(Kind::Transcript, &id, &name)).await
}

pub async fn change_transcript_core(state: SharedState, id: String, index: usize, text: String) -> Result<(), String> {
    blocking(move || state.store.change_transcript(&id, index, &text)).await
}

pub async fn list_words_core(state: SharedState) -> Result<WordList, String> {
    blocking(move || Ok(state.store.word_list())).await
}

pub async fn save_word_core(state: SharedState, word: WordInput) -> Result<WordList, String> {
    blocking(move || {
        state.store.save_word(word)?;
        Ok(state.store.word_list())
    })
    .await
}

pub async fn delete_word_core(state: SharedState, id: String) -> Result<WordList, String> {
    blocking(move || {
        state.store.delete_word(&id)?;
        Ok(state.store.word_list())
    })
    .await
}

pub async fn list_name_sets_core(state: SharedState) -> Result<Vec<NameSet>, String> {
    blocking(move || state.store.name_sets()).await
}

pub async fn save_name_set_core(state: SharedState, set: NameSetInput) -> Result<Vec<NameSet>, String> {
    blocking(move || {
        state.store.save_name_set(set)?;
        state.store.name_sets()
    })
    .await
}

pub async fn delete_name_set_core(state: SharedState, id: String) -> Result<Vec<NameSet>, String> {
    blocking(move || {
        state.store.delete_name_set(&id)?;
        state.store.name_sets()
    })
    .await
}

pub async fn mark_voice_core(state: SharedState, id: String, favorite: Option<bool>, hidden: Option<bool>) -> Result<(), String> {
    blocking(move || state.store.mark_voice(&id, favorite, hidden)).await
}

pub async fn save_settings_core(state: SharedState, settings: Settings) -> Result<(), String> {
    blocking(move || state.store.save_settings(settings)).await
}

#[cfg(feature = "desktop")]
mod desktop {
    use super::*;
    use tauri::State;

    #[tauri::command]
    pub async fn list_readings(state: State<'_, SharedState>, limit: u32) -> Result<ReadingList, String> {
        list_readings_core(state.inner().clone(), limit).await
    }

    #[tauri::command]
    pub async fn open_reading(state: State<'_, SharedState>, id: String) -> Result<ReadingDetails, String> {
        open_reading_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn delete_readings(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
        delete_readings_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn restore_readings(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
        restore_readings_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn purge_readings(state: State<'_, SharedState>, ids: Vec<String>) -> Result<usize, String> {
        purge_readings_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn list_transcripts(state: State<'_, SharedState>, limit: u32) -> Result<TranscriptList, String> {
        list_transcripts_core(state.inner().clone(), limit).await
    }

    #[tauri::command]
    pub async fn open_transcript(state: State<'_, SharedState>, id: String) -> Result<SavedTranscript, String> {
        open_transcript_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn delete_transcripts(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
        delete_transcripts_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn restore_transcripts(state: State<'_, SharedState>, ids: Vec<String>) -> Result<(), String> {
        restore_transcripts_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn purge_transcripts(state: State<'_, SharedState>, ids: Vec<String>) -> Result<usize, String> {
        purge_transcripts_core(state.inner().clone(), ids).await
    }

    #[tauri::command]
    pub async fn rename_reading(state: State<'_, SharedState>, id: String, name: String) -> Result<(), String> {
        rename_reading_core(state.inner().clone(), id, name).await
    }

    #[tauri::command]
    pub async fn rename_transcript(state: State<'_, SharedState>, id: String, name: String) -> Result<(), String> {
        rename_transcript_core(state.inner().clone(), id, name).await
    }

    #[tauri::command]
    pub async fn change_transcript(state: State<'_, SharedState>, id: String, index: usize, text: String) -> Result<(), String> {
        change_transcript_core(state.inner().clone(), id, index, text).await
    }

    #[tauri::command]
    pub async fn list_words(state: State<'_, SharedState>) -> Result<WordList, String> {
        list_words_core(state.inner().clone()).await
    }

    #[tauri::command]
    pub async fn save_word(state: State<'_, SharedState>, word: WordInput) -> Result<WordList, String> {
        save_word_core(state.inner().clone(), word).await
    }

    #[tauri::command]
    pub async fn delete_word(state: State<'_, SharedState>, id: String) -> Result<WordList, String> {
        delete_word_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn list_name_sets(state: State<'_, SharedState>) -> Result<Vec<NameSet>, String> {
        list_name_sets_core(state.inner().clone()).await
    }

    #[tauri::command]
    pub async fn save_name_set(state: State<'_, SharedState>, set: NameSetInput) -> Result<Vec<NameSet>, String> {
        save_name_set_core(state.inner().clone(), set).await
    }

    #[tauri::command]
    pub async fn delete_name_set(state: State<'_, SharedState>, id: String) -> Result<Vec<NameSet>, String> {
        delete_name_set_core(state.inner().clone(), id).await
    }

    #[tauri::command]
    pub async fn mark_voice(state: State<'_, SharedState>, id: String, favorite: Option<bool>, hidden: Option<bool>) -> Result<(), String> {
        mark_voice_core(state.inner().clone(), id, favorite, hidden).await
    }

    #[tauri::command]
    pub async fn save_settings(state: State<'_, SharedState>, settings: Settings) -> Result<(), String> {
        save_settings_core(state.inner().clone(), settings).await
    }
}

#[cfg(feature = "desktop")]
pub use desktop::*;
