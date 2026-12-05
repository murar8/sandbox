use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use tokio::net;
use tokio_test::{assert_pending, task};

use super::{Config, Runner};
use crate::tcp;

#[tokio::test]
async fn waits_for_work() {
    // Kept open, as a guest closing its NIC would end the wait.
    let (socket, _guest) = net::UnixDatagram::pair().unwrap();
    // Any addresses, as waiting doesn't depend on them.
    let config = Config {
        address_v4: Ipv4Addr::UNSPECIFIED,
        prefix_len_v4: 0,
        address_v6: Ipv6Addr::UNSPECIFIED,
        prefix_len_v6: 0,
        mac: [0; 6],
        socket,
        tcp: tcp::Config {
            buffer_size_bytes: 1024,
            idle_timeout: Duration::from_secs(2),
            keep_alive_interval: Duration::from_secs(1),
            max_sockets: 1,
        },
    };
    let (mut runner, _listener) = Runner::new(config);
    assert_pending!(task::spawn(runner.wait()).poll());
}
