#![warn(unnameable_types)]

mod command;

use std::{io, num::NonZeroUsize, os::fd::OwnedFd, path::PathBuf, process::ExitStatus};

use tokio::process::Child;

#[derive(Debug)]
pub struct Config {
    pub cpus: NonZeroUsize,
    pub disks: Vec<Disk>,
    pub initrd: PathBuf,
    pub kernel: PathBuf,
    pub kernel_args: Vec<String>,
    pub memory_mib: u32,
    pub networks: Vec<Network>,
    pub qemu: PathBuf,
    pub shares: Vec<Share>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Disk {
    pub format: Format,
    /// Serial, exposed in the guest as `/dev/disk/by-id/virtio-<id>`.
    pub id: Option<String>,
    pub path: PathBuf,
    pub readonly: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Qcow2,
    Raw,
}

/// A guest NIC.
#[derive(Debug)]
pub struct Network {
    /// Connected stream socket carrying the NIC's Ethernet frames, each prefixed by its length as a
    /// 32-bit big-endian integer.
    pub fd: OwnedFd,
}

/// A virtiofs share.
#[derive(Debug)]
pub struct Share {
    /// Connected stream socket to the share's vhost-user backend.
    pub fd: OwnedFd,
    pub tag: String,
}

/// Spawns a QEMU microVM, consuming the backends of `config`, and returns a future waiting for it
/// to exit. Dropping the future kills the microVM.
///
/// Closes the parent's copies of the network and share fds once QEMU has inherited them.
///
/// # Errors
///
/// Returns an error if the microVM fails to start, and the future if waiting on it fails.
pub fn spawn(config: Config) -> io::Result<impl Future<Output = io::Result<ExitStatus>> + Send> {
    Ok(wait(command::command(config).spawn()?))
}

async fn wait(mut child: Child) -> io::Result<ExitStatus> {
    child.wait().await
}
