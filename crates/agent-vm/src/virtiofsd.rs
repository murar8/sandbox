use std::{io, process::ExitStatus};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("virtiofsd of share `{tag}` failed: {status}")]
    Failed { tag: String, status: ExitStatus },
    #[error("failed to wait for virtiofsd of share `{tag}`")]
    Wait { tag: String, source: io::Error },
}

/// Checks the result of waiting for virtiofsd. A clean exit is not an error, as virtiofsd may
/// observe the guest shutdown before the instance is reaped.
pub fn check(tag: String, result: io::Result<ExitStatus>) -> Result<(), Error> {
    match result {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::Failed { tag, status }),
        Err(source) => Err(Error::Wait { tag, source }),
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error as _, io, os::unix::process::ExitStatusExt as _, process::ExitStatus};

    use super::check;

    #[test]
    fn accepts_success() {
        check("t".into(), Ok(ExitStatus::from_raw(0))).unwrap();
    }

    #[test]
    fn rejects_failure() {
        let err = check("t".into(), Ok(ExitStatus::from_raw(1 << 8))).unwrap_err();
        assert_eq!(
            err.to_string(),
            "virtiofsd of share `t` failed: exit status: 1"
        );
    }

    #[test]
    fn rejects_wait_error() {
        let err = check("t".into(), Err(io::Error::other("e"))).unwrap_err();
        assert_eq!(err.to_string(), "failed to wait for virtiofsd of share `t`");
        assert_eq!(err.source().unwrap().to_string(), "e");
    }
}
