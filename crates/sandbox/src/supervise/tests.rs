use std::{
    assert_matches,
    collections::HashMap,
    future, io,
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
    time::Duration,
};

use tokio::{task, time};

use super::supervise;
use crate::Error;

use Outcome::{Exit, Hang, WaitFails};

enum Outcome {
    /// Exits with a raw wait status.
    Exit(i32),
    Hang,
    WaitFails,
}

/// Awaits `future`, failing instead of hanging on the paused clock.
async fn completes<F>(future: F) -> F::Output
where
    F: Future,
{
    time::timeout(Duration::from_secs(1), future)
        .await
        .expect("supervision should finish")
}

/// Behaves as `outcome`, after yielding once if `yields`. Shared by instances and daemons so that
/// coverage, reported for the best covered instantiation of [`supervise`], sees a single one.
async fn process(yields: bool, outcome: Outcome) -> io::Result<ExitStatus> {
    if yields {
        task::yield_now().await;
    }
    match outcome {
        Exit(raw) => Ok(ExitStatus::from_raw(raw)),
        Hang => future::pending().await,
        WaitFails => Err(io::Error::other("wait")),
    }
}

/// Behaves as `outcome`, with any exit status as a clean exit.
async fn runner(outcome: Outcome) -> io::Result<()> {
    process(false, outcome).await.map(drop)
}

#[tokio::test(start_paused = true)]
async fn returns_instance_code_after_clean_daemon_exit() {
    let daemons = HashMap::from([(String::from("a"), process(false, Exit(0)))]);
    let supervision = supervise(process(true, Exit(3 << 8)), runner(Hang), daemons);
    let code = completes(supervision).await;
    assert_eq!(code.unwrap(), ExitCode::from(3));
}

#[tokio::test(start_paused = true)]
async fn fails_on_instance_wait() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let supervision = supervise(process(false, WaitFails), runner(Hang), daemons);
    let err = completes(supervision).await.unwrap_err();
    assert_matches!(err, Error::WaitInstance(e) if e.to_string() == "wait");
}

#[tokio::test(start_paused = true)]
async fn fails_on_no_exit_code() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let supervision = supervise(process(false, Exit(0x137f)), runner(Hang), daemons);
    let err = completes(supervision).await.unwrap_err();
    let message =
        "instance has no exit code or signal: stopped (not terminated) by signal: 19 (SIGSTOP)";
    assert_eq!(err.to_string(), message);
    assert_matches!(err, Error::NoExitCode(status) if status.into_raw() == 0x137f);
}

#[tokio::test(start_paused = true)]
async fn fails_on_daemon_failure() {
    let daemons = HashMap::from([(String::from("a"), process(false, Exit(1 << 8)))]);
    let supervision = supervise(process(false, Hang), runner(Hang), daemons);
    let err = completes(supervision).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "virtiofsd of share `a` failed: exit status: 1"
    );
    assert_matches!(
        err,
        Error::VirtiofsdFailed { tag, status } if tag == "a" && status.into_raw() == 1 << 8
    );
}

#[tokio::test(start_paused = true)]
async fn fails_on_daemon_failure_after_clean_exit() {
    let daemons = HashMap::from([
        (String::from("a"), process(false, Exit(0))),
        (String::from("b"), process(true, Exit(1 << 8))),
    ]);
    let supervision = supervise(process(false, Hang), runner(Hang), daemons);
    let err = completes(supervision).await.unwrap_err();
    assert_matches!(err, Error::VirtiofsdFailed { tag, .. } if tag == "b");
}

#[tokio::test(start_paused = true)]
async fn fails_on_daemon_wait() {
    let daemons = HashMap::from([(String::from("a"), process(false, WaitFails))]);
    let supervision = supervise(process(false, Hang), runner(Hang), daemons);
    let err = completes(supervision).await.unwrap_err();
    assert_eq!(err.to_string(), "failed to wait for virtiofsd of share `a`");
    assert_matches!(
        err,
        Error::WaitVirtiofsd { tag, source } if tag == "a" && source.to_string() == "wait"
    );
}

#[tokio::test(start_paused = true)]
async fn returns_instance_code_after_clean_runner_exit() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let supervision = supervise(process(true, Exit(3 << 8)), runner(Exit(0)), daemons);
    let code = completes(supervision).await;
    assert_eq!(code.unwrap(), ExitCode::from(3));
}

#[tokio::test(start_paused = true)]
async fn fails_on_runner_failure() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let supervision = supervise(process(false, Hang), runner(WaitFails), daemons);
    let err = completes(supervision).await.unwrap_err();
    assert_eq!(err.to_string(), "network stack failed");
    assert_matches!(err, Error::RunnerFailed(e) if e.to_string() == "wait");
}
