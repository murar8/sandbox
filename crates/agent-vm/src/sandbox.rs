use std::{collections::HashMap, io, process::ExitStatus};

use futures_util::{StreamExt as _, stream::FuturesUnordered};

use crate::{args::Args, share::Share};

#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    #[error("failed to spawn instance")]
    Instance(#[source] io::Error),
    #[error("failed to spawn virtiofsd for share `{tag}`")]
    Virtiofsd { tag: String, source: io::Error },
}

#[derive(Debug, thiserror::Error)]
pub enum WaitError {
    #[error("failed to wait for instance")]
    Instance(#[source] io::Error),
    #[error("failed to wait for virtiofsd of share `{tag}`")]
    Virtiofsd { tag: String, source: io::Error },
    #[error("virtiofsd of share `{tag}` failed: {status}")]
    VirtiofsdFailed { tag: String, status: ExitStatus },
}

pub struct Sandbox {
    instance: agent_vm_vmm::Instance,
    virtiofsds: HashMap<String, agent_vm_virtiofs::Virtiofsd>,
}

impl Sandbox {
    pub fn spawn(args: Args) -> Result<Self, SpawnError> {
        let mut vmm_shares = vec![];
        let mut virtiofsds = HashMap::new();
        for share in args.shares {
            let virtiofsd = spawn_virtiofsd(&share)?;
            vmm_shares.push(agent_vm_vmm::Share {
                socket: virtiofsd.socket(),
                tag: share.tag.clone(),
            });
            virtiofsds.insert(share.tag, virtiofsd);
        }
        let config = agent_vm_vmm::Config {
            cpus: args.cpus,
            initrd: args.initrd,
            kernel: args.kernel,
            kernel_args: args.kernel_args,
            memory_mib: args.memory_mib,
            qemu: args.qemu,
            shares: vmm_shares,
        };
        let instance = agent_vm_vmm::Instance::spawn(&config).map_err(SpawnError::Instance)?;
        Ok(Self {
            instance,
            virtiofsds,
        })
    }

    /// Waits for the guest, failing if a virtiofsd fails. A clean virtiofsd exit is not an error,
    /// as it may observe the guest shutdown before the instance is reaped. Remaining processes are
    /// killed on drop.
    pub async fn wait(mut self) -> Result<ExitStatus, WaitError> {
        let mut virtiofsds = self
            .virtiofsds
            .into_iter()
            .map(|(tag, virtiofsd)| wait_virtiofsd(tag, virtiofsd))
            .collect::<FuturesUnordered<_>>();
        loop {
            tokio::select! {
                status = self.instance.wait() => return status.map_err(WaitError::Instance),
                Some(result) = virtiofsds.next() => result?,
            }
        }
    }
}

/// Waits for virtiofsd, treating a clean exit as success.
async fn wait_virtiofsd(
    tag: String,
    virtiofsd: agent_vm_virtiofs::Virtiofsd,
) -> Result<(), WaitError> {
    match virtiofsd.wait().await {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(WaitError::VirtiofsdFailed { tag, status }),
        Err(source) => Err(WaitError::Virtiofsd { tag, source }),
    }
}

#[tracing::instrument(name = "virtiofsd", skip_all, fields(tag = share.tag))]
fn spawn_virtiofsd(share: &Share) -> Result<agent_vm_virtiofs::Virtiofsd, SpawnError> {
    agent_vm_virtiofs::Virtiofsd::spawn(&agent_vm_virtiofs::Config {
        readonly: share.readonly,
        shared_dir: share.path.clone(),
    })
    .map_err(|source| SpawnError::Virtiofsd {
        tag: share.tag.clone(),
        source,
    })
}
