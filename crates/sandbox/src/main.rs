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
};

use sandbox_net::Netstack;
use tokio::net;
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
    let netstack = Netstack::new(sandbox_net::Config {
        address_v4: NETSTACK_ADDRESS_V4,
        prefix_len_v4: NETSTACK_PREFIX_LEN_V4,
        address_v6: NETSTACK_ADDRESS_V6,
        prefix_len_v6: NETSTACK_PREFIX_LEN_V6,
        mac: NETSTACK_MAC,
        socket,
    });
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
