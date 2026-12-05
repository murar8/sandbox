use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use sandbox_net::tcp;
use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        ArpOperation, EthernetFrame, EthernetProtocol, IpProtocol, Ipv4Packet, Ipv4Repr,
        Ipv6Packet, Ipv6Repr, NdiscRepr, TcpControl, TcpPacket, TcpRepr, TcpSeqNumber,
    },
};
use tokio::{
    io::{self, AsyncReadExt as _, AsyncWriteExt as _},
    net,
};
use tokio_test::{assert_pending, assert_ready, task};

use crate::common::{GUEST, NETSTACK, TCP, arp, frame, ndisc, netstack, recv, spawn_netstack};

/// A destination of guest TCP connections.
const DESTINATION: Ipv4Addr = Ipv4Addr::new(1, 2, 3, 4);
/// An IPv6 destination of guest TCP connections.
const DESTINATION_V6: Ipv6Addr = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1);

/// TCP settings with timers short enough for tests to wait them out.
const SHORT_TIMERS: tcp::Config = tcp::Config {
    idle_timeout: Duration::from_millis(250),
    keep_alive_interval: Duration::from_millis(100),
    ..TCP
};

/// Initial sequence number of the guest's connections.
const GUEST_ISN: TcpSeqNumber = TcpSeqNumber(1000);
/// Sequence number of the guest's first byte after its SYN.
const GUEST_SEQ: TcpSeqNumber = TcpSeqNumber(GUEST_ISN.0 + 1);

/// A Hop-by-Hop header: next header TCP, length 0, then a `PadN` option filling its 8 bytes.
const HOP_BY_HOP: [u8; 8] = [6, 0, 1, 4, 0, 0, 0, 0];

/// Builds a TCP over IPv4 frame from the guest to `dst_addr`, sent to the network stack.
fn tcp_v4(dst_addr: Ipv4Addr, repr: &TcpRepr) -> Vec<u8> {
    let ip_repr = Ipv4Repr {
        src_addr: GUEST.address_v4,
        dst_addr,
        next_header: IpProtocol::Tcp,
        payload_len: repr.buffer_len(),
        hop_limit: 64,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(
        &GUEST,
        NETSTACK.mac,
        EthernetProtocol::Ipv4,
        len,
        |payload| {
            let mut packet = Ipv4Packet::new_unchecked(payload);
            let caps = ChecksumCapabilities::default();
            ip_repr.emit(&mut packet, &caps);
            let mut tcp_packet = TcpPacket::new_unchecked(packet.payload_mut());
            repr.emit(
                &mut tcp_packet,
                &GUEST.address_v4.into(),
                &dst_addr.into(),
                &caps,
            );
        },
    )
}

/// Builds a TCP over IPv6 frame from the guest to `dst_addr`, behind `hop_by_hop` unless empty.
fn tcp_v6(dst_addr: Ipv6Addr, hop_by_hop: &[u8], repr: &TcpRepr) -> Vec<u8> {
    let next_header = if hop_by_hop.is_empty() {
        IpProtocol::Tcp
    } else {
        IpProtocol::HopByHop
    };
    let ip_repr = Ipv6Repr {
        src_addr: GUEST.address_v6,
        dst_addr,
        next_header,
        payload_len: hop_by_hop.len().strict_add(repr.buffer_len()),
        hop_limit: 64,
    };
    let len = ip_repr.buffer_len().strict_add(ip_repr.payload_len);
    frame(
        &GUEST,
        NETSTACK.mac,
        EthernetProtocol::Ipv6,
        len,
        |payload| {
            let mut packet = Ipv6Packet::new_unchecked(payload);
            ip_repr.emit(&mut packet);
            let (header, segment) = packet.payload_mut().split_at_mut(hop_by_hop.len());
            header.copy_from_slice(hop_by_hop);
            let mut tcp_packet = TcpPacket::new_unchecked(segment);
            let caps = ChecksumCapabilities::default();
            repr.emit(
                &mut tcp_packet,
                &GUEST.address_v6.into(),
                &dst_addr.into(),
                &caps,
            );
        },
    )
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
async fn learn_mac_v4(guest: &net::UnixDatagram) {
    guest
        .send(&arp(ArpOperation::Request, &GUEST, &NETSTACK))
        .await
        .unwrap();
    recv(guest).await;
}

/// Lets the network stack learn the guest's MAC over IPv6, which it only does from NDP.
async fn learn_mac_v6(guest: &net::UnixDatagram) {
    let solicit = NdiscRepr::NeighborSolicit {
        target_addr: NETSTACK.address_v6,
        lladdr: Some(GUEST.mac.into()),
    };
    let ndp_request = ndisc(&GUEST, NETSTACK.address_v6, NETSTACK.mac, solicit);
    guest.send(&ndp_request).await.unwrap();
    recv(guest).await;
}

/// Sends a TCP segment from the guest to `DESTINATION`.
async fn send_tcp(guest: &net::UnixDatagram, repr: &TcpRepr<'_>) {
    guest.send(&tcp_v4(DESTINATION, repr)).await.unwrap();
}

/// Sends the guest's SYN from port 49152 to `DESTINATION`, returning the reply.
async fn send_syn(guest: &net::UnixDatagram) -> Vec<u8> {
    learn_mac_v4(guest).await;
    send_tcp(guest, &syn(49152)).await;
    recv(guest).await
}

/// Connects the guest to `DESTINATION`, returning its next acknowledgment number.
async fn handshake(guest: &net::UnixDatagram) -> TcpSeqNumber {
    let reply = send_syn(guest).await;
    let ack_number = TcpSeqNumber(parse_tcp(&reply).seq_number().0.wrapping_add(1));
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    send_tcp(guest, &ack).await;
    ack_number
}

/// Parses the TCP segment of an IPv4 frame from the network stack.
fn parse_tcp(frame: &[u8]) -> TcpPacket<&[u8]> {
    let frame = EthernetFrame::new_checked(frame).unwrap();
    let packet = Ipv4Packet::new_checked(frame.payload()).unwrap();
    TcpPacket::new_checked(packet.payload()).unwrap()
}

/// Parses the TCP segment of an IPv6 frame from the network stack.
fn parse_tcp_v6(frame: &[u8]) -> TcpPacket<&[u8]> {
    let frame = EthernetFrame::new_checked(frame).unwrap();
    let packet = Ipv6Packet::new_checked(frame.payload()).unwrap();
    TcpPacket::new_checked(packet.payload()).unwrap()
}

/// Asserts the network stack accepts a new connection, so the only socket was freed.
async fn assert_socket_freed(guest: &net::UnixDatagram) {
    send_tcp(guest, &syn(49153)).await;
    let reply = recv(guest).await;
    let segment = parse_tcp(&reply);
    assert!(segment.syn() && segment.ack());
    assert_eq!(segment.dst_port(), 49153);
}

#[tokio::test]
async fn answers_syn() {
    let (_listener, guest) = spawn_netstack(TCP);
    // The network stack picks its own sequence number, so parse the reply instead of rebuilding it.
    let reply = send_syn(&guest).await;
    let frame = EthernetFrame::new_checked(&reply).unwrap();
    let packet = Ipv4Packet::new_checked(frame.payload()).unwrap();
    let segment = TcpPacket::new_checked(packet.payload()).unwrap();
    let request = syn(49152);
    assert_eq!(packet.src_addr(), DESTINATION);
    assert_eq!(segment.src_port(), request.dst_port);
    assert!(segment.syn() && segment.ack());
    assert_eq!(segment.ack_number(), GUEST_SEQ);
}

#[tokio::test]
async fn accepts_connection() {
    let (mut listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    let stream = listener.accept().await.unwrap();
    assert_eq!(stream.local_addr(), SocketAddr::from((DESTINATION, 80)));
}

#[tokio::test]
async fn resets_over_socket_limit() {
    let (_listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    send_tcp(&guest, &syn(49153)).await;
    assert!(parse_tcp(&recv(&guest).await).rst());
}

#[tokio::test]
async fn frees_socket_on_timeout() {
    let (_listener, guest) = spawn_netstack(tcp::Config {
        idle_timeout: Duration::from_millis(2),
        keep_alive_interval: Duration::from_millis(1),
        ..TCP
    });
    send_syn(&guest).await;
    // Left unacknowledged, the handshake times out, resetting and freeing the only socket.
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn keeps_idle_connection_alive() {
    let (mut listener, guest) = spawn_netstack(SHORT_TIMERS);
    let ack_number = handshake(&guest).await;
    let _stream = listener.accept().await.unwrap();
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    // Answering probes keeps the connection alive well past the timeout.
    for _ in 0..3 {
        assert!(!parse_tcp(&recv(&guest).await).rst());
        send_tcp(&guest, &ack).await;
    }
}

#[tokio::test]
async fn resets_unclosed_after_drop() {
    let (mut listener, guest) = spawn_netstack(SHORT_TIMERS);
    let ack_number = handshake(&guest).await;
    drop(listener.accept().await.unwrap());
    assert!(parse_tcp(&recv(&guest).await).fin());
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number + 1));
    send_tcp(&guest, &ack).await;
    // Probes stop once the stream drops, so the timeout resets a guest that never sends its FIN.
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn resets_on_abort() {
    let (mut listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    listener.accept().await.unwrap().abort();
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn resets_on_drop_with_unread_data() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let stream = listener.accept().await.unwrap();
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number, b"hello")).await;
    // Waits for the data's ACK, so it was received before the drop.
    assert_eq!(parse_tcp(&recv(&guest).await).ack_number(), GUEST_SEQ + 5);
    drop(stream);
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn resets_on_data_after_drop() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    drop(listener.accept().await.unwrap());
    assert!(parse_tcp(&recv(&guest).await).fin());
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number + 1, b"hello")).await;
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn accepts_fin_before_ack() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let reply = send_syn(&guest).await;
    let ack_number = parse_tcp(&reply).seq_number() + 1;
    // As if the handshake ACK were lost, the guest's next segment carries data and its FIN.
    let fin = TcpRepr {
        payload: b"hello",
        ..tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number))
    };
    send_tcp(&guest, &fin).await;
    let mut stream = listener.accept().await.unwrap();
    let mut buffer = vec![];
    stream.read_to_end(&mut buffer).await.unwrap();
    assert_eq!(buffer, b"hello");
}

#[tokio::test]
async fn reads_into_zero_length_buffer() {
    let (mut listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    assert_eq!(stream.read(&mut []).await.unwrap(), 0);
}

#[tokio::test]
async fn answers_syn_behind_hop_by_hop() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v6(&guest).await;
    let request = tcp_v6(DESTINATION_V6, &HOP_BY_HOP, &syn(49152));
    guest.send(&request).await.unwrap();
    let reply = recv(&guest).await;
    let segment = parse_tcp_v6(&reply);
    assert!(segment.syn() && segment.ack());
}

#[tokio::test]
async fn reads_from_guest() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number, b"hello")).await;
    let mut stream = listener.accept().await.unwrap();
    let mut buffer = [0; 5];
    stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hello");
}

#[tokio::test]
async fn writes_to_guest() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    assert_eq!(stream.write(b"hello").await.unwrap(), 5);
    stream.flush().await.unwrap();
    let reply = recv(&guest).await;
    let segment = parse_tcp(&reply);
    assert_eq!(segment.seq_number(), ack_number);
    assert_eq!(segment.payload(), b"hello");
}

#[tokio::test]
async fn writes_zero_length_buffer() {
    let (mut listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    let written = assert_ready!(task::spawn(stream.write(&[])).poll());
    assert_eq!(written.unwrap(), 0);
}

#[tokio::test]
async fn waits_to_write_when_buffer_full() {
    let (mut listener, guest) = spawn_netstack(TCP);
    handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    assert_eq!(stream.write(&[0; 1024]).await.unwrap(), 1024);
    let write = tokio::spawn(async move { stream.write(b"!").await });
    let reply = recv(&guest).await;
    let segment = parse_tcp(&reply);
    assert!(!write.is_finished());
    let ack = tcp_repr(
        TcpControl::None,
        GUEST_SEQ,
        Some(segment.seq_number() + segment.payload().len()),
    );
    send_tcp(&guest, &ack).await;
    assert_eq!(write.await.unwrap().unwrap(), 1);
}

#[tokio::test]
async fn waits_to_read() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    let mut buffer = [0; 5];
    let mut read = task::spawn(stream.read(&mut buffer));
    assert_pending!(read.poll());
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number, b"hello")).await;
    assert_eq!(read.await.unwrap(), 5);
    assert_eq!(&buffer, b"hello");
}

#[tokio::test]
async fn shuts_down_writes() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    assert_eq!(parse_tcp(&recv(&guest).await).payload(), b"hello");
    stream.shutdown().await.unwrap();
    let write = stream.write(b"!").await;
    assert_eq!(write.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    let reply = recv(&guest).await;
    let segment = parse_tcp(&reply);
    assert!(segment.fin());
    assert_eq!(segment.seq_number(), ack_number + 5);
    // The guest may still send after the FIN.
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number + 6, b"world")).await;
    let mut buffer = [0; 5];
    stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"world");
}

#[tokio::test]
async fn resets_on_guest_rst() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    let rst = tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(ack_number));
    send_tcp(&guest, &rst).await;
    let read = stream.read(&mut [0; 1]).await;
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    let write = stream.write(b"!").await;
    assert_eq!(write.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    drop(stream);
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn frees_socket_after_close() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    drop(listener.accept().await.unwrap());
    assert!(parse_tcp(&recv(&guest).await).fin());
    let fin = tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number + 1));
    send_tcp(&guest, &fin).await;
    let reply = recv(&guest).await;
    let ack = parse_tcp(&reply);
    assert!(ack.ack() && !ack.rst());
    assert_eq!(ack.ack_number(), GUEST_SEQ + 1);
    // Freed without waiting out TIME-WAIT, so a retransmitted FIN gets a RST.
    send_tcp(&guest, &fin).await;
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn frees_socket_on_handshake_rst() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let reply = send_syn(&guest).await;
    let ack_number = parse_tcp(&reply).seq_number() + 1;
    let rst = tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(ack_number));
    send_tcp(&guest, &rst).await;
    assert_socket_freed(&guest).await;
    assert_pending!(task::spawn(listener.accept()).poll());
}

#[tokio::test]
async fn ignores_retransmitted_syn() {
    let (mut listener, guest) = spawn_netstack(tcp::Config {
        max_sockets: 2,
        ..TCP
    });
    learn_mac_v4(&guest).await;
    send_tcp(&guest, &syn(49153)).await;
    let other_ack_number = parse_tcp(&recv(&guest).await).seq_number() + 1;
    send_tcp(&guest, &syn(49152)).await;
    let ack_number = parse_tcp(&recv(&guest).await).seq_number() + 1;
    // Frees the first socket's slot, so a new socket would take it, ahead of the second socket.
    let rst = TcpRepr {
        src_port: 49153,
        ..tcp_repr(TcpControl::Rst, GUEST_SEQ, Some(other_ack_number))
    };
    send_tcp(&guest, &rst).await;
    send_tcp(&guest, &syn(49152)).await;
    // The second socket drops the retransmission, completing the handshake with the data instead of
    // a new socket answering with its SYN-ACK.
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number, b"hello")).await;
    let reply = recv(&guest).await;
    let segment = parse_tcp(&reply);
    assert!(!segment.syn());
    assert_eq!(segment.ack_number(), GUEST_SEQ + 5);
    let mut buffer = [0; 5];
    let mut stream = listener.accept().await.unwrap();
    stream.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"hello");
}

#[tokio::test]
async fn drops_corrupt_syn() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let mut frame = tcp_v4(DESTINATION, &syn(49152));
    // Flips the TCP checksum, past the Ethernet and IPv4 headers.
    frame[14 + 20 + 16] ^= 0xff;
    guest.send(&frame).await.unwrap();
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn resets_syn_to_broadcast() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let request = tcp_v4(Ipv4Addr::BROADCAST, &syn(49152));
    guest.send(&request).await.unwrap();
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn drops_syn_to_port_zero() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let request = TcpRepr {
        dst_port: 0,
        ..syn(49152)
    };
    send_tcp(&guest, &request).await;
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn resets_guest_syn_ack() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let syn_ack = tcp_repr(TcpControl::Syn, GUEST_ISN, Some(TcpSeqNumber(2000)));
    send_tcp(&guest, &syn_ack).await;
    assert!(parse_tcp(&recv(&guest).await).rst());
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn closes_connection_without_listener() {
    let (listener, guest) = spawn_netstack(TCP);
    drop(listener);
    let ack_number = handshake(&guest).await;
    assert!(parse_tcp(&recv(&guest).await).fin());
    let fin = tcp_repr(TcpControl::Fin, GUEST_SEQ, Some(ack_number + 1));
    send_tcp(&guest, &fin).await;
    assert_eq!(parse_tcp(&recv(&guest).await).ack_number(), GUEST_SEQ + 1);
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn stops_accepting_after_netstack_drop() {
    let (netstack, mut listener, _guest) = netstack(TCP);
    drop(netstack);
    assert!(listener.accept().await.is_none());
}

#[tokio::test]
#[should_panic(expected = "keep_alive_interval should be shorter than idle_timeout")]
async fn rejects_keep_alive_not_shorter_than_idle_timeout() {
    netstack(tcp::Config {
        keep_alive_interval: TCP.idle_timeout,
        ..TCP
    });
}

#[tokio::test]
async fn drops_truncated_syn() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let mut frame = tcp_v4(DESTINATION, &syn(49152));
    // Claims a 60-byte TCP header in the 20-byte segment, past the Ethernet and IPv4 headers.
    frame[14 + 20 + 12] = 0xf0;
    guest.send(&frame).await.unwrap();
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn accepts_ipv6_connection() {
    let (mut listener, guest) = spawn_netstack(TCP);
    learn_mac_v6(&guest).await;
    guest
        .send(&tcp_v6(DESTINATION_V6, &[], &syn(49152)))
        .await
        .unwrap();
    let ack_number = parse_tcp_v6(&recv(&guest).await).seq_number() + 1;
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    guest
        .send(&tcp_v6(DESTINATION_V6, &[], &ack))
        .await
        .unwrap();
    let stream = listener.accept().await.unwrap();
    assert_eq!(stream.local_addr(), SocketAddr::from((DESTINATION_V6, 80)));
}

#[tokio::test]
async fn drops_oversized_frame() {
    let (_listener, guest) = spawn_netstack(TCP);
    learn_mac_v4(&guest).await;
    let request = TcpRepr {
        payload: &[0; 1600],
        ..syn(49152)
    };
    let frame = tcp_v4(DESTINATION, &request);
    assert!(frame.len() > 1514);
    guest.send(&frame).await.unwrap();
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn fails_streams_after_netstack_stops() {
    let (netstack, mut listener, guest) = netstack(TCP);
    let run = tokio::spawn(netstack.run());
    handshake(&guest).await;
    let (mut reader, mut writer) = io::split(listener.accept().await.unwrap());
    assert_eq!(writer.write(&[0; 1024]).await.unwrap(), 1024);
    let mut buffer = [0; 1];
    let mut read = task::spawn(reader.read(&mut buffer));
    let mut write = task::spawn(writer.write(b"!"));
    assert_pending!(read.poll());
    assert_pending!(write.poll());
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    assert_eq!(
        read.await.unwrap_err().kind(),
        io::ErrorKind::ConnectionReset
    );
    assert_eq!(write.await.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}

#[tokio::test]
async fn sends_window_update_after_read() {
    let (mut listener, guest) = spawn_netstack(TCP);
    let ack_number = handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    send_tcp(&guest, &data_segment(GUEST_SEQ, ack_number, &[0; 1024])).await;
    let reply = recv(&guest).await;
    let ack = parse_tcp(&reply);
    assert_eq!(ack.ack_number(), GUEST_SEQ + 1024);
    assert_eq!(ack.window_len(), 0);
    stream.read_exact(&mut [0; 1024]).await.unwrap();
    assert_eq!(parse_tcp(&recv(&guest).await).window_len(), 1024);
}

#[tokio::test]
async fn resets_silent_connection() {
    let (mut listener, guest) = spawn_netstack(SHORT_TIMERS);
    handshake(&guest).await;
    let mut stream = listener.accept().await.unwrap();
    // Leaves the keep-alive probes unanswered until the timeout resets the connection.
    while !parse_tcp(&recv(&guest).await).rst() {}
    let read = stream.read(&mut [0; 1]).await;
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    drop(stream);
    assert_socket_freed(&guest).await;
}

#[tokio::test]
async fn isolates_concurrent_connections() {
    let (mut listener, guest) = spawn_netstack(tcp::Config {
        max_sockets: 2,
        ..TCP
    });
    learn_mac_v4(&guest).await;
    let connections = [(49152, b"a"), (49153, b"b")];
    for (src_port, data) in connections {
        send_tcp(&guest, &syn(src_port)).await;
        let ack_number = parse_tcp(&recv(&guest).await).seq_number() + 1;
        let segment = TcpRepr {
            src_port,
            ..data_segment(GUEST_SEQ, ack_number, data)
        };
        send_tcp(&guest, &segment).await;
    }
    for _ in connections {
        let mut stream = listener.accept().await.unwrap();
        let mut data = [0; 1];
        stream.read_exact(&mut data).await.unwrap();
        stream.write_all(&data).await.unwrap();
        // Skips acknowledgments of the guest's data.
        let reply = loop {
            let reply = recv(&guest).await;
            if !parse_tcp(&reply).payload().is_empty() {
                break reply;
            }
        };
        let echo = parse_tcp(&reply);
        assert_eq!(echo.payload(), data);
        let (dst_port, _) = connections.iter().find(|(_, d)| **d == data).unwrap();
        assert_eq!(echo.dst_port(), *dst_port);
    }
}
