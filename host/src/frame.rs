//! HaoLink frame layer (Part 1): CRC-32, header, frame building and the receiver.

pub const MAGIC: [u8; 2] = [0xA5, 0x5A];
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_SIZE: usize = 16;
pub const CRC_SIZE: usize = 4;
pub const FRAME_OVERHEAD: usize = HEADER_SIZE + CRC_SIZE;
pub const MAX_LENGTH: usize = 65_535;

pub const KIND_MASK: u8 = 0x03;
pub const KIND_REQUEST: u8 = 0;
pub const KIND_RESPONSE: u8 = 1;
pub const KIND_EVENT: u8 = 2;
pub const KIND_NOT_USED: u8 = 3;
pub const FLAG_NO_REPLY: u8 = 0x04;
/// Flag bit 3, kept for signing (Part 1 Annex B); a reserved bit until 1.1.
pub const FLAG_SIGNED_RESERVED: u8 = 0x08;

pub const ADDRESS_HOST: u8 = 0x00;
pub const ADDRESS_BROADCAST: u8 = 0xFF;

/// 0x00 and 0xE0-0xFE (Part 1 §5).
pub fn is_host_address(address: u8) -> bool {
    address == ADDRESS_HOST || (0xE0..=0xFE).contains(&address)
}

/// CRC-32/ISO-HDLC, chained like zlib: start with 0, pass the last result to continue.
/// Bit by bit on purpose: the C library uses a table, so the two check each other.
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut value = !crc;
    for &byte in data {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = if value & 1 != 0 { (value >> 1) ^ 0xEDB8_8320 } else { value >> 1 };
        }
    }
    !value
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub version: u8,
    pub flags: u8,
    pub msg_id: u16,
    pub txn: u16,
    pub dst: u8,
    pub src: u8,
    pub status: u8,
    pub reserved: [u8; 3],
}

impl Header {
    pub fn kind(&self) -> u8 {
        self.flags & KIND_MASK
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub header: Header,
    pub payload: Vec<u8>,
}

/// The whole frame: magic, header, payload, CRC. None when the payload is longer than 65 535 bytes.
pub fn build(header: &Header, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() > MAX_LENGTH {
        return None;
    }
    let mut frame = Vec::with_capacity(payload.len() + FRAME_OVERHEAD);
    frame.extend_from_slice(&MAGIC);
    frame.push(header.version);
    frame.push(header.flags);
    frame.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    frame.extend_from_slice(&header.msg_id.to_le_bytes());
    frame.extend_from_slice(&header.txn.to_le_bytes());
    frame.push(header.dst);
    frame.push(header.src);
    frame.push(header.status);
    frame.extend_from_slice(&header.reserved);
    frame.extend_from_slice(payload);
    let crc = crc32(&frame[2..]);
    frame.extend_from_slice(&crc.to_le_bytes());
    Some(frame)
}

/// Reads a frame the receiver has already checked (magic, header, length, CRC).
pub fn parse(frame: &[u8]) -> Frame {
    let length = usize::from(u16::from_le_bytes([frame[4], frame[5]]));
    Frame {
        header: Header {
            version: frame[2],
            flags: frame[3],
            msg_id: u16::from_le_bytes([frame[6], frame[7]]),
            txn: u16::from_le_bytes([frame[8], frame[9]]),
            dst: frame[10],
            src: frame[11],
            status: frame[12],
            reserved: [frame[13], frame[14], frame[15]],
        },
        payload: frame[HEADER_SIZE..HEADER_SIZE + length].to_vec(),
    }
}

/// The receiver of Part 1 §8.2: finds frames in a byte stream, rescans after a failed check.
pub struct Receiver {
    held: Vec<u8>,
    max_payload: usize,
    pub crc_errors: u32,
    pub bad_headers: u32,
}

impl Receiver {
    pub fn new(max_payload: usize) -> Self {
        Receiver { held: Vec::new(), max_payload, crc_errors: 0, bad_headers: 0 }
    }

    /// Drops a partial frame (byte timeout, §8.2 rule 5).
    pub fn reset(&mut self) {
        self.held.clear();
    }

    pub fn has_partial_frame(&self) -> bool {
        self.held.len() >= 2
    }

    /// Gives up the partial frame at the front, as after a failed check (§8.2 rule 4): the bytes
    /// after its first A5 are scanned again. Returns any whole frame found in them.
    pub fn give_up_partial(&mut self) -> Vec<Vec<u8>> {
        if self.held.len() < 2 {
            return Vec::new();
        }
        self.held.remove(0);
        self.push(&[])
    }

    /// Feeds bytes; returns every whole frame with a correct CRC, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.held.extend_from_slice(bytes);
        let mut frames = Vec::new();
        loop {
            self.drop_until_magic();
            if self.held.len() < HEADER_SIZE {
                return frames;
            }
            let length = usize::from(u16::from_le_bytes([self.held[4], self.held[5]]));
            let kind = self.held[3] & KIND_MASK;
            if self.held[2] != PROTOCOL_VERSION || kind == KIND_NOT_USED || length > self.max_payload {
                self.bad_headers += 1;
                self.held.remove(0); // rescan from the byte after the failed A5 (rule 4)
                continue;
            }
            let total = length + FRAME_OVERHEAD;
            if self.held.len() < total {
                return frames;
            }
            let body_end = total - CRC_SIZE;
            let received = u32::from_le_bytes([
                self.held[body_end],
                self.held[body_end + 1],
                self.held[body_end + 2],
                self.held[body_end + 3],
            ]);
            if crc32(&self.held[2..body_end]) != received {
                self.crc_errors += 1;
                self.held.remove(0);
                continue;
            }
            frames.push(self.held.drain(..total).collect());
        }
    }

    /// Keeps bytes from the first "A5 5A", or a lone A5 at the very end.
    fn drop_until_magic(&mut self) {
        let start = (0..self.held.len())
            .find(|&i| self.held[i] == MAGIC[0] && (i + 1 == self.held.len() || self.held[i + 1] == MAGIC[1]))
            .unwrap_or(self.held.len());
        self.held.drain(..start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ping(txn: u16) -> Vec<u8> {
        let header = Header { version: PROTOCOL_VERSION, msg_id: 1, txn, dst: 1, ..Header::default() };
        build(&header, b"hi").expect("fits")
    }

    /// Part 1 §12 rule 1: after a damaged length the receiver holds every following byte until
    /// max_payload + 20 bytes have arrived. With a small limit the next frames come out at once;
    /// with a 64 KB limit 300 good frames (6.6 KB) are all still held, far past any response timeout.
    #[test]
    fn damaged_length_holds_at_most_max_payload() {
        let mut damaged = ping(0);
        damaged[5] = 0x40; // length 0x4002: one flipped bit in the length field
        let count_out = |max_payload: usize| {
            let mut receiver = Receiver::new(max_payload);
            let mut stream = damaged.clone();
            for txn in 1..=300u16 {
                stream.extend(ping(txn));
            }
            receiver.push(&stream).len()
        };
        assert_eq!(count_out(256), 300); // the rescan finds every frame in the bytes already held
        assert_eq!(count_out(65_535), 0);
    }
}
