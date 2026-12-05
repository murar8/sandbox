//! Userspace network stack serving a guest NIC.

#![warn(missing_docs, unnameable_types)]

mod device;
mod ip;
pub mod tcp;

use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, Ipv6Addr},
};

use smoltcp::{
    iface::{self, Interface},
    time::Instant,
    wire::{EthernetAddress, IpProtocol, Ipv4Cidr, Ipv6Cidr},
};
use tokio::{net, time};

use crate::device::Device;

/// Settings for a [`Netstack`].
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

/// A userspace network stack serving a guest NIC.
#[expect(missing_debug_implementations, reason = "Interface isn't Debug")]
pub struct Netstack {
    device: Device,
    iface: Interface,
    socket: net::UnixDatagram,
    tcp: tcp::Driver,
}

impl Netstack {
    async fn drive(&mut self) -> io::Result<Infallible> {
        loop {
            self.poll();
            if let Some(frame) = self.device.tx() {
                self.socket.send(frame).await?;
                self.device.clear_tx();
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
        let mut device = Device::default();
        let ifconfig = iface::Config::new(EthernetAddress(config.mac).into());
        let mut iface = Interface::new(ifconfig, &mut device, Instant::now());
        iface.set_any_ip(true);
        let cidr_v4 = Ipv4Cidr::new(config.address_v4, config.prefix_len_v4);
        let cidr_v6 = Ipv6Cidr::new(config.address_v6, config.prefix_len_v6);
        iface.update_ip_addrs(|addrs| {
            addrs
                .extend_from_slice(&[cidr_v4.into(), cidr_v6.into()])
                .expect("ip addresses fit");
        });
        let (tcp, listener) = tcp::new(config.tcp);
        let netstack = Self {
            device,
            iface,
            socket: config.socket,
            tcp,
        };
        (netstack, listener)
    }

    /// Polls the interface, updating the TCP sockets around it.
    fn poll(&mut self) {
        self.tcp.before_poll();
        let now = Instant::now();
        self.iface
            .poll(now, &mut self.device, &mut self.tcp.lock_sockets());
        self.tcp.after_poll();
    }

    /// Drives the network stack until the guest closes its NIC, which is only noticed on send.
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

    /// Waits for a frame from the guest, a stream change, or the next timer.
    async fn wait(&mut self) -> io::Result<()> {
        // smoltcp only leaves a received frame while a reply is pending.
        debug_assert!(self.device.rx_mut().is_empty(), "rx not consumed");
        let delay = self
            .iface
            .poll_delay(Instant::now(), &self.tcp.lock_sockets());
        tokio::select! {
            // Oversized frames are truncated, then dropped by smoltcp as malformed.
            received = self.socket.recv_buf(self.device.rx_mut()) => received?,
            () = self.tcp.wait() => return Ok(()),
            () = time::sleep(delay.unwrap_or_default().into()), if delay.is_some() => return Ok(())
        };
        if let Some((ip_repr, payload)) = ip::payload(self.device.rx_mut())
            && ip_repr.next_header() == IpProtocol::Tcp
        {
            self.tcp.listen_for_syn(&ip_repr, payload);
        }
        Ok(())
    }
}
