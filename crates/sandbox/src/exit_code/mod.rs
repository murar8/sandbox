use std::{
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
};

#[cfg(test)]
mod tests;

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
