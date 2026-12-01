use std::os::unix::net::UnixListener;

use crate::{args::Args, share::Share};

#[cfg(test)]
mod tests;

/// Builds the virtiofsd config for `share`, served on `listener`.
pub fn virtiofsd(share: &Share, listener: UnixListener) -> sandbox_virtiofs::Config {
    sandbox_virtiofs::Config {
        listener,
        readonly: share.readonly,
        shared_dir: share.path.clone(),
    }
}

/// Builds the microVM config with `networks`, and `shares` in place of the shares in `args`.
pub fn vmm(
    args: Args,
    networks: Vec<sandbox_vmm::Network>,
    shares: Vec<sandbox_vmm::Share>,
) -> sandbox_vmm::Config {
    sandbox_vmm::Config {
        cpus: args.cpus,
        disks: args.disks,
        initrd: args.initrd,
        kernel: args.kernel,
        kernel_args: args.kernel_args,
        memory_mib: args.memory_mib,
        networks,
        qemu: args.qemu,
        shares,
    }
}
