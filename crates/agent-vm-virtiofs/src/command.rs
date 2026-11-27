use std::{
    os::{fd::AsRawFd as _, unix::net::UnixListener},
    process::Stdio,
};

use command_fds::CommandFdExt as _;
use tokio::process::Command;

use crate::Config;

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

#[cfg(test)]
mod tests {
    use std::os::{fd::AsRawFd as _, unix::net::UnixListener};

    use super::command;
    use crate::Config;

    #[test]
    fn builds_command() {
        for (readonly, extra) in [(false, None), (true, Some("--readonly"))] {
            let dir = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(dir.path().join("socket")).unwrap();
            let fd = format!("--fd={}", listener.as_raw_fd());
            let config = Config {
                readonly,
                shared_dir: "/s".into(),
            };
            let command = command(&config, listener);
            assert!(command.get_kill_on_drop());
            let command = command.as_std();
            assert_eq!(command.get_program(), "virtiofsd");
            let expected: Vec<_> = ["--shared-dir", "/s", &fd]
                .into_iter()
                .chain(extra)
                .collect();
            assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
        }
    }
}
