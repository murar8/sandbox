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

/// A microVM launcher.
pub trait Vmm {
    type Instance: Instance;

    /// Spawns a microVM, consuming the backends of `config`.
    ///
    /// # Errors
    ///
    /// Returns an error if the microVM fails to start.
    fn spawn(&self, config: Config) -> io::Result<Self::Instance>;
}

/// A running microVM.
pub trait Instance {
    /// Waits for the microVM to exit.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the microVM fails.
    fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send;
}

/// Launches QEMU microVMs.
#[derive(Debug)]
pub struct Qemu;

impl Vmm for Qemu {
    type Instance = QemuInstance;

    /// Closes the parent's copies of the network and share fds once QEMU has inherited them.
    fn spawn(&self, config: Config) -> io::Result<QemuInstance> {
        let child = command::command(config).spawn()?;
        Ok(QemuInstance { child })
    }
}

/// A QEMU microVM process. Killed on drop.
#[derive(Debug)]
pub struct QemuInstance {
    child: Child,
}

impl Instance for QemuInstance {
    async fn wait(mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}
