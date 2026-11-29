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
            listener,
            readonly,
            shared_dir: "/s".into(),
        };
        let command = command(config);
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
