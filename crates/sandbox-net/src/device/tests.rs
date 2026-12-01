use smoltcp::{
    phy::{self, Device as _},
    time::Instant,
};

use super::Device;

/// Fills the device's outgoing buffer with `frame`.
fn transmit(device: &mut Device, frame: &[u8]) {
    let token = device.transmit(Instant::ZERO).unwrap();
    phy::TxToken::consume(token, frame.len(), |buffer| buffer.copy_from_slice(frame));
}

#[test]
fn reports_max_frame_len() {
    let device = Device::default();
    assert_eq!(device.capabilities().max_transmission_unit, 1514);
}

#[test]
fn receives_nothing_without_frame() {
    let mut device = Device::default();
    assert!(device.receive(Instant::ZERO).is_none(), "unexpected tokens");
}

#[test]
fn receives_and_clears_frame() {
    let mut device = Device::default();
    device.rx_mut().extend([1, 2, 3]);
    let (rx, _) = device.receive(Instant::ZERO).unwrap();
    phy::RxToken::consume(rx, |frame| assert_eq!(frame, [1, 2, 3]));
    assert!(device.rx_mut().is_empty(), "rx not cleared");
}

#[test]
fn defers_receive_while_tx_pending() {
    let mut device = Device::default();
    device.rx_mut().extend([1, 2, 3]);
    transmit(&mut device, &[4]);
    assert!(device.receive(Instant::ZERO).is_none(), "unexpected tokens");
}

#[test]
fn transmits_frame() {
    let mut device = Device::default();
    assert_eq!(device.tx(), None);
    transmit(&mut device, &[1, 2, 3]);
    assert_eq!(device.tx(), Some(&[1, 2, 3][..]));
}

#[test]
fn defers_transmit_while_tx_pending() {
    let mut device = Device::default();
    transmit(&mut device, &[1]);
    assert!(device.transmit(Instant::ZERO).is_none(), "unexpected token");
}

#[test]
fn clears_tx() {
    let mut device = Device::default();
    transmit(&mut device, &[1]);
    device.clear_tx();
    assert_eq!(device.tx(), None);
}
