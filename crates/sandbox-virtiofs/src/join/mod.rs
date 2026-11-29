use std::{io, panic};

use tokio::task::JoinHandle;

#[cfg(test)]
mod tests;

/// Awaits `task`, resuming its panic if it panicked.
pub async fn join(task: JoinHandle<()>) -> io::Result<()> {
    task.await.or_else(|e| match e.try_into_panic() {
        Ok(payload) => panic::resume_unwind(payload),
        Err(e) => Err(e.into()),
    })
}
