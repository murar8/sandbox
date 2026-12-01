use std::{net::Ipv4Addr, os::unix::net::UnixDatagram};

use smoltcp::wire::{
    ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol,
    EthernetRepr,
};
use tokio::net;

use super::{Config, Netstack};

const GUEST: Host = Host {
    address: Ipv4Addr::new(10, 0, 2, 15),
    mac: EthernetAddress([2, 0, 0, 0, 0, 2]),
};

const NETSTACK: Host = Host {
    address: Ipv4Addr::new(10, 0, 2, 2),
    mac: EthernetAddress([2, 0, 0, 0, 0, 1]),
};

/// An endpoint on the guest's link.
struct Host {
    address: Ipv4Addr,
    mac: EthernetAddress,
}

/// Creates a netstack, returning it with the guest's end of its socket.
fn netstack() -> (Netstack, net::UnixDatagram) {
    let (socket, guest) = UnixDatagram::pair().unwrap();
    let netstack = Netstack::new(Config {
        address: NETSTACK.address,
        mac: NETSTACK.mac.0,
        prefix_len: 24,
        socket,
    });
    guest.set_nonblocking(true).unwrap();
    let datagram = net::UnixDatagram::from_std(guest);
    (netstack.unwrap(), datagram.unwrap())
}

/// Builds a frame from `from` to `to`, its `len`-byte payload written by `emit`.
fn frame<F>(from: &Host, to: &Host, ethertype: EthernetProtocol, len: usize, emit: F) -> Vec<u8>
where
    F: FnOnce(&mut [u8]),
{
    let mut buffer = vec![0; EthernetFrame::<&[u8]>::buffer_len(len)];
    let mut frame = EthernetFrame::new_unchecked(&mut buffer);
    let repr = EthernetRepr {
        src_addr: from.mac,
        dst_addr: to.mac,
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
        source_protocol_addr: from.address,
        target_hardware_addr: to.mac,
        target_protocol_addr: to.address,
    };
    let len = repr.buffer_len();
    frame(from, to, EthernetProtocol::Arp, len, |payload| {
        repr.emit(&mut ArpPacket::new_unchecked(payload));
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
async fn stops_on_guest_close() {
    let (netstack, guest) = netstack();
    // The close is only noticed on send, so give the netstack something to answer.
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    drop(guest);
    netstack.run().await.unwrap();
}
