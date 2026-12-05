use std::{io, net::Shutdown, os::fd::OwnedFd};

use sandbox_net::{Config, Netstack};
use smoltcp::wire::ArpOperation;
use tokio::{io::AsyncWriteExt as _, net};

use crate::common::{GUEST, NETSTACK, TCP, arp, config, netstack};

#[tokio::test]
async fn stops_on_guest_close() {
    let (netstack, _listener, guest) = netstack(TCP);
    // The close is only noticed on send, so give the network stack something to answer.
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    drop(guest);
    netstack.run().await.unwrap();
}

#[tokio::test]
async fn fails_on_send_error() {
    let (netstack, _listener, guest) = netstack(TCP);
    // Linux fails sends to a datagram socket whose peer shut down reading.
    guest.shutdown(Shutdown::Read).unwrap();
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    let err = netstack.run().await.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
}

#[tokio::test]
async fn fails_on_recv_error() {
    // A stream socket, as Linux fails its reads, unlike a datagram socket's, once the peer closes
    // with data unread.
    let (socket, mut guest) = net::UnixStream::pair().unwrap();
    let socket = OwnedFd::from(socket.into_std().unwrap());
    let socket = net::UnixDatagram::from_std(socket.into()).unwrap();
    let (netstack, _listener) = Netstack::new(config(socket, TCP));
    let netstack = tokio::spawn(netstack.run());
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.write_all(&arp_request).await.unwrap();
    // Closes with the reply unread.
    guest.readable().await.unwrap();
    drop(guest);
    let err = netstack.await.unwrap().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::ConnectionReset);
}

#[tokio::test]
#[should_panic(expected = "prefix_len <= 32")]
async fn rejects_prefix_len_v4_over_32() {
    let (socket, _guest) = net::UnixDatagram::pair().unwrap();
    Netstack::new(Config {
        prefix_len_v4: 33,
        ..config(socket, TCP)
    });
}

#[tokio::test]
#[should_panic(expected = "prefix_len <= 128")]
async fn rejects_prefix_len_v6_over_128() {
    let (socket, _guest) = net::UnixDatagram::pair().unwrap();
    Netstack::new(Config {
        prefix_len_v6: 129,
        ..config(socket, TCP)
    });
}
