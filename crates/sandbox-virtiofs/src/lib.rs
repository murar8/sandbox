#![warn(unnameable_types)]

mod command;
mod forward;
mod join;

use std::{io, os::unix::net::UnixListener, path::PathBuf, process::ExitStatus};

use tokio::{process::Child, task::JoinHandle};
use tracing::Instrument as _;

#[derive(Debug)]
pub struct Config {
    /// Listening socket to serve vhost-user on.
    pub listener: UnixListener,
    pub readonly: bool,
    pub shared_dir: PathBuf,
}

/// Spawns virtiofsd serving `config`, consuming its listener, and returns a future waiting for it
/// to exit and its logs to be forwarded. Dropping the future kills virtiofsd.
///
/// Forwards its stderr to tracing within the current span.
///
/// # Errors
///
/// Returns an error if virtiofsd fails to start, and the future if waiting on it fails.
#[expect(clippy::missing_panics_doc, reason = "stderr is always piped")]
pub fn spawn(config: Config) -> io::Result<impl Future<Output = io::Result<ExitStatus>> + Send> {
    let mut child = command::command(config).spawn()?;
    let stderr = child.stderr.take().expect("stderr is piped");
    let forwarder = tokio::spawn(forward::forward(stderr).in_current_span());
    Ok(wait(child, forwarder))
}

/// Waits for `child` to exit, then for `forwarder` to forward its logs.
async fn wait(mut child: Child, forwarder: JoinHandle<()>) -> io::Result<ExitStatus> {
    let status = child.wait().await?;
    join::join(forwarder).await?;
    Ok(status)
}
