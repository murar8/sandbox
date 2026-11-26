#![warn(unnameable_types)]

use std::{io, num::NonZeroUsize, path::PathBuf, process::ExitStatus};

use tokio::process::{Child, Command};

#[derive(Debug)]
pub struct Config {
    pub cpus: NonZeroUsize,
    pub initrd: PathBuf,
    pub kernel: PathBuf,
    pub kernel_args: Vec<String>,
    pub memory_mib: u32,
    pub qemu: PathBuf,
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
        let cmdline = format!("console=hvc0 panic=-1 {}", config.kernel_args.join(" "));
        Ok(Self {
            child: Command::new(&config.qemu)
                .args(["-M", "microvm,pit=off,pic=off,rtc=off"])
                .args(["-accel", "kvm"])
                .args(["-cpu", "host"])
                .args(["-m", &format!("{}M", config.memory_mib)])
                .args(["-smp", &config.cpus.to_string()])
                .arg("-nodefaults")
                .arg("-no-user-config")
                .args(["-display", "none"])
                .arg("-no-reboot")
                .arg("-kernel")
                .arg(&config.kernel)
                .arg("-initrd")
                .arg(&config.initrd)
                .arg("-append")
                .arg(cmdline)
                .args(["-chardev", "stdio,id=con0"])
                .args(["-device", "virtio-serial-device"])
                .args(["-device", "virtconsole,chardev=con0"])
                .kill_on_drop(true)
                .spawn()?,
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
