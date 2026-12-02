#![warn(unnameable_types)]

mod device;
#[cfg(test)]
mod tests;

use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr},
};

use smoltcp::{
    iface::{self, Interface, SocketSet},
    time::Instant,
    wire::{EthernetAddress, Ipv4Cidr, Ipv6Cidr},
};
use tokio::{net, time};

use crate::device::Device;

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
}

/// A userspace network stack serving a guest NIC.
#[expect(missing_debug_implementations, reason = "Interface isn't Debug")]
pub struct Netstack {
    device: Device,
    iface: Interface,
    socket: net::UnixDatagram,
}

impl Netstack {
    /// Creates a network stack serving the guest NIC of `config`, consuming its socket.
    ///
    /// # Panics
    ///
    /// Panics if `prefix_len_v4` exceeds 32 or `prefix_len_v6` exceeds 128.
    pub fn new(config: Config) -> Self {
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
        Self {
            device,
            iface,
            socket: config.socket,
        }
    }

    /// Drives the network stack until the guest closes its NIC, which is only noticed on send.
    /// Frames still queued from the guest are dropped.
    ///
    /// # Errors
    ///
    /// Returns the socket's I/O error.
    pub async fn run(mut self) -> io::Result<()> {
        let mut sockets = SocketSet::new(vec![]);
        loop {
            let now = Instant::now();
            self.iface.poll(now, &mut self.device, &mut sockets);
            if let Some(frame) = self.device.tx() {
                match self.socket.send(frame).await {
                    Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => return Ok(()),
                    Err(err) => return Err(err),
                    Ok(_) => {
                        self.device.clear_tx();
                        continue;
                    }
                }
            }
            // smoltcp only leaves a received frame while a reply is pending.
            debug_assert!(self.device.rx_mut().is_empty(), "rx not consumed");
            let delay = self.iface.poll_delay(Instant::now(), &sockets);
            tokio::select! {
                // Oversized frames are truncated, then dropped by smoltcp as malformed.
                received = self.socket.recv_buf(self.device.rx_mut()) => { received?; }
                () = time::sleep(delay.unwrap_or_default().into()), if delay.is_some() => {}
            }
        }
    }
}
