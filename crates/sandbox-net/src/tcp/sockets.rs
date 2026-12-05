use std::sync::{Mutex, MutexGuard};

use smoltcp::iface::{SocketHandle, SocketSet};
use tokio::sync::{Notify, mpsc};

#[derive(Debug)]
pub struct Sockets {
    changed: Notify,
    dropped: mpsc::UnboundedSender<SocketHandle>,
    set: Mutex<SocketSet<'static>>,
}

impl Sockets {
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Queues the socket of a dropped stream for the driver to close.
    pub fn drop_stream(&self, handle: SocketHandle) {
        let _ = self.dropped.send(handle);
        self.notify_changed();
    }

    pub fn lock(&self) -> MutexGuard<'_, SocketSet<'static>> {
        self.set.lock().expect("set should lock")
    }

    pub fn new(dropped: mpsc::UnboundedSender<SocketHandle>) -> Self {
        Self {
            changed: Notify::new(),
            dropped,
            set: Mutex::new(SocketSet::new(vec![])),
        }
    }

    pub fn notify_changed(&self) {
        self.changed.notify_one();
    }
}
