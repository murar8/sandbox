#![warn(unnameable_types)]

mod command;

use std::{io, num::NonZeroUsize, path::PathBuf, process::ExitStatus};

use tokio::process::Child;

#[derive(Debug)]
pub struct Config {
    pub cpus: NonZeroUsize,
    pub initrd: PathBuf,
    pub kernel: PathBuf,
    pub kernel_args: Vec<String>,
    pub memory_mib: u32,
    pub qemu: PathBuf,
    pub shares: Vec<Share>,
}

#[derive(Debug)]
pub struct Share {
    pub socket: PathBuf,
    pub tag: String,
}

#[derive(Debug)]
pub struct Instance {
    child: Child,
}

impl Instance {
    /// Spawns a QEMU microVM.
    ///
    /// # Errors
    ///
    /// Returns an error if QEMU fails to start.
    pub fn spawn(config: &Config) -> io::Result<Self> {
        Ok(Self {
            child: command::command(config).spawn()?,
        })
    }

    /// Waits for the microVM to exit.
    ///
    /// # Errors
    ///
    /// Returns an error if waiting on the QEMU process fails.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}
