use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use smoltcp::{
    phy::ChecksumCapabilities,
    time::{self, Instant},
    wire::{
        ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol,
        EthernetRepr, Icmpv6Packet, Icmpv6Repr, IpProtocol, Ipv4Cidr, Ipv4Packet, Ipv4Repr,
        Ipv6Cidr, Ipv6Packet, Ipv6Repr, NdiscRepr, TcpControl, TcpPacket, TcpRepr, TcpSeqNumber,
    },
};
use tokio::io::{self, AsyncReadExt as _, AsyncWriteExt as _};
use tokio_test::{assert_pending, assert_ready, task};

use super::Stack;
use crate::tcp;

const MAC: EthernetAddress = EthernetAddress([2, 0, 0, 0, 0, 1]);
const ADDRESS_V4: Ipv4Cidr = Ipv4Cidr::new(Ipv4Addr::new(192, 0, 0, 2), 31);
const ADDRESS_V6: Ipv6Cidr =
    Ipv6Cidr::new(Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 2), 127);

const GUEST_MAC: EthernetAddress = EthernetAddress([2, 0, 0, 0, 0, 2]);
const GUEST_V4: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 3);
const GUEST_V6: Ipv6Addr = Ipv6Addr::new(0xfd57, 0xba8a, 0x702f, 0, 0, 0, 0, 3);

/// A destination of guest TCP connections.
const DESTINATION: Ipv4Addr = Ipv4Addr::new(1, 2, 3, 4);
/// An IPv6 destination of guest TCP connections.
const DESTINATION_V6: Ipv6Addr = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);

/// A Hop-by-Hop header: next header TCP, length 0, then a `PadN` option filling its 8 bytes.
const HOP_BY_HOP: [u8; 8] = [6, 0, 1, 4, 0, 0, 0, 0];

/// Initial sequence number of the guest's connections.
const GUEST_ISN: TcpSeqNumber = TcpSeqNumber(1000);
/// Sequence number of the guest's first byte after its SYN.
const GUEST_SEQ: TcpSeqNumber = TcpSeqNumber(GUEST_ISN.0 + 1);

/// TCP settings with a single socket.
const TCP: tcp::Config = tcp::Config {
    buffer_size_bytes: 1024,
    idle_timeout: Duration::from_secs(2),
    keep_alive_interval: Duration::from_secs(1),
    max_sockets: 1,
};

/// Creates a network stack at `Instant::ZERO`, and its listener.
fn stack(tcp: tcp::Config) -> (Stack, tcp::Listener) {
    Stack::new(
        MAC,
        [ADDRESS_V4.into(), ADDRESS_V6.into()],
        tcp,
        Instant::ZERO,
    )
}

/// Polls the network stack at `now` like the runner, again while due, returning its frame for the
/// guest, if any.
fn poll(stack: &mut Stack, now: Instant) -> Option<Vec<u8>> {
    let mut attempts = 0..10;
    loop {
        // Bounded, so a network stack staying due fails instead of hanging.
        assert!(
            attempts.next().is_some(),
            "network stack should stop being due"
        );
        stack.poll(now);
        if let Some(frame) = stack.transmit() {
            let frame = frame.to_vec();
            stack.clear_tx();
            return Some(frame);
        }
        if stack.poll_delay(now) != Some(time::Duration::ZERO) {
            return None;
        }
    }
}

/// Hands a frame from the guest to the network stack at `now`, returning its reply, if any.
fn send(stack: &mut Stack, frame: &[u8], now: Instant) -> Option<Vec<u8>> {
    stack.receive(&mut frame.to_vec());
    poll(stack, now)
}

/// Builds a frame from the guest to the network stack, its `len`-byte payload written by `emit`.
fn frame<F>(ethertype: EthernetProtocol, len: usize, emit: F) -> Vec<u8>
where
    F: FnOnce(&mut [u8]),
{
    let mut buffer = vec![0; EthernetFrame::<&[u8]>::buffer_len(len)];
    let mut frame = EthernetFrame::new_unchecked(&mut buffer);
    let repr = EthernetRepr {
        src_addr: GUEST_MAC,
        dst_addr: MAC,
        ethertype,
    };
    repr.emit(&mut frame);
    emit(frame.payload_mut());
    buffer
}

/// Builds the guest's ARP request for the network stack's IPv4 address.
fn arp_request() -> Vec<u8> {
    let repr = ArpRepr::EthernetIpv4 {
        operation: ArpOperation::Request,
        source_hardware_addr: GUEST_MAC,
        source_protocol_addr: GUEST_V4,
        target_hardware_addr: MAC,
        target_protocol_addr: ADDRESS_V4.address(),
    };
    frame(EthernetProtocol::Arp, repr.buffer_len(), |payload| {
        repr.emit(&mut ArpPacket::new_unchecked(payload));
    })
}

/// Builds the guest's NDP neighbor solicitation for the network stack's IPv6 address.
fn neighbor_solicit() -> Vec<u8> {
    let icmp_repr = Icmpv6Repr::Ndisc(NdiscRepr::NeighborSolicit {
        target_addr: ADDRESS_V6.address(),
        lladdr: Some(GUEST_MAC.into()),
    });
    let ip_repr = Ipv6Repr {
        src_addr: GUEST_V6,
        dst_addr: ADDRESS_V6.address(),
        next_header: IpProtocol::Icmpv6,
        payload_len: icmp_repr.buffer_len(),
        hop_limit: 0xff,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(EthernetProtocol::Ipv6, len, |payload| {
        let mut packet = Ipv6Packet::new_unchecked(payload);
        ip_repr.emit(&mut packet);
        let mut icmp = Icmpv6Packet::new_unchecked(packet.payload_mut());
        let caps = ChecksumCapabilities::default();
        icmp_repr.emit(&GUEST_V6, &ADDRESS_V6.address(), &mut icmp, &caps);
    })
}

/// Builds a TCP over IPv4 frame from the guest to `DESTINATION`.
fn tcp_v4(repr: &TcpRepr) -> Vec<u8> {
    tcp_v4_to(DESTINATION, repr)
}

/// Builds a TCP over IPv4 frame from the guest to `dst_addr`, not `DESTINATION`.
fn tcp_v4_to(dst_addr: Ipv4Addr, repr: &TcpRepr) -> Vec<u8> {
    let ip_repr = Ipv4Repr {
        src_addr: GUEST_V4,
        dst_addr,
        next_header: IpProtocol::Tcp,
        payload_len: repr.buffer_len(),
        hop_limit: 64,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(EthernetProtocol::Ipv4, len, |payload| {
        let mut packet = Ipv4Packet::new_unchecked(payload);
        let caps = ChecksumCapabilities::default();
        ip_repr.emit(&mut packet, &caps);
        let mut tcp_packet = TcpPacket::new_unchecked(packet.payload_mut());
        repr.emit(&mut tcp_packet, &GUEST_V4.into(), &dst_addr.into(), &caps);
    })
}

/// Builds a TCP over IPv6 frame from the guest to `DESTINATION_V6`, behind `hop_by_hop` unless
/// empty.
fn tcp_v6(hop_by_hop: &[u8], repr: &TcpRepr) -> Vec<u8> {
    let next_header = if hop_by_hop.is_empty() {
        IpProtocol::Tcp
    } else {
        IpProtocol::HopByHop
    };
    let ip_repr = Ipv6Repr {
        src_addr: GUEST_V6,
        dst_addr: DESTINATION_V6,
        next_header,
        payload_len: hop_by_hop.len().strict_add(repr.buffer_len()),
        hop_limit: 64,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(EthernetProtocol::Ipv6, len, |payload| {
        let mut packet = Ipv6Packet::new_unchecked(payload);
        ip_repr.emit(&mut packet);
        let (header, segment) = packet.payload_mut().split_at_mut(hop_by_hop.len());
        header.copy_from_slice(hop_by_hop);
        let mut tcp_packet = TcpPacket::new_unchecked(segment);
        let caps = ChecksumCapabilities::default();
        repr.emit(
            &mut tcp_packet,
            &GUEST_V6.into(),
            &DESTINATION_V6.into(),
            &caps,
        );
    })
}

/// Builds a guest TCP segment from port 49152 to port 80, without options or payload.
fn tcp_repr(
    control: TcpControl,
    seq_number: TcpSeqNumber,
    ack_number: Option<TcpSeqNumber>,
) -> TcpRepr<'static> {
    TcpRepr {
        src_port: 49152,
        dst_port: 80,
        control,
        seq_number,
        ack_number,
        window_len: 64240,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: &[],
    }
}

/// Builds a guest segment carrying `payload`, from port 49152 to port 80.
fn data_segment(seq_number: TcpSeqNumber, ack_number: TcpSeqNumber, payload: &[u8]) -> TcpRepr<'_> {
    TcpRepr {
        payload,
        ..tcp_repr(TcpControl::Psh, seq_number, Some(ack_number))
    }
}

/// Builds a guest SYN from `src_port` to port 80.
fn syn(src_port: u16) -> TcpRepr<'static> {
    TcpRepr {
        src_port,
        ..tcp_repr(TcpControl::Syn, GUEST_ISN, None)
    }
}

/// Lets the network stack learn the guest's MAC, which it only does from ARP.
fn learn_mac_v4(stack: &mut Stack) {
    send(stack, &arp_request(), Instant::ZERO).unwrap();
}

/// Lets the network stack learn the guest's MAC over IPv6, which it only does from NDP.
fn learn_mac_v6(stack: &mut Stack) {
    send(stack, &neighbor_solicit(), Instant::ZERO).unwrap();
}

/// Sends the guest's SYN from port 49152 to `DESTINATION`, returning the reply.
fn send_syn(stack: &mut Stack) -> Vec<u8> {
    learn_mac_v4(stack);
    send(stack, &tcp_v4(&syn(49152)), Instant::ZERO).unwrap()
}

/// Connects the guest to `DESTINATION`, returning its next acknowledgment number.
fn handshake(stack: &mut Stack) -> TcpSeqNumber {
    let syn_ack = send_syn(stack);
    let ack_number = TcpSeqNumber(parse_tcp(&syn_ack).seq_number().0.wrapping_add(1));
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    let reply = send(stack, &tcp_v4(&ack), Instant::ZERO);
    assert_eq!(reply, None);
    ack_number
}

/// Asserts the network stack accepts a new connection at `now`, so the only socket was freed.
fn assert_socket_freed(stack: &mut Stack, now: Instant) {
    let reply = send(stack, &tcp_v4(&syn(49153)), now).unwrap();
    let segment = parse_tcp(&reply);
    assert!(segment.syn() && segment.ack());
    assert_eq!(segment.dst_port(), 49153);
}

/// Parses the TCP segment of an IPv4 frame from the network stack.
fn parse_tcp(frame: &[u8]) -> TcpPacket<&[u8]> {
    TcpPacket::new_checked(parse_ipv4(frame).payload()).unwrap()
}

/// Parses the IPv4 packet of a frame from the network stack.
fn parse_ipv4(frame: &[u8]) -> Ipv4Packet<&[u8]> {
    let frame = EthernetFrame::new_checked(frame).unwrap();
    Ipv4Packet::new_checked(frame.payload()).unwrap()
}

/// Parses the TCP segment of an IPv6 frame from the network stack.
fn parse_tcp_v6(frame: &[u8]) -> TcpPacket<&[u8]> {
    let frame = EthernetFrame::new_checked(frame).unwrap();
    let packet = Ipv6Packet::new_checked(frame.payload()).unwrap();
    TcpPacket::new_checked(packet.payload()).unwrap()
}

#[test]
fn idles_without_timers() {
    let (mut stack, _listener) = stack(TCP);
    stack.poll(Instant::ZERO);
    assert_eq!(stack.poll_delay(Instant::ZERO), None);
}

#[test]
fn answers_syn() {
    let (mut stack, _listener) = stack(TCP);
    // The network stack picks its own sequence number, so parse the reply instead of rebuilding it.
    let reply = send_syn(&mut stack);
    assert_eq!(parse_ipv4(&reply).src_addr(), DESTINATION);
    let segment = parse_tcp(&reply);
    assert_eq!(segment.src_port(), 80);
    assert!(segment.syn() && segment.ack());
    assert_eq!(segment.ack_number(), GUEST_SEQ);
}

#[test]
fn wakes_on_stream_drop() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let mut changed = task::spawn(stack.changed());
    assert_pending!(changed.poll());
    drop(stream);
    assert!(changed.is_woken());
    assert_ready!(changed.poll());
}

#[test]
fn accepts_connection() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    assert_eq!(stream.local_addr(), SocketAddr::from((DESTINATION, 80)));
}

#[test]
fn reads_from_guest() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let data = tcp_v4(&data_segment(GUEST_SEQ, ack_number, b"hello"));
    send(&mut stack, &data, Instant::ZERO);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let mut buffer = [0; 5];
    assert_ready!(task::spawn(stream.read_exact(&mut buffer)).poll()).unwrap();
    assert_eq!(&buffer, b"hello");
}

#[test]
fn writes_to_guest() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let written = assert_ready!(task::spawn(stream.write(b"hello")).poll());
    assert_eq!(written.unwrap(), 5);
    assert_ready!(task::spawn(stream.flush()).poll()).unwrap();
    let reply = poll(&mut stack, Instant::ZERO).unwrap();
    let segment = parse_tcp(&reply);
    assert_eq!(segment.seq_number(), ack_number);
    assert_eq!(segment.payload(), b"hello");
}

#[test]
fn writes_zero_length_buffer() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let written = assert_ready!(task::spawn(stream.write(&[])).poll());
    assert_eq!(written.unwrap(), 0);
}

#[test]
fn waits_to_write_when_buffer_full() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let written = assert_ready!(task::spawn(stream.write(&[0; 1024])).poll());
    assert_eq!(written.unwrap(), 1024);
    let mut write = task::spawn(stream.write(b"!"));
    assert_pending!(write.poll());
    let reply = poll(&mut stack, Instant::ZERO).unwrap();
    let segment = parse_tcp(&reply);
    assert_pending!(write.poll());
    let ack_number = Some(segment.seq_number() + segment.payload().len());
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, ack_number);
    send(&mut stack, &tcp_v4(&ack), Instant::ZERO);
    assert!(write.is_woken());
    assert_eq!(assert_ready!(write.poll()).unwrap(), 1);
}

#[test]
fn waits_to_read() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let mut buffer = [0; 5];
    let mut read = task::spawn(stream.read(&mut buffer));
    assert_pending!(read.poll());
    let data = tcp_v4(&data_segment(GUEST_SEQ, ack_number, b"hello"));
    send(&mut stack, &data, Instant::ZERO);
    assert!(read.is_woken());
    assert_eq!(assert_ready!(read.poll()).unwrap(), 5);
    drop(read);
    assert_eq!(&buffer, b"hello");
}

#[test]
fn accepts_fin_before_ack() {
    let (mut stack, mut listener) = stack(TCP);
    let reply = send_syn(&mut stack);
    let ack_number = parse_tcp(&reply).seq_number() + 1;
    // As if the handshake ACK were lost, the guest's next segment carries data and its FIN.
    let fin = TcpRepr {
        payload: b"hello",
        ..tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number))
    };
    send(&mut stack, &tcp_v4(&fin), Instant::ZERO);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let mut buffer = vec![];
    assert_ready!(task::spawn(stream.read_to_end(&mut buffer)).poll()).unwrap();
    assert_eq!(buffer, b"hello");
}

#[test]
fn reads_into_zero_length_buffer() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let read = assert_ready!(task::spawn(stream.read(&mut [])).poll());
    assert_eq!(read.unwrap(), 0);
}

#[test]
fn resets_unclosed_after_drop() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    drop(assert_ready!(task::spawn(listener.accept()).poll()).unwrap());
    assert!(parse_tcp(&poll(&mut stack, Instant::ZERO).unwrap()).fin());
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number + 1));
    let reply = send(&mut stack, &tcp_v4(&ack), Instant::ZERO);
    assert_eq!(reply, None);
    // Probes stop once the stream drops, so the timeout resets a guest that never sends its FIN.
    let timeout = Instant::ZERO + TCP.idle_timeout.into();
    let before = timeout - time::Duration::from_micros(1);
    assert_eq!(poll(&mut stack, before), None);
    assert!(parse_tcp(&poll(&mut stack, timeout).unwrap()).rst());
    assert_socket_freed(&mut stack, timeout);
}

#[test]
fn resets_on_abort() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    assert_ready!(task::spawn(listener.accept()).poll())
        .unwrap()
        .abort();
    assert!(parse_tcp(&poll(&mut stack, Instant::ZERO).unwrap()).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn resets_on_drop_with_unread_data() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let data = tcp_v4(&data_segment(GUEST_SEQ, ack_number, b"hello"));
    send(&mut stack, &data, Instant::ZERO);
    drop(stream);
    assert!(parse_tcp(&poll(&mut stack, Instant::ZERO).unwrap()).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn resets_on_data_after_drop() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    drop(assert_ready!(task::spawn(listener.accept()).poll()).unwrap());
    assert!(parse_tcp(&poll(&mut stack, Instant::ZERO).unwrap()).fin());
    let data = data_segment(GUEST_SEQ, ack_number + 1, b"hello");
    let reply = send(&mut stack, &tcp_v4(&data), Instant::ZERO).unwrap();
    assert!(parse_tcp(&reply).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn shuts_down_writes() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    assert_ready!(task::spawn(stream.write_all(b"hello")).poll()).unwrap();
    let written = poll(&mut stack, Instant::ZERO).unwrap();
    assert_eq!(parse_tcp(&written).payload(), b"hello");
    assert_ready!(task::spawn(stream.shutdown()).poll()).unwrap();
    let write = assert_ready!(task::spawn(stream.write(b"!")).poll());
    assert_eq!(write.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    let reply = poll(&mut stack, Instant::ZERO).unwrap();
    let segment = parse_tcp(&reply);
    assert!(segment.fin());
    assert_eq!(segment.seq_number(), ack_number + 5);
    // The guest may still send after the FIN.
    let data = data_segment(GUEST_SEQ, ack_number + 6, b"world");
    send(&mut stack, &tcp_v4(&data), Instant::ZERO);
    let mut buffer = [0; 5];
    assert_ready!(task::spawn(stream.read_exact(&mut buffer)).poll()).unwrap();
    assert_eq!(&buffer, b"world");
}

#[test]
fn resets_on_guest_rst() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let rst = tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(ack_number));
    let reply = send(&mut stack, &tcp_v4(&rst), Instant::ZERO);
    assert_eq!(reply, None);
    let read = assert_ready!(task::spawn(stream.read(&mut [0; 1])).poll());
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    let write = assert_ready!(task::spawn(stream.write(b"!")).poll());
    assert_eq!(write.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    drop(stream);
    assert_eq!(poll(&mut stack, Instant::ZERO), None);
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn frees_socket_after_close() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    drop(assert_ready!(task::spawn(listener.accept()).poll()).unwrap());
    assert!(parse_tcp(&poll(&mut stack, Instant::ZERO).unwrap()).fin());
    let guest_fin = tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number + 1));
    let fin = tcp_v4(&guest_fin);
    let reply = send(&mut stack, &fin, Instant::ZERO).unwrap();
    let ack = parse_tcp(&reply);
    assert!(ack.ack() && !ack.rst());
    assert_eq!(ack.ack_number(), GUEST_SEQ + 1);
    // Freed without waiting out TIME-WAIT, so a retransmitted FIN gets a RST.
    let rst = send(&mut stack, &fin, Instant::ZERO).unwrap();
    assert!(parse_tcp(&rst).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn fails_streams_after_stack_drop() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let (mut reader, mut writer) = io::split(stream);
    let written = assert_ready!(task::spawn(writer.write(&[0; 1024])).poll());
    assert_eq!(written.unwrap(), 1024);
    let mut buffer = [0; 1];
    let mut read = task::spawn(reader.read(&mut buffer));
    let mut write = task::spawn(writer.write(b"!"));
    assert_pending!(read.poll());
    assert_pending!(write.poll());
    drop(stack);
    assert!(read.is_woken() && write.is_woken());
    let read = assert_ready!(read.poll());
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    let write = assert_ready!(write.poll());
    assert_eq!(write.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}

#[test]
fn resets_over_socket_limit() {
    let (mut stack, _listener) = stack(TCP);
    handshake(&mut stack);
    let syn = tcp_v4(&syn(49153));
    let reply = send(&mut stack, &syn, Instant::ZERO).unwrap();
    assert!(parse_tcp(&reply).rst());
}

#[test]
fn frees_socket_on_timeout() {
    let (mut stack, _listener) = stack(TCP);
    send_syn(&mut stack);
    // Left unacknowledged, the handshake times out, resetting and freeing the only socket.
    let timeout = Instant::ZERO + TCP.idle_timeout.into();
    let before = timeout - time::Duration::from_micros(1);
    assert!(!parse_tcp(&poll(&mut stack, before).unwrap()).rst());
    assert!(parse_tcp(&poll(&mut stack, timeout).unwrap()).rst());
    assert_socket_freed(&mut stack, timeout);
}

#[test]
fn keeps_idle_connection_alive() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let _stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let ack = tcp_v4(&tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number)));
    // Answering probes keeps the connection alive well past the timeout.
    let mut now = Instant::ZERO;
    for _ in 0..3 {
        now += TCP.keep_alive_interval.into();
        assert!(!parse_tcp(&poll(&mut stack, now).unwrap()).rst());
        send(&mut stack, &ack, now);
    }
}

#[test]
fn resets_silent_connection() {
    let (mut stack, mut listener) = stack(TCP);
    handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    // Leaves the keep-alive probe unanswered until the timeout resets the connection.
    let probe_at = Instant::ZERO + TCP.keep_alive_interval.into();
    assert!(!parse_tcp(&poll(&mut stack, probe_at).unwrap()).rst());
    let timeout = Instant::ZERO + TCP.idle_timeout.into();
    assert!(parse_tcp(&poll(&mut stack, timeout).unwrap()).rst());
    let read = assert_ready!(task::spawn(stream.read(&mut [0; 1])).poll());
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    drop(stream);
    assert_eq!(poll(&mut stack, timeout), None);
    assert_socket_freed(&mut stack, timeout);
}

#[test]
fn answers_syn_behind_hop_by_hop() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v6(&mut stack);
    let request = tcp_v6(&HOP_BY_HOP, &syn(49152));
    let reply = send(&mut stack, &request, Instant::ZERO).unwrap();
    let segment = parse_tcp_v6(&reply);
    assert!(segment.syn() && segment.ack());
}

#[test]
fn accepts_ipv6_connection() {
    let (mut stack, mut listener) = stack(TCP);
    learn_mac_v6(&mut stack);
    let reply = send(&mut stack, &tcp_v6(&[], &syn(49152)), Instant::ZERO).unwrap();
    let ack_number = parse_tcp_v6(&reply).seq_number() + 1;
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    assert_eq!(send(&mut stack, &tcp_v6(&[], &ack), Instant::ZERO), None);
    let stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    assert_eq!(stream.local_addr(), SocketAddr::from((DESTINATION_V6, 80)));
}

#[test]
fn frees_socket_on_handshake_rst() {
    let (mut stack, mut listener) = stack(TCP);
    let syn_ack = send_syn(&mut stack);
    let ack_number = parse_tcp(&syn_ack).seq_number() + 1;
    let rst = tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(ack_number));
    let reply = send(&mut stack, &tcp_v4(&rst), Instant::ZERO);
    assert_eq!(reply, None);
    assert_socket_freed(&mut stack, Instant::ZERO);
    assert_pending!(task::spawn(listener.accept()).poll());
}

#[test]
fn ignores_retransmitted_syn() {
    let (mut stack, mut listener) = stack(tcp::Config {
        max_sockets: 2,
        ..TCP
    });
    learn_mac_v4(&mut stack);
    let first_syn = tcp_v4(&syn(49153));
    let first_syn_ack = send(&mut stack, &first_syn, Instant::ZERO).unwrap();
    let other_ack_number = parse_tcp(&first_syn_ack).seq_number() + 1;
    let retransmission = tcp_v4(&syn(49152));
    let syn_ack = send(&mut stack, &retransmission, Instant::ZERO).unwrap();
    let ack_number = parse_tcp(&syn_ack).seq_number() + 1;
    // Frees the first socket's slot, so a new socket would take it, ahead of the second socket.
    let rst = TcpRepr {
        src_port: 49153,
        ..tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(other_ack_number))
    };
    let reply = send(&mut stack, &tcp_v4(&rst), Instant::ZERO);
    assert_eq!(reply, None);
    send(&mut stack, &retransmission, Instant::ZERO);
    // The second socket drops the retransmission, completing the handshake with the data instead of
    // a new socket answering with its SYN-ACK.
    let data = tcp_v4(&data_segment(GUEST_SEQ, ack_number, b"hello"));
    send(&mut stack, &data, Instant::ZERO);
    let mut buffer = [0; 5];
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    assert_ready!(task::spawn(stream.read_exact(&mut buffer)).poll()).unwrap();
    assert_eq!(&buffer, b"hello");
}

#[test]
fn drops_corrupt_syn() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v4(&mut stack);
    let mut frame = tcp_v4(&syn(49152));
    // Flips the TCP checksum, past the Ethernet and IPv4 headers.
    frame[14 + 20 + 16] ^= 0xff;
    assert_eq!(send(&mut stack, &frame, Instant::ZERO), None);
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn drops_truncated_syn() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v4(&mut stack);
    let mut frame = tcp_v4(&syn(49152));
    // Claims a 60-byte TCP header in the 20-byte segment, past the Ethernet and IPv4 headers.
    frame[14 + 20 + 12] = 0xf0;
    assert_eq!(send(&mut stack, &frame, Instant::ZERO), None);
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn resets_syn_to_broadcast() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v4(&mut stack);
    let request = tcp_v4_to(Ipv4Addr::BROADCAST, &syn(49152));
    let reply = send(&mut stack, &request, Instant::ZERO).unwrap();
    assert!(parse_tcp(&reply).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn drops_syn_to_port_zero() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v4(&mut stack);
    let request = TcpRepr {
        dst_port: 0,
        ..syn(49152)
    };
    let reply = send(&mut stack, &tcp_v4(&request), Instant::ZERO);
    assert_eq!(reply, None);
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn resets_guest_syn_ack() {
    let (mut stack, _listener) = stack(TCP);
    learn_mac_v4(&mut stack);
    let syn_ack = tcp_repr(TcpControl::Syn, GUEST_ISN, Some(TcpSeqNumber(2000)));
    let reply = send(&mut stack, &tcp_v4(&syn_ack), Instant::ZERO).unwrap();
    assert!(parse_tcp(&reply).rst());
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn closes_connection_without_listener() {
    let (mut stack, listener) = stack(TCP);
    drop(listener);
    let reply = send_syn(&mut stack);
    let ack_number = parse_tcp(&reply).seq_number() + 1;
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    let server_fin = send(&mut stack, &tcp_v4(&ack), Instant::ZERO).unwrap();
    assert!(parse_tcp(&server_fin).fin());
    let guest_fin = tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number + 1));
    let fin_ack = send(&mut stack, &tcp_v4(&guest_fin), Instant::ZERO).unwrap();
    assert_eq!(parse_tcp(&fin_ack).ack_number(), GUEST_SEQ + 1);
    assert_socket_freed(&mut stack, Instant::ZERO);
}

#[test]
fn stops_accepting_after_stack_drop() {
    let (stack, mut listener) = stack(TCP);
    drop(stack);
    assert!(assert_ready!(task::spawn(listener.accept()).poll()).is_none());
}

#[test]
#[should_panic(expected = "keep_alive_interval should be shorter than idle_timeout")]
fn rejects_keep_alive_not_shorter_than_idle_timeout() {
    stack(tcp::Config {
        keep_alive_interval: TCP.idle_timeout,
        ..TCP
    });
}

#[test]
fn sends_window_update_after_read() {
    let (mut stack, mut listener) = stack(TCP);
    let ack_number = handshake(&mut stack);
    let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
    let data = tcp_v4(&data_segment(GUEST_SEQ, ack_number, &[0; 1024]));
    // The ACK is delayed.
    assert_eq!(send(&mut stack, &data, Instant::ZERO), None);
    let ack_at = Instant::ZERO + stack.poll_delay(Instant::ZERO).unwrap();
    let reply = poll(&mut stack, ack_at).unwrap();
    let ack = parse_tcp(&reply);
    assert_eq!(ack.ack_number(), GUEST_SEQ + 1024);
    assert_eq!(ack.window_len(), 0);
    assert_ready!(task::spawn(stream.read_exact(&mut [0; 1024])).poll()).unwrap();
    let update = poll(&mut stack, ack_at).unwrap();
    assert_eq!(parse_tcp(&update).window_len(), 1024);
}

#[test]
fn isolates_concurrent_connections() {
    let (mut stack, mut listener) = stack(tcp::Config {
        max_sockets: 2,
        ..TCP
    });
    learn_mac_v4(&mut stack);
    let connections = [(49152, b"a"), (49153, b"b")];
    for (src_port, data) in connections {
        let syn = tcp_v4(&syn(src_port));
        let reply = send(&mut stack, &syn, Instant::ZERO);
        let ack_number = parse_tcp(&reply.unwrap()).seq_number() + 1;
        let segment = TcpRepr {
            src_port,
            ..data_segment(GUEST_SEQ, ack_number, data)
        };
        send(&mut stack, &tcp_v4(&segment), Instant::ZERO);
    }
    for (dst_port, data) in connections {
        let mut stream = assert_ready!(task::spawn(listener.accept()).poll()).unwrap();
        let mut buffer = [0; 1];
        assert_ready!(task::spawn(stream.read_exact(&mut buffer)).poll()).unwrap();
        assert_eq!(&buffer, data);
        assert_ready!(task::spawn(stream.write_all(&buffer)).poll()).unwrap();
        let reply = poll(&mut stack, Instant::ZERO).unwrap();
        let echo = parse_tcp(&reply);
        assert_eq!(echo.payload(), data);
        assert_eq!(echo.dst_port(), dst_port);
    }
}
