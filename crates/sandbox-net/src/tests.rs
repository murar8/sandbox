use std::net::{Ipv4Addr, Ipv6Addr};

use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol,
        EthernetRepr, Icmpv6Packet, Icmpv6Repr, IpProtocol, Ipv6Packet, Ipv6Repr,
        NdiscNeighborFlags, NdiscRepr,
    },
};
use tokio::net;

use super::{Config, Netstack};

const GUEST: Host = Host {
    address_v4: Ipv4Addr::new(192, 0, 0, 3),
    address_v6: Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 3),
    mac: EthernetAddress([2, 0, 0, 0, 0, 2]),
};

const NETSTACK: Host = Host {
    address_v4: Ipv4Addr::new(192, 0, 0, 2),
    address_v6: Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 2),
    mac: EthernetAddress([2, 0, 0, 0, 0, 1]),
};

/// An endpoint on the guest's link.
struct Host {
    address_v4: Ipv4Addr,
    address_v6: Ipv6Addr,
    mac: EthernetAddress,
}

/// Creates a network stack, returning it with the guest's end of its socket.
fn netstack() -> (Netstack, net::UnixDatagram) {
    let (socket, guest) = net::UnixDatagram::pair().unwrap();
    let config = Config {
        address_v4: NETSTACK.address_v4,
        prefix_len_v4: 31,
        address_v6: NETSTACK.address_v6,
        prefix_len_v6: 127,
        mac: NETSTACK.mac.0,
        socket,
    };
    (Netstack::new(config), guest)
}

/// Builds a frame from `from` to `dst_addr`, its `len`-byte payload written by `emit`.
fn frame<F>(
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

fn arp(operation: ArpOperation, from: &Host, to: &Host) -> Vec<u8> {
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
fn ndisc(from: &Host, dst_addr: Ipv6Addr, dst_mac: EthernetAddress, repr: NdiscRepr) -> Vec<u8> {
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

async fn recv(guest: &net::UnixDatagram) -> Vec<u8> {
    let mut buffer = vec![0; 1514];
    let len = guest.recv(&mut buffer).await.unwrap();
    buffer.truncate(len);
    buffer
}

#[tokio::test]
async fn answers_arp() {
    let (netstack, guest) = netstack();
    let _netstack = tokio::spawn(netstack.run());
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    let arp_reply = arp(ArpOperation::Reply, &NETSTACK, &GUEST);
    assert_eq!(recv(&guest).await, arp_reply);
}

#[tokio::test]
async fn answers_ndp() {
    let (netstack, guest) = netstack();
    let _netstack = tokio::spawn(netstack.run());
    // Solicited-node multicast address of the target, and its Ethernet multicast address.
    let [.., a, b, c] = NETSTACK.address_v6.octets();
    let solicited_node = Ipv6Addr::from([0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, a, b, c]);
    let mac = EthernetAddress([0x33, 0x33, 0xff, a, b, c]);
    let solicit = NdiscRepr::NeighborSolicit {
        target_addr: NETSTACK.address_v6,
        lladdr: Some(GUEST.mac.into()),
    };
    let ndp_request = ndisc(&GUEST, solicited_node, mac, solicit);
    guest.send(&ndp_request).await.unwrap();
    let advert = NdiscRepr::NeighborAdvert {
        flags: NdiscNeighborFlags::SOLICITED,
        target_addr: NETSTACK.address_v6,
        lladdr: Some(NETSTACK.mac.into()),
    };
    let ndp_reply = ndisc(&NETSTACK, GUEST.address_v6, GUEST.mac, advert);
    assert_eq!(recv(&guest).await, ndp_reply);
}

#[tokio::test]
async fn stops_on_guest_close() {
    let (netstack, guest) = netstack();
    // The close is only noticed on send, so give the network stack something to answer.
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    drop(guest);
    netstack.run().await.unwrap();
}
