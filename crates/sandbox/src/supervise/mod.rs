use std::{
    collections::HashMap,
    io,
    process::{ExitCode, ExitStatus},
};

use futures_util::{TryStreamExt as _, stream::FuturesUnordered};

use crate::{Error, exit_code};

#[cfg(test)]
mod tests;

/// Waits for `instance`, returning its exit code, or for `netstack` or the first of `daemons`, by
/// tag, to fail. A clean network stack exit is not an error, as the network stack stops once the
/// guest's NIC is closed, possibly before the instance is reaped.
pub async fn supervise<I, N, D>(
    instance: I,
    netstack: N,
    daemons: HashMap<String, D>,
) -> Result<ExitCode, Error>
where
    I: Future<Output = io::Result<ExitStatus>>,
    N: Future<Output = io::Result<()>>,
    D: Future<Output = io::Result<ExitStatus>>,
{
    // Remaining processes are killed on drop.
    let daemons = daemons
        .into_iter()
        .map(|(tag, daemon)| wait_virtiofsd(tag, daemon))
        .collect::<FuturesUnordered<_>>();
    tokio::select! {
        Err(err) = daemons.try_collect::<()>() => Err(err),
        Err(source) = netstack => Err(Error::NetstackFailed(source)),
        status = instance => {
            let status = status.map_err(Error::WaitInstance)?;
            exit_code::from_status(status).ok_or(Error::NoExitCode(status))
        }
    }
}

/// Waits for virtiofsd. A clean exit is not an error, as virtiofsd may observe the guest shutdown
/// before the instance is reaped.
async fn wait_virtiofsd<D>(tag: String, daemon: D) -> Result<(), Error>
where
    D: Future<Output = io::Result<ExitStatus>>,
{
    match daemon.await {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::VirtiofsdFailed { tag, status }),
        Err(source) => Err(Error::WaitVirtiofsd { tag, source }),
    }
}
