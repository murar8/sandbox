use smoltcp::{
    phy::{self, DeviceCapabilities},
    time::Instant,
    wire::ETHERNET_HEADER_LEN,
};

#[cfg(test)]
mod tests;

/// Maximum Ethernet payload length, the guest's IP MTU.
const ETH_DATA_LEN: usize = 1500;

/// Maximum Ethernet frame length excluding FCS.
pub const MAX_FRAME_LEN: usize = ETH_DATA_LEN + ETHERNET_HEADER_LEN;

/// The guest NIC as seen by smoltcp, backed by one-frame buffers the caller fills and drains.
#[derive(Debug)]
pub struct Device {
    /// Frame from the guest awaiting smoltcp, empty once consumed.
    rx_buffer: Vec<u8>,
    /// Frame from smoltcp awaiting the guest, empty once sent.
    tx_buffer: Vec<u8>,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            rx_buffer: Vec::with_capacity(MAX_FRAME_LEN),
            tx_buffer: Vec::with_capacity(MAX_FRAME_LEN),
        }
    }
}

impl Device {
    /// Marks the pending frame as sent.
    pub fn clear_tx(&mut self) {
        self.tx_buffer.clear();
    }

    /// Buffer to fill with the next frame from the guest, empty when free.
    pub const fn rx_mut(&mut self) -> &mut Vec<u8> {
        &mut self.rx_buffer
    }

    /// Frame awaiting the guest, if any.
    pub fn tx(&self) -> Option<&[u8]> {
        let pending = !self.tx_buffer.is_empty();
        pending.then_some(&self.tx_buffer)
    }
}

impl phy::Device for Device {
    type RxToken<'a> = Token<'a>;
    type TxToken<'a> = Token<'a>;

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.max_transmission_unit = MAX_FRAME_LEN;
        capabilities
    }

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let ready = !self.rx_buffer.is_empty() && self.tx_buffer.is_empty();
        ready.then_some((Token(&mut self.rx_buffer), Token(&mut self.tx_buffer)))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        self.tx_buffer
            .is_empty()
            .then_some(Token(&mut self.tx_buffer))
    }
}

/// A frame buffer lent to smoltcp, holding a received frame or filled with one to transmit.
#[derive(Debug)]
pub struct Token<'a>(&'a mut Vec<u8>);

impl phy::RxToken for Token<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        let result = f(self.0);
        self.0.clear();
        result
    }
}

impl phy::TxToken for Token<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        self.0.resize(len, 0);
        f(self.0)
    }
}
