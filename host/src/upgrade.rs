//! Firmware upgrade flow (Part 2 §8): Begin, Write by offset, Commit.

use crate::frame::crc32;
use crate::host::{Error, Host, Request};
use crate::messages::{msg, status, status_name, FieldReader};

#[derive(Debug)]
pub enum UpgradeError {
    Link(Error),
    Refused { step: &'static str, status: u8 },
}

impl std::fmt::Display for UpgradeError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpgradeError::Link(error) => write!(out, "{error}"),
            UpgradeError::Refused { step, status } => write!(out, "{step} answered {}", status_name(*status)),
        }
    }
}

impl From<Error> for UpgradeError {
    fn from(error: Error) -> Self {
        UpgradeError::Link(error)
    }
}

/// Sends a whole image to device `dst`. `image_crc` is normally crc32(image); tests pass a wrong one.
/// Does not send Reset: the caller decides when the device restarts.
pub fn send_image(host: &mut Host, dst: u8, image: &[u8], image_crc: u32, max_frame_payload: usize)
                  -> Result<(), UpgradeError> {
    let mut begin = Vec::with_capacity(9);
    begin.extend_from_slice(&(image.len() as u32).to_le_bytes());
    begin.extend_from_slice(&image_crc.to_le_bytes());
    begin.push(0); // target 0: main firmware
    let response = host.request(&Request::new(dst, msg::UPGRADE_BEGIN, &begin))?;
    if response.status != status::OK {
        return Err(UpgradeError::Refused { step: "UpgradeBegin", status: response.status });
    }
    let max_chunk = usize::from(FieldReader::new(&response.payload).u16()).min(max_frame_payload.saturating_sub(4));
    let mut offset = 0usize;
    while offset < image.len() {
        let end = (offset + max_chunk.max(1)).min(image.len());
        let mut write = Vec::with_capacity(4 + end - offset);
        write.extend_from_slice(&(offset as u32).to_le_bytes());
        write.extend_from_slice(&image[offset..end]);
        let response = host.request(&Request::new(dst, msg::UPGRADE_WRITE, &write))?;
        if response.status != status::OK {
            return Err(UpgradeError::Refused { step: "UpgradeWrite", status: response.status });
        }
        offset = FieldReader::new(&response.payload).u32() as usize; // resume where the device is
    }
    let response = host.request(&Request::new(dst, msg::UPGRADE_COMMIT, &[]))?;
    if response.status != status::OK {
        return Err(UpgradeError::Refused { step: "UpgradeCommit", status: response.status });
    }
    Ok(())
}

pub fn image_crc(image: &[u8]) -> u32 {
    crc32(image)
}
