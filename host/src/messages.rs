//! Core message ids, codes and payloads (Part 2). The ids and codes come from schema/core.toml;
//! tests/vectors.rs checks them against it.

pub mod msg {
    pub const PING: u16 = 0x0001;
    pub const GET_INFO: u16 = 0x0002;
    pub const HEARTBEAT: u16 = 0x0003;
    pub const GET_STATS: u16 = 0x0004;
    pub const RESET: u16 = 0x0005;
    pub const STOP_ALL: u16 = 0x0006;
    pub const PARAM_GET: u16 = 0x0010;
    pub const PARAM_SET: u16 = 0x0011;
    pub const LOG: u16 = 0x0020;
    pub const FAULT: u16 = 0x0021;
    pub const JOB_DONE: u16 = 0x0022;
    pub const BOOT: u16 = 0x0023;
    pub const UPGRADE_BEGIN: u16 = 0x0030;
    pub const UPGRADE_WRITE: u16 = 0x0031;
    pub const UPGRADE_COMMIT: u16 = 0x0032;
    pub const UPGRADE_ABORT: u16 = 0x0033;
}

pub mod status {
    pub const OK: u8 = 0;
    pub const UNKNOWN_MSG: u8 = 1;
    pub const BAD_LENGTH: u8 = 2;
    pub const BAD_PARAM: u8 = 3;
    pub const BUSY: u8 = 4;
    pub const NOT_READY: u8 = 5;
    pub const NOT_ALLOWED: u8 = 6;
    pub const FAILED: u8 = 7;
    pub const UNSUPPORTED: u8 = 8;
    pub const ACCEPTED: u8 = 9;
}

pub const FAULT_LINK_LOST: u16 = 0x0001;

pub fn status_name(code: u8) -> String {
    let names = [
        "ok", "unknown_msg", "bad_length", "bad_param", "busy", "not_ready", "not_allowed", "failed", "unsupported",
        "accepted",
    ];
    match names.get(usize::from(code)) {
        Some(name) => (*name).to_string(),
        None if code >= 64 => format!("project_{code}"),
        None => format!("reserved_{code}"),
    }
}

pub fn message_name(msg_id: u16) -> String {
    let name = match msg_id {
        msg::PING => "Ping",
        msg::GET_INFO => "GetInfo",
        msg::HEARTBEAT => "Heartbeat",
        msg::GET_STATS => "GetStats",
        msg::RESET => "Reset",
        msg::STOP_ALL => "StopAll",
        msg::PARAM_GET => "ParamGet",
        msg::PARAM_SET => "ParamSet",
        msg::LOG => "Log",
        msg::FAULT => "Fault",
        msg::JOB_DONE => "JobDone",
        msg::BOOT => "Boot",
        msg::UPGRADE_BEGIN => "UpgradeBegin",
        msg::UPGRADE_WRITE => "UpgradeWrite",
        msg::UPGRADE_COMMIT => "UpgradeCommit",
        msg::UPGRADE_ABORT => "UpgradeAbort",
        _ => return format!("0x{msg_id:04x}"),
    };
    name.to_string()
}

/// Reads little-endian fields; a missing field at the end reads as 0 (Part 3 rule 2.2).
pub struct FieldReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> FieldReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        FieldReader { bytes, offset: 0 }
    }

    fn take(&mut self, size: usize) -> Vec<u8> {
        let mut out = vec![0u8; size];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = self.bytes.get(self.offset + i).copied().unwrap_or(0);
        }
        self.offset += size;
        out
    }

    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    pub fn u16(&mut self) -> u16 {
        let bytes = self.take(2);
        u16::from_le_bytes([bytes[0], bytes[1]])
    }

    pub fn u32(&mut self) -> u32 {
        let bytes = self.take(4);
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    pub fn array(&mut self, size: usize) -> Vec<u8> {
        self.take(size)
    }

    /// u8 length, then UTF-8 (Part 2 §3).
    pub fn text(&mut self) -> String {
        let len = usize::from(self.u8());
        String::from_utf8_lossy(&self.take(len)).into_owned()
    }

    pub fn rest(&mut self) -> Vec<u8> {
        let rest = self.bytes.get(self.offset..).unwrap_or(&[]).to_vec();
        self.offset = self.bytes.len();
        rest
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub proto_version: u8,
    pub fw_version: (u8, u8, u8),
    pub max_payload: u16,
    pub device_type: u16,
    pub schema_crc: u32,
    pub uid: Vec<u8>,
    pub name: String,
}

impl DeviceInfo {
    pub fn decode(payload: &[u8]) -> Self {
        let mut reader = FieldReader::new(payload);
        DeviceInfo {
            proto_version: reader.u8(),
            fw_version: (reader.u8(), reader.u8(), reader.u8()),
            max_payload: reader.u16(),
            device_type: reader.u16(),
            schema_crc: reader.u32(),
            uid: reader.array(12),
            name: reader.text(),
        }
    }
}

pub const STAT_NAMES: [&str; 7] =
    ["uptime_ms", "rx_frames", "tx_frames", "rx_crc_errors", "rx_bad_frames", "rx_overflows", "dropped_events"];

pub fn decode_stats(payload: &[u8]) -> Vec<(&'static str, u32)> {
    let mut reader = FieldReader::new(payload);
    STAT_NAMES.iter().map(|name| (*name, reader.u32())).collect()
}

/// Parameter type codes (Part 2 §6.1).
pub const PARAM_TYPES: [&str; 11] = ["u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64", "f32", "bool", "str"];

pub fn param_type_code(name: &str) -> Option<u8> {
    PARAM_TYPES.iter().position(|known| *known == name).map(|index| index as u8)
}

/// Encodes a parameter value written as text ("1000", "-3", "1.5", "true", "hao-lab").
pub fn encode_param_value(type_code: u8, text: &str) -> Result<Vec<u8>, String> {
    let message = format!("'{text}' is not a valid {}", PARAM_TYPES.get(usize::from(type_code)).unwrap_or(&"?"));
    Ok(match type_code {
        0 => text.parse::<u8>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        1 => text.parse::<i8>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        2 => text.parse::<u16>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        3 => text.parse::<i16>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        4 => text.parse::<u32>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        5 => text.parse::<i32>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        6 => text.parse::<u64>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        7 => text.parse::<i64>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        8 => text.parse::<f32>().map_err(|_| message.clone())?.to_le_bytes().to_vec(),
        9 => vec![u8::from(text.parse::<bool>().map_err(|_| message.clone())?)],
        10 => {
            if text.len() > 255 {
                return Err("text longer than 255 bytes".to_string());
            }
            let mut value = vec![text.len() as u8];
            value.extend_from_slice(text.as_bytes());
            value
        }
        _ => return Err(format!("unknown type code {type_code}")),
    })
}

/// Shows a parameter value; an empty value (write-only, Part 2 §6.4) shows as "(hidden)".
pub fn show_param_value(type_code: u8, value: &[u8]) -> String {
    if value.is_empty() {
        return "(hidden)".to_string();
    }
    let mut padded = value.to_vec();
    padded.resize(8, 0);
    let bytes8 = [padded[0], padded[1], padded[2], padded[3], padded[4], padded[5], padded[6], padded[7]];
    match type_code {
        0 => padded[0].to_string(),
        1 => (padded[0] as i8).to_string(),
        2 => u16::from_le_bytes([padded[0], padded[1]]).to_string(),
        3 => i16::from_le_bytes([padded[0], padded[1]]).to_string(),
        4 => u32::from_le_bytes([padded[0], padded[1], padded[2], padded[3]]).to_string(),
        5 => i32::from_le_bytes([padded[0], padded[1], padded[2], padded[3]]).to_string(),
        6 => u64::from_le_bytes(bytes8).to_string(),
        7 => i64::from_le_bytes(bytes8).to_string(),
        8 => f32::from_le_bytes([padded[0], padded[1], padded[2], padded[3]]).to_string(),
        9 => (padded[0] != 0).to_string(),
        10 => FieldReader::new(value).text(),
        _ => format!("{value:02x?}"),
    }
}

/// One line for an event's payload (Log, Fault, JobDone, Boot); other events show as hex.
pub fn describe_event(msg_id: u16, payload: &[u8]) -> String {
    let mut reader = FieldReader::new(payload);
    match msg_id {
        msg::LOG => {
            let level = reader.u8();
            format!("level {level}: {}", String::from_utf8_lossy(&reader.rest()))
        }
        msg::FAULT => {
            let code = reader.u16();
            let is_active = reader.u8() != 0;
            format!("code 0x{code:04x} {} detail {:02x?}", if is_active { "raised" } else { "cleared" }, reader.rest())
        }
        msg::JOB_DONE => {
            let (job_msg_id, txn, final_status) = (reader.u16(), reader.u16(), reader.u8());
            format!("{} txn {txn}: {}", message_name(job_msg_id), status_name(final_status))
        }
        msg::BOOT => format!("reset reason {}", reader.u8()),
        _ => format!("{payload:02x?}"),
    }
}
