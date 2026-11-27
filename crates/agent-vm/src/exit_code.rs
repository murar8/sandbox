use std::{
    num::TryFromIntError,
    os::unix::process::ExitStatusExt as _,
    process::{ExitCode, ExitStatus},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("process has no exit code or signal")]
    Missing,
    #[error("exit code out of range")]
    OutOfRange(#[from] TryFromIntError),
}

/// Maps a status to a shell exit code, using `128 + signal` for signal terminations.
pub fn from_status(status: ExitStatus) -> Result<ExitCode, Error> {
    let code = status
        .code()
        .or_else(|| status.signal().map(|s| s.wrapping_add(128)))
        .ok_or(Error::Missing)?;
    Ok(u8::try_from(code)?.into())
}
