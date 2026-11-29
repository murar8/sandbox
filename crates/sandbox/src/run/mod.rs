use std::{
    collections::HashMap,
    io,
    os::unix::net::{UnixListener, UnixStream},
    process::{ExitCode, ExitStatus},
};

use futures_util::{TryStreamExt as _, stream::FuturesUnordered};
use sandbox_sockets::Sockets;
use sandbox_virtiofs::{Daemon, Virtiofs};
use sandbox_vmm::{Instance as _, Vmm};

use crate::{args::Args, exit_code, share};

#[cfg(test)]
mod tests;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to create sockets for share `{tag}`")]
    CreateSockets { tag: String, source: io::Error },
    #[error("instance has no exit code or signal: {0}")]
    NoExitCode(ExitStatus),
    #[error("failed to spawn instance")]
    SpawnInstance(#[source] io::Error),
    #[error("failed to spawn virtiofsd for share `{tag}`")]
    SpawnVirtiofsd { tag: String, source: io::Error },
    #[error("virtiofsd of share `{tag}` failed: {status}")]
    VirtiofsdFailed { tag: String, status: ExitStatus },
    #[error("failed to wait for instance")]
    WaitInstance(#[source] io::Error),
    #[error("failed to wait for virtiofsd of share `{tag}`")]
    WaitVirtiofsd { tag: String, source: io::Error },
}

pub async fn run<V, F, S>(args: Args, vmm: &V, virtiofs: &F, sockets: &S) -> Result<ExitCode, Error>
where
    V: Vmm,
    F: Virtiofs,
    S: Sockets,
{
    let mut vmm_shares = vec![];
    let mut daemons = HashMap::new();
    for share in args.shares {
        let (listener, stream) = create_sockets(sockets, &share)?;
        let daemon = spawn_virtiofsd(virtiofs, &share, listener)?;
        let tag = share.tag.clone();
        let fd = stream.into();
        vmm_shares.push(sandbox_vmm::Share { fd, tag });
        daemons.insert(share.tag, daemon);
    }
    let config = sandbox_vmm::Config {
        cpus: args.cpus,
        disks: args.disks,
        initrd: args.initrd,
        kernel: args.kernel,
        kernel_args: args.kernel_args,
        memory_mib: args.memory_mib,
        networks: vec![],
        qemu: args.qemu,
        shares: vmm_shares,
    };
    let instance = vmm.spawn(config).map_err(Error::SpawnInstance)?;
    // Remaining processes are killed on drop.
    let daemons = daemons
        .into_iter()
        .map(|(tag, daemon)| wait_virtiofsd(tag, daemon))
        .collect::<FuturesUnordered<_>>();
    tokio::select! {
        Err(err) = daemons.try_collect::<()>() => Err(err),
        status = instance.wait() => {
            let status = status.map_err(Error::WaitInstance)?;
            exit_code::from_status(status).ok_or(Error::NoExitCode(status))
        }
    }
}

fn create_sockets<S>(sockets: &S, share: &share::Share) -> Result<(UnixListener, UnixStream), Error>
where
    S: Sockets,
{
    sockets
        .listener_pair()
        .map_err(|source| Error::CreateSockets {
            tag: share.tag.clone(),
            source,
        })
}

#[tracing::instrument(name = "virtiofsd", skip_all, fields(tag = %share.tag))]
fn spawn_virtiofsd<F>(
    virtiofs: &F,
    share: &share::Share,
    listener: UnixListener,
) -> Result<F::Daemon, Error>
where
    F: Virtiofs,
{
    virtiofs
        .spawn(sandbox_virtiofs::Config {
            listener,
            readonly: share.readonly,
            shared_dir: share.path.clone(),
        })
        .map_err(|source| Error::SpawnVirtiofsd {
            tag: share.tag.clone(),
            source,
        })
}

/// Waits for virtiofsd. A clean exit is not an error, as virtiofsd may observe the guest shutdown
/// before the instance is reaped.
async fn wait_virtiofsd<D>(tag: String, daemon: D) -> Result<(), Error>
where
    D: Daemon,
{
    match daemon.wait().await {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::VirtiofsdFailed { tag, status }),
        Err(source) => Err(Error::WaitVirtiofsd { tag, source }),
    }
}
