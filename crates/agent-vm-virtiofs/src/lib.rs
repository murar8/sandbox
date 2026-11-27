#![warn(unnameable_types)]

mod command;
mod forward;
mod join;

use std::{io, os::unix::net::UnixListener, path::PathBuf, process::ExitStatus};

use tempfile::TempDir;
use tokio::{process::Child, task::JoinHandle};
use tracing::Instrument as _;

/// File name of the vhost-user socket inside the private directory.
const SOCKET: &str = "socket";

#[derive(Debug)]
pub struct Config {
    pub readonly: bool,
    pub shared_dir: PathBuf,
}

#[derive(Debug)]
pub struct Virtiofsd {
    child: Child,
    dir: TempDir,
    forwarder: JoinHandle<()>,
}

impl Virtiofsd {
    /// Path of the vhost-user socket.
    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.dir.path().join(SOCKET)
    }

    /// Spawns virtiofsd serving vhost-user on a socket in a private temporary directory, forwarding
    /// its stderr to tracing within the current span.
    ///
    /// # Errors
    ///
    /// Returns an error if the socket cannot be created or virtiofsd fails to start.
    #[expect(clippy::missing_panics_doc, reason = "stderr is piped")]
    pub fn spawn(config: &Config) -> io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let listener = UnixListener::bind(dir.path().join(SOCKET))?;
        let mut child = command::command(config, listener).spawn()?;
        let stderr = child.stderr.take().expect("stderr is piped");
        Ok(Self {
            child,
            dir,
            forwarder: tokio::spawn(forward::forward(stderr).in_current_span()),
        })
    }

    /// Waits for virtiofsd to exit and its logs to be forwarded.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the virtiofsd process or the log forwarder fails.
    pub async fn wait(mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        join::join(self.forwarder).await?;
        Ok(status)
    }
}
