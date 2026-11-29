//! The host side of Part 1 §9: random starting txn, stop-and-wait, identical retries, matching by
//! (src, txn, msg_id), events kept aside while waiting.

use std::collections::hash_map::RandomState;
use std::collections::VecDeque;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::time::{Duration, Instant};

use crate::frame::{self, Frame, Header};
use crate::link::Link;

/// Part 1 §11.1. A host MAY use a shorter timeout than the row, as long as
/// (retries + 1) × response_timeout stays within the device's reply-cache lifetime.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub response_timeout: Duration,
    pub retries: u32,
    pub byte_timeout: Duration,
    pub reply_cache_lifetime: Duration,
}

impl Timing {
    pub const WIRED: Timing = Timing {
        response_timeout: Duration::from_millis(500),
        retries: 2,
        byte_timeout: Duration::from_millis(100),
        reply_cache_lifetime: Duration::from_secs(2),
    };
    pub const NETWORK: Timing = Timing {
        response_timeout: Duration::from_secs(3),
        retries: 2,
        byte_timeout: Duration::from_secs(1),
        reply_cache_lifetime: Duration::from_secs(10),
    };

    /// The formula of Part 1 §11.1: every retry, and the pause before the last one, must fall inside
    /// the device's cache lifetime.
    pub fn is_safe(&self) -> bool {
        self.response_timeout * (self.retries + 1) + self.byte_timeout <= self.reply_cache_lifetime
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    NoResponse { msg_id: u16, txn: u16, tries: u32 },
    PayloadTooLong,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(out, "link error: {error}"),
            Error::NoResponse { msg_id, txn, tries } => {
                write!(out, "no response to {} (txn {txn}) after {tries} tries", crate::messages::message_name(*msg_id))
            }
            Error::PayloadTooLong => write!(out, "payload longer than 65 535 bytes"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u8,
    pub payload: Vec<u8>,
}

/// What to send: normally only dst, msg_id and payload; tests can also set flags, src and reserved bytes.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub dst: u8,
    pub msg_id: u16,
    pub payload: &'a [u8],
    pub flags: u8,
    pub src: Option<u8>,
    pub reserved: [u8; 3],
}

impl<'a> Request<'a> {
    pub fn new(dst: u8, msg_id: u16, payload: &'a [u8]) -> Self {
        Request { dst, msg_id, payload, flags: frame::KIND_REQUEST, src: None, reserved: [0; 3] }
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct HostCounters {
    pub requests: u32,
    pub retries: u32,
    pub dropped_frames: u32,
}

/// Until GetInfo tells the device's limit: enough for any GetInfo response (25 + 255 bytes).
pub const START_MAX_PAYLOAD: usize = 512;

pub struct Host {
    link: Box<dyn Link>,
    receiver: frame::Receiver,
    last_byte: Instant,
    address: u8,
    next_txn: u16,
    pub timing: Timing,
    events: VecDeque<Frame>,
    pub counters: HostCounters,
    /// Print every frame sent and received on stderr (set HAOLINK_TRACE=1, or set it directly).
    pub is_tracing: bool,
}

fn trace_line(direction: &str, bytes: &[u8]) {
    let shown: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    eprintln!("[haolink {direction}] {shown}");
}

fn random_u16() -> u16 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(Instant::now().elapsed().as_nanos());
    hasher.finish() as u16
}

impl Host {
    /// `address` is 0x00, or 0xE0-0xFE when several hosts share the link (Part 1 §5.1).
    pub fn new(link: Box<dyn Link>, address: u8, timing: Timing) -> Self {
        Host {
            link,
            receiver: frame::Receiver::new(START_MAX_PAYLOAD),
            last_byte: Instant::now(),
            address,
            next_txn: random_u16(), // Part 1 §9.2 rule 1
            timing,
            events: VecDeque::new(),
            counters: HostCounters::default(),
            is_tracing: std::env::var_os("HAOLINK_TRACE").is_some(),
        }
    }

    pub fn address(&self) -> u8 {
        self.address
    }

    /// Accept frames up to `max_payload` bytes. Keep it as small as the device's own limit: a damaged
    /// length field makes the receiver wait for up to max_payload + 20 bytes (Part 1 §12 rule 1).
    pub fn set_max_payload(&mut self, max_payload: usize) {
        self.receiver = frame::Receiver::new(max_payload.clamp(128, frame::MAX_LENGTH));
    }

    /// The start of every connection (Part 3 §6): GetInfo, then use the device's max_payload.
    pub fn start(&mut self, dst: u8) -> Result<crate::messages::DeviceInfo, Error> {
        let response = self.request(&Request::new(dst, crate::messages::msg::GET_INFO, &[]))?;
        let info = crate::messages::DeviceInfo::decode(&response.payload);
        if response.status == crate::messages::status::OK {
            self.set_max_payload(usize::from(info.max_payload));
        }
        Ok(info)
    }

    fn take_txn(&mut self) -> u16 {
        let txn = self.next_txn;
        self.next_txn = self.next_txn.wrapping_add(1);
        txn
    }

    fn header_for(&self, request: &Request<'_>, txn: u16) -> Header {
        Header {
            version: frame::PROTOCOL_VERSION,
            flags: request.flags,
            msg_id: request.msg_id,
            txn,
            dst: request.dst,
            src: request.src.unwrap_or(self.address),
            status: 0,
            reserved: request.reserved,
        }
    }

    /// Reads for at most `wait`; returns the frames that arrived (empty when none).
    fn read_frames(&mut self, wait: Duration) -> Result<Vec<Frame>, Error> {
        let mut buffer = [0u8; 4096];
        let count = self.link.read_some(&mut buffer, wait)?;
        let now = Instant::now();
        if count == 0 {
            if self.receiver.has_partial_frame() && now - self.last_byte >= self.timing.byte_timeout {
                self.receiver.reset();
            }
            return Ok(Vec::new());
        }
        if now - self.last_byte >= self.timing.byte_timeout {
            self.receiver.reset(); // a frame started before a long gap is dropped (§8.2 rule 5)
        }
        self.last_byte = now;
        let (crc_before, bad_before) = (self.receiver.crc_errors, self.receiver.bad_headers);
        let frames = self.receiver.push(&buffer[..count]);
        if self.is_tracing {
            for bytes in &frames {
                trace_line("rx", bytes);
            }
            if self.receiver.crc_errors != crc_before || self.receiver.bad_headers != bad_before {
                eprintln!("[haolink rx] dropped: {} wrong CRC, {} bad header",
                          self.receiver.crc_errors - crc_before, self.receiver.bad_headers - bad_before);
            }
        }
        Ok(frames.iter().map(|bytes| frame::parse(bytes)).collect())
    }

    /// Keeps events; returns a frame that answers (src = dst, txn, msg_id) to this host.
    fn sort_frame(&mut self, frame: Frame, dst: u8, txn: u16, msg_id: u16) -> Option<Response> {
        let header = frame.header;
        match header.kind() {
            frame::KIND_EVENT => {
                self.events.push_back(frame);
                None
            }
            frame::KIND_RESPONSE
                if header.dst == self.address && header.src == dst && header.txn == txn && header.msg_id == msg_id =>
            {
                Some(Response { status: header.status, payload: frame.payload })
            }
            _ => {
                self.counters.dropped_frames += 1; // Part 1 §8.3: no matching open request, or not for us
                None
            }
        }
    }

    /// Sends a request and waits for its response, resending the identical frame on timeout.
    pub fn request(&mut self, request: &Request<'_>) -> Result<Response, Error> {
        let txn = self.take_txn();
        let header = self.header_for(request, txn);
        let bytes = frame::build(&header, request.payload).ok_or(Error::PayloadTooLong)?;
        self.counters.requests += 1;
        for attempt in 0..=self.timing.retries {
            if attempt > 0 {
                self.counters.retries += 1;
                // §9.3 rule 5: a damaged length may hold our receiver; scan its bytes again.
                let found: Vec<Frame> = self.receiver.give_up_partial().iter().map(|bytes| frame::parse(bytes)).collect();
                if let Some(response) = self.sort_frames(found, request.dst, txn, request.msg_id) {
                    return Ok(response);
                }
            }
            if attempt > 0 && attempt == self.timing.retries {
                // §9.3 rule 6: silence, so the device's byte timeout drops a partial frame.
                if let Some(response) = self.read_until(Instant::now() + self.timing.byte_timeout, request.dst, txn,
                                                        request.msg_id)? {
                    return Ok(response);
                }
            }
            if self.is_tracing {
                trace_line(if attempt > 0 { "tx retry" } else { "tx" }, &bytes);
            }
            self.link.write_all(&bytes)?; // a retry never changes a byte (§9.3 rule 3)
            let deadline = Instant::now() + self.timing.response_timeout;
            if let Some(response) = self.read_until(deadline, request.dst, txn, request.msg_id)? {
                return Ok(response);
            }
        }
        Err(Error::NoResponse { msg_id: request.msg_id, txn, tries: self.timing.retries + 1 })
    }

    /// Sorts every frame of one read: events are kept even when they come after the response in the
    /// same read (on a shared bus they always do, Part 1 §11). Returns the matching response, if any.
    fn sort_frames(&mut self, frames: Vec<Frame>, dst: u8, txn: u16, msg_id: u16) -> Option<Response> {
        let mut found = None;
        for frame in frames {
            if let Some(response) = self.sort_frame(frame, dst, txn, msg_id) {
                found.get_or_insert(response);
            }
        }
        found
    }

    /// Reads until `deadline`; returns the matching response as soon as it arrives.
    fn read_until(&mut self, deadline: Instant, dst: u8, txn: u16, msg_id: u16) -> Result<Option<Response>, Error> {
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let frames = self.read_frames(left)?;
            if let Some(response) = self.sort_frames(frames, dst, txn, msg_id) {
                return Ok(Some(response));
            }
        }
        Ok(None)
    }

    /// Sends a request that gets no response: no_reply set, or broadcast.
    pub fn send_only(&mut self, request: &Request<'_>) -> Result<u16, Error> {
        let txn = self.take_txn();
        let header = self.header_for(request, txn);
        let bytes = frame::build(&header, request.payload).ok_or(Error::PayloadTooLong)?;
        self.link.write_all(&bytes)?;
        Ok(txn)
    }

    /// Sends a request and checks that nothing answers it within `wait` (for conformance checks).
    pub fn expect_silence(&mut self, request: &Request<'_>, wait: Duration) -> Result<bool, Error> {
        let txn = self.send_only(request)?;
        let deadline = Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            for frame in self.read_frames(left)? {
                let header = frame.header;
                if header.kind() == frame::KIND_RESPONSE && header.txn == txn && header.msg_id == request.msg_id {
                    return Ok(false);
                }
                if header.kind() == frame::KIND_EVENT {
                    self.events.push_back(frame);
                }
            }
        }
        Ok(true)
    }

    /// Waits up to `wait` and returns the events received so far, oldest first.
    pub fn take_events(&mut self, wait: Duration) -> Result<Vec<Frame>, Error> {
        let deadline = Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            for frame in self.read_frames(left)? {
                if frame.header.kind() == frame::KIND_EVENT {
                    self.events.push_back(frame);
                } else {
                    self.counters.dropped_frames += 1;
                }
            }
        }
        Ok(self.events.drain(..).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A device in one function: answers each request with its response and an event in the same
    /// read, as a shared-bus device does (Part 1 §11).
    struct ResponseThenEvent {
        pending: VecDeque<u8>,
    }

    impl Link for ResponseThenEvent {
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            let request = frame::parse(bytes);
            let response = Header {
                version: frame::PROTOCOL_VERSION,
                flags: frame::KIND_RESPONSE,
                dst: request.header.src,
                src: request.header.dst,
                ..request.header
            };
            let event = Header { flags: frame::KIND_EVENT, msg_id: 0x0020, txn: 7, dst: 0, ..response };
            self.pending.extend(frame::build(&response, &[]).expect("fits"));
            self.pending.extend(frame::build(&event, b"\x01hi").expect("fits"));
            Ok(())
        }

        fn read_some(&mut self, buffer: &mut [u8], _timeout: Duration) -> io::Result<usize> {
            let count = self.pending.len().min(buffer.len());
            for (slot, byte) in buffer.iter_mut().zip(self.pending.drain(..count)) {
                *slot = byte;
            }
            Ok(count)
        }
    }

    #[test]
    fn event_in_the_same_read_as_the_response_is_kept() {
        let link = ResponseThenEvent { pending: VecDeque::new() };
        let mut host = Host::new(Box::new(link), 0x00, Timing::WIRED);
        let response = host.request(&Request::new(0x01, 0x0001, &[])).expect("response");
        assert_eq!(response.status, 0);
        let events = host.take_events(Duration::ZERO).expect("events");
        assert_eq!(events.len(), 1, "the event after the response was lost");
        assert_eq!(events[0].header.txn, 7);
    }
}
