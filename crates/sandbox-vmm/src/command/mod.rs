use std::os::fd::AsRawFd as _;

use command_fds::CommandFdExt as _;
use tokio::process::Command;

use crate::{Config, Disk, Format, Network, Share};

#[cfg(test)]
mod tests;

/// Builds the QEMU command for a microVM, which owns the network and share fds until dropped.
pub fn command(config: Config) -> Command {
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
    for (i, Network { fd }) in config.networks.into_iter().enumerate() {
        let raw = fd.as_raw_fd();
        let netdev = format!("stream,id=net{i},server=off,addr.type=fd,addr.str={raw}");
        let device = format!("virtio-net-device,netdev=net{i}");
        command
            .args(["-netdev", &netdev])
            .args(["-device", &device])
            .preserved_fds(vec![fd]);
    }
    for (i, Share { fd, tag }) in config.shares.into_iter().enumerate() {
        let chardev = format!("socket,id=fs{i},fd={}", fd.as_raw_fd());
        let device = format!("vhost-user-fs-device,chardev=fs{i},tag={}", escape(&tag));
        command
            .args(["-chardev", &chardev])
            .args(["-device", &device])
            .preserved_fds(vec![fd]);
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
