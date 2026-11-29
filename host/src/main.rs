//! `haolink`: talk to a HaoLink device from the PC.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use haolink::frame::Frame;
use haolink::host::{Host, Request, Timing};
use haolink::link::{Link, SerialLink, TcpLink};
use haolink::messages::{self, msg, status, DeviceInfo, FieldReader};
use haolink::{capture, conformance, upgrade};

const HELP: &str = "\
haolink: talk to a HaoLink device

usage: haolink (--tcp HOST:PORT | --serial PATH[:BAUD]) [options] COMMAND [ARGS]

options:
  --dst ADDRESS           device address (default 0x01)
  --host-address ADDRESS  this host's address: 0x00, or 0xE0-0xFE on a shared link (default 0x00)
  --timeout-ms MS         response timeout (default: 500 serial, 3000 TCP)
  --retries N             retries after a timeout (default 2)

commands:
  info                          GetInfo
  ping [TEXT]                   Ping, shows the round-trip time
  stats                         GetStats counters
  stop                          StopAll: every output to its safe state
  heartbeat TIMEOUT_MS SECONDS  arm the watchdog and keep it fed, then stop feeding it
  param-get ID                  ParamGet
  param-set ID TYPE VALUE       ParamSet; TYPE is u8 i8 u16 i16 u32 i32 u64 i64 f32 bool str
  upgrade FILE                  send a firmware image (UpgradeBegin, Write, Commit); no Reset
  listen [SECONDS]              print events (Log, Fault, JobDone, Boot)
  conformance                   check the device against the spec. Sends StopAll and lets the
                                watchdog run out: bench only, never on a running machine
  capture FILE [SECONDS]        record every byte on the link into a pcap file for Wireshark
                                (tools/wireshark/haolink.lua). Sends nothing: safe on a shared bus";

/// Quiet time that ends a capture record: a few byte times at 115 200 baud.
const CAPTURE_GAP: Duration = Duration::from_millis(3);

struct Options {
    link: Option<String>,
    is_serial: bool,
    dst: u8,
    host_address: u8,
    timeout_ms: Option<u64>,
    retries: Option<u32>,
    command: Vec<String>,
}

fn parse_number(text: &str) -> Result<u64, String> {
    let parsed = match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => text.parse::<u64>(),
    };
    parsed.map_err(|_| format!("'{text}' is not a number"))
}

fn parse_options(arguments: &[String]) -> Result<Options, String> {
    let mut options = Options {
        link: None,
        is_serial: false,
        dst: 0x01,
        host_address: 0x00,
        timeout_ms: None,
        retries: None,
        command: Vec::new(),
    };
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        let value = || arguments.get(index + 1).cloned().ok_or(format!("{argument} needs a value"));
        match argument {
            "--tcp" => options.link = Some(value()?),
            "--serial" => {
                options.link = Some(value()?);
                options.is_serial = true;
            }
            "--dst" => options.dst = parse_number(&value()?)? as u8,
            "--host-address" => options.host_address = parse_number(&value()?)? as u8,
            "--timeout-ms" => options.timeout_ms = Some(parse_number(&value()?)?),
            "--retries" => options.retries = Some(parse_number(&value()?)? as u32),
            "-h" | "--help" => return Err(HELP.to_string()),
            _ => {
                options.command = arguments[index..].to_vec();
                return Ok(options);
            }
        }
        index += 2;
    }
    Err(HELP.to_string())
}

fn open_link(options: &Options) -> Result<(Box<dyn Link>, Timing), String> {
    let target = options.link.clone().ok_or("give --tcp or --serial")?;
    let (link, timing): (Box<dyn Link>, Timing) = if options.is_serial {
        let (path, baud) = match target.rsplit_once(':') {
            Some((path, baud)) => (path.to_string(), parse_number(baud)? as u32),
            None => (target.clone(), 115_200),
        };
        (Box::new(SerialLink::open(&path, baud).map_err(|error| format!("{path}: {error}"))?), Timing::WIRED)
    } else {
        (Box::new(TcpLink::connect(&target).map_err(|error| format!("{target}: {error}"))?), Timing::NETWORK)
    };
    Ok((link, timing))
}

fn open_host(options: &Options) -> Result<Host, String> {
    let (link, mut timing) = open_link(options)?;
    if let Some(timeout_ms) = options.timeout_ms {
        timing.response_timeout = Duration::from_millis(timeout_ms);
    }
    if let Some(retries) = options.retries {
        timing.retries = retries;
    }
    if !timing.is_safe() {
        eprintln!("warning: (retries + 1) × timeout is longer than the reply-cache lifetime (Part 1 §11.1): a retry may run twice");
    }
    Ok(Host::new(link, options.host_address, timing))
}

fn show_event(event: &Frame) {
    let header = event.header;
    let text = messages::describe_event(header.msg_id, &event.payload);
    println!("event #{} from 0x{:02x} {}: {text}", header.txn, header.src, messages::message_name(header.msg_id));
}

fn require_ok(response: &haolink::host::Response) -> Result<(), String> {
    if response.status == status::OK {
        Ok(())
    } else {
        Err(format!("device answered {}", messages::status_name(response.status)))
    }
}

/// Listens only: no GetInfo, no byte sent.
fn run_capture(options: &Options, path: &str, seconds: u64) -> Result<bool, String> {
    let (mut link, _) = open_link(options)?;
    let mut writer = capture::PcapWriter::create(std::path::Path::new(path)).map_err(|error| format!("{path}: {error}"))?;
    println!("capturing for {seconds} s into {path} ...");
    let counts = capture::capture(link.as_mut(), &mut writer, Duration::from_secs(seconds), CAPTURE_GAP)
        .map_err(|error| error.to_string())?;
    println!("{} records, {} bytes; open with: wireshark -X lua_script:tools/wireshark/haolink.lua {path}",
             counts.records, counts.bytes);
    Ok(true)
}

fn run(options: &Options) -> Result<bool, String> {
    if let [command, path, rest @ ..] = options.command.as_slice() {
        if command == "capture" {
            let seconds = rest.first().map(|text| parse_number(text)).transpose()?.unwrap_or(60);
            return run_capture(options, path, seconds);
        }
    }
    let mut host = open_host(options)?;
    let dst = options.dst;
    host.start(dst).map_err(|error| error.to_string())?; // GetInfo first; sets the receive limit
    let command: Vec<&str> = options.command.iter().map(String::as_str).collect();
    let fail = |error: haolink::host::Error| error.to_string();
    match command.as_slice() {
        ["info"] => {
            let response = host.request(&Request::new(dst, msg::GET_INFO, &[])).map_err(fail)?;
            require_ok(&response)?;
            let info = DeviceInfo::decode(&response.payload);
            println!("name          {}", info.name);
            println!("protocol      {}", info.proto_version);
            println!("firmware      {}.{}.{}", info.fw_version.0, info.fw_version.1, info.fw_version.2);
            println!("max payload   {} bytes", info.max_payload);
            println!("device type   0x{:04x}", info.device_type);
            println!("schema CRC    0x{:08x}", info.schema_crc);
            println!("uid           {}", info.uid.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        }
        ["ping", rest @ ..] => {
            let text = if rest.is_empty() { "hi".to_string() } else { rest.join(" ") };
            let started = Instant::now();
            let response = host.request(&Request::new(dst, msg::PING, text.as_bytes())).map_err(fail)?;
            require_ok(&response)?;
            let is_same = response.payload == text.as_bytes();
            println!("{} in {:.1} ms", if is_same { "echo ok" } else { "echo DIFFERENT" },
                     started.elapsed().as_secs_f64() * 1000.0);
            return Ok(is_same);
        }
        ["stats"] => {
            let response = host.request(&Request::new(dst, msg::GET_STATS, &[])).map_err(fail)?;
            require_ok(&response)?;
            for (name, value) in messages::decode_stats(&response.payload) {
                println!("{name:<15} {value}");
            }
        }
        ["stop"] => {
            let response = host.request(&Request::new(dst, msg::STOP_ALL, &[])).map_err(fail)?;
            println!("StopAll: {}", messages::status_name(response.status));
        }
        ["heartbeat", timeout_ms, seconds] => {
            let timeout_ms = parse_number(timeout_ms)? as u16;
            let end = Instant::now() + Duration::from_secs(parse_number(seconds)?);
            let response = host.request(&Request::new(dst, msg::HEARTBEAT, &timeout_ms.to_le_bytes())).map_err(fail)?;
            require_ok(&response)?; // the first arm must get a response (Part 2 §5.3 rule 6)
            println!("watchdog armed ({timeout_ms} ms); feeding it until the time is up");
            let timeout_bytes = timeout_ms.to_le_bytes();
            while Instant::now() < end {
                let mut feed = Request::new(dst, msg::HEARTBEAT, &timeout_bytes);
                feed.flags |= haolink::frame::FLAG_NO_REPLY;
                host.send_only(&feed).map_err(fail)?;
                for event in host.take_events(Duration::from_millis(u64::from(timeout_ms / 3).max(1))).map_err(fail)? {
                    show_event(&event);
                }
            }
            println!("stopped feeding; the device should stop within {timeout_ms} ms");
            for event in host.take_events(Duration::from_millis(u64::from(timeout_ms) + 500)).map_err(fail)? {
                show_event(&event);
            }
        }
        ["param-get", id] => {
            let id = parse_number(id)? as u16;
            let response = host.request(&Request::new(dst, msg::PARAM_GET, &id.to_le_bytes())).map_err(fail)?;
            require_ok(&response)?;
            let mut reader = FieldReader::new(&response.payload);
            let (_, type_code) = (reader.u16(), reader.u8());
            println!("0x{id:04x} = {}", messages::show_param_value(type_code, &reader.rest()));
        }
        ["param-set", id, type_name, value] => {
            let id = parse_number(id)? as u16;
            let type_code = messages::param_type_code(type_name).ok_or(format!("unknown type {type_name}"))?;
            let mut payload = id.to_le_bytes().to_vec();
            payload.push(type_code);
            payload.extend(messages::encode_param_value(type_code, value)?);
            let response = host.request(&Request::new(dst, msg::PARAM_SET, &payload)).map_err(fail)?;
            require_ok(&response)?;
            let mut reader = FieldReader::new(&response.payload);
            let (_, type_code) = (reader.u16(), reader.u8());
            println!("0x{id:04x} now {}", messages::show_param_value(type_code, &reader.rest()));
        }
        ["upgrade", path] => {
            let image = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
            let info = host.request(&Request::new(dst, msg::GET_INFO, &[])).map_err(fail)?;
            let max_payload = usize::from(DeviceInfo::decode(&info.payload).max_payload);
            upgrade::send_image(&mut host, dst, &image, upgrade::image_crc(&image), max_payload)
                .map_err(|error| error.to_string())?;
            println!("image sent and accepted ({} bytes); send Reset to boot it", image.len());
        }
        ["listen", rest @ ..] => {
            let seconds = rest.first().map(|text| parse_number(text)).transpose()?.unwrap_or(10);
            let end = Instant::now() + Duration::from_secs(seconds);
            // A device sends events only on a link it knows is open; a TCP connect is enough.
            while Instant::now() < end {
                for event in host.take_events(Duration::from_millis(200)).map_err(fail)? {
                    show_event(&event);
                }
            }
        }
        ["conformance"] => {
            let results = conformance::run(&mut host, dst).map_err(fail)?;
            let mut is_all_passed = true;
            for check in &results {
                is_all_passed &= check.passed;
                println!("{} {}{}", if check.passed { "🟢" } else { "🔴" }, check.name,
                         if check.passed || check.detail.is_empty() { String::new() } else { format!(": {}", check.detail) });
            }
            println!("{} of {} checks passed", results.iter().filter(|check| check.passed).count(), results.len());
            return Ok(is_all_passed);
        }
        _ => return Err(HELP.to_string()),
    }
    Ok(true)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse_options(&arguments) {
        Ok(options) => options,
        Err(text) => {
            eprintln!("{text}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(text) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    }
}
