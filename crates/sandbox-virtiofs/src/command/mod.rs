use std::{
    os::{fd::AsRawFd as _, unix::net::UnixListener},
    process::Stdio,
};

use command_fds::CommandFdExt as _;
use tokio::process::Command;

use crate::Config;

#[cfg(test)]
mod tests;

/// Builds the virtiofsd command serving vhost-user on `listener`.
pub fn command(config: &Config, listener: UnixListener) -> Command {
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
    command
}
