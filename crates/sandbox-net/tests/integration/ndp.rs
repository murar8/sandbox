use std::net::Ipv6Addr;

use smoltcp::wire::{EthernetAddress, NdiscNeighborFlags, NdiscRepr};

use crate::common::{GUEST, NETSTACK, TCP, ndisc, recv, spawn_netstack};

#[tokio::test]
async fn answers_ndp() {
    let (_listener, guest) = spawn_netstack(TCP);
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
