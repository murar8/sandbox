#![warn(unnameable_types)]

mod command;

use std::{io, num::NonZeroUsize, path::PathBuf, process::ExitStatus};

use tokio::process::Child;

#[derive(Debug, Eq, PartialEq)]
pub struct Config {
    pub cpus: NonZeroUsize,
    pub disks: Vec<Disk>,
    pub initrd: PathBuf,
    pub kernel: PathBuf,
    pub kernel_args: Vec<String>,
    pub memory_mib: u32,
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

#[derive(Debug, Eq, PartialEq)]
pub struct Share {
    pub socket: PathBuf,
    pub tag: String,
}

/// A running microVM.
pub trait Instance: Sized {
    /// Spawns a microVM.
    ///
    /// # Errors
    ///
    /// Returns an error if the microVM fails to start.
    fn spawn(config: &Config) -> io::Result<Self>;

    /// Waits for the microVM to exit.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the microVM fails.
    fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send;
}

/// A QEMU microVM process. Killed on drop.
#[derive(Debug)]
pub struct Qemu {
    child: Child,
}

impl Instance for Qemu {
    fn spawn(config: &Config) -> io::Result<Self> {
        let child = command::command(config).spawn()?;
        Ok(Self { child })
    }

    async fn wait(mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}
