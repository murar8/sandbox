use std::{
    num::NonZeroUsize,
    os::{
        fd::{AsRawFd as _, OwnedFd},
        unix::net::{UnixDatagram, UnixListener, UnixStream},
    },
    path::Path,
};

use sandbox_vmm::{Disk, Format};

use crate::{args::Args, share::Share};

#[test]
fn builds_virtiofsd() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("socket")).unwrap();
    let fd = listener.as_raw_fd();
    let share = Share {
        path: "p".into(),
        readonly: true,
        tag: "t".into(),
    };
    // Destructured so that new fields must be asserted.
    let sandbox_virtiofs::Config {
        listener,
        readonly,
        shared_dir,
    } = super::virtiofsd(&share, listener);
    assert_eq!(listener.as_raw_fd(), fd);
    assert!(readonly, "not readonly");
    assert_eq!(shared_dir, Path::new("p"));
}

#[test]
fn builds_vmm() {
    let args = Args::try_parse_from([
        "sandbox",
        "--cpus=2",
        "--disk=path=d,format=raw",
        "--initrd=i",
        "--kernel=k",
        "--kernel-arg=a",
        "--kernel-arg=b",
        "--memory-mib=64",
        "--qemu=q",
        "--share=path=p,tag=ignored",
    ])
    .unwrap();
    let share_fd = OwnedFd::from(UnixStream::pair().unwrap().0);
    let share_raw_fd = share_fd.as_raw_fd();
    let network_fd = OwnedFd::from(UnixDatagram::pair().unwrap().0);
    let network_raw_fd = network_fd.as_raw_fd();
    // Destructured so that new fields must be asserted.
    let sandbox_vmm::Config {
        cpus,
        disks,
        initrd,
        kernel,
        kernel_args,
        memory_mib,
        networks,
        qemu,
        shares,
    } = super::vmm(
        args,
        vec![sandbox_vmm::Network { fd: network_fd }],
        vec![sandbox_vmm::Share {
            fd: share_fd,
            tag: "t".into(),
        }],
    );
    let disk = Disk {
        format: Format::Raw,
        id: None,
        path: "d".into(),
        readonly: false,
    };
    let [network]: [sandbox_vmm::Network; 1] = networks.try_into().unwrap();
    let [share]: [sandbox_vmm::Share; 1] = shares.try_into().unwrap();
    assert_eq!(cpus, NonZeroUsize::new(2).unwrap());
    assert_eq!(disks, &[disk]);
    assert_eq!(initrd, Path::new("i"));
    assert_eq!(kernel, Path::new("k"));
    assert_eq!(kernel_args, &["a", "b"]);
    assert_eq!(memory_mib, 64);
    assert_eq!(network.fd.as_raw_fd(), network_raw_fd);
    assert_eq!(qemu, Path::new("q"));
    assert_eq!(share.fd.as_raw_fd(), share_raw_fd);
    assert_eq!(share.tag, "t");
}
