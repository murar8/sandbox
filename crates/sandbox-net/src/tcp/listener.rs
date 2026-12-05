use tokio::sync::mpsc;

use super::stream::Stream;

/// Yields TCP connections the guest opens to any address.
#[derive(Debug)]
pub struct Listener {
    accepted: mpsc::UnboundedReceiver<Stream>,
}

impl Listener {
    /// Returns the next guest connection, or `None` once the network stack is dropped.
    pub async fn accept(&mut self) -> Option<Stream> {
        self.accepted.recv().await
    }

    pub(super) fn new(accepted: mpsc::UnboundedReceiver<Stream>) -> Self {
        Self { accepted }
    }
}
