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

/// A virtiofsd launcher.
pub trait Virtiofs {
    type Daemon: Daemon;

    /// Spawns a daemon serving `config`.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon fails to start.
    fn spawn(&self, config: &Config) -> io::Result<Self::Daemon>;
}

/// A running virtiofsd daemon.
pub trait Daemon {
    /// Path of the vhost-user socket.
    fn socket(&self) -> PathBuf;

    /// Waits for the daemon to exit.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the daemon fails.
    fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send;
}

/// Launches virtiofsd processes.
#[derive(Debug)]
pub struct Virtiofsd;

impl Virtiofs for Virtiofsd {
    type Daemon = VirtiofsdDaemon;

    fn spawn(&self, config: &Config) -> io::Result<VirtiofsdDaemon> {
        let dir = tempfile::tempdir()?;
        let listener = UnixListener::bind(dir.path().join(SOCKET))?;
        let mut child = command::command(config, listener).spawn()?;
        let stderr = child.stderr.take().expect("stderr is piped");
        Ok(VirtiofsdDaemon {
            child,
            dir,
            forwarder: tokio::spawn(forward::forward(stderr).in_current_span()),
        })
    }
}

/// A virtiofsd process serving vhost-user on a socket in a private temporary directory, forwarding
/// its stderr to tracing within the current span. Killed on drop.
#[derive(Debug)]
pub struct VirtiofsdDaemon {
    child: Child,
    dir: TempDir,
    forwarder: JoinHandle<()>,
}

impl Daemon for VirtiofsdDaemon {
    fn socket(&self) -> PathBuf {
        self.dir.path().join(SOCKET)
    }

    /// Also waits for the logs to be forwarded.
    async fn wait(mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        join::join(self.forwarder).await?;
        Ok(status)
    }
}
