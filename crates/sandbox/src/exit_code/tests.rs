use std::{
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
};

use super::from_status;

#[test]
fn maps_code() {
    assert_eq!(
        from_status(ExitStatus::from_raw(3 << 8)),
        Some(ExitCode::from(3))
    );
}

#[test]
fn maps_signal() {
    assert_eq!(
        from_status(ExitStatus::from_raw(9)),
        Some(ExitCode::from(137))
    );
}

#[test]
fn maps_stopped_to_none() {
    assert_eq!(from_status(ExitStatus::from_raw(0x137f)), None);
}
