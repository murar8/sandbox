use smoltcp::{
    phy::ChecksumCapabilities,
    wire::{
        EthernetFrame, EthernetProtocol, IpProtocol, IpRepr, Ipv4Packet, Ipv4Repr, Ipv6ExtHeader,
        Ipv6ExtHeaderRepr, Ipv6Packet, Ipv6Repr,
    },
};

#[cfg(test)]
mod tests;

/// Parses a frame's IP header and payload, past a Hop-by-Hop header as smoltcp does.
///
/// The header's `next_header` then describes the payload.
pub fn payload(frame: &[u8]) -> Option<(IpRepr, &[u8])> {
    let frame = EthernetFrame::new_checked(frame).ok()?;
    match frame.ethertype() {
        EthernetProtocol::Arp | EthernetProtocol::Unknown(_) => None,
        EthernetProtocol::Ipv4 => {
            let v4 = Ipv4Packet::new_checked(frame.payload()).ok()?;
            let repr = Ipv4Repr::parse(&v4, &ChecksumCapabilities::default()).ok()?;
            Some((repr.into(), v4.payload()))
        }
        EthernetProtocol::Ipv6 => {
            let v6 = Ipv6Packet::new_checked(frame.payload()).ok()?;
            let mut repr = Ipv6Repr::parse(&v6).ok()?;
            let mut payload = v6.payload();
            if repr.next_header == IpProtocol::HopByHop {
                let ext = Ipv6ExtHeader::new_checked(payload).ok()?;
                let ext_repr = Ipv6ExtHeaderRepr::parse(&ext).expect("checked header should parse");
                repr.next_header = ext_repr.next_header;
                let offset = ext_repr.header_len().strict_add(ext_repr.data.len());
                payload = payload.split_at(offset).1;
            }
            Some((repr.into(), payload))
        }
    }
}
