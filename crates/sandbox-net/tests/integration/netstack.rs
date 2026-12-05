use std::{io, net::Shutdown};

use sandbox_net::{Config, Netstack};
use smoltcp::wire::ArpOperation;
use tokio::net;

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
