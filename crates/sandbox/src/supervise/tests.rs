use std::{
    assert_matches,
    collections::HashMap,
    future, io,
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
};

use tokio::task;

use super::supervise;
use crate::Error;

use Outcome::{Exit, Hang, WaitFails};

enum Outcome {
    /// Exits with a raw wait status.
    Exit(i32),
    Hang,
    WaitFails,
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
async fn netstack(outcome: Outcome) -> io::Result<()> {
    process(false, outcome).await.map(drop)
}

#[tokio::test]
async fn returns_instance_code_after_clean_daemon_exit() {
    let daemons = HashMap::from([(String::from("a"), process(false, Exit(0)))]);
    let code = supervise(process(true, Exit(3 << 8)), netstack(Hang), daemons).await;
    assert_eq!(code.unwrap(), ExitCode::from(3));
}

#[tokio::test]
async fn fails_on_instance_wait() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let err = supervise(process(false, WaitFails), netstack(Hang), daemons)
        .await
        .unwrap_err();
    assert_matches!(err, Error::WaitInstance(e) if e.to_string() == "wait");
}

#[tokio::test]
async fn fails_on_no_exit_code() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let err = supervise(process(false, Exit(0x137f)), netstack(Hang), daemons)
        .await
        .unwrap_err();
    let message =
        "instance has no exit code or signal: stopped (not terminated) by signal: 19 (SIGSTOP)";
    assert_eq!(err.to_string(), message);
    assert_matches!(err, Error::NoExitCode(status) if status.into_raw() == 0x137f);
}

#[tokio::test]
async fn fails_on_daemon_failure() {
    let daemons = HashMap::from([(String::from("a"), process(false, Exit(1 << 8)))]);
    let err = supervise(process(false, Hang), netstack(Hang), daemons)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "virtiofsd of share `a` failed: exit status: 1"
    );
    assert_matches!(
        err,
        Error::VirtiofsdFailed { tag, status } if tag == "a" && status.into_raw() == 1 << 8
    );
}

#[tokio::test]
async fn fails_on_daemon_failure_after_clean_exit() {
    let daemons = HashMap::from([
        (String::from("a"), process(false, Exit(0))),
        (String::from("b"), process(true, Exit(1 << 8))),
    ]);
    let err = supervise(process(false, Hang), netstack(Hang), daemons)
        .await
        .unwrap_err();
    assert_matches!(err, Error::VirtiofsdFailed { tag, .. } if tag == "b");
}

#[tokio::test]
async fn fails_on_daemon_wait() {
    let daemons = HashMap::from([(String::from("a"), process(false, WaitFails))]);
    let err = supervise(process(false, Hang), netstack(Hang), daemons)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "failed to wait for virtiofsd of share `a`");
    assert_matches!(
        err,
        Error::WaitVirtiofsd { tag, source } if tag == "a" && source.to_string() == "wait"
    );
}

#[tokio::test]
async fn returns_instance_code_after_clean_netstack_exit() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let code = supervise(process(true, Exit(3 << 8)), netstack(Exit(0)), daemons).await;
    assert_eq!(code.unwrap(), ExitCode::from(3));
}

#[tokio::test]
async fn fails_on_netstack_failure() {
    let daemons = HashMap::from([(String::from("a"), process(false, Hang))]);
    let err = supervise(process(false, Hang), netstack(WaitFails), daemons)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "network stack failed");
    assert_matches!(err, Error::NetstackFailed(e) if e.to_string() == "wait");
}
