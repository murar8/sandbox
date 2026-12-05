#![warn(dead_code_pub_in_binary)]

mod args;
mod config;
mod disk;
mod exit_code;
mod options;
mod share;
mod supervise;

use std::{
    collections::HashMap,
    env, error, io, mem,
    net::{Ipv4Addr, Ipv6Addr},
    os::unix::net::{UnixDatagram, UnixListener, UnixStream},
    process::{ExitCode, ExitStatus},
    time::Duration,
};

use sandbox_net::{Netstack, tcp};
use tokio::{io::copy_bidirectional, net};
use tracing_subscriber::fmt;

use crate::{args::Args, share::Share};

/// IPv4 address of the network stack on the guest's link, in the non-globally-routed RFC 7335 range.
const NETSTACK_ADDRESS_V4: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 2);
/// Prefix length of the guest's IPv4 link subnet.
const NETSTACK_PREFIX_LEN_V4: u8 = 31;

/// IPv6 address of the network stack on the guest's link, in a random RFC 4193 ULA prefix.
const NETSTACK_ADDRESS_V6: Ipv6Addr = Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 2);
/// Prefix length of the guest's IPv6 link subnet.
const NETSTACK_PREFIX_LEN_V6: u8 = 127;

/// MAC address of the network stack on the guest's link, locally administered.
const NETSTACK_MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 1];

/// Size of each guest TCP connection's receive and send buffers.
const NETSTACK_TCP_BUFFER_SIZE_BYTES: usize = 64 * 1024;
/// How long a guest TCP connection may go without hearing from the guest before it is reset.
const NETSTACK_TCP_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Interval of probes keeping idle guest TCP connections alive.
const NETSTACK_TCP_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(30);
/// Maximum concurrent guest TCP connections, bounding netstack memory to 128 MiB.
const NETSTACK_TCP_MAX_SOCKETS: usize = 1024;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("failed to create sockets for network stack")]
    CreateNetstackSockets(#[source] io::Error),
    #[error("failed to create sockets for share `{tag}`")]
    CreateShareSockets { tag: String, source: io::Error },
    #[error("network stack failed")]
    NetstackFailed(#[source] io::Error),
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

#[tokio::main]
async fn main() -> ExitCode {
    fmt().with_writer(io::stderr).init();
    let args = Args::try_parse_from(env::args_os()).unwrap_or_else(|e| e.exit());
    match run(args).await {
        Ok(code) => code,
        Err(err) => {
            let err: &dyn error::Error = &err;
            tracing::error!(error = err);
            ExitCode::FAILURE
        }
    }
}

async fn run(mut args: Args) -> Result<ExitCode, Error> {
    let (socket, vmm_socket) = datagram_pair().map_err(Error::CreateNetstackSockets)?;
    let (netstack, tcp_listener) = Netstack::new(sandbox_net::Config {
        address_v4: NETSTACK_ADDRESS_V4,
        prefix_len_v4: NETSTACK_PREFIX_LEN_V4,
        address_v6: NETSTACK_ADDRESS_V6,
        prefix_len_v6: NETSTACK_PREFIX_LEN_V6,
        mac: NETSTACK_MAC,
        socket,
        tcp: tcp::Config {
            buffer_size_bytes: NETSTACK_TCP_BUFFER_SIZE_BYTES,
            idle_timeout: NETSTACK_TCP_IDLE_TIMEOUT,
            keep_alive_interval: NETSTACK_TCP_KEEP_ALIVE_INTERVAL,
            max_sockets: NETSTACK_TCP_MAX_SOCKETS,
        },
    });
    tokio::spawn(forward(tcp_listener));
    let networks = vec![sandbox_vmm::Network {
        fd: vmm_socket.into(),
    }];
    let mut vmm_shares = vec![];
    let mut daemons = HashMap::new();
    for share in mem::take(&mut args.shares) {
        let (listener, stream) = create_share_sockets(&share)?;
        let daemon = spawn_virtiofsd(&share, listener)?;
        let tag = share.tag.clone();
        let fd = stream.into();
        vmm_shares.push(sandbox_vmm::Share { fd, tag });
        daemons.insert(share.tag, daemon);
    }
    let config = config::vmm(args, networks, vmm_shares);
    let instance = sandbox_vmm::spawn(config).map_err(Error::SpawnInstance)?;
    supervise::supervise(instance, netstack.run(), daemons).await
}

/// Forwards every guest connection straight to its destination.
// TODO: Route through the credential-injecting proxy instead.
async fn forward(mut listener: tcp::Listener) {
    while let Some(mut stream) = listener.accept().await {
        tokio::spawn(async move {
            if let Err(err) = forward_connection(&mut stream).await {
                tracing::debug!(dst = %stream.local_addr(), error = %err, "failed to forward connection");
                stream.abort();
            }
        });
    }
}

async fn forward_connection(stream: &mut tcp::Stream) -> io::Result<(u64, u64)> {
    let mut upstream = net::TcpStream::connect(stream.local_addr()).await?;
    copy_bidirectional(stream, &mut upstream).await
}

fn create_share_sockets(share: &Share) -> Result<(UnixListener, UnixStream), Error> {
    listener_pair().map_err(|source| Error::CreateShareSockets {
        tag: share.tag.clone(),
        source,
    })
}

/// Creates a listener with a stream connected to it. Removes the socket file before returning.
fn listener_pair() -> io::Result<(UnixListener, UnixStream)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("socket");
    let listener = UnixListener::bind(&path)?;
    let stream = UnixStream::connect(path)?;
    dir.close()?;
    Ok((listener, stream))
}

/// Creates a connected datagram pair, only the first end nonblocking and registered with tokio.
fn datagram_pair() -> io::Result<(net::UnixDatagram, UnixDatagram)> {
    let (socket, vmm_socket) = UnixDatagram::pair()?;
    socket.set_nonblocking(true)?;
    let socket = net::UnixDatagram::from_std(socket)?;
    Ok((socket, vmm_socket))
}

#[tracing::instrument(name = "virtiofsd", skip_all, fields(tag = %share.tag))]
fn spawn_virtiofsd(
    share: &Share,
    listener: UnixListener,
) -> Result<impl Future<Output = io::Result<ExitStatus>> + use<>, Error> {
    sandbox_virtiofs::spawn(config::virtiofsd(share, listener)).map_err(|source| {
        Error::SpawnVirtiofsd {
            tag: share.tag.clone(),
            source,
        }
    })
}
