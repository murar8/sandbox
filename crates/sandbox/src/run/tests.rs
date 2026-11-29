use std::{
    assert_matches,
    cell::OnceCell,
    collections::HashMap,
    future,
    io::{self, Read as _, Write as _},
    num::NonZeroUsize,
    os::{
        fd::OwnedFd,
        unix::{
            net::{UnixListener, UnixStream},
            process::ExitStatusExt as _,
        },
    },
    path::{Path, PathBuf},
    process::{ExitCode, ExitStatus},
    sync::LazyLock,
};

use sandbox_sockets::{Sockets, UnixSockets};
use sandbox_virtiofs::{Daemon, Virtiofs};
use sandbox_vmm::{Disk, Format, Instance, Share, Vmm};
use tokio::task;
use tracing::{
    Dispatch,
    field::display,
    subscriber::{NoSubscriber, set_default},
};
use tracing_mock::{expect, subscriber};

use super::{Error, run};
use crate::args::Args;

use Behavior::{Exit, Hang, SpawnFails, WaitFails, YieldExit};

/// Arguments matching the config asserted by [`spawns_instance_with_config`].
const CONFIG_ARGS: &[&str] = &[
    "--cpus=2",
    "--disk=path=d,format=raw",
    "--kernel-arg=a",
    "--kernel-arg=b",
    "--memory-mib=64",
    "--qemu=q",
    "--share=path=a,tag=a",
    "--share=path=b,tag=b,readonly",
];

/// Keeps two dispatchers registered so tracing always computes interest from all registered
/// dispatchers. Otherwise a callsite first hit on another test thread could cache `never`
/// over a mock subscriber's interest.
static DISPATCHERS: LazyLock<[Dispatch; 2]> =
    LazyLock::new(|| [(); 2].map(|()| Dispatch::new(NoSubscriber::default())));

/// How a mock process behaves. A value rather than a type so that tests share
/// instantiations of [`run`], as coverage is reported for its best covered instantiation.
#[derive(Clone, Copy)]
enum Behavior {
    /// Exits with a raw wait status.
    Exit(i32),
    Hang,
    SpawnFails,
    WaitFails,
    /// Yields once, then exits with a raw wait status.
    YieldExit(i32),
}

/// Mock process.
struct Mock(Behavior);

impl Mock {
    /// Spawns a mock process behaving as `behavior`.
    fn spawn(behavior: Behavior) -> io::Result<Self> {
        match behavior {
            SpawnFails => Err(io::Error::other("spawn")),
            _ => Ok(Self(behavior)),
        }
    }
}

impl Instance for Mock {
    async fn wait(self) -> io::Result<ExitStatus> {
        match self.0 {
            Exit(raw) => Ok(ExitStatus::from_raw(raw)),
            Hang => future::pending().await,
            SpawnFails => unreachable!("spawn fails"),
            WaitFails => Err(io::Error::other("wait")),
            YieldExit(raw) => {
                task::yield_now().await;
                Ok(ExitStatus::from_raw(raw))
            }
        }
    }
}

impl Daemon for Mock {
    fn wait(self) -> impl Future<Output = io::Result<ExitStatus>> + Send {
        Instance::wait(self)
    }
}

/// VMM spawning a [`Mock`] behaving as its field.
struct MockVmm(Behavior);

impl Vmm for MockVmm {
    type Instance = Mock;

    fn spawn(&self, _: sandbox_vmm::Config) -> io::Result<Mock> {
        Mock::spawn(self.0)
    }
}

/// VMM recording the config it spawns, then exiting successfully.
#[derive(Default)]
struct RecordingVmm(OnceCell<sandbox_vmm::Config>);

impl Vmm for RecordingVmm {
    type Instance = Mock;

    fn spawn(&self, config: sandbox_vmm::Config) -> io::Result<Mock> {
        let _ = self.0.set(config);
        Ok(Mock(Exit(0)))
    }
}

/// Virtiofs spawning [`Mock`]s behaving as mapped from their shared directory, writing their
/// mode to the VMM end of their socket. Emits a `spawned` event.
struct MockVirtiofs(HashMap<PathBuf, Behavior>);

impl MockVirtiofs {
    fn new(daemons: &[(&str, Behavior)]) -> Self {
        Self(
            daemons
                .iter()
                .map(|&(path, behavior)| (path.into(), behavior))
                .collect(),
        )
    }
}

impl Virtiofs for MockVirtiofs {
    type Daemon = Mock;

    #[expect(clippy::unwrap_in_result, reason = "`?` would add uncovered regions")]
    fn spawn(&self, config: sandbox_virtiofs::Config) -> io::Result<Mock> {
        let mock = Mock::spawn(self.0[&config.shared_dir])?;
        tracing::info!("spawned");
        let mode = if config.readonly { "ro" } else { "rw" };
        let (mut stream, _) = config.listener.accept().unwrap();
        stream.write_all(mode.as_bytes()).unwrap();
        Ok(mock)
    }
}

/// Sockets creating real pairs, unless failing.
struct MockSockets {
    fails: bool,
}

impl Sockets for MockSockets {
    fn listener_pair(&self) -> io::Result<(UnixListener, UnixStream)> {
        if self.fails {
            Err(io::Error::other("sockets"))
        } else {
            UnixSockets.listener_pair()
        }
    }
}

/// Reads the mode written by [`MockVirtiofs`] to the VMM end of a share's socket.
fn mode(fd: OwnedFd) -> String {
    let mut mode = String::new();
    UnixStream::from(fd).read_to_string(&mut mode).unwrap();
    mode
}

/// Parses `extra` arguments. Forces [`DISPATCHERS`], so call it before emitting anything.
fn args(extra: &[impl AsRef<str>]) -> Args {
    LazyLock::force(&DISPATCHERS);
    let base = ["sandbox", "--initrd=i", "--kernel=k"];
    let extra = extra.iter().map(AsRef::as_ref);
    Args::try_parse_from(base.into_iter().chain(extra)).expect("valid arguments")
}

/// Runs with an instance behaving as `vmm`, and a share per entry of `daemons`, named and
/// located as its tag, with a daemon behaving as its behavior.
async fn run_mock(vmm: Behavior, daemons: &[(&str, Behavior)]) -> Result<ExitCode, Error> {
    let shares: Vec<_> = daemons
        .iter()
        .map(|(tag, _)| format!("--share=path={tag},tag={tag}"))
        .collect();
    let virtiofs = MockVirtiofs::new(daemons);
    let sockets = MockSockets { fails: false };
    run(args(&shares), &MockVmm(vmm), &virtiofs, &sockets).await
}

#[tokio::test]
async fn returns_instance_exit_code() {
    let code = run_mock(Exit(768), &[]).await.unwrap();
    assert_eq!(code, ExitCode::from(3));
}

#[tokio::test]
async fn spawns_instance_with_config() {
    let vmm = RecordingVmm::default();
    let virtiofs = MockVirtiofs::new(&[("a", Hang), ("b", Hang)]);
    let sockets = MockSockets { fails: false };
    let code = run(args(CONFIG_ARGS), &vmm, &virtiofs, &sockets)
        .await
        .unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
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
    } = vmm.0.into_inner().unwrap();
    let disk = Disk {
        format: Format::Raw,
        id: None,
        path: "d".into(),
        readonly: false,
    };
    let [a, b]: [Share; 2] = shares.try_into().unwrap();
    assert_eq!(cpus, NonZeroUsize::new(2).unwrap());
    assert_eq!(disks, &[disk]);
    assert_eq!(initrd, Path::new("i"));
    assert_eq!(kernel, Path::new("k"));
    assert_eq!(kernel_args, &["a", "b"]);
    assert_eq!(memory_mib, 64);
    assert!(networks.is_empty(), "unexpected networks");
    assert_eq!(qemu, Path::new("q"));
    assert_eq!(a.tag, "a");
    assert_eq!(mode(a.fd), "rw");
    assert_eq!(b.tag, "b");
    assert_eq!(mode(b.fd), "ro");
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
    let code = run_mock(Exit(0), &[("a", Hang)]).await.unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
    handle.assert_finished();
}

#[tokio::test]
async fn ignores_clean_virtiofsd_exit() {
    let code = run_mock(YieldExit(768), &[("a", Exit(0))]).await.unwrap();
    assert_eq!(code, ExitCode::from(3));
}

#[tokio::test]
async fn fails_without_exit_code() {
    let err = run_mock(Exit(4991), &[]).await.unwrap_err();
    let message =
        "instance has no exit code or signal: stopped (not terminated) by signal: 19 (SIGSTOP)";
    assert_eq!(err.to_string(), message);
    assert_matches!(err, Error::NoExitCode(status) if status.into_raw() == 4991);
}

#[tokio::test]
async fn fails_to_spawn_instance() {
    let err = run_mock(SpawnFails, &[]).await.unwrap_err();
    assert_matches!(err, Error::SpawnInstance(e) if e.to_string() == "spawn");
}

#[tokio::test]
async fn fails_to_wait_for_instance() {
    let err = run_mock(WaitFails, &[]).await.unwrap_err();
    assert_matches!(err, Error::WaitInstance(e) if e.to_string() == "wait");
}

#[tokio::test]
async fn fails_to_create_sockets() {
    let args = args(&["--share=path=a,tag=a"]);
    let vmm = MockVmm(Exit(0));
    let virtiofs = MockVirtiofs::new(&[]);
    let sockets = MockSockets { fails: true };
    let err = run(args, &vmm, &virtiofs, &sockets).await.unwrap_err();
    assert_eq!(err.to_string(), "failed to create sockets for share `a`");
    assert_matches!(
        err,
        Error::CreateSockets { tag, source } if tag == "a" && source.to_string() == "sockets"
    );
}

#[tokio::test]
async fn fails_to_spawn_virtiofsd() {
    let err = run_mock(Exit(0), &[("a", SpawnFails)]).await.unwrap_err();
    assert_eq!(err.to_string(), "failed to spawn virtiofsd for share `a`");
    assert_matches!(
        err,
        Error::SpawnVirtiofsd { tag, source } if tag == "a" && source.to_string() == "spawn"
    );
}

#[tokio::test]
async fn fails_on_virtiofsd_failure() {
    let err = run_mock(Hang, &[("a", Exit(256))]).await.unwrap_err();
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
    let daemons = [("a", Exit(0)), ("b", YieldExit(256))];
    let err = run_mock(Hang, &daemons).await.unwrap_err();
    assert_matches!(
        err,
        Error::VirtiofsdFailed { tag, status } if tag == "b" && status.into_raw() == 256
    );
}

#[tokio::test]
async fn fails_to_wait_for_virtiofsd() {
    let err = run_mock(Hang, &[("a", WaitFails)]).await.unwrap_err();
    assert_eq!(err.to_string(), "failed to wait for virtiofsd of share `a`");
    assert_matches!(
        err,
        Error::WaitVirtiofsd { tag, source } if tag == "a" && source.to_string() == "wait"
    );
}
