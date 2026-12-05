use std::{
    io,
    net::{Ipv4Addr, Shutdown},
    os::fd::OwnedFd,
};

use sandbox_net::{Config, Runner};
use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        ArpOperation, EthernetFrame, EthernetProtocol, IpProtocol, Ipv4Packet, Ipv4Repr,
        TcpControl, TcpPacket, TcpRepr, TcpSeqNumber,
    },
};
use tokio::{io::AsyncWriteExt as _, net};

use crate::common::{GUEST, NETSTACK, TCP, arp, config, frame, recv, runner, spawn_runner};

/// A destination of guest TCP connections.
const DESTINATION: Ipv4Addr = Ipv4Addr::new(1, 2, 3, 4);

/// Initial sequence number of the guest's connections.
const GUEST_ISN: TcpSeqNumber = TcpSeqNumber(1000);
/// Sequence number of the guest's first byte after its SYN.
const GUEST_SEQ: TcpSeqNumber = TcpSeqNumber(GUEST_ISN.0 + 1);

/// Builds a TCP over IPv4 frame from the guest to `DESTINATION`, sent to the network stack.
fn tcp_v4(repr: &TcpRepr) -> Vec<u8> {
    let ip_repr = Ipv4Repr {
        src_addr: GUEST.address_v4,
        dst_addr: DESTINATION,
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
                &DESTINATION.into(),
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

/// Sends a TCP segment from the guest to `DESTINATION`.
async fn send_tcp(guest: &net::UnixDatagram, repr: &TcpRepr<'_>) {
    guest.send(&tcp_v4(repr)).await.unwrap();
}

/// Parses the TCP segment of an IPv4 frame from the network stack.
fn parse_tcp(frame: &[u8]) -> TcpPacket<&[u8]> {
    let frame = EthernetFrame::new_checked(frame).unwrap();
    let packet = Ipv4Packet::new_checked(frame.payload()).unwrap();
    TcpPacket::new_checked(packet.payload()).unwrap()
}

#[tokio::test]
async fn stops_on_guest_close() {
    let (runner, _listener, guest) = runner(TCP);
    // The close is only noticed on send, so give the network stack something to answer.
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    drop(guest);
    runner.run().await.unwrap();
}

#[tokio::test]
async fn fails_on_send_error() {
    let (runner, _listener, guest) = runner(TCP);
    // Linux fails sends to a datagram socket whose peer shut down reading.
    guest.shutdown(Shutdown::Read).unwrap();
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    let err = runner.run().await.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
}

#[tokio::test]
async fn fails_on_recv_error() {
    // A stream socket, as Linux fails its reads, unlike a datagram socket's, once the peer closes
    // with data unread.
    let (socket, mut guest) = net::UnixStream::pair().unwrap();
    let socket = OwnedFd::from(socket.into_std().unwrap());
    let socket = net::UnixDatagram::from_std(socket.into()).unwrap();
    let (runner, _listener) = Runner::new(config(socket, TCP));
    let runner = tokio::spawn(runner.run());
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.write_all(&arp_request).await.unwrap();
    // Closes with the reply unread.
    guest.readable().await.unwrap();
    drop(guest);
    let err = runner.await.unwrap().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::ConnectionReset);
}

#[tokio::test]
#[should_panic(expected = "prefix_len <= 32")]
async fn rejects_prefix_len_v4_over_32() {
    let (socket, _guest) = net::UnixDatagram::pair().unwrap();
    Runner::new(Config {
        prefix_len_v4: 33,
        ..config(socket, TCP)
    });
}

#[tokio::test]
#[should_panic(expected = "prefix_len <= 128")]
async fn rejects_prefix_len_v6_over_128() {
    let (socket, _guest) = net::UnixDatagram::pair().unwrap();
    Runner::new(Config {
        prefix_len_v6: 129,
        ..config(socket, TCP)
    });
}

#[tokio::test]
async fn drops_oversized_frame() {
    let (_listener, guest) = spawn_runner(TCP);
    learn_mac_v4(&guest).await;
    let request = TcpRepr {
        payload: &[0; 1600],
        ..syn(49152)
    };
    let frame = tcp_v4(&request);
    assert!(frame.len() > 1514);
    guest.send(&frame).await.unwrap();
    // The only socket is still free.
    send_tcp(&guest, &syn(49153)).await;
    let reply = recv(&guest).await;
    let segment = parse_tcp(&reply);
    assert!(segment.syn() && segment.ack());
    assert_eq!(segment.dst_port(), 49153);
}

#[tokio::test]
async fn wakes_on_timer_and_stream_change() {
    let (mut listener, guest) = spawn_runner(TCP);
    learn_mac_v4(&guest).await;
    send_tcp(&guest, &syn(49152)).await;
    let ack_number = parse_tcp(&recv(&guest).await).seq_number() + 1;
    let ack = tcp_repr(TcpControl::None, GUEST_SEQ, Some(ack_number));
    send_tcp(&guest, &ack).await;
    let mut stream = listener.accept().await.unwrap();
    let data = TcpRepr {
        payload: b"hello",
        ..tcp_repr(TcpControl::Psh, GUEST_SEQ, Some(ack_number))
    };
    send_tcp(&guest, &data).await;
    // Sent once the delayed ACK timer fires.
    assert_eq!(parse_tcp(&recv(&guest).await).ack_number(), GUEST_SEQ + 5);
    stream.write_all(b"world").await.unwrap();
    // Received before the keep-alive timer, so the write itself woke the runner.
    assert_eq!(parse_tcp(&recv(&guest).await).payload(), b"world");
}
