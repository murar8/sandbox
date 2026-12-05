use std::net::{Ipv4Addr, Ipv6Addr};

use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        EthernetFrame, EthernetProtocol, IpProtocol, IpRepr, Ipv4Packet, Ipv4Repr, Ipv6Packet,
        Ipv6Repr,
    },
};

use super::payload;

const PAYLOAD: &[u8] = b"payload";

const V4: Ipv4Repr = Ipv4Repr {
    src_addr: Ipv4Addr::new(192, 0, 0, 3),
    dst_addr: Ipv4Addr::new(1, 2, 3, 4),
    next_header: IpProtocol::Tcp,
    payload_len: PAYLOAD.len(),
    hop_limit: 64,
};

const V6: Ipv6Repr = Ipv6Repr {
    src_addr: Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 3),
    dst_addr: Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1),
    next_header: IpProtocol::Tcp,
    payload_len: PAYLOAD.len(),
    hop_limit: 64,
};

/// Builds an Ethernet frame carrying `payload`.
fn ethernet(ethertype: EthernetProtocol, payload: &[u8]) -> Vec<u8> {
    let mut buffer = vec![0; EthernetFrame::<&[u8]>::buffer_len(payload.len())];
    let mut frame = EthernetFrame::new_unchecked(&mut buffer);
    frame.set_ethertype(ethertype);
    frame.payload_mut().copy_from_slice(payload);
    buffer
}

/// Builds the IPv4 packet of `V4`, carrying `PAYLOAD`.
fn ipv4() -> Vec<u8> {
    let mut buffer = vec![0; V4.buffer_len().strict_add(PAYLOAD.len())];
    let mut packet = Ipv4Packet::new_unchecked(&mut buffer);
    V4.emit(&mut packet, &ChecksumCapabilities::default());
    packet.payload_mut().copy_from_slice(PAYLOAD);
    buffer
}

/// Builds the IPv6 packet of `repr`, carrying `payload`.
fn ipv6(repr: &Ipv6Repr, payload: &[u8]) -> Vec<u8> {
    let mut buffer = vec![0; repr.buffer_len().strict_add(payload.len())];
    let mut packet = Ipv6Packet::new_unchecked(&mut buffer);
    repr.emit(&mut packet);
    packet.payload_mut().copy_from_slice(payload);
    buffer
}

#[test]
fn parses_ipv4() {
    let frame = ethernet(EthernetProtocol::Ipv4, &ipv4());
    assert_eq!(payload(&frame), Some((IpRepr::Ipv4(V4), PAYLOAD)));
}

#[test]
fn parses_ipv6() {
    let frame = ethernet(EthernetProtocol::Ipv6, &ipv6(&V6, PAYLOAD));
    assert_eq!(payload(&frame), Some((IpRepr::Ipv6(V6), PAYLOAD)));
}

#[test]
fn skips_hop_by_hop() {
    // Next header TCP, length 0, then a PadN option filling the header's 8 bytes.
    let packet = [&[IpProtocol::Tcp.into(), 0, 1, 4, 0, 0, 0, 0], PAYLOAD].concat();
    let repr = Ipv6Repr {
        next_header: IpProtocol::HopByHop,
        payload_len: packet.len(),
        ..V6
    };
    let frame = ethernet(EthernetProtocol::Ipv6, &ipv6(&repr, &packet));
    let parsed = Ipv6Repr {
        next_header: IpProtocol::Tcp,
        ..repr
    };
    assert_eq!(payload(&frame), Some((IpRepr::Ipv6(parsed), PAYLOAD)));
}

#[test]
fn ignores_non_ip() {
    for ethertype in [EthernetProtocol::Arp, EthernetProtocol::Unknown(0x88b5)] {
        assert_eq!(payload(&ethernet(ethertype, &ipv4())), None);
    }
}

#[test]
fn rejects_truncated_ethernet() {
    let frame = ethernet(EthernetProtocol::Ipv4, &ipv4());
    assert_eq!(payload(&frame[..13]), None);
}

#[test]
fn rejects_truncated_ipv4() {
    let frame = ethernet(EthernetProtocol::Ipv4, &ipv4());
    assert_eq!(payload(&frame[..frame.len() - 1]), None);
}

#[test]
fn rejects_corrupt_ipv4() {
    let mut frame = ethernet(EthernetProtocol::Ipv4, &ipv4());
    // Flips the header checksum, past the Ethernet header.
    frame[14 + 10] ^= 0xff;
    assert_eq!(payload(&frame), None);
}

#[test]
fn rejects_truncated_ipv6() {
    let frame = ethernet(EthernetProtocol::Ipv6, &ipv6(&V6, PAYLOAD));
    assert_eq!(payload(&frame[..frame.len() - 1]), None);
}

#[test]
fn rejects_wrong_ipv6_version() {
    let mut frame = ethernet(EthernetProtocol::Ipv6, &ipv6(&V6, PAYLOAD));
    // Sets version 4 in the first nibble, past the Ethernet header.
    frame[14] = 0x40;
    assert_eq!(payload(&frame), None);
}

#[test]
fn rejects_truncated_hop_by_hop() {
    // Claims 16 bytes with length 1, but ends after its first 8.
    let packet = [IpProtocol::Tcp.into(), 1, 1, 4, 0, 0, 0, 0];
    let repr = Ipv6Repr {
        next_header: IpProtocol::HopByHop,
        payload_len: packet.len(),
        ..V6
    };
    let frame = ethernet(EthernetProtocol::Ipv6, &ipv6(&repr, &packet));
    assert_eq!(payload(&frame), None);
}
