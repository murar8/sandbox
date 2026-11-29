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

/// A virtiofsd launcher.
pub trait Virtiofs {
    type Daemon: Daemon;

    /// Spawns a daemon serving `config`, consuming its listener.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon fails to start.
    fn spawn(&self, config: Config) -> io::Result<Self::Daemon>;
}

/// A running virtiofsd daemon.
pub trait Daemon {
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

    fn spawn(&self, config: Config) -> io::Result<VirtiofsdDaemon> {
        let mut child = command::command(config).spawn()?;
        let stderr = child.stderr.take().expect("stderr is piped");
        Ok(VirtiofsdDaemon {
            child,
            forwarder: tokio::spawn(forward::forward(stderr).in_current_span()),
        })
    }
}

/// A virtiofsd process, forwarding its stderr to tracing within the current span. Killed on drop.
#[derive(Debug)]
pub struct VirtiofsdDaemon {
    child: Child,
    forwarder: JoinHandle<()>,
}

impl Daemon for VirtiofsdDaemon {
    /// Also waits for the logs to be forwarded.
    async fn wait(mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        join::join(self.forwarder).await?;
        Ok(status)
    }
}
