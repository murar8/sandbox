#![warn(unnameable_types)]

mod device;
#[cfg(test)]
mod tests;

use std::{io, net::Ipv4Addr, os::unix::net::UnixDatagram};

use smoltcp::{
    iface::{self, Interface, SocketSet},
    time::Instant,
    wire::{EthernetAddress, Ipv4Cidr},
};
use tokio::{net, time};

use crate::device::Device;

#[derive(Debug)]
pub struct Config {
    /// Address of the netstack on the guest's link.
    pub address: Ipv4Addr,
    /// MAC address of the netstack on the guest's link.
    pub mac: [u8; 6],
    /// Prefix length of the guest's link subnet.
    pub prefix_len: u8,
    /// Connected datagram socket carrying the guest NIC's Ethernet frames, one per datagram.
    pub socket: UnixDatagram,
}

/// A userspace netstack serving a guest NIC.
#[expect(missing_debug_implementations, reason = "Interface isn't Debug")]
pub struct Netstack {
    device: Device,
    iface: Interface,
    /// Socket carrying the guest NIC's Ethernet frames, one per datagram.
    socket: net::UnixDatagram,
}

impl Netstack {
    /// Creates a netstack serving the guest NIC of `config`, consuming its socket.
    ///
    /// # Errors
    ///
    /// Returns an error if the socket can't be registered with the runtime.
    ///
    /// # Panics
    ///
    /// Panics if called outside a tokio runtime, or if `prefix_len` exceeds 32.
    pub fn new(
        Config {
            address,
            mac,
            prefix_len,
            socket,
        }: Config,
    ) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        let socket = net::UnixDatagram::from_std(socket)?;
        let mut device = Device::default();
        let ifconfig = iface::Config::new(EthernetAddress(mac).into());
        let mut iface = Interface::new(ifconfig, &mut device, Instant::now());
        let cidr = Ipv4Cidr::new(address, prefix_len);
        iface.update_ip_addrs(|addrs| addrs.push(cidr.into()).expect("first address fits"));
        Ok(Self {
            device,
            iface,
            socket,
        })
    }

    /// Drives the netstack until the guest closes its NIC, which is only noticed on send. Frames
    /// still queued from the guest are dropped.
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
