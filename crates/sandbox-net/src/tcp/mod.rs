//! TCP connections from the guest.

mod driver;
mod listener;
mod sockets;
mod stream;

use std::time::Duration;

use tokio::sync::mpsc;

pub(crate) use driver::Driver;
pub use listener::Listener;
pub use stream::Stream;

/// Settings for TCP connections from the guest.
#[derive(Debug)]
pub struct Config {
    /// Size of each socket's receive and send buffers.
    pub buffer_size_bytes: usize,
    /// How long a connection may go without hearing from the guest before it is reset.
    pub idle_timeout: Duration,
    /// Interval of probes keeping idle connections alive past `idle_timeout`, so it must be
    /// shorter.
    pub keep_alive_interval: Duration,
    /// Maximum concurrent sockets, bounding memory to twice the buffer size each; further SYNs get
    /// a RST.
    pub max_sockets: usize,
}

pub(crate) fn new(config: Config) -> (Driver, Listener) {
    let (accepted_tx, accepted_rx) = mpsc::unbounded_channel();
    (Driver::new(accepted_tx, config), Listener::new(accepted_rx))
}
