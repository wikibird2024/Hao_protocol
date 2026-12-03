//! The UI's worker against real devices: the C board library (ports/linux fake device) and a
//! "silent device" written here that answers only some messages, so a request can be kept waiting
//! while STOP and the watchdog feed must still go out.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use haolink::frame::{self, Header};
use haolink::host::Timing;
use haolink::messages::{msg, status};
use haolink_ui::worker::{Command, ConnectSettings, Connection, Target, Update};

use common::FakeDevice;

const DEVICE: u8 = 0x01;

fn settings(target: Target) -> ConnectSettings {
    // Shorter than the NETWORK row, still inside its 10 s reply-cache lifetime (Part 1 §11.1).
    let timing = Timing { response_timeout: Duration::from_millis(400), retries: 2, ..Timing::NETWORK };
    assert!(timing.is_safe());
    ConnectSettings { target, device: DEVICE, host_address: 0x00, timing: Some(timing) }
}

fn open(port: u16) -> Connection {
    Connection::open(settings(Target::Tcp(format!("127.0.0.1:{port}"))), || {})
}

/// Collects updates until one matches, or panics after `wait` with everything seen.
fn wait_for(connection: &Connection, wait: Duration, is_wanted: impl Fn(&Update) -> bool) -> Update {
    let updates = wait_for_all(connection, wait, &is_wanted);
    updates.into_iter().find(|update| is_wanted(update)).expect("the wanted update")
}

/// Like `wait_for`, but returns every update read, including any after the wanted one.
fn wait_for_all(connection: &Connection, wait: Duration, is_wanted: impl Fn(&Update) -> bool) -> Vec<Update> {
    let deadline = Instant::now() + wait;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let batch = connection.take_updates();
        let is_done = batch.iter().any(&is_wanted);
        seen.extend(batch);
        if is_done {
            return seen;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("not seen in {wait:?}; got {seen:#?}");
}

fn connected(connection: &Connection) {
    match wait_for(connection, Duration::from_secs(3), |update| {
        matches!(update, Update::Connected(_) | Update::Disconnected(_))
    }) {
        Update::Connected(info) => assert_eq!(info.name, "linux-fake-device"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn reads_and_sets_parameters_and_counters() {
    let device = FakeDevice::start();
    let connection = open(device.port);
    connected(&connection);

    connection.send(Command::ReadStats);
    match wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Stats(_))) {
        Update::Stats(stats) => {
            assert_eq!(stats.len(), 7);
            assert_eq!(stats[0].0, "uptime_ms");
        }
        _ => unreachable!(),
    }

    connection.send(Command::ParamSet { param_id: 0x0001, type_code: 4, text: "250".to_string() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Param { .. }));
    assert!(matches!(update, Update::Param { param_id: 1, type_code: 4, ref value_text } if value_text == "250"));
    connection.send(Command::ParamGet(0x0001));
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Param { .. }));
    assert!(matches!(update, Update::Param { ref value_text, .. } if value_text == "250"));

    // The board refuses 0 (bad_param); a value of the wrong type never leaves the PC.
    connection.send(Command::ParamSet { param_id: 0x0001, type_code: 4, text: "0".to_string() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::ParamFailed { .. }));
    assert!(matches!(update, Update::ParamFailed { param_id: 1, ref error } if error.contains("bad_param")), "{update:?}");
    connection.send(Command::ParamSet { param_id: 0x0001, type_code: 4, text: "-5".to_string() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::ParamFailed { .. }));
    assert!(matches!(update, Update::ParamFailed { ref error, .. } if error.contains("not a valid u32")), "{update:?}");

    // Write-only parameter: the value is never sent back.
    connection.send(Command::ParamSet { param_id: 0x0003, type_code: 10, text: "secret".to_string() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Param { .. }));
    assert!(matches!(update, Update::Param { param_id: 3, ref value_text, .. } if value_text == "(hidden)"));

    connection.send(Command::Send { msg_id: msg::PING, payload: b"hi".to_vec() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Reply { .. }));
    assert!(matches!(update, Update::Reply { status: status::OK, ref payload, .. } if payload == b"hi"));
    connection.send(Command::Send { msg_id: 0x7777, payload: Vec::new() });
    let update = wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::Reply { .. }));
    assert!(matches!(update, Update::Reply { status: status::UNKNOWN_MSG, .. }), "{update:?}");
    assert!(!connection.is_busy());
}

#[test]
fn stop_reaches_the_board_and_is_confirmed() {
    let device = FakeDevice::start();
    let connection = open(device.port);
    connected(&connection);
    device.drain_lines();
    let pressed = Instant::now();
    connection.stop();
    let reached = device.wait_for_line("SAFE STATE", Duration::from_secs(1)).expect("StopAll never reached the board");
    assert!(reached - pressed < Duration::from_millis(200), "took {:?}", reached - pressed);
    wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::StopConfirmed));
}

#[test]
fn watchdog_is_fed_and_runs_out_after_disconnect() {
    let device = FakeDevice::start();
    let connection = open(device.port);
    connected(&connection);
    connection.send(Command::ArmWatchdog(300));
    wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::WatchdogArmed(300)));
    device.drain_lines();

    // 1.5 s = five timeouts: fed all the time, so no link_lost fault and no safe state.
    thread::sleep(Duration::from_millis(1500));
    let updates = connection.take_updates();
    assert!(!updates.iter().any(|update| matches!(update, Update::Event(event) if event.is_fault)), "{updates:#?}");
    assert!(device.wait_for_line("SAFE STATE", Duration::ZERO).is_none());
    assert!(connection.guard().feeds_sent() >= 15, "{} feeds", connection.guard().feeds_sent());

    // Disconnect while armed: feeding ends, the board stops on its own (Part 1 §9.4 rule 7).
    let closed = Instant::now();
    drop(connection);
    let stopped = device.wait_for_line("SAFE STATE", Duration::from_secs(2)).expect("watchdog never ran out");
    let after = stopped - closed;
    assert!(after >= Duration::from_millis(200) && after < Duration::from_millis(1000), "after {after:?}");
}

#[test]
fn disarm_stops_the_watchdog() {
    let device = FakeDevice::start();
    let connection = open(device.port);
    connected(&connection);
    connection.send(Command::ArmWatchdog(200));
    wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::WatchdogArmed(200)));
    connection.send(Command::DisarmWatchdog);
    wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::WatchdogDisarmed));
    assert!(!connection.guard().is_feeding());
    device.drain_lines();
    drop(connection);
    assert!(device.wait_for_line("SAFE STATE", Duration::from_millis(800)).is_none(), "disarmed watchdog ran out");
}

#[test]
fn losing_the_link_is_reported() {
    let mut device = FakeDevice::start();
    let connection = open(device.port);
    connected(&connection);
    device.child.kill().unwrap();
    let update = wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Disconnected(_)));
    assert!(matches!(update, Update::Disconnected(ref reason) if reason.starts_with("link lost")), "{update:?}");
}

#[test]
fn connect_failures_say_what_to_do() {
    let free_port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let connection = open(free_port);
    let update = wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Disconnected(_)));
    assert!(matches!(update, Update::Disconnected(ref text) if text.contains("Nothing is listening")), "{update:?}");

    let serial = Target::Serial { path: "/dev/ttyHAOLINK_NONE".to_string(), baud: 115_200 };
    let connection = Connection::open(settings(serial), || {});
    let update = wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Disconnected(_)));
    assert!(matches!(update, Update::Disconnected(ref text) if text.contains("does not exist")), "{update:?}");
}

// ── The silent device ──────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct Received {
    at: Instant,
    msg_id: u16,
    is_no_reply: bool,
}

/// Answers GetInfo, Heartbeat and StopAll (with a response unless no_reply); never answers
/// anything else, so the host waits through all its retries.
fn start_silent_device() -> (u16, Arc<Mutex<Vec<Received>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = received.clone();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut receiver = frame::Receiver::new(1024);
        let mut buffer = [0u8; 1024];
        loop {
            let count = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(count) => count,
            };
            for bytes in receiver.push(&buffer[..count]) {
                let request = frame::parse(&bytes).header;
                let is_no_reply = request.flags & frame::FLAG_NO_REPLY != 0;
                log.lock().unwrap().push(Received { at: Instant::now(), msg_id: request.msg_id, is_no_reply });
                let payload: Vec<u8> = match request.msg_id {
                    msg::GET_INFO => {
                        let mut info = vec![1, 1, 0, 0];
                        info.extend(512u16.to_le_bytes());
                        info.extend([0u8; 2 + 4 + 12]);
                        info.push(6);
                        info.extend(b"silent");
                        info
                    }
                    msg::HEARTBEAT | msg::STOP_ALL => Vec::new(),
                    _ => continue,
                };
                if is_no_reply {
                    continue;
                }
                let response = Header {
                    flags: frame::KIND_RESPONSE,
                    dst: request.src,
                    src: request.dst,
                    status: status::OK,
                    ..request
                };
                let _ = stream.write_all(&frame::build(&response, &payload).unwrap());
            }
        }
    });
    (port, received)
}

#[test]
fn stop_does_not_wait_behind_a_request_and_cancels_older_commands() {
    let (port, received) = start_silent_device();
    let connection = open(port);
    let update = wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Connected(_)));
    assert!(matches!(update, Update::Connected(ref info) if info.name == "silent"));

    // ParamGet is never answered: the worker waits 3 × 400 ms. ReadStats waits behind it.
    connection.send(Command::ParamGet(0x0001));
    connection.send(Command::ReadStats);
    thread::sleep(Duration::from_millis(150));
    let pressed = Instant::now();
    connection.stop();

    let mut updates = wait_for_all(&connection, Duration::from_secs(3), |update| matches!(update, Update::StopConfirmed));
    let log = received.lock().unwrap().clone();
    let first_stop = log.iter().find(|item| item.msg_id == msg::STOP_ALL).expect("no StopAll");
    assert!(first_stop.is_no_reply, "the first StopAll must be the no_reply one");
    assert!(first_stop.at - pressed < Duration::from_millis(50), "StopAll took {:?}", first_stop.at - pressed);
    // Nothing given before the STOP went out after it: no ParamGet retry, no GetStats at all.
    assert!(!log.iter().any(|item| item.msg_id == msg::PARAM_GET && item.at > first_stop.at), "{log:#?}");
    assert!(!log.iter().any(|item| item.msg_id == msg::GET_STATS), "{log:#?}");
    let stop_count = log.iter().filter(|item| item.msg_id == msg::STOP_ALL).count();
    assert_eq!(stop_count, 2, "fast no_reply StopAll, then the confirmed one");

    // Both older commands are reported as cancelled; a new command after the STOP still runs.
    thread::sleep(Duration::from_millis(100));
    updates.extend(connection.take_updates());
    updates.retain(|update| matches!(update, Update::Cancelled { .. }));
    assert_eq!(updates.len(), 2, "{updates:#?}");
    connection.send(Command::ParamGet(0x0002));
    thread::sleep(Duration::from_millis(100));
    assert!(received.lock().unwrap().iter().any(|item| item.msg_id == msg::PARAM_GET && item.at > first_stop.at));
}

#[test]
fn watchdog_is_fed_while_a_request_waits() {
    let (port, received) = start_silent_device();
    let connection = open(port);
    wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Connected(_)));
    connection.send(Command::ArmWatchdog(200)); // a feed every 50 ms
    wait_for(&connection, Duration::from_secs(2), |update| matches!(update, Update::WatchdogArmed(200)));

    let started = Instant::now();
    connection.send(Command::ParamGet(0x0001)); // blocks the worker for 1.2 s
    wait_for(&connection, Duration::from_secs(3), |update| matches!(update, Update::Failed { .. }));
    let blocked_until = Instant::now();
    let log = received.lock().unwrap().clone();
    let feeds: Vec<Instant> = log
        .iter()
        .filter(|item| item.msg_id == msg::HEARTBEAT && item.is_no_reply && item.at >= started && item.at <= blocked_until)
        .map(|item| item.at)
        .collect();
    assert!(feeds.len() >= 20, "{} feeds in {:?}", feeds.len(), blocked_until - started);
    let longest_gap = feeds.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap();
    assert!(longest_gap < Duration::from_millis(100), "longest gap {longest_gap:?} (timeout 200 ms)");
}
