use std::{
    collections::HashMap,
    io,
    process::{ExitCode, ExitStatus},
};

use futures_util::{TryStreamExt as _, stream::FuturesUnordered};
use sandbox_virtiofs::Daemon;
use sandbox_vmm::Instance;

use crate::{args::Args, exit_code, share};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("instance has no exit code or signal: {0}")]
    NoExitCode(ExitStatus),
    #[error("failed to spawn instance")]
    SpawnInstance(#[source] io::Error),
    #[error("failed to spawn virtiofsd for share `{tag}`")]
    SpawnVirtiofsd { tag: String, source: io::Error },
    #[error("virtiofsd of share `{tag}` failed: {status}")]
    VirtiofsdFailed { tag: String, status: ExitStatus },
    #[error("failed to wait for instance")]
    WaitInstance(#[source] io::Error),
    #[error("failed to wait for virtiofsd of share `{tag}`")]
    WaitVirtiofsd { tag: String, source: io::Error },
}

pub async fn run<I, D>(args: Args) -> Result<ExitCode, Error>
where
    I: Instance,
    D: Daemon,
{
    let mut vmm_shares = vec![];
    let mut daemons = HashMap::new();
    for share in args.shares {
        let daemon = spawn_virtiofsd::<D>(&share)?;
        let socket = daemon.socket();
        let tag = share.tag.clone();
        vmm_shares.push(sandbox_vmm::Share { socket, tag });
        daemons.insert(share.tag, daemon);
    }
    let config = sandbox_vmm::Config {
        cpus: args.cpus,
        disks: args.disks,
        initrd: args.initrd,
        kernel: args.kernel,
        kernel_args: args.kernel_args,
        memory_mib: args.memory_mib,
        networks: vec![],
        qemu: args.qemu,
        shares: vmm_shares,
    };
    let instance = I::spawn(config).map_err(Error::SpawnInstance)?;
    // Remaining processes are killed on drop.
    let daemons = daemons
        .into_iter()
        .map(|(tag, daemon)| wait_virtiofsd(tag, daemon))
        .collect::<FuturesUnordered<_>>();
    tokio::select! {
        Err(err) = daemons.try_collect::<()>() => Err(err),
        status = instance.wait() => {
            let status = status.map_err(Error::WaitInstance)?;
            exit_code::from_status(status).ok_or(Error::NoExitCode(status))
        }
    }
}

#[tracing::instrument(name = "virtiofsd", skip_all, fields(tag = %share.tag))]
fn spawn_virtiofsd<D>(share: &share::Share) -> Result<D, Error>
where
    D: Daemon,
{
    D::spawn(&sandbox_virtiofs::Config {
        readonly: share.readonly,
        shared_dir: share.path.clone(),
    })
    .map_err(|source| Error::SpawnVirtiofsd {
        tag: share.tag.clone(),
        source,
    })
}

/// Waits for virtiofsd. A clean exit is not an error, as virtiofsd may observe the guest shutdown
/// before the instance is reaped.
async fn wait_virtiofsd<D>(tag: String, daemon: D) -> Result<(), Error>
where
    D: Daemon,
{
    match daemon.wait().await {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::VirtiofsdFailed { tag, status }),
        Err(source) => Err(Error::WaitVirtiofsd { tag, source }),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        assert_matches, future, io,
        num::NonZeroUsize,
        os::unix::process::ExitStatusExt as _,
        path::{Path, PathBuf},
        process::{ExitCode, ExitStatus},
        sync::LazyLock,
    };

    use sandbox_virtiofs::Daemon;
    use sandbox_vmm::{Disk, Format, Instance, Share};
    use tokio::task;
    use tracing::{
        Dispatch,
        field::display,
        subscriber::{NoSubscriber, set_default},
    };
    use tracing_mock::{expect, subscriber};

    use super::{Error, run};
    use crate::args::Args;

    /// Arguments matching the config asserted by [`InstanceAssertConfig`].
    const CONFIG_ARGS: &[&str] = &[
        "--cpus=2",
        "--disk=path=d,format=raw",
        "--kernel-arg=a",
        "--kernel-arg=b",
        "--memory-mib=64",
        "--qemu=q",
        "--share=path=hang,tag=a",
        "--share=path=hang,tag=b,readonly",
    ];

    /// Keeps two dispatchers registered so tracing always computes interest from all registered
    /// dispatchers. Otherwise a callsite first hit on another test thread could cache `never`
    /// over a mock subscriber's interest.
    static DISPATCHERS: LazyLock<[Dispatch; 2]> =
        LazyLock::new(|| [(); 2].map(|()| Dispatch::new(NoSubscriber::default())));

    /// Mock process behaving as its path: `spawn-fails`, `wait-fails`, `hang`, or a raw wait status
    /// to exit with, optionally prefixed by `yield:` to yield once before waiting. Behaviors are
    /// read at runtime so that tests share a single instantiation of [`run`], as coverage is
    /// reported for its best covered instantiation. As an instance, behaves as its QEMU path.
    struct Mock(PathBuf);

    impl Mock {
        fn new(path: &Path) -> io::Result<Self> {
            if path == Path::new("spawn-fails") {
                Err(io::Error::other("spawn"))
            } else {
                Ok(Self(path.to_owned()))
            }
        }
    }

    impl Instance for Mock {
        fn spawn(config: sandbox_vmm::Config) -> io::Result<Self> {
            Self::new(&config.qemu)
        }

        async fn wait(self) -> io::Result<ExitStatus> {
            let path = self.0.to_str().unwrap();
            let behavior = match path.strip_prefix("yield:") {
                None => path,
                Some(behavior) => {
                    task::yield_now().await;
                    behavior
                }
            };
            match behavior {
                "hang" => future::pending().await,
                "wait-fails" => Err(io::Error::other("wait")),
                status => {
                    let raw = status.parse().expect("raw wait status");
                    Ok(ExitStatus::from_raw(raw))
                }
            }
        }
    }

    /// Instance asserting it is spawned with the config of [`CONFIG_ARGS`], then exiting
    /// successfully.
    struct InstanceAssertConfig;

    impl Instance for InstanceAssertConfig {
        #[expect(clippy::panic_in_result_fn, reason = "asserts its input")]
        fn spawn(
            sandbox_vmm::Config {
                cpus,
                disks,
                initrd,
                kernel,
                kernel_args,
                memory_mib,
                networks,
                qemu,
                shares,
            }: sandbox_vmm::Config,
        ) -> io::Result<Self> {
            // Destructured so that new fields must be asserted.
            let disk = Disk {
                format: Format::Raw,
                id: None,
                path: "d".into(),
                readonly: false,
            };
            let expected_shares = [
                Share {
                    socket: "hang/rw".into(),
                    tag: "a".into(),
                },
                Share {
                    socket: "hang/ro".into(),
                    tag: "b".into(),
                },
            ];
            assert_eq!(cpus, NonZeroUsize::new(2).unwrap());
            assert_eq!(disks, &[disk]);
            assert_eq!(initrd, Path::new("i"));
            assert_eq!(kernel, Path::new("k"));
            assert_eq!(kernel_args, &["a", "b"]);
            assert_eq!(memory_mib, 64);
            assert!(networks.is_empty(), "unexpected networks");
            assert_eq!(qemu, Path::new("q"));
            assert_eq!(shares, &expected_shares);
            Ok(Self)
        }

        fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send {
            future::ready(Ok(ExitStatus::from_raw(0)))
        }
    }

    /// Daemon behaving as its shared directory, with a socket encoding its config. Emits a
    /// `spawned` event.
    struct MockDaemon {
        mock: Mock,
        socket: PathBuf,
    }

    impl Daemon for MockDaemon {
        fn socket(&self) -> PathBuf {
            self.socket.clone()
        }

        fn spawn(config: &sandbox_virtiofs::Config) -> io::Result<Self> {
            let mock = Mock::new(&config.shared_dir)?;
            tracing::info!("spawned");
            let mode = if config.readonly { "ro" } else { "rw" };
            let socket = config.shared_dir.join(mode);
            Ok(Self { mock, socket })
        }

        fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send {
            self.mock.wait()
        }
    }

    /// Parses `extra` arguments. Forces [`DISPATCHERS`], so call it before emitting anything.
    fn args(extra: &[&str]) -> Args {
        LazyLock::force(&DISPATCHERS);
        Args::try_parse_from(["sandbox", "--initrd=i", "--kernel=k"].iter().chain(extra))
            .expect("valid arguments")
    }

    /// Runs mock processes with `extra` arguments.
    async fn run_mock(extra: &[&str]) -> Result<ExitCode, Error> {
        run::<Mock, MockDaemon>(args(extra)).await
    }

    #[tokio::test]
    async fn returns_instance_exit_code() {
        let code = run_mock(&["--qemu=768"]).await.unwrap();
        assert_eq!(code, ExitCode::from(3));
    }

    #[tokio::test]
    async fn spawns_instance_with_config() {
        let code = run::<InstanceAssertConfig, MockDaemon>(args(CONFIG_ARGS))
            .await
            .unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
    }

    #[tokio::test]
    async fn spawns_virtiofsd_in_span() {
        let tag = expect::field("tag").with_value(&display("a"));
        let span = expect::span().named("virtiofsd");
        let (subscriber, handle) = subscriber::mock()
            .new_span(span.clone().with_fields(tag))
            .enter(span.clone())
            .event(expect::event().with_fields(expect::msg("spawned")))
            .exit(span)
            .only()
            .run_with_handle();
        let _guard = set_default(subscriber);
        let code = run_mock(&["--qemu=0", "--share=path=hang,tag=a"])
            .await
            .unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
        handle.assert_finished();
    }

    #[tokio::test]
    async fn ignores_clean_virtiofsd_exit() {
        let code = run_mock(&["--qemu=yield:768", "--share=path=0,tag=a"])
            .await
            .unwrap();
        assert_eq!(code, ExitCode::from(3));
    }

    #[tokio::test]
    async fn fails_without_exit_code() {
        let err = run_mock(&["--qemu=4991"]).await.unwrap_err();
        let message =
            "instance has no exit code or signal: stopped (not terminated) by signal: 19 (SIGSTOP)";
        assert_eq!(err.to_string(), message);
        assert_matches!(err, Error::NoExitCode(status) if status.into_raw() == 4991);
    }

    #[tokio::test]
    async fn fails_to_spawn_instance() {
        let err = run_mock(&["--qemu=spawn-fails"]).await.unwrap_err();
        assert_matches!(err, Error::SpawnInstance(e) if e.to_string() == "spawn");
    }

    #[tokio::test]
    async fn fails_to_wait_for_instance() {
        let err = run_mock(&["--qemu=wait-fails"]).await.unwrap_err();
        assert_matches!(err, Error::WaitInstance(e) if e.to_string() == "wait");
    }

    #[tokio::test]
    async fn fails_to_spawn_virtiofsd() {
        let err = run_mock(&["--qemu=0", "--share=path=spawn-fails,tag=a"])
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "failed to spawn virtiofsd for share `a`");
        assert_matches!(
            err,
            Error::SpawnVirtiofsd { tag, source } if tag == "a" && source.to_string() == "spawn"
        );
    }

    #[tokio::test]
    async fn fails_on_virtiofsd_failure() {
        let err = run_mock(&["--qemu=hang", "--share=path=256,tag=a"])
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "virtiofsd of share `a` failed: exit status: 1"
        );
        assert_matches!(
            err,
            Error::VirtiofsdFailed { tag, status } if tag == "a" && status.into_raw() == 256
        );
    }

    #[tokio::test]
    async fn fails_on_virtiofsd_failure_after_clean_exit() {
        let err = run_mock(&[
            "--qemu=hang",
            "--share=path=0,tag=a",
            "--share=path=yield:256,tag=b",
        ])
        .await
        .unwrap_err();
        assert_matches!(
            err,
            Error::VirtiofsdFailed { tag, status } if tag == "b" && status.into_raw() == 256
        );
    }

    #[tokio::test]
    async fn fails_to_wait_for_virtiofsd() {
        let err = run_mock(&["--qemu=hang", "--share=path=wait-fails,tag=a"])
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "failed to wait for virtiofsd of share `a`");
        assert_matches!(
            err,
            Error::WaitVirtiofsd { tag, source } if tag == "a" && source.to_string() == "wait"
        );
    }
}
