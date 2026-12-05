use std::{
    iter,
    sync::{Arc, MutexGuard},
};

use smoltcp::{
    iface::{SocketHandle, SocketSet},
    phy::ChecksumCapabilities,
    socket::{AnySocket as _, tcp},
    wire::{IpEndpoint, IpRepr, TcpControl, TcpPacket, TcpRepr},
};
use tokio::sync::mpsc;

use super::{Config, sockets::Sockets, stream::Stream};

#[derive(Debug)]
pub struct Driver {
    accepted: mpsc::UnboundedSender<Stream>,
    closing: Vec<SocketHandle>,
    config: Config,
    dropped: mpsc::UnboundedReceiver<SocketHandle>,
    handshaking: Vec<SocketHandle>,
    sockets: Arc<Sockets>,
}

impl Driver {
    /// Hands sockets past their handshake to the listener, freeing those whose handshake failed.
    fn accept_established(&mut self) {
        let mut sockets = self.sockets.lock();
        self.handshaking.retain(|handle| {
            let socket = sockets.get::<tcp::Socket>(*handle);
            match socket.state() {
                tcp::State::SynReceived => true,
                tcp::State::Closed => {
                    // Freed by `close_dropped` once its RST is sent.
                    self.closing.push(*handle);
                    false
                }
                tcp::State::Listen => {
                    sockets.remove(*handle);
                    false
                }
                // Also `CloseWait`, when the guest's FIN arrives before its handshake ACK.
                _ => {
                    let local = socket.local_endpoint().expect("endpoint should be set");
                    let stream = Stream::new(*handle, local.into(), Arc::clone(&self.sockets));
                    // On failure the stream drops and queues its socket for `close_dropped`, as the
                    // lock is held.
                    let _ = self.accepted.send(stream);
                    false
                }
            }
        });
    }

    /// Updates sockets after the interface polls them.
    pub fn after_poll(&mut self) {
        self.accept_established();
        self.close_dropped();
    }

    /// Updates sockets before the interface polls them.
    pub fn before_poll(&mut self) {
        self.close_dropped();
    }

    /// Closes the sockets of dropped streams and failed handshakes, resetting those with unread data
    /// like Linux, and frees them once their connection has closed.
    fn close_dropped(&mut self) {
        let mut sockets = self.sockets.lock();
        self.closing
            .extend(iter::from_fn(|| self.dropped.try_recv().ok()));
        self.closing.retain(|handle| {
            let socket = sockets.get_mut::<tcp::Socket>(*handle);
            if is_closed(socket) {
                sockets.remove(*handle);
                return false;
            }
            // Checked after `is_closed`, as aborting keeps the data.
            if socket.recv_queue() > 0 {
                socket.abort();
            } else {
                socket.close();
            }
            // Lets the timeout reset guests that never close their end, like Linux's FIN timeout.
            socket.set_keep_alive(None);
            true
        });
    }

    /// Adds a listening socket for a SYN opening a new connection, before the interface handles it.
    pub fn listen_for_syn(&mut self, ip_repr: &IpRepr, payload: &[u8]) {
        // TCP is unicast only, though smoltcp then answers broadcast with a RST.
        if !ip_repr.dst_addr().is_unicast() {
            return;
        }
        // Only a SYN without an ACK opens a connection.
        let Some(TcpRepr {
            control: TcpControl::Syn,
            ack_number: None,
            src_port,
            dst_port,
            ..
        }) = tcp_repr(ip_repr, payload)
        else {
            return;
        };
        let local = IpEndpoint::new(ip_repr.dst_addr(), dst_port);
        let remote = IpEndpoint::new(ip_repr.src_addr(), src_port);
        let mut sockets = self.sockets.lock();
        let full = sockets.iter().count() >= self.config.max_sockets;
        // A SYN reusing a held connection's ports gets its challenge ACK, so the guest resets the
        // connection and retries.
        if !full && !has_connection(&sockets, local, remote) {
            let handle = sockets.add(self.listening_socket(local));
            self.handshaking.push(handle);
        }
    }

    fn listening_socket(&self, local: IpEndpoint) -> tcp::Socket<'static> {
        let rx_buffer = tcp::SocketBuffer::new(vec![0; self.config.buffer_size_bytes]);
        let tx_buffer = tcp::SocketBuffer::new(vec![0; self.config.buffer_size_bytes]);
        let mut socket = tcp::Socket::new(rx_buffer, tx_buffer);
        socket.set_keep_alive(Some(self.config.keep_alive_interval.into()));
        socket.set_timeout(Some(self.config.idle_timeout.into()));
        socket.listen(local).expect("socket should listen");
        socket
    }

    pub fn lock_sockets(&self) -> MutexGuard<'_, SocketSet<'static>> {
        self.sockets.lock()
    }

    pub fn new(accepted: mpsc::UnboundedSender<Stream>, config: Config) -> Self {
        assert!(
            config.keep_alive_interval < config.idle_timeout,
            "keep_alive_interval should be shorter than idle_timeout"
        );
        let (dropped_tx, dropped) = mpsc::unbounded_channel();
        Self {
            accepted,
            closing: vec![],
            config,
            dropped,
            handshaking: vec![],
            sockets: Arc::new(Sockets::new(dropped_tx)),
        }
    }

    /// Waits for a stream to change a socket or be dropped.
    pub async fn wait(&self) {
        self.sockets.changed().await;
    }
}

impl Drop for Driver {
    /// Aborts the remaining connections, so their streams fail instead of waiting on a stopped
    /// network stack.
    fn drop(&mut self) {
        self.sockets
            .lock()
            .iter_mut()
            .filter_map(|(_, s)| tcp::Socket::downcast_mut(s))
            .for_each(tcp::Socket::abort);
    }
}

fn has_connection(sockets: &SocketSet, local: IpEndpoint, remote: IpEndpoint) -> bool {
    sockets
        .iter()
        .filter_map(|(_, s)| tcp::Socket::downcast(s))
        .any(|s| s.local_endpoint() == Some(local) && s.remote_endpoint() == Some(remote))
}

/// Whether a socket's connection has closed, with nothing left to send.
fn is_closed(socket: &tcp::Socket) -> bool {
    match socket.state() {
        // An aborted socket keeps its endpoint until its RST is sent.
        tcp::State::Closed => socket.local_endpoint().is_none(),
        // Freed without waiting out TIME-WAIT, so a retransmitted FIN gets a RST instead of an ACK.
        tcp::State::TimeWait => true,
        _ => false,
    }
}

fn tcp_repr<'a>(ip_repr: &IpRepr, payload: &'a [u8]) -> Option<TcpRepr<'a>> {
    let packet = TcpPacket::new_checked(payload).ok()?;
    let caps = ChecksumCapabilities::default();
    TcpRepr::parse(&packet, &ip_repr.src_addr(), &ip_repr.dst_addr(), &caps).ok()
}
