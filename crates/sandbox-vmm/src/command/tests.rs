use std::{
    num::NonZeroUsize,
    os::{fd::AsRawFd as _, unix::net::UnixStream},
};

use super::command;
use crate::{Config, Disk, Format, Network, Share};

/// Config without devices.
fn config() -> Config {
    Config {
        cpus: NonZeroUsize::new(2).unwrap(),
        disks: vec![],
        initrd: "i".into(),
        kernel: "k".into(),
        kernel_args: vec!["a".into(), "b".into()],
        memory_mib: 64,
        networks: vec![],
        qemu: "q".into(),
        shares: vec![],
    }
}

/// Writable raw disk at `/d`, without an id.
fn disk() -> Disk {
    Disk {
        format: Format::Raw,
        id: None,
        path: "/d".into(),
        readonly: false,
    }
}

fn args(config: Config) -> Vec<String> {
    let command = command(config);
    let args = command.as_std().get_args();
    args.map(|arg| arg.to_str().unwrap().to_owned()).collect()
}

/// Arguments of `config` after those of [`config()`], which must come first.
fn device_args(config: Config) -> Vec<String> {
    let base = args(self::config());
    let all = args(config);
    let devices = all
        .strip_prefix(base.as_slice())
        .expect("base arguments first");
    devices.to_vec()
}

/// Arguments of a config with only `disk`.
fn disk_args(disk: Disk) -> Vec<String> {
    device_args(Config {
        disks: vec![disk],
        ..config()
    })
}

#[test]
fn builds_command() {
    let command = command(config());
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
        ]
    );
}

#[test]
fn adds_disks() {
    let config = Config {
        disks: vec![disk(), disk()],
        ..config()
    };
    assert_eq!(
        device_args(config),
        [
            "-blockdev",
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d",
            "-device",
            "virtio-blk-device,drive=disk0",
            "-blockdev",
            "driver=raw,node-name=disk1,file.driver=file,file.filename=/d",
            "-device",
            "virtio-blk-device,drive=disk1",
        ]
    );
}

#[test]
fn adds_qcow2_disk() {
    let disk = Disk {
        format: Format::Qcow2,
        ..disk()
    };
    assert_eq!(
        disk_args(disk),
        [
            "-blockdev",
            "driver=qcow2,node-name=disk0,file.driver=file,file.filename=/d",
            "-device",
            "virtio-blk-device,drive=disk0",
        ]
    );
}

#[test]
fn adds_disk_with_escaped_path() {
    let disk = Disk {
        path: "/d,0".into(),
        ..disk()
    };
    assert_eq!(
        disk_args(disk),
        [
            "-blockdev",
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d,,0",
            "-device",
            "virtio-blk-device,drive=disk0",
        ]
    );
}

#[test]
fn adds_readonly_disk() {
    let disk = Disk {
        readonly: true,
        ..disk()
    };
    assert_eq!(
        disk_args(disk),
        [
            "-blockdev",
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d,read-only=on",
            "-device",
            "virtio-blk-device,drive=disk0",
        ]
    );
}

#[test]
fn adds_disk_with_escaped_id() {
    let disk = Disk {
        id: Some("d,0".into()),
        ..disk()
    };
    assert_eq!(
        disk_args(disk),
        [
            "-blockdev",
            "driver=raw,node-name=disk0,file.driver=file,file.filename=/d",
            "-device",
            "virtio-blk-device,drive=disk0,serial=d,,0",
        ]
    );
}

#[test]
fn adds_networks() {
    let (fd0, _peer0) = UnixStream::pair().unwrap();
    let (fd1, _peer1) = UnixStream::pair().unwrap();
    let netdev0 = format!(
        "stream,id=net0,server=off,addr.type=fd,addr.str={}",
        fd0.as_raw_fd()
    );
    let netdev1 = format!(
        "stream,id=net1,server=off,addr.type=fd,addr.str={}",
        fd1.as_raw_fd()
    );
    let config = Config {
        networks: vec![Network { fd: fd0.into() }, Network { fd: fd1.into() }],
        ..config()
    };
    assert_eq!(
        device_args(config),
        [
            "-netdev",
            &netdev0,
            "-device",
            "virtio-net-device,netdev=net0",
            "-netdev",
            &netdev1,
            "-device",
            "virtio-net-device,netdev=net1",
        ]
    );
}

#[test]
fn adds_shares() {
    let (fd0, _peer0) = UnixStream::pair().unwrap();
    let (fd1, _peer1) = UnixStream::pair().unwrap();
    let chardev0 = format!("socket,id=fs0,fd={}", fd0.as_raw_fd());
    let chardev1 = format!("socket,id=fs1,fd={}", fd1.as_raw_fd());
    let shares = vec![
        Share {
            fd: fd0.into(),
            tag: "t,0".into(),
        },
        Share {
            fd: fd1.into(),
            tag: "t1".into(),
        },
    ];
    let config = Config { shares, ..config() };
    assert_eq!(
        device_args(config),
        [
            "-chardev",
            &chardev0,
            "-device",
            "vhost-user-fs-device,chardev=fs0,tag=t,,0",
            "-chardev",
            &chardev1,
            "-device",
            "vhost-user-fs-device,chardev=fs1,tag=t1",
        ]
    );
}
