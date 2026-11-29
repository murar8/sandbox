use std::{num::NonZeroUsize, path::Path, thread};

use super::Args;
use clap::error::ErrorKind;

/// Parses the required arguments plus `extra`, with one iterator type so that coverage of the
/// generic `try_parse_from` is not split across instantiations.
fn try_parse(extra: &[&str]) -> Result<Args, clap::Error> {
    Args::try_parse_from(["sandbox", "--initrd=i", "--kernel=k"].iter().chain(extra))
}

fn parse(extra: &[&str]) -> Args {
    try_parse(extra).expect("valid arguments")
}

fn parse_err(extra: &[&str]) -> clap::Error {
    try_parse(extra).expect_err("invalid arguments")
}

#[test]
fn parses() {
    let args = parse(&[
        "--disk=path=/a,format=raw,id=a",
        "--disk=path=/b,format=raw",
        "--kernel-arg=a",
        "--kernel-arg=b",
        "--share=path=/a,tag=a",
        "--share=path=/b,tag=b",
    ]);
    let cpus = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
    assert_eq!(args.cpus, cpus);
    let paths: Vec<_> = args
        .disks
        .iter()
        .map(|d| d.path.to_str().unwrap())
        .collect();
    assert_eq!(paths, ["/a", "/b"]);
    assert_eq!(args.initrd, Path::new("i"));
    assert_eq!(args.kernel, Path::new("k"));
    assert_eq!(args.kernel_args, ["a", "b"]);
    assert_eq!(args.memory_mib, 512);
    assert_eq!(args.qemu, Path::new("qemu-system-x86_64"));
    let tags: Vec<_> = args.shares.iter().map(|s| s.tag.as_str()).collect();
    assert_eq!(tags, ["a", "b"]);
}

#[test]
fn rejects_duplicate_tags() {
    let err = parse_err(&["--share=path=/a,tag=t", "--share=path=/b,tag=t"]);
    assert_eq!(err.kind(), ErrorKind::ValueValidation);
    assert!(err.to_string().contains("duplicate share tag `t`"));
}

#[test]
fn rejects_duplicate_disk_ids() {
    let err = parse_err(&[
        "--disk=path=/a,format=raw,id=d",
        "--disk=path=/b,format=raw",
        "--disk=path=/c,format=raw,id=d",
    ]);
    assert_eq!(err.kind(), ErrorKind::ValueValidation);
    assert!(err.to_string().contains("duplicate disk id `d`"));
}

#[test]
fn rejects_invalid_disk() {
    let err = parse_err(&["--disk=path=/a"]);
    assert_eq!(err.kind(), ErrorKind::ValueValidation);
    assert!(err.to_string().contains("missing option `format`"));
}

#[test]
fn rejects_unknown_argument() {
    assert_eq!(parse_err(&["--unknown"]).kind(), ErrorKind::UnknownArgument);
}
