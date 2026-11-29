//! Passive capture: records every byte a link delivers into a pcap file that Wireshark opens with
//! tools/wireshark/haolink.lua (link type USER0). It never sends a byte, so it can listen on a
//! shared RS-485 bus without taking part.
//!
//! Records are cut at gaps in the byte flow, not by the receiver, so damaged frames and junk stay
//! visible: the Wireshark plugin finds the frames inside each record and marks a wrong CRC.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::link::Link;

pub const LINKTYPE_USER0: u32 = 147;
const PCAP_MAGIC: u32 = 0xA1B2_C3D4;
const SNAP_LENGTH: u32 = 65_535;
/// A record never grows past this, even on a link that never goes quiet.
const RECORD_MAX: usize = 65_535;

pub struct PcapWriter<W: Write> {
    out: W,
}

impl PcapWriter<BufWriter<File>> {
    pub fn create(path: &Path) -> io::Result<Self> {
        PcapWriter::new(BufWriter::new(File::create(path)?))
    }
}

impl<W: Write> PcapWriter<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        out.write_all(&PCAP_MAGIC.to_le_bytes())?;
        out.write_all(&2u16.to_le_bytes())?; // version 2.4
        out.write_all(&4u16.to_le_bytes())?;
        out.write_all(&0i32.to_le_bytes())?; // time zone
        out.write_all(&0u32.to_le_bytes())?; // accuracy
        out.write_all(&SNAP_LENGTH.to_le_bytes())?;
        out.write_all(&LINKTYPE_USER0.to_le_bytes())?;
        Ok(PcapWriter { out })
    }

    pub fn write_record(&mut self, time: SystemTime, bytes: &[u8]) -> io::Result<()> {
        let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        let length = bytes.len() as u32;
        self.out.write_all(&(since_epoch.as_secs() as u32).to_le_bytes())?;
        self.out.write_all(&since_epoch.subsec_micros().to_le_bytes())?;
        self.out.write_all(&length.to_le_bytes())?;
        self.out.write_all(&length.to_le_bytes())?;
        self.out.write_all(bytes)
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureCounts {
    pub records: u32,
    pub bytes: u64,
}

/// Reads `link` until `duration` has passed; a quiet gap of at least `gap` ends a record.
pub fn capture<W: Write>(link: &mut dyn Link, writer: &mut PcapWriter<W>, duration: Duration, gap: Duration)
                         -> io::Result<CaptureCounts> {
    let end = Instant::now() + duration;
    let mut counts = CaptureCounts::default();
    let mut record: Vec<u8> = Vec::new();
    let mut record_time = SystemTime::now();
    let mut buffer = [0u8; 4096];
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let count = link.read_some(&mut buffer, left.min(gap))?;
        if (count == 0 || record.len() + count > RECORD_MAX) && !record.is_empty() {
            writer.write_record(record_time, &record)?;
            counts.records += 1;
            record.clear();
        }
        if count > 0 {
            if record.is_empty() {
                record_time = SystemTime::now();
            }
            record.extend_from_slice(&buffer[..count]);
            counts.bytes += count as u64;
        }
    }
    if !record.is_empty() {
        writer.write_record(record_time, &record)?;
        counts.records += 1;
    }
    writer.flush()?;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Hands out preset pieces; an empty piece is a quiet gap.
    struct ScriptedLink(VecDeque<Vec<u8>>);

    impl Link for ScriptedLink {
        fn write_all(&mut self, _bytes: &[u8]) -> io::Result<()> {
            panic!("a capture must never send");
        }

        fn read_some(&mut self, buffer: &mut [u8], timeout: Duration) -> io::Result<usize> {
            match self.0.pop_front() {
                Some(piece) if !piece.is_empty() => {
                    buffer[..piece.len()].copy_from_slice(&piece);
                    Ok(piece.len())
                }
                _ => {
                    std::thread::sleep(timeout);
                    Ok(0)
                }
            }
        }
    }

    #[test]
    fn records_are_cut_at_quiet_gaps() {
        let mut link = ScriptedLink(VecDeque::from([vec![0xA5, 0x5A], vec![1, 2, 3], vec![], vec![9], vec![]]));
        let mut writer = PcapWriter::new(Vec::new()).expect("header");
        let counts = capture(&mut link, &mut writer, Duration::from_millis(60), Duration::from_millis(5))
            .expect("capture");
        assert_eq!(counts, CaptureCounts { records: 2, bytes: 6 });
        let file = writer.into_inner();
        assert_eq!(&file[..4], &PCAP_MAGIC.to_le_bytes());
        assert_eq!(&file[20..24], &LINKTYPE_USER0.to_le_bytes());
        let first_length = u32::from_le_bytes(file[32..36].try_into().expect("4 bytes")) as usize;
        assert_eq!(&file[40..40 + first_length], &[0xA5, 0x5A, 1, 2, 3]);
        assert_eq!(&file[file.len() - 1..], &[9]);
    }
}
