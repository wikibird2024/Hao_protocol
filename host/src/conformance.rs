//! Checks a device against the MUST rules a host can see from outside (Part 0 §8).
//! Some checks trigger StopAll on purpose: run them only on a bench, never on a running machine.

use std::time::Duration;

use crate::frame::{self, FLAG_NO_REPLY, FLAG_SIGNED_RESERVED};
use crate::host::{Error, Host, Request};
use crate::messages::{msg, status, DeviceInfo, FieldReader, FAULT_LINK_LOST};

const WATCHDOG_MS: u16 = 300;
/// Margin for the device's tick and the link: the Fault must come within timeout + this.
const WATCHDOG_MARGIN_MS: u64 = 400;
const NOT_A_HOST_ADDRESS: u8 = 0x05;

pub struct CheckResult {
    pub name: &'static str,
    pub passed: bool,
    pub detail: String,
}

fn result(name: &'static str, passed: bool, detail: impl Into<String>) -> CheckResult {
    CheckResult { name, passed, detail: detail.into() }
}

fn expect_status(host: &mut Host, name: &'static str, request: &Request<'_>, wanted: u8) -> CheckResult {
    match host.request(request) {
        Ok(response) if response.status == wanted => result(name, true, ""),
        Ok(response) => result(
            name,
            false,
            format!("status {} (wanted {})", crate::messages::status_name(response.status),
                    crate::messages::status_name(wanted)),
        ),
        Err(error) => result(name, false, error.to_string()),
    }
}

fn check_watchdog(host: &mut Host, dst: u8) -> Result<CheckResult, Error> {
    let name = "Heartbeat watchdog runs out → StopAll + Fault link_lost with this host's address";
    host.take_events(Duration::ZERO)?;
    let arm = host.request(&Request::new(dst, msg::HEARTBEAT, &WATCHDOG_MS.to_le_bytes()))?;
    if arm.status != status::OK {
        return Ok(result(name, false, format!("arming answered {}", crate::messages::status_name(arm.status))));
    }
    let events = host.take_events(Duration::from_millis(u64::from(WATCHDOG_MS) + WATCHDOG_MARGIN_MS))?;
    let fault = events.iter().find(|event| {
        let mut reader = FieldReader::new(&event.payload);
        event.header.msg_id == msg::FAULT && reader.u16() == FAULT_LINK_LOST
    });
    Ok(match fault {
        Some(event) if event.payload.get(3) == Some(&host.address()) => result(name, true, ""),
        Some(event) => result(name, false, format!("detail {:02x?}, wanted [{:02x}]", &event.payload[3..], host.address())),
        None => result(name, false, "no Fault event in time"),
    })
}

fn check_disarm(host: &mut Host, dst: u8) -> Result<CheckResult, Error> {
    let name = "Heartbeat 0 disarms the watchdog";
    host.request(&Request::new(dst, msg::HEARTBEAT, &WATCHDOG_MS.to_le_bytes()))?;
    host.request(&Request::new(dst, msg::HEARTBEAT, &0u16.to_le_bytes()))?;
    let events = host.take_events(Duration::from_millis(u64::from(WATCHDOG_MS) + WATCHDOG_MARGIN_MS))?;
    let has_fault = events.iter().any(|event| event.header.msg_id == msg::FAULT);
    Ok(result(name, !has_fault, if has_fault { "a Fault came anyway" } else { "" }))
}

/// Runs every check against device `dst`. Stops early only on a link error.
pub fn run(host: &mut Host, dst: u8) -> Result<Vec<CheckResult>, Error> {
    let mut results = Vec::new();

    let info = host.request(&Request::new(dst, msg::GET_INFO, &[]))?;
    let device = DeviceInfo::decode(&info.payload);
    host.set_max_payload(usize::from(device.max_payload));
    results.push(result(
        "GetInfo: ok, protocol 1, max_payload ≥ 128",
        info.status == status::OK && device.proto_version == 1 && device.max_payload >= 128 && info.payload.len() >= 25,
        format!("{device:?}"),
    ));

    let ping = host.request(&Request::new(dst, msg::PING, b"hi"))?;
    results.push(result("Ping echoes its payload", ping.status == status::OK && ping.payload == b"hi", ""));
    let full: Vec<u8> = (0..device.max_payload).map(|i| i as u8).collect();
    let full_ping = host.request(&Request::new(dst, msg::PING, &full))?;
    results.push(result("Ping with max_payload bytes", full_ping.status == status::OK && full_ping.payload == full, ""));

    results.push(expect_status(host, "Unknown core id → unknown_msg", &Request::new(dst, 0x00FF, &[]), status::UNKNOWN_MSG));
    results.push(expect_status(host, "Event id as a request → unknown_msg", &Request::new(dst, msg::LOG, &[]), status::UNKNOWN_MSG));
    results.push(expect_status(host, "Short payload → bad_length", &Request::new(dst, msg::HEARTBEAT, &[1]), status::BAD_LENGTH));

    let mut signed = Request::new(dst, msg::PING, &[]);
    signed.flags |= FLAG_SIGNED_RESERVED;
    results.push(expect_status(host, "Flag bit 3 (kept for signing) → unsupported", &signed, status::UNSUPPORTED));
    let mut reserved = Request::new(dst, msg::PING, &[]);
    reserved.reserved = [0, 1, 0];
    results.push(expect_status(host, "Reserved byte set → unsupported", &reserved, status::UNSUPPORTED));

    let mut odd_stop = Request::new(dst, msg::STOP_ALL, b"x");
    odd_stop.flags |= 0x80;
    odd_stop.reserved = [0x7F, 0, 0];
    results.push(expect_status(host, "StopAll with reserved bits and a payload still answers ok", &odd_stop, status::OK));

    let broadcast = Request::new(frame::ADDRESS_BROADCAST, msg::GET_INFO, &[]);
    results.push(result("Broadcast of a non-broadcast message gets no response",
                        host.expect_silence(&broadcast, Duration::from_millis(300))?, ""));
    let mut no_reply = Request::new(dst, msg::PING, &[]);
    no_reply.flags |= FLAG_NO_REPLY;
    results.push(result("no_reply request gets no response", host.expect_silence(&no_reply, Duration::from_millis(300))?, ""));
    let mut stranger = Request::new(dst, msg::PING, &[]);
    stranger.src = Some(NOT_A_HOST_ADDRESS);
    results.push(result("Request from a device address (not a host) is ignored",
                        host.expect_silence(&stranger, Duration::from_millis(300))?, ""));

    let stats = host.request(&Request::new(dst, msg::GET_STATS, &[]))?;
    results.push(result("GetStats: ok, 7 counters", stats.status == status::OK && stats.payload.len() >= 28, ""));

    results.push(check_watchdog(host, dst)?);
    results.push(check_disarm(host, dst)?);
    Ok(results)
}
