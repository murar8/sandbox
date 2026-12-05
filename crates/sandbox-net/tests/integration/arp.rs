use smoltcp::wire::ArpOperation;

use crate::common::{GUEST, NETSTACK, TCP, arp, recv, spawn_netstack};

#[tokio::test]
async fn answers_arp() {
    let (_listener, guest) = spawn_netstack(TCP);
    let arp_request = arp(ArpOperation::Request, &GUEST, &NETSTACK);
    guest.send(&arp_request).await.unwrap();
    let arp_reply = arp(ArpOperation::Reply, &NETSTACK, &GUEST);
    assert_eq!(recv(&guest).await, arp_reply);
}
