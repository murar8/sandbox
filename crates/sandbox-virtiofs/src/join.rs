use std::{io, panic};

use tokio::task::JoinHandle;

/// Awaits `task`, resuming its panic if it panicked.
pub async fn join(task: JoinHandle<()>) -> io::Result<()> {
    task.await.or_else(|e| match e.try_into_panic() {
        Ok(payload) => panic::resume_unwind(payload),
        Err(e) => Err(e.into()),
    })
}

#[cfg(test)]
mod tests {
    use std::future;

    use super::join;

    #[tokio::test]
    async fn joins_finished() {
        join(tokio::spawn(async {})).await.unwrap();
    }

    #[tokio::test]
    #[should_panic(expected = "forwarder")]
    async fn resumes_panic() {
        let task = tokio::spawn(async { panic!("forwarder") });
        join(task).await.unwrap();
    }

    #[tokio::test]
    async fn fails_on_cancel() {
        let task = tokio::spawn(future::pending());
        task.abort();
        let error = join(task).await.unwrap_err();
        assert_eq!(error.to_string(), "task was cancelled");
    }
}
