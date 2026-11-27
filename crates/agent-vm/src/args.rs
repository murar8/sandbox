use std::{collections::HashSet, num::NonZeroUsize, path::PathBuf, thread};

use clap::{CommandFactory as _, Parser, error::ErrorKind};

use crate::share::Share;

#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Args {
    /// Number of vCPUs.
    #[arg(long, default_value_t = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))]
    pub cpus: NonZeroUsize,
    /// Initrd image.
    #[arg(long)]
    pub initrd: PathBuf,
    /// Kernel image.
    #[arg(long)]
    pub kernel: PathBuf,
    /// Extra kernel command-line parameter (repeatable).
    #[arg(long = "kernel-arg")]
    #[expect(clippy::struct_field_names, reason = "matches `agent_vm_vmm::Config`")]
    pub kernel_args: Vec<String>,
    /// Guest memory in MiB.
    #[arg(long, default_value_t = 512)]
    pub memory_mib: u32,
    /// QEMU binary.
    #[arg(long, default_value = "qemu-system-x86_64")]
    pub qemu: PathBuf,
    /// Host directory to share: `path=<dir>,tag=<tag>[,readonly]`, `,,` for a literal comma (repeatable).
    #[arg(long = "share")]
    pub shares: Vec<Share>,
}

impl Args {
    /// Parses arguments, exiting on duplicate share tags.
    pub fn parse_validated() -> Self {
        let args = Self::parse();
        let mut tags = HashSet::new();
        match args.shares.iter().find(|s| !tags.insert(&s.tag)) {
            None => args,
            Some(share) => {
                let message = format!("duplicate share tag `{}`", share.tag);
                Self::command()
                    .error(ErrorKind::ValueValidation, message)
                    .exit();
            }
        }
    }
}
