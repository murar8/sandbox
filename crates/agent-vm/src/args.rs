use std::{num::NonZeroUsize, path::PathBuf, thread};

use clap::Parser;

#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Args {
    /// Number of vCPUs.
    #[arg(long, default_value_t = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))]
    cpus: NonZeroUsize,
    /// Initrd image.
    #[arg(long)]
    initrd: PathBuf,
    /// Kernel image.
    #[arg(long)]
    kernel: PathBuf,
    /// Extra kernel command-line parameter (repeatable).
    #[arg(long)]
    kernel_arg: Vec<String>,
    /// Guest memory in MiB.
    #[arg(long, default_value_t = 512)]
    memory_mib: u32,
    /// QEMU binary.
    #[arg(long, default_value = "qemu-system-x86_64")]
    qemu: PathBuf,
}

impl From<Args> for agent_vm_vmm::Config {
    fn from(args: Args) -> Self {
        Self {
            cpus: args.cpus,
            initrd: args.initrd,
            kernel: args.kernel,
            kernel_args: args.kernel_arg,
            memory_mib: args.memory_mib,
            qemu: args.qemu,
        }
    }
}
