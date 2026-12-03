//! C and Rust read the same random streams and must agree byte for byte: the same frames, in the
//! same order, and the same error counts. The two receivers were written apart from the spec, so a
//! difference means one of them (or the spec) is wrong. The C side runs as a program
//! (c/tests/stream_dump), never linked in (docs/decisions.md: the two check each other).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Once;

use haolink::frame::{self, Header, Receiver};

const STREAMS: u32 = 400;

static BUILD: Once = Once::new();

fn stream_dump() -> PathBuf {
    let tests_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("c").join("tests");
    BUILD.call_once(|| {
        let made = Command::new("make").args(["-s", "-C"]).arg(&tests_dir).arg("build/stream_dump").status().expect("make");
        assert!(made.success(), "make -C c/tests build/stream_dump failed");
    });
    tests_dir.join("build").join("stream_dump")
}

/// xorshift32: a fixed seed gives the same streams on every run.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

/// Good frames, damaged frames and junk, mixed: what a noisy UART delivers.
fn random_stream(random: &mut Random) -> Vec<u8> {
    let mut stream = Vec::new();
    for _ in 0..random.below(12) + 1 {
        match random.below(10) {
            0 => stream.extend((0..random.below(40)).map(|_| random.byte())),
            1 => stream.extend([0xA5, 0x5A, 0xA5]),
            _ => {
                let header = Header {
                    version: if random.below(12) == 0 { 2 } else { frame::PROTOCOL_VERSION },
                    flags: random.byte() & 0x07,
                    msg_id: random.below(0x1100) as u16,
                    txn: random.byte().into(),
                    dst: random.byte(),
                    src: random.byte(),
                    status: random.byte(),
                    reserved: [0; 3],
                };
                let size = if random.below(8) == 0 { random.below(600) } else { random.below(40) };
                let payload: Vec<u8> = (0..size).map(|_| if random.below(6) == 0 { 0xA5 } else { random.byte() }).collect();
                let mut bytes = frame::build(&header, &payload).expect("fits");
                match random.below(6) {
                    0 => {
                        let at = random.below(bytes.len() as u32) as usize;
                        bytes[at] ^= 1 << random.below(8);
                    }
                    1 => bytes.truncate(random.below(bytes.len() as u32) as usize),
                    _ => {}
                }
                stream.extend(bytes);
            }
        }
    }
    stream
}

fn rust_result(stream: &[u8], max_payload: usize, piece: usize) -> Vec<String> {
    let mut receiver = Receiver::new(max_payload);
    let mut lines = Vec::new();
    for chunk in stream.chunks(piece) {
        for found in receiver.push(chunk) {
            lines.push(found.iter().map(|byte| format!("{byte:02x}")).collect());
        }
    }
    lines.push(format!("crc_errors {} bad_headers {}", receiver.crc_errors, receiver.bad_headers));
    lines
}

fn c_result(program: &PathBuf, stream: &[u8], max_payload: usize, piece: usize) -> Vec<String> {
    let mut child = Command::new(program)
        .args([max_payload.to_string(), piece.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start stream_dump");
    child.stdin.take().expect("stdin").write_all(stream).expect("write stream");
    let output = child.wait_with_output().expect("stream_dump output");
    assert!(output.status.success(), "stream_dump failed");
    String::from_utf8(output.stdout).expect("text").lines().map(str::to_owned).collect()
}

#[test]
fn c_and_rust_receivers_agree() {
    let program = stream_dump();
    let mut random = Random(0x4841_4F21);
    let mut frames_seen = 0usize;
    let mut damage_seen = 0usize;
    for round in 0..STREAMS {
        let stream = random_stream(&mut random);
        let max_payload = if round % 2 == 0 { 128 } else { 512 };
        let piece = [1, 7, 20, stream.len().max(1)][(round % 4) as usize];
        let rust = rust_result(&stream, max_payload, piece);
        let c = c_result(&program, &stream, max_payload, piece);
        assert_eq!(rust, c, "round {round}: max_payload {max_payload}, pieces of {piece}, stream {stream:02x?}");
        frames_seen += rust.len() - 1;
        damage_seen += usize::from(rust.last().is_some_and(|line| line != "crc_errors 0 bad_headers 0"));
    }
    // The streams must really test something: many frames found, many streams with damage.
    assert!(frames_seen > STREAMS as usize * 2, "only {frames_seen} frames");
    assert!(damage_seen > STREAMS as usize / 4, "only {damage_seen} damaged streams");
}
