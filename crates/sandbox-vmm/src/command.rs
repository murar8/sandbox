use tokio::process::Command;

use crate::{Config, Disk, Format, Share};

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
    for (i, disk) in config.disks.iter().enumerate() {
        command
            .args(["-blockdev", &blockdev(i, disk)])
            .args(["-device", &device(i, disk)]);
    }
    for (i, Share { socket, tag }) in config.shares.iter().enumerate() {
        let chardev = format!("socket,id=fs{i},path={}", escape(&socket.to_string_lossy()));
        let device = format!("vhost-user-fs-device,chardev=fs{i},tag={}", escape(tag));
        command
            .args(["-chardev", &chardev])
            .args(["-device", &device]);
    }
    command
}

/// Builds the `-blockdev` value of the `i`th disk.
fn blockdev(i: usize, disk: &Disk) -> String {
    let driver = match disk.format {
        Format::Qcow2 => "qcow2",
        Format::Raw => "raw",
    };
    let path = escape(&disk.path.to_string_lossy());
    let mut options = vec![
        format!("driver={driver}"),
        format!("node-name=disk{i}"),
        "file.driver=file".into(),
        format!("file.filename={path}"),
    ];
    if disk.readonly {
        options.push("read-only=on".into());
    }
    options.join(",")
}

/// Builds the `-device` value of the `i`th disk.
fn device(i: usize, disk: &Disk) -> String {
    let mut options = vec!["virtio-blk-device".into(), format!("drive=disk{i}")];
    if let Some(id) = &disk.id {
        options.push(format!("serial={}", escape(id)));
    }
    options.join(",")
}

/// Escapes a QEMU option value by doubling commas.
fn escape(value: &str) -> String {
    value.replace(',', ",,")
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::{blockdev, command, device};
    use crate::{Config, Disk, Format, Share};

    /// Writable raw disk at `/d`, without an id.
    fn disk() -> Disk {
        Disk {
            format: Format::Raw,
            id: None,
            path: "/d".into(),
            readonly: false,
        }
    }

    #[test]
    fn builds_blockdev_qcow2() {
        let disk = Disk {
            format: Format::Qcow2,
            ..disk()
        };
        assert_eq!(
            blockdev(0, &disk),
            "driver=qcow2,node-name=disk0,file.driver=file,file.filename=/d"
        );
    }

    #[test]
    fn builds_blockdev_escaped_path() {
        let disk = Disk {
            path: "/d,0".into(),
            ..disk()
        };
        assert_eq!(
            blockdev(0, &disk),
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d,,0"
        );
    }

    #[test]
    fn builds_blockdev_readonly() {
        let disk = Disk {
            readonly: true,
            ..disk()
        };
        assert_eq!(
            blockdev(0, &disk),
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d,read-only=on"
        );
    }

    #[test]
    fn builds_device_with_id() {
        let disk = Disk {
            id: Some("d,0".into()),
            ..disk()
        };
        assert_eq!(
            device(0, &disk),
            "virtio-blk-device,drive=disk0,serial=d,,0"
        );
    }

    #[test]
    fn builds_command() {
        let command = command(&Config {
            cpus: NonZeroUsize::new(2).unwrap(),
            disks: vec![disk(), disk()],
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
                "-blockdev",
                "driver=raw,node-name=disk0,file.driver=file,file.filename=/d",
                "-device",
                "virtio-blk-device,drive=disk0",
                "-blockdev",
                "driver=raw,node-name=disk1,file.driver=file,file.filename=/d",
                "-device",
                "virtio-blk-device,drive=disk1",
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
