#![warn(unnameable_types)]

use std::{
    io,
    os::{fd::AsRawFd as _, unix::net::UnixListener},
    panic,
    path::PathBuf,
    process::{ExitStatus, Stdio},
};

use command_fds::CommandFdExt as _;
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    process::{Child, ChildStderr, Command},
    task::JoinHandle,
};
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
        let mut command = Command::new("virtiofsd");
        command
            .arg("--shared-dir")
            .arg(&config.shared_dir)
            .arg(format!("--fd={}", listener.as_raw_fd()))
            .preserved_fds(vec![listener.into()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if config.readonly {
            command.arg("--readonly");
        }
        let mut child = command.spawn()?;
        let stderr = child.stderr.take().expect("stderr is piped");
        Ok(Self {
            child,
            dir,
            forwarder: tokio::spawn(forward(stderr).in_current_span()),
        })
    }

    /// Waits for virtiofsd to exit and its logs to be forwarded.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the virtiofsd process or the log forwarder fails.
    pub async fn wait(mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        match self.forwarder.await {
            Ok(()) => Ok(status),
            Err(e) => match e.try_into_panic() {
                Ok(payload) => panic::resume_unwind(payload),
                Err(e) => Err(e.into()),
            },
        }
    }
}

/// Forwards virtiofsd stderr lines (`[<ts> <LEVEL> <target>] <message>`) to tracing.
async fn forward(stderr: ChildStderr) {
    let mut stderr = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match stderr.read_until(b'\n', &mut buf).await {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to read stderr");
                return;
            }
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end();
        let (level, message) = line
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .and_then(|(header, message)| Some((header.split_whitespace().nth(1)?, message)))
            .unwrap_or(("INFO", line));
        match level {
            "ERROR" => tracing::error!("{message}"),
            "WARN" => tracing::warn!("{message}"),
            "DEBUG" => tracing::debug!("{message}"),
            "TRACE" => tracing::trace!("{message}"),
            _ => tracing::info!("{message}"),
        }
    }
}
