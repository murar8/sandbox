use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, Ipv6Addr},
    time::Instant,
};

use smoltcp::wire::{EthernetAddress, Ipv4Cidr, Ipv6Cidr};
use tokio::{net, time};

use crate::{device::MAX_FRAME_LEN, stack::Stack, tcp};

#[cfg(test)]
mod tests;

/// Settings for a [`Runner`].
#[derive(Debug)]
pub struct Config {
    /// IPv4 address of the network stack on the guest's link.
    pub address_v4: Ipv4Addr,
    /// IPv6 address of the network stack on the guest's link.
    pub address_v6: Ipv6Addr,
    /// MAC address of the network stack on the guest's link.
    pub mac: [u8; 6],
    /// Prefix length of the guest's IPv4 link subnet.
    pub prefix_len_v4: u8,
    /// Prefix length of the guest's IPv6 link subnet.
    pub prefix_len_v6: u8,
    /// Connected datagram socket carrying the guest NIC's Ethernet frames, one per datagram.
    pub socket: net::UnixDatagram,
    /// TCP connections from the guest.
    pub tcp: tcp::Config,
}

/// Runs a userspace network stack serving a guest NIC.
#[expect(missing_debug_implementations, reason = "Stack isn't Debug")]
pub struct Runner {
    /// Frame received from the guest.
    rx: Vec<u8>,
    socket: net::UnixDatagram,
    stack: Stack,
}

impl Runner {
    async fn drive(&mut self) -> io::Result<Infallible> {
        loop {
            self.stack.poll(Instant::now().into());
            if let Some(frame) = self.stack.transmit() {
                self.socket.send(frame).await?;
                self.stack.clear_tx();
            } else {
                self.wait().await?;
            }
        }
    }

    /// Creates a network stack serving the guest NIC of `config`, consuming its socket, and a
    /// listener for the guest's TCP connections.
    ///
    /// # Panics
    ///
    /// Panics if `prefix_len_v4` exceeds 32, `prefix_len_v6` exceeds 128, or the TCP keep-alive
    /// interval isn't shorter than the idle timeout.
    pub fn new(config: Config) -> (Self, tcp::Listener) {
        let cidr_v4 = Ipv4Cidr::new(config.address_v4, config.prefix_len_v4);
        let cidr_v6 = Ipv6Cidr::new(config.address_v6, config.prefix_len_v6);
        let (stack, listener) = Stack::new(
            EthernetAddress(config.mac),
            [cidr_v4.into(), cidr_v6.into()],
            config.tcp,
            Instant::now().into(),
        );
        let runner = Self {
            rx: Vec::with_capacity(MAX_FRAME_LEN),
            socket: config.socket,
            stack,
        };
        (runner, listener)
    }

    /// Runs the network stack until the guest closes its NIC, which is only noticed on send.
    /// Frames still queued from the guest are dropped.
    ///
    /// # Errors
    ///
    /// Returns the socket's I/O error.
    pub async fn run(mut self) -> io::Result<()> {
        let Err(err) = self.drive().await;
        if err.kind() == io::ErrorKind::ConnectionRefused {
            Ok(())
        } else {
            Err(err)
        }
    }

    /// Waits for a stream change, the next timer, or a frame from the guest, then takes the frame.
    async fn wait(&mut self) -> io::Result<()> {
        let delay = self.stack.poll_delay(Instant::now().into());
        tokio::select! {
            () = self.stack.changed() => Ok(()),
            () = time::sleep(delay.unwrap_or_default().into()), if delay.is_some() => Ok(()),
            // Oversized frames are truncated, then dropped by smoltcp as malformed.
            received = self.socket.recv_buf(&mut self.rx) => {
                received?;
                self.stack.receive(&mut self.rx);
                Ok(())
            }
        }
    }
}
