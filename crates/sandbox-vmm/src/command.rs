use tokio::process::Command;

use crate::{Config, Share};

/// Builds the QEMU command for a microVM.
pub fn command(config: &Config) -> Command {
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
    command
}

/// Escapes a QEMU option value by doubling commas.
fn escape(value: &str) -> String {
    value.replace(',', ",,")
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::command;
    use crate::{Config, Share};

    #[test]
    fn builds_command() {
        let command = command(&Config {
            cpus: NonZeroUsize::new(2).unwrap(),
            initrd: "i".into(),
            kernel: "k".into(),
            kernel_args: vec!["a".into(), "b".into()],
            memory_mib: 64,
            qemu: "q".into(),
            shares: vec![
                Share {
                    socket: "/s,0".into(),
                    tag: "t,0".into(),
                },
                Share {
                    socket: "/s1".into(),
                    tag: "t1".into(),
                },
            ],
        });
        assert!(command.get_kill_on_drop());
        let command = command.as_std();
        assert_eq!(command.get_program(), "q");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "-M",
                "microvm,pit=off,pic=off,rtc=off,memory-backend=mem",
                "-accel",
                "kvm",
                "-cpu",
                "host",
                "-m",
                "64M",
                "-object",
                "memory-backend-memfd,id=mem,size=64M,share=on",
                "-smp",
                "2",
                "-nodefaults",
                "-no-user-config",
                "-display",
                "none",
                "-no-reboot",
                "-run-with",
                "exit-with-parent=on",
                "-kernel",
                "k",
                "-initrd",
                "i",
                "-append",
                "console=hvc0 panic=-1 a b",
                "-chardev",
                "stdio,id=con0,mux=on,signal=off",
                "-device",
                "virtio-serial-device",
                "-device",
                "virtconsole,chardev=con0",
                "-chardev",
                "socket,id=fs0,path=/s,,0",
                "-device",
                "vhost-user-fs-device,chardev=fs0,tag=t,,0",
                "-chardev",
                "socket,id=fs1,path=/s1",
                "-device",
                "vhost-user-fs-device,chardev=fs1,tag=t1",
            ]
        );
    }
}
