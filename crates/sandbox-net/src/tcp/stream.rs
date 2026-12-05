use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use smoltcp::{iface::SocketHandle, socket::tcp};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use super::sockets::Sockets;

/// A guest TCP connection; dropping it closes the connection gracefully, or resets it if unread
/// data remains.
///
/// Once the network stack stops, writes fail as if the guest reset the connection, and reads do too
/// after returning data already received, or return EOF if the guest had closed.
///
/// If the guest closes after the stream shuts down, unread data and EOF are kept only for smoltcp's
/// 10 s TIME-WAIT, after which reads fail the same way.
#[derive(Debug)]
pub struct Stream {
    handle: SocketHandle,
    local_addr: SocketAddr,
    sockets: Arc<Sockets>,
}

impl Stream {
    /// Resets the connection instead of closing it gracefully.
    pub fn abort(self) {
        // Dropping `self` then wakes the driver to send the RST.
        self.sockets
            .lock()
            .get_mut::<tcp::Socket>(self.handle)
            .abort();
    }

    /// Returns the destination the guest connected to.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub(super) fn new(handle: SocketHandle, local_addr: SocketAddr, sockets: Arc<Sockets>) -> Self {
        Self {
            handle,
            local_addr,
            sockets,
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.sockets.drop_stream(self.handle);
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let mut sockets = self.sockets.lock();
        let socket = sockets.get_mut::<tcp::Socket>(self.handle);
        match socket.recv_slice(buf.initialize_unfilled()) {
            Err(tcp::RecvError::Finished) => Poll::Ready(Ok(())),
            Err(tcp::RecvError::InvalidState) => {
                Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()))
            }
            Ok(0) => {
                socket.register_recv_waker(cx.waker());
                Poll::Pending
            }
            Ok(n) => {
                buf.advance(n);
                self.sockets.notify_changed();
                Poll::Ready(Ok(()))
            }
        }
    }
}

impl AsyncWrite for Stream {
    /// Like tokio's `TcpStream`, doesn't wait for written data to reach the guest.
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::from(Ok(())) // As cargo-mutants would, so it skips the equivalent mutant.
    }

    /// Queues a FIN after written data, without waiting for either to reach the guest.
    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.sockets
            .lock()
            .get_mut::<tcp::Socket>(self.handle)
            .close();
        self.sockets.notify_changed();
        Poll::Ready(Ok(()))
    }

    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut sockets = self.sockets.lock();
        let socket = sockets.get_mut::<tcp::Socket>(self.handle);
        match socket.send_slice(buf) {
            Err(tcp::SendError::InvalidState) => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
            Ok(0) if !buf.is_empty() => {
                socket.register_send_waker(cx.waker());
                Poll::Pending
            }
            Ok(n) => {
                self.sockets.notify_changed();
                Poll::Ready(Ok(n))
            }
        }
    }
}
