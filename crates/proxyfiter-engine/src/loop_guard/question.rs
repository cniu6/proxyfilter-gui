//! Parse only the question of a standard client query (RFC 1035 / RFC 9619).
//! Never retain raw packets. EDNS, flags and transaction IDs are outside its identity.

const HEADER_LEN: usize = 12;
const MAX_NAME: usize = 255;

#[derive(Hash)]
pub(super) struct Question {
    name: Vec<u8>,
    pub(super) qtype: u16,
    class: u16,
}

impl Question {
    pub(super) fn parse(packet: &[u8]) -> Option<Self> {
        let header = packet.get(..HEADER_LEN)?;
        if packet.len() > u16::MAX as usize
            || header[2] & 0xf8 != 0 // response or opcode other than QUERY
            || header[4..6] != [0, 1]
        {
            return None;
        }
        let mut offset = HEADER_LEN;
        loop {
            let len = usize::from(*packet.get(offset)?);
            // The sole QNAME is the first name in the message. There is no
            // preceding label that a legal compression pointer could refer to.
            if len > 63 || offset + 1 + len > HEADER_LEN + MAX_NAME {
                return None;
            }
            offset += 1 + len;
            if len == 0 {
                break;
            }
        }
        let fields = packet.get(offset..offset + 4)?;
        let qtype = u16::from_be_bytes([fields[0], fields[1]]);
        let class = u16::from_be_bytes([fields[2], fields[3]]);
        if qtype == 0 || class == 0 {
            return None;
        }
        // Retain label lengths so that a dot in the label and a separator
        // remain distinct. Length octets are <= 63, unaffected by ASCII folding.
        Some(Self {
            name: packet[HEADER_LEN..offset].to_ascii_lowercase(),
            qtype,
            class,
        })
    }
}
