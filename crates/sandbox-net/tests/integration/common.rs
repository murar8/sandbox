//! Helpers shared by the network stack's integration tests.

use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use sandbox_net::{Config, Netstack, tcp};
use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol,
        EthernetRepr, Icmpv6Packet, Icmpv6Repr, IpProtocol, Ipv6Packet, Ipv6Repr, NdiscRepr,
    },
};
use tokio::{net, time};

pub const GUEST: Host = Host {
    address_v4: Ipv4Addr::new(192, 0, 0, 3),
    address_v6: Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 3),
    mac: EthernetAddress([2, 0, 0, 0, 0, 2]),
};

pub const NETSTACK: Host = Host {
    address_v4: Ipv4Addr::new(192, 0, 0, 2),
    address_v6: Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 2),
    mac: EthernetAddress([2, 0, 0, 0, 0, 1]),
};

/// TCP settings with a single socket, and timings generous enough for tests not exercising them.
pub const TCP: tcp::Config = tcp::Config {
    buffer_size_bytes: 1024,
    idle_timeout: Duration::from_secs(2),
    keep_alive_interval: Duration::from_secs(1),
    max_sockets: 1,
};

/// How long to wait for a frame, shorter than the timers of `TCP` so frames they send late fail.
const RECV_TIMEOUT: Duration = Duration::from_millis(500);

/// An endpoint on the guest's link.
pub struct Host {
    pub address_v4: Ipv4Addr,
    pub address_v6: Ipv6Addr,
    pub mac: EthernetAddress,
}

/// Builds the network stack's settings, serving the guest NIC behind `socket`.
pub fn config(socket: net::UnixDatagram, tcp: tcp::Config) -> Config {
    Config {
        address_v4: NETSTACK.address_v4,
        prefix_len_v4: 31,
        address_v6: NETSTACK.address_v6,
        prefix_len_v6: 127,
        mac: NETSTACK.mac.0,
        socket,
        tcp,
    }
}

/// Creates a network stack, returning it with its listener and the guest's end of its socket.
pub fn netstack(tcp: tcp::Config) -> (Netstack, tcp::Listener, net::UnixDatagram) {
    let (socket, guest) = net::UnixDatagram::pair().unwrap();
    let (netstack, listener) = Netstack::new(config(socket, tcp));
    (netstack, listener, guest)
}

/// Creates and runs a network stack, returning its listener and the guest's end of its socket.
pub fn spawn_netstack(tcp: tcp::Config) -> (tcp::Listener, net::UnixDatagram) {
    let (netstack, listener, guest) = netstack(tcp);
    tokio::spawn(netstack.run());
    (listener, guest)
}

/// Builds a frame from `from` to `dst_addr`, its `len`-byte payload written by `emit`.
pub fn frame<F>(
    from: &Host,
    dst_addr: EthernetAddress,
    ethertype: EthernetProtocol,
    len: usize,
    emit: F,
) -> Vec<u8>
where
    F: FnOnce(&mut [u8]),
{
    let mut buffer = vec![0; EthernetFrame::<&[u8]>::buffer_len(len)];
    let mut frame = EthernetFrame::new_unchecked(&mut buffer);
    let repr = EthernetRepr {
        src_addr: from.mac,
        dst_addr,
        ethertype,
    };
    repr.emit(&mut frame);
    emit(frame.payload_mut());
    buffer
}

pub fn arp(operation: ArpOperation, from: &Host, to: &Host) -> Vec<u8> {
    let repr = ArpRepr::EthernetIpv4 {
        operation,
        source_hardware_addr: from.mac,
        source_protocol_addr: from.address_v4,
        target_hardware_addr: to.mac,
        target_protocol_addr: to.address_v4,
    };
    let len = repr.buffer_len();
    frame(from, to.mac, EthernetProtocol::Arp, len, |payload| {
        repr.emit(&mut ArpPacket::new_unchecked(payload));
    })
}

/// Builds an NDP frame from `from` to `dst_addr`, sent to `dst_mac`.
pub fn ndisc(
    from: &Host,
    dst_addr: Ipv6Addr,
    dst_mac: EthernetAddress,
    repr: NdiscRepr,
) -> Vec<u8> {
    let icmp_repr = Icmpv6Repr::Ndisc(repr);
    let ip_repr = Ipv6Repr {
        src_addr: from.address_v6,
        dst_addr,
        next_header: IpProtocol::Icmpv6,
        payload_len: icmp_repr.buffer_len(),
        hop_limit: 0xff,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(from, dst_mac, EthernetProtocol::Ipv6, len, |payload| {
        let mut packet = Ipv6Packet::new_unchecked(payload);
        ip_repr.emit(&mut packet);
        let mut icmp = Icmpv6Packet::new_unchecked(packet.payload_mut());
        let caps = ChecksumCapabilities::default();
        icmp_repr.emit(&from.address_v6, &dst_addr, &mut icmp, &caps);
    })
}

/// Receives the next frame from the network stack, failing if it doesn't arrive promptly.
pub async fn recv(guest: &net::UnixDatagram) -> Vec<u8> {
    let mut buffer = vec![0; 1514];
    let received = time::timeout(RECV_TIMEOUT, guest.recv(&mut buffer)).await;
    let len = received.expect("frame should arrive").unwrap();
    buffer.truncate(len);
    buffer
}
