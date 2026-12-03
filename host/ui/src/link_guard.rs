//! The safety jobs that must never wait behind a slow request: STOP and the watchdog feed.
//!
//! `GuardedLink` wraps the real link inside the worker thread. While the host waits for a response
//! (up to `(retries + 1) × timeout`), it reads in slices of at most `SLICE`, and between slices it
//! sends what the guard has due: a StopAll and Heartbeat feeds. Both go with no_reply, so they never
//! open a second request (Part 1 §9.1), and each one is a whole frame written between other whole
//! frames, never inside one.
//!
//! STOP also cancels: every command carries the stop generation it was given under. After a STOP,
//! `write_all` refuses the frames of older commands (and their retries), so nothing asked for
//! before the STOP can run after it.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use haolink::frame::{self, Header};
use haolink::link::Link;
use haolink::messages::msg;

/// The longest time a due STOP or feed can wait inside a read.
pub const SLICE: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug)]
struct Feed {
    timeout_ms: u16,
    next_due: Instant,
}

/// Shared between the UI thread (STOP, close) and the worker thread (the link).
pub struct LinkGuard {
    device: u8,
    host_address: u8,
    next_txn: AtomicU16,
    stop_generation: AtomicU32,
    running_generation: AtomicU32,
    is_stop_frame_due: AtomicBool,
    is_stop_confirm_due: AtomicBool,
    is_closed: AtomicBool,
    feed: Mutex<Option<Feed>>,
    stops_sent: AtomicU32,
    feeds_sent: AtomicU32,
}

/// The time between two Heartbeat feeds: four per timeout, so one lost feed never trips the
/// watchdog (Part 2 §5.3 rule 5 asks for at least three).
pub fn feed_period(timeout_ms: u16) -> Duration {
    Duration::from_millis(u64::from(timeout_ms / 4).max(1))
}

impl LinkGuard {
    pub fn new(device: u8, host_address: u8) -> Self {
        LinkGuard {
            device,
            host_address,
            next_txn: AtomicU16::new(0x8000),
            stop_generation: AtomicU32::new(0),
            running_generation: AtomicU32::new(0),
            is_stop_frame_due: AtomicBool::new(false),
            is_stop_confirm_due: AtomicBool::new(false),
            is_closed: AtomicBool::new(false),
            feed: Mutex::new(None),
            stops_sent: AtomicU32::new(0),
            feeds_sent: AtomicU32::new(0),
        }
    }

    /// STOP: cancels every command given before now, and sends StopAll within one `SLICE`.
    /// The generation goes up first, so a frame checked after the StopAll went out is refused.
    pub fn request_stop(&self) {
        self.stop_generation.fetch_add(1, Ordering::SeqCst);
        self.is_stop_frame_due.store(true, Ordering::SeqCst);
        self.is_stop_confirm_due.store(true, Ordering::SeqCst);
    }

    pub fn stop_generation(&self) -> u32 {
        self.stop_generation.load(Ordering::SeqCst)
    }

    /// The worker sets this before it runs a command: the generation the command was given under.
    pub fn set_running_generation(&self, generation: u32) {
        self.running_generation.store(generation, Ordering::SeqCst);
    }

    /// True once after each STOP: the worker then sends a StopAll that gets a response.
    pub fn take_stop_confirm(&self) -> bool {
        self.is_stop_confirm_due.swap(false, Ordering::SeqCst)
    }

    /// Start feeding the watchdog. Call only after a Heartbeat with a response armed it (rule 6).
    pub fn start_feeding(&self, timeout_ms: u16) {
        let feed = Feed { timeout_ms, next_due: Instant::now() + feed_period(timeout_ms) };
        *self.feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(feed);
    }

    pub fn stop_feeding(&self) {
        *self.feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    pub fn is_feeding(&self) -> bool {
        self.feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_some()
    }

    /// Disconnect: the link refuses every read and write from now on, so a waiting request ends at
    /// once. Feeding stops with it, so an armed watchdog runs out on the device.
    pub fn close(&self) {
        self.is_closed.store(true, Ordering::SeqCst);
        self.stop_feeding();
    }

    pub fn stops_sent(&self) -> u32 {
        self.stops_sent.load(Ordering::SeqCst)
    }

    pub fn feeds_sent(&self) -> u32 {
        self.feeds_sent.load(Ordering::SeqCst)
    }

    fn no_reply_frame(&self, msg_id: u16, payload: &[u8]) -> Vec<u8> {
        let header = Header {
            version: frame::PROTOCOL_VERSION,
            flags: frame::KIND_REQUEST | frame::FLAG_NO_REPLY,
            msg_id,
            // no_reply requests are never cached (Part 1 §9.4 rule 5), so these txn values cannot
            // clash with the host's own.
            txn: self.next_txn.fetch_add(1, Ordering::SeqCst),
            dst: self.device,
            src: self.host_address,
            status: 0,
            reserved: [0; 3],
        };
        frame::build(&header, payload).expect("a small frame always fits")
    }

    /// The frames due now: StopAll first, then a feed.
    fn take_due_frames(&self, now: Instant) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        if self.is_stop_frame_due.swap(false, Ordering::SeqCst) {
            frames.push(self.no_reply_frame(msg::STOP_ALL, &[]));
            self.stops_sent.fetch_add(1, Ordering::SeqCst);
        }
        let mut feed = self.feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(feed) = feed.as_mut() {
            if now >= feed.next_due {
                feed.next_due = now + feed_period(feed.timeout_ms);
                frames.push(self.no_reply_frame(msg::HEARTBEAT, &feed.timeout_ms.to_le_bytes()));
                self.feeds_sent.fetch_add(1, Ordering::SeqCst);
            }
        }
        frames
    }

    fn closed_error() -> io::Error {
        io::Error::new(io::ErrorKind::ConnectionAborted, "disconnected")
    }
}

/// True for the error `write_all` gives a command cancelled by STOP.
pub fn is_cancelled_by_stop(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Interrupted && error.to_string() == CANCELLED
}

const CANCELLED: &str = "cancelled by STOP";

pub struct GuardedLink {
    inner: Box<dyn Link>,
    guard: std::sync::Arc<LinkGuard>,
}

impl GuardedLink {
    pub fn new(inner: Box<dyn Link>, guard: std::sync::Arc<LinkGuard>) -> Self {
        GuardedLink { inner, guard }
    }

    fn send_due(&mut self) -> io::Result<()> {
        for bytes in self.guard.take_due_frames(Instant::now()) {
            self.inner.write_all(&bytes)?;
        }
        Ok(())
    }
}

impl Link for GuardedLink {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.guard.is_closed.load(Ordering::SeqCst) {
            return Err(LinkGuard::closed_error());
        }
        self.send_due()?;
        // Checked after the due StopAll went out: a STOP that came before it always refuses this
        // frame, and a STOP that comes later sends its StopAll after this frame.
        if self.guard.running_generation.load(Ordering::SeqCst) != self.guard.stop_generation() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, CANCELLED));
        }
        self.inner.write_all(bytes)
    }

    fn read_some(&mut self, buffer: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.guard.is_closed.load(Ordering::SeqCst) {
                return Err(LinkGuard::closed_error());
            }
            self.send_due()?;
            let left = deadline.saturating_duration_since(Instant::now());
            let count = self.inner.read_some(buffer, left.min(SLICE))?;
            if count > 0 || left <= SLICE {
                return Ok(count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Every frame written, in order.
    type Written = Arc<Mutex<Vec<Vec<u8>>>>;

    /// Records every write; reads wait the given time and return nothing.
    struct QuietLink {
        written: Written,
    }

    impl Link for QuietLink {
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.written.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }

        fn read_some(&mut self, _buffer: &mut [u8], timeout: Duration) -> io::Result<usize> {
            std::thread::sleep(timeout);
            Ok(0)
        }
    }

    fn guarded() -> (GuardedLink, Arc<LinkGuard>, Written) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let guard = Arc::new(LinkGuard::new(0x01, 0x00));
        let link = GuardedLink::new(Box::new(QuietLink { written: written.clone() }), guard.clone());
        (link, guard, written)
    }

    fn headers(written: &Written) -> Vec<Header> {
        written.lock().unwrap().iter().map(|bytes| frame::parse(bytes).header).collect()
    }

    #[test]
    fn stop_goes_out_inside_a_long_read() {
        let (mut link, guard, written) = guarded();
        let stopper = {
            let guard = guard.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                guard.request_stop();
                Instant::now()
            })
        };
        let mut buffer = [0u8; 64];
        let read_started = Instant::now();
        link.read_some(&mut buffer, Duration::from_millis(300)).unwrap();
        let stop_pressed = stopper.join().unwrap();
        let sent = headers(&written);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].msg_id, msg::STOP_ALL);
        assert_eq!(sent[0].flags, frame::KIND_REQUEST | frame::FLAG_NO_REPLY);
        assert_eq!((sent[0].dst, sent[0].src), (0x01, 0x00));
        assert_eq!(guard.stops_sent(), 1);
        assert!(stop_pressed > read_started);
    }

    #[test]
    fn stop_frame_is_a_valid_frame_with_empty_payload() {
        let (mut link, guard, written) = guarded();
        guard.request_stop();
        link.read_some(&mut [0u8; 8], Duration::ZERO).unwrap();
        let bytes = written.lock().unwrap()[0].clone();
        let mut receiver = frame::Receiver::new(64);
        let frames = receiver.push(&bytes);
        assert_eq!(frames.len(), 1, "CRC or header wrong");
        assert!(frame::parse(&frames[0]).payload.is_empty());
    }

    #[test]
    fn commands_given_before_a_stop_are_refused_after_it() {
        let (mut link, guard, written) = guarded();
        guard.set_running_generation(guard.stop_generation());
        link.write_all(b"first").unwrap();
        guard.request_stop();
        let error = link.write_all(b"second").unwrap_err();
        assert!(is_cancelled_by_stop(&error));
        // The StopAll still went out, before the refusal.
        let sent = written.lock().unwrap().clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], b"first");
        assert_eq!(frame::parse(&sent[1]).header.msg_id, msg::STOP_ALL);
        // A command given after the STOP runs.
        guard.set_running_generation(guard.stop_generation());
        link.write_all(b"third").unwrap();
        assert!(guard.take_stop_confirm());
        assert!(!guard.take_stop_confirm(), "the confirm is due once per STOP");
    }

    #[test]
    fn feeds_four_times_per_timeout_while_reading() {
        let (mut link, guard, written) = guarded();
        guard.start_feeding(200); // a feed every 50 ms
        link.read_some(&mut [0u8; 8], Duration::from_millis(330)).unwrap();
        let feeds = headers(&written);
        assert!((5..=7).contains(&feeds.len()), "{} feeds in 330 ms", feeds.len());
        for header in &feeds {
            assert_eq!(header.msg_id, msg::HEARTBEAT);
            assert_eq!(header.flags & frame::FLAG_NO_REPLY, frame::FLAG_NO_REPLY);
        }
        let payload = frame::parse(&written.lock().unwrap()[0]).payload;
        assert_eq!(payload, 200u16.to_le_bytes());
        guard.stop_feeding();
        let before = guard.feeds_sent();
        link.read_some(&mut [0u8; 8], Duration::from_millis(120)).unwrap();
        assert_eq!(guard.feeds_sent(), before);
    }

    #[test]
    fn close_ends_a_waiting_read_and_stops_feeding() {
        let (mut link, guard, _) = guarded();
        guard.start_feeding(100);
        let closer = {
            let guard = guard.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                guard.close();
            })
        };
        let started = Instant::now();
        let error = link.read_some(&mut [0u8; 8], Duration::from_secs(5)).unwrap_err();
        closer.join().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(!guard.is_feeding());
    }
}
