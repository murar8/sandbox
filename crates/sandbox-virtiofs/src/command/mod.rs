use std::{os::fd::AsRawFd as _, process::Stdio};

use command_fds::CommandFdExt as _;
use tokio::process::Command;

use crate::Config;

#[cfg(test)]
mod tests;

/// Builds the virtiofsd command for `config`, which owns its listener until dropped.
pub fn command(config: Config) -> Command {
    let mut command = Command::new("virtiofsd");
    command
        .arg("--shared-dir")
        .arg(&config.shared_dir)
        .arg(format!("--fd={}", config.listener.as_raw_fd()))
        .preserved_fds(vec![config.listener.into()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if config.readonly {
        command.arg("--readonly");
    }
    command
}
