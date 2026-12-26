//! Shared async runtime helpers used by both the desktop app and the headless web server.

use std::{future::Future, sync::OnceLock};
use tokio::runtime::{Builder, Handle, Runtime};

static HANDLE: OnceLock<Handle> = OnceLock::new();
static FALLBACK: OnceLock<Runtime> = OnceLock::new();

/// Registers the active Tokio runtime handle at startup so background `std::thread`s
/// (such as the dubbing queue worker and `Studio`) can drive async futures via `block_on`.
pub fn set_handle(handle: Handle) {
    let _ = HANDLE.set(handle);
}

fn handle() -> Handle {
    if let Some(handle) = HANDLE.get() {
        return handle.clone();
    }
    if let Ok(current) = Handle::try_current() {
        return current;
    }
    FALLBACK
        .get_or_init(|| Builder::new_multi_thread().enable_all().build().expect("cannot start async runtime"))
        .handle()
        .clone()
}

/// Runs a future to completion from a synchronous or blocking thread.
pub fn block_on<F: Future>(future: F) -> F::Output {
    handle().block_on(future)
}

/// Runs a blocking closure on Tokio's blocking thread pool.
pub fn spawn_blocking<F, R>(work: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    handle().spawn_blocking(work)
}
