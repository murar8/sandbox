use std::{collections::HashSet, ffi::OsString, num::NonZeroUsize, path::PathBuf, thread};

use clap::{CommandFactory as _, Parser, error::ErrorKind};
use sandbox_vmm::Disk;

use crate::{disk, share::Share};

#[cfg(test)]
mod tests;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Number of vCPUs.
    #[arg(long, default_value_t = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))]
    pub cpus: NonZeroUsize,
    /// Disk image: `path=<file>,format=<raw|qcow2>[,id=<id>][,readonly]`, `,,` for a literal comma
    /// (repeatable). `id` exposes it in the guest as `/dev/disk/by-id/virtio-<id>`.
    #[arg(long = "disk", value_parser = disk::parse)]
    pub disks: Vec<Disk>,
    /// Initrd image.
    #[arg(long)]
    pub initrd: PathBuf,
    /// Kernel image.
    #[arg(long)]
    pub kernel: PathBuf,
    /// Extra kernel command-line parameter (repeatable).
    #[arg(long = "kernel-arg")]
    #[expect(clippy::struct_field_names, reason = "matches `sandbox_vmm::Config`")]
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
    /// Parses arguments, failing on duplicate share tags or disk ids.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid arguments, duplicate share tags or duplicate disk ids.
    pub fn try_parse_from<I>(itr: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item: Into<OsString> + Clone>,
    {
        let Cli { args } = Cli::try_parse_from(itr)?;
        unique("share tag", args.shares.iter().map(|s| s.tag.as_str()))?;
        unique("disk id", args.disks.iter().filter_map(|d| d.id.as_deref()))?;
        Ok(args)
    }
}

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(flatten)]
    args: Args,
}

/// Fails on the first of `values` seen twice, naming it as a `kind`.
fn unique<'a>(kind: &str, values: impl IntoIterator<Item = &'a str>) -> Result<(), clap::Error> {
    let mut seen = HashSet::new();
    match values.into_iter().find(|value| !seen.insert(*value)) {
        None => Ok(()),
        Some(value) => {
            let message = format!("duplicate {kind} `{value}`");
            Err(Cli::command().error(ErrorKind::ValueValidation, message))
        }
    }
}
