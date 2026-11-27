use std::{
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
};

/// Maps a status to a shell exit code, using `128 + signal` for signal terminations, or `None` if
/// the status has neither or it does not fit in `u8`.
#[must_use]
pub fn from_status(status: ExitStatus) -> Option<ExitCode> {
    status
        .code()
        .or_else(|| status.signal().map(|s| s.wrapping_add(128)))
        .and_then(|code| u8::try_from(code).ok())
        .map(ExitCode::from)
}

#[cfg(test)]
mod tests {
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
}
