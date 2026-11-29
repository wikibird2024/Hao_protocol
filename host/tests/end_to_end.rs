//! The Rust host against the C board library (ports/linux fake device over TCP): two separate
//! implementations of the spec talking to each other, with and without damaged bytes.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Once;
use std::time::{Duration, Instant};

use haolink::conformance;
use haolink::host::{Host, Request, Timing};
use haolink::link::TcpLink;
use haolink::messages::{msg, status, FieldReader, FAULT_LINK_LOST};
use haolink::upgrade::{self, UpgradeError};

const DEVICE: u8 = 0x01;
const MSG_WAIT: u16 = 0x1000; // the fake device's long job
const PARAM_WIFI_NAME: u16 = 0x0002;
const PARAM_WIFI_PASSWORD: u16 = 0x0003;
const PARAM_BOARD_TEMP_C: u16 = 0x0004;
const TYPE_STR: u8 = 10;

static BUILD: Once = Once::new();

struct FakeDevice {
    child: Child,
    port: u16,
}

impl Drop for FakeDevice {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn ports_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("ports").join("linux")
}

fn start_device(extra: &[&str]) -> FakeDevice {
    BUILD.call_once(|| {
        let made = Command::new("make").arg("-s").arg("-C").arg(ports_dir()).status().expect("run make");
        assert!(made.success(), "make -C ports/linux failed");
    });
    let port = TcpListener::bind("127.0.0.1:0").expect("free port").local_addr().expect("address").port();
    let child = Command::new(ports_dir().join("build").join("fake_device"))
        .args(["--port", &port.to_string()])
        .args(extra)
        .stdout(Stdio::null())
        .spawn()
        .expect("start fake device");
    let device = FakeDevice { child, port };
    let deadline = Instant::now() + Duration::from_secs(3);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "fake device did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    device
}

/// Shorter than the NETWORK row but still inside the 10 s reply-cache lifetime (Part 1 §11.1).
fn quick_timing(retries: u32) -> Timing {
    Timing { response_timeout: Duration::from_millis(400), retries, ..Timing::NETWORK }
}

fn connect(device: &FakeDevice, address: u8, timing: Timing) -> Host {
    assert!(timing.is_safe());
    let link = TcpLink::connect(&format!("127.0.0.1:{}", device.port)).expect("connect");
    let mut host = Host::new(Box::new(link), address, timing);
    // GetInfo first (Part 3 §6); it also makes sure the device has opened the link.
    let info = host.start(DEVICE).expect("GetInfo");
    assert_eq!(info.name, "linux-fake-device");
    host
}

#[test]
fn conformance_passes() {
    let device = start_device(&[]);
    let mut host = connect(&device, 0x00, quick_timing(2));
    let results = conformance::run(&mut host, DEVICE).expect("link works");
    for check in &results {
        assert!(check.passed, "{}: {}", check.name, check.detail);
    }
    assert!(results.len() >= 15);
}

#[test]
fn second_host_cannot_hide_a_lost_host() {
    let device = start_device(&[]);
    let mut phone = connect(&device, 0x00, quick_timing(2));
    let mut computer = connect(&device, 0x00, quick_timing(2)); // same address, other link: another host
    let armed = phone.request(&Request::new(DEVICE, msg::HEARTBEAT, &300u16.to_le_bytes())).expect("arm");
    assert_eq!(armed.status, status::OK);
    let mut fault_detail = None;
    let deadline = Instant::now() + Duration::from_millis(900);
    while Instant::now() < deadline && fault_detail.is_none() {
        let ping = computer.request(&Request::new(DEVICE, msg::PING, b"busy")).expect("computer ping");
        assert_eq!(ping.status, status::OK);
        for event in computer.take_events(Duration::from_millis(50)).expect("events") {
            let mut reader = FieldReader::new(&event.payload);
            if event.header.msg_id == msg::FAULT && reader.u16() == FAULT_LINK_LOST {
                fault_detail = event.payload.get(3).copied();
            }
        }
    }
    assert_eq!(fault_detail, Some(0x00), "the computer's traffic must not keep the device moving");
}

#[test]
fn extra_host_address_gets_its_own_responses() {
    let device = start_device(&[]);
    let mut host = connect(&device, 0xE1, quick_timing(2));
    let response = host.request(&Request::new(DEVICE, msg::GET_INFO, &[])).expect("info");
    assert_eq!(response.status, status::OK);
    assert_eq!(host.counters.dropped_frames, 0);
}

fn param_set(host: &mut Host, id: u16, type_code: u8, value: &[u8]) -> (u8, Vec<u8>) {
    let mut payload = id.to_le_bytes().to_vec();
    payload.push(type_code);
    payload.extend_from_slice(value);
    let response = host.request(&Request::new(DEVICE, msg::PARAM_SET, &payload)).expect("param set");
    (response.status, response.payload.get(3..).unwrap_or(&[]).to_vec())
}

fn param_get(host: &mut Host, id: u16) -> (u8, Vec<u8>) {
    let response = host.request(&Request::new(DEVICE, msg::PARAM_GET, &id.to_le_bytes())).expect("param get");
    (response.status, response.payload.get(3..).unwrap_or(&[]).to_vec())
}

#[test]
fn text_and_write_only_parameters() {
    let device = start_device(&[]);
    let mut host = connect(&device, 0x00, quick_timing(2));
    assert_eq!(param_get(&mut host, PARAM_WIFI_NAME), (status::OK, b"\x07hao-lab".to_vec()));
    assert_eq!(param_set(&mut host, PARAM_WIFI_NAME, TYPE_STR, b"\x05lab-2"), (status::OK, b"\x05lab-2".to_vec()));
    assert_eq!(param_get(&mut host, PARAM_WIFI_NAME).1, b"\x05lab-2".to_vec());
    // Write-only: set answers an empty value, get is refused (Part 2 §6.4).
    assert_eq!(param_set(&mut host, PARAM_WIFI_PASSWORD, TYPE_STR, b"\x06secret"), (status::OK, Vec::new()));
    assert_eq!(param_get(&mut host, PARAM_WIFI_PASSWORD).0, status::NOT_ALLOWED);
    assert_eq!(param_set(&mut host, PARAM_BOARD_TEMP_C, 3, &[1, 0]).0, status::NOT_ALLOWED);
    assert_eq!(param_set(&mut host, PARAM_WIFI_NAME, 4, &[1, 0, 0, 0]).0, status::BAD_PARAM);
    assert_eq!(param_set(&mut host, PARAM_WIFI_NAME, TYPE_STR, b"\x09short").0, status::BAD_PARAM);
}

fn test_image(len: usize) -> Vec<u8> {
    let mut seed = 7u32;
    (0..len)
        .map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        })
        .collect()
}

#[test]
fn firmware_upgrade() {
    let device = start_device(&[]);
    let mut host = connect(&device, 0x00, quick_timing(2));
    let image = test_image(20_000);
    upgrade::send_image(&mut host, DEVICE, &image, upgrade::image_crc(&image), 256).expect("upgrade");
    let wrong = upgrade::send_image(&mut host, DEVICE, &image, upgrade::image_crc(&image) ^ 1, 256);
    assert!(matches!(wrong, Err(UpgradeError::Refused { step: "UpgradeCommit", status: status::FAILED })));
}

#[test]
fn long_job_ends_with_job_done() {
    let device = start_device(&[]);
    let mut host = connect(&device, 0x00, quick_timing(2));
    let started = host.request(&Request::new(DEVICE, MSG_WAIT, &200u32.to_le_bytes())).expect("start job");
    assert_eq!(started.status, status::ACCEPTED);
    let second = host.request(&Request::new(DEVICE, MSG_WAIT, &200u32.to_le_bytes())).expect("second job");
    assert_eq!(second.status, status::BUSY);
    let events = host.take_events(Duration::from_millis(700)).expect("events");
    let done = events.iter().find(|event| event.header.msg_id == msg::JOB_DONE).expect("JobDone event");
    let mut reader = FieldReader::new(&done.payload);
    assert_eq!((reader.u16(), reader.u16(), reader.u8()), (MSG_WAIT, done_txn(&events), status::OK));
}

fn done_txn(events: &[haolink::frame::Frame]) -> u16 {
    let done = events.iter().find(|event| event.header.msg_id == msg::JOB_DONE).expect("JobDone");
    u16::from_le_bytes([done.payload[2], done.payload[3]])
}

/// 0.1 % of bytes dropped and 0.1 % flipped, both ways (about 1 frame in 4 damaged): CRC, rescan, identical retries and the
/// reply cache must still deliver every answer, once.
#[test]
fn survives_damaged_bytes() {
    let device = start_device(&["--drop", "1", "--flip", "1", "--seed", "42"]);
    let link = TcpLink::connect(&format!("127.0.0.1:{}", device.port)).expect("connect");
    let mut host = Host::new(Box::new(link), 0x00, Timing { response_timeout: Duration::from_millis(150), retries: 10, ..Timing::NETWORK });
    assert!(host.timing.is_safe());
    host.start(DEVICE).expect("GetInfo through damage");
    for round in 0..300u32 {
        let text: Vec<u8> = (0..(round % 60)).map(|i| (i * 7 + round) as u8).collect();
        let response = host.request(&Request::new(DEVICE, msg::PING, &text)).expect("ping through damage");
        assert_eq!(response.status, status::OK);
        assert_eq!(response.payload, text, "round {round}");
    }
    let image = test_image(8_000);
    upgrade::send_image(&mut host, DEVICE, &image, upgrade::image_crc(&image), 256).expect("upgrade through damage");
    let stats = host.request(&Request::new(DEVICE, msg::GET_STATS, &[])).expect("stats");
    let mut reader = FieldReader::new(&stats.payload);
    let counters: Vec<u32> = (0..7).map(|_| reader.u32()).collect();
    assert!(host.counters.retries > 0, "no retry happened: the damage did not work");
    assert!(counters[3] + counters[4] > 0, "device saw no bad frame: the damage did not work");
}

/// Part 1 §11, shared bus (RS-485 multi-drop): the device never talks on its own. JobDone waits until
/// the host polls, then follows the device's response.
#[test]
fn shared_bus_events_wait_for_a_poll() {
    let device = start_device(&["--link", "bus"]);
    let mut host = connect(&device, 0x00, Timing { response_timeout: Duration::from_millis(400), ..Timing::WIRED });
    let started = host.request(&Request::new(DEVICE, MSG_WAIT, &100u32.to_le_bytes())).expect("start job");
    assert_eq!(started.status, status::ACCEPTED);
    let quiet = host.take_events(Duration::from_millis(400)).expect("events");
    assert!(quiet.iter().all(|event| event.header.msg_id != msg::JOB_DONE), "the device spoke on its own");
    let poll = host.request(&Request::new(DEVICE, msg::PING, &[])).expect("poll");
    assert_eq!(poll.status, status::OK);
    let events = host.take_events(Duration::from_millis(200)).expect("events");
    assert!(events.iter().any(|event| event.header.msg_id == msg::JOB_DONE), "JobDone did not follow the poll");
}

/// A BLE-like link: every frame in 20-byte pieces, 20 ms late (Part 1 §11.3).
#[test]
fn small_pieces_and_a_slow_link() {
    let device = start_device(&["--chunk", "20", "--delay-ms", "20"]);
    let mut host = connect(&device, 0x00, quick_timing(2));
    for check in conformance::run(&mut host, DEVICE).expect("link works") {
        assert!(check.passed, "{}: {}", check.name, check.detail);
    }
    let image = test_image(4_000);
    upgrade::send_image(&mut host, DEVICE, &image, upgrade::image_crc(&image), 180).expect("upgrade");
}
