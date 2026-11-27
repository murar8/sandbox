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
        let cmdline = format!("console=hvc0 panic=-1 {}", config.kernel_args.join(" "));
        let memory = format!("{}M", config.memory_mib);
        let memory_backend = format!("memory-backend-memfd,id=mem,size={memory},share=on");
        let mut command = Command::new(&config.qemu);
        command
            .args(["-M", "microvm,pit=off,pic=off,rtc=off,memory-backend=mem"])
            .args(["-accel", "kvm"])
            .args(["-cpu", "host"])
            .args(["-m", &memory])
            .args(["-object", &memory_backend])
            .args(["-smp", &config.cpus.to_string()])
            .arg("-nodefaults")
            .arg("-no-user-config")
            .args(["-display", "none"])
            .arg("-no-reboot")
            .args(["-run-with", "exit-with-parent=on"])
            .arg("-kernel")
            .arg(&config.kernel)
            .arg("-initrd")
            .arg(&config.initrd)
            .arg("-append")
            .arg(cmdline)
            .args(["-chardev", "stdio,id=con0,mux=on,signal=off"])
            .args(["-device", "virtio-serial-device"])
            .args(["-device", "virtconsole,chardev=con0"])
            .kill_on_drop(true);
        for (i, Share { socket, tag }) in config.shares.iter().enumerate() {
            let socket = escape(&socket.to_string_lossy());
            let chardev = format!("socket,id=fs{i},path={socket}");
            let device = format!("vhost-user-fs-device,chardev=fs{i},tag={}", escape(tag));
            command
                .args(["-chardev", &chardev])
                .args(["-device", &device]);
        }
        Ok(Self {
            child: command.spawn()?,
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

/// Escapes a QEMU option value by doubling commas.
fn escape(value: &str) -> String {
    value.replace(',', ",,")
}
