use std::mem;

use smoltcp::{
    iface::{self, Interface},
    time::{Duration, Instant},
    wire::{EthernetAddress, IpCidr, IpProtocol},
};

use crate::{device::Device, ip, tcp};

#[cfg(test)]
mod tests;

/// A userspace network stack, exchanging Ethernet frames with a guest NIC without doing I/O.
pub struct Stack {
    device: Device,
    iface: Interface,
    tcp: tcp::Driver,
}

impl Stack {
    /// Waits for a stream to change a socket or be dropped.
    pub async fn changed(&self) {
        self.tcp.wait().await;
    }

    /// Marks the frame returned by [`Self::transmit`] as sent.
    pub fn clear_tx(&mut self) {
        self.device.clear_tx();
    }

    /// Creates a network stack at `addrs` on the link, and a listener for the guest's TCP
    /// connections.
    ///
    /// # Panics
    ///
    /// Panics if the TCP keep-alive interval isn't shorter than the idle timeout.
    pub fn new(
        mac: EthernetAddress,
        addrs: [IpCidr; 2],
        tcp: tcp::Config,
        now: Instant,
    ) -> (Self, tcp::Listener) {
        let mut device = Device::default();
        let ifconfig = iface::Config::new(mac.into());
        let mut iface = Interface::new(ifconfig, &mut device, now);
        iface.set_any_ip(true);
        iface.update_ip_addrs(|ip_addrs| {
            ip_addrs
                .extend_from_slice(&addrs)
                .expect("ip addresses fit");
        });
        let (tcp, listener) = tcp::new(tcp);
        (Self { device, iface, tcp }, listener)
    }

    /// Polls the interface, then updates the TCP sockets.
    pub fn poll(&mut self, now: Instant) {
        self.iface
            .poll(now, &mut self.device, &mut self.tcp.lock_sockets());
        self.tcp.after_poll();
    }

    /// Returns how long until the next poll is due, if a timer is pending.
    pub fn poll_delay(&mut self, now: Instant) -> Option<Duration> {
        self.iface.poll_delay(now, &self.tcp.lock_sockets())
    }

    /// Takes a frame from the guest, handled by the next poll, leaving `frame` empty.
    pub fn receive(&mut self, frame: &mut Vec<u8>) {
        let rx = self.device.rx_mut();
        // smoltcp only leaves a received frame while a reply is pending.
        debug_assert!(rx.is_empty(), "rx not consumed");
        mem::swap(rx, frame);
        if let Some((ip_repr, payload)) = ip::payload(rx)
            && ip_repr.next_header() == IpProtocol::Tcp
        {
            self.tcp.listen_for_syn(&ip_repr, payload);
        }
    }

    /// Returns the next frame for the guest, if any.
    pub fn transmit(&self) -> Option<&[u8]> {
        self.device.tx()
    }
}
