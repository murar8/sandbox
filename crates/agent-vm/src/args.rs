use std::{collections::HashSet, ffi::OsString, num::NonZeroUsize, path::PathBuf, thread};

use clap::{CommandFactory as _, Parser, error::ErrorKind};

use crate::share::Share;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Number of vCPUs.
    #[arg(long, default_value_t = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN))]
    pub cpus: NonZeroUsize,
    /// Initrd image.
    #[arg(long)]
    pub initrd: PathBuf,
    /// Kernel image.
    #[arg(long)]
    pub kernel: PathBuf,
    /// Extra kernel command-line parameter (repeatable).
    #[arg(long = "kernel-arg")]
    #[expect(clippy::struct_field_names, reason = "matches `agent_vm_vmm::Config`")]
    pub kernel_args: Vec<String>,
    /// Guest memory in MiB.
    #[arg(long, default_value_t = 512)]
    pub memory_mib: u32,
    /// QEMU binary.
    #[arg(long, default_value = "qemu-system-x86_64")]
    pub qemu: PathBuf,
    /// Host directory to share: `path=<dir>,tag=<tag>[,readonly]`, `,,` for a literal comma (repeatable).
    #[arg(long = "share")]
    pub shares: Vec<Share>,
}

impl Args {
    /// Parses arguments, failing on duplicate share tags.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid arguments or duplicate share tags.
    pub fn try_parse_from<I>(itr: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item: Into<OsString> + Clone>,
    {
        let Cli { args } = Cli::try_parse_from(itr)?;
        let mut tags = HashSet::new();
        match args.shares.iter().find(|s| !tags.insert(&s.tag)) {
            None => Ok(args),
            Some(share) => {
                let message = format!("duplicate share tag `{}`", share.tag);
                Err(Cli::command().error(ErrorKind::ValueValidation, message))
            }
        }
    }
}

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(flatten)]
    args: Args,
}

#[cfg(test)]
mod tests {
    use std::{num::NonZeroUsize, path::Path, thread};

    use super::Args;
    use clap::error::ErrorKind;

    /// Parses the required arguments plus `extra`, with one iterator type so that coverage of the
    /// generic `try_parse_from` is not split across instantiations.
    fn try_parse(extra: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(["agent-vm", "--initrd=i", "--kernel=k"].iter().chain(extra))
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
            "--kernel-arg=a",
            "--kernel-arg=b",
            "--share=path=/a,tag=a",
            "--share=path=/b,tag=b",
        ]);
        let cpus = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        assert_eq!(args.cpus, cpus);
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
    fn rejects_unknown_argument() {
        assert_eq!(parse_err(&["--unknown"]).kind(), ErrorKind::UnknownArgument);
    }
}
