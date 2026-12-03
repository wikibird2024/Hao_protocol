//! One worker thread per connection. It opens the link itself and is the only owner of the `Host`,
//! so the UI thread never blocks on the device. The UI sends `Command`s and reads `Update`s; STOP
//! and disconnect go through the shared `LinkGuard` and never wait in the command queue.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use haolink::frame::Frame;
use haolink::host::{self, Host, Request, Timing};
use haolink::link::{Link, SerialLink, TcpLink};
use haolink::messages::{self, msg, status, DeviceInfo, FieldReader};

use crate::link_guard::{is_cancelled_by_stop, GuardedLink, LinkGuard};

/// How long the worker waits for events when it has no command.
const IDLE_WAIT: Duration = Duration::from_millis(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Tcp(String),
    Serial { path: String, baud: u32 },
}

impl Target {
    pub fn describe(&self) -> String {
        match self {
            Target::Tcp(address) => address.clone(),
            Target::Serial { path, baud } => format!("{path} @ {baud}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConnectSettings {
    pub target: Target,
    pub device: u8,
    pub host_address: u8,
    /// None: the binding's row (Part 1 §11.1), WIRED for serial, NETWORK for TCP.
    pub timing: Option<Timing>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    ReadInfo,
    ReadStats,
    Ping(String),
    ParamGet(u16),
    ParamSet { param_id: u16, type_code: u8, text: String },
    /// Any request, for the Messages screen.
    Send { msg_id: u16, payload: Vec<u8> },
    ArmWatchdog(u16),
    DisarmWatchdog,
}

#[derive(Clone, Debug)]
pub struct EventLine {
    pub received: SystemTime,
    pub src: u8,
    pub txn: u16,
    pub msg_id: u16,
    pub name: String,
    pub text: String,
    pub is_fault: bool,
}

impl EventLine {
    fn from_frame(frame: &Frame) -> Self {
        let header = frame.header;
        EventLine {
            received: SystemTime::now(),
            src: header.src,
            txn: header.txn,
            msg_id: header.msg_id,
            name: messages::message_name(header.msg_id),
            text: messages::describe_event(header.msg_id, &frame.payload),
            is_fault: header.msg_id == msg::FAULT,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Update {
    Connected(DeviceInfo),
    Info(DeviceInfo),
    Stats(Vec<(&'static str, u32)>),
    Pong { round_trip_ms: f64, is_same: bool },
    Param { param_id: u16, type_code: u8, value_text: String },
    ParamFailed { param_id: u16, error: String },
    Reply { msg_id: u16, status: u8, payload: Vec<u8>, round_trip_ms: f64 },
    WatchdogArmed(u16),
    WatchdogDisarmed,
    /// The StopAll that gets a response came back: the device says it is in its safe state.
    StopConfirmed,
    Event(EventLine),
    /// A command failed; the connection is still up.
    Failed { action: String, error: String },
    /// A command given before a STOP was not sent.
    Cancelled { action: String },
    /// The worker has ended: the link failed, or the user disconnected.
    Disconnected(String),
}

pub struct Connection {
    commands: Sender<(u32, Command)>,
    updates: Receiver<Update>,
    guard: Arc<LinkGuard>,
    pending: Arc<AtomicUsize>,
    target: Target,
}

impl Connection {
    /// Starts the worker; it connects and sends `Connected` or `Disconnected`. `wake` is called after
    /// every update (the UI passes its repaint request).
    pub fn open(settings: ConnectSettings, wake: impl Fn() + Send + 'static) -> Self {
        let (command_sender, command_receiver) = mpsc::channel();
        let (update_sender, update_receiver) = mpsc::channel();
        let guard = Arc::new(LinkGuard::new(settings.device, settings.host_address));
        let pending = Arc::new(AtomicUsize::new(0));
        let target = settings.target.clone();
        let worker = Worker {
            guard: guard.clone(),
            pending: pending.clone(),
            updates: update_sender,
            wake: Box::new(wake),
            device: settings.device,
        };
        thread::Builder::new()
            .name("haolink-worker".to_string())
            .spawn(move || worker.run(settings, command_receiver))
            .expect("start the worker thread");
        Connection { commands: command_sender, updates: update_receiver, guard, pending, target }
    }

    pub fn send(&self, command: Command) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.commands.send((self.guard.stop_generation(), command)).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst); // the worker has ended; Disconnected says why
        }
    }

    /// STOP: StopAll goes out within one link slice, whatever the worker is doing; every command
    /// given before it is cancelled; then a StopAll with a response confirms it.
    pub fn stop(&self) {
        self.guard.request_stop();
    }

    pub fn take_updates(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }

    pub fn is_busy(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0
    }

    pub fn guard(&self) -> &LinkGuard {
        &self.guard
    }

    pub fn target(&self) -> &Target {
        &self.target
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.guard.close(); // ends a waiting request at once; the worker then exits
    }
}

struct Worker {
    guard: Arc<LinkGuard>,
    pending: Arc<AtomicUsize>,
    updates: Sender<Update>,
    wake: Box<dyn Fn() + Send>,
    device: u8,
}

fn open_link(target: &Target) -> io::Result<(Box<dyn Link>, Timing)> {
    Ok(match target {
        Target::Tcp(address) => (Box::new(TcpLink::connect(address)?), Timing::NETWORK),
        Target::Serial { path, baud } => (Box::new(SerialLink::open(path, *baud)?), Timing::WIRED),
    })
}

/// A short hint for the most common connect failures, in plain words.
pub fn connect_hint(target: &Target, error: &io::Error) -> String {
    let place = target.describe();
    match (target, error.kind()) {
        (Target::Serial { path, .. }, io::ErrorKind::PermissionDenied) => format!(
            "No permission to open {path}. Add your user to the 'uucp' group (Arch) or 'dialout' \
             (Debian, Ubuntu), then log in again."
        ),
        (Target::Serial { path, .. }, io::ErrorKind::NotFound) => {
            format!("{path} does not exist. Is the board plugged in? Press Refresh to look for ports again.")
        }
        (Target::Tcp(_), io::ErrorKind::ConnectionRefused) => {
            format!("Nothing is listening at {place}. Is the device (or the fake device) running?")
        }
        _ => format!("{place}: {error}"),
    }
}

impl Worker {
    fn send_update(&self, update: Update) {
        let _ = self.updates.send(update);
        (self.wake)();
    }

    fn run(self, settings: ConnectSettings, commands: Receiver<(u32, Command)>) {
        let (link, default_timing) = match open_link(&settings.target) {
            Ok(opened) => opened,
            Err(error) => {
                self.send_update(Update::Disconnected(connect_hint(&settings.target, &error)));
                return;
            }
        };
        let timing = settings.timing.unwrap_or(default_timing);
        let link = GuardedLink::new(link, self.guard.clone());
        let mut host = Host::new(Box::new(link), settings.host_address, timing);
        self.guard.set_running_generation(self.guard.stop_generation());
        match host.start(self.device) {
            Ok(info) => self.send_update(Update::Connected(info)),
            Err(error) => {
                let text = match &error {
                    host::Error::NoResponse { .. } => format!(
                        "The device did not answer GetInfo at address 0x{:02x}. Check the baud rate, \
                         the cable and the device address.",
                        self.device
                    ),
                    _ => error.to_string(),
                };
                self.send_update(Update::Disconnected(text));
                return;
            }
        }
        let reason = self.serve(&mut host, &commands);
        self.send_update(Update::Disconnected(reason));
    }

    /// Runs commands until the link fails or the UI drops the connection; returns why it ended.
    fn serve(&self, host: &mut Host, commands: &Receiver<(u32, Command)>) -> String {
        loop {
            if self.guard.take_stop_confirm() {
                self.guard.set_running_generation(self.guard.stop_generation());
                match host.request(&Request::new(self.device, msg::STOP_ALL, &[])) {
                    Ok(_) => self.send_update(Update::StopConfirmed), // always ok (Part 2 §5.6)
                    Err(host::Error::Io(io_error)) if is_cancelled_by_stop(&io_error) => {} // a newer STOP confirms
                    Err(error) => {
                        if let Some(reason) = self.link_failure(&error) {
                            return reason;
                        }
                        self.send_update(Update::Failed { action: "StopAll".to_string(), error: error.to_string() });
                    }
                }
            }
            match commands.try_recv() {
                Ok((generation, command)) => {
                    self.guard.set_running_generation(generation);
                    let action = describe_command(&command);
                    let result = self.run_command(host, command);
                    self.pending.fetch_sub(1, Ordering::SeqCst);
                    match result {
                        Ok(update) => self.send_update(update),
                        Err(error) => {
                            if let Some(reason) = self.link_failure(&error) {
                                return reason;
                            }
                            if let host::Error::Io(io_error) = &error {
                                if is_cancelled_by_stop(io_error) {
                                    self.send_update(Update::Cancelled { action });
                                    continue;
                                }
                            }
                            self.send_update(Update::Failed { action, error: error.to_string() });
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => return "disconnected".to_string(),
                Err(TryRecvError::Empty) => {}
            }
            let wait = if self.pending.load(Ordering::SeqCst) > 0 { Duration::ZERO } else { IDLE_WAIT };
            match host.take_events(wait) {
                Ok(events) => {
                    for event in &events {
                        self.send_update(Update::Event(EventLine::from_frame(event)));
                    }
                }
                Err(error) => {
                    if let Some(reason) = self.link_failure(&error) {
                        return reason;
                    }
                }
            }
        }
    }

    /// The link is gone (closed, cable pulled): the reason to show. None for errors that leave the
    /// link working (no response, cancelled by STOP).
    fn link_failure(&self, error: &host::Error) -> Option<String> {
        match error {
            host::Error::Io(io_error) if is_cancelled_by_stop(io_error) => None,
            host::Error::Io(io_error) if io_error.kind() == io::ErrorKind::ConnectionAborted => {
                Some("disconnected".to_string())
            }
            host::Error::Io(io_error) => Some(format!("link lost: {io_error}")),
            _ => None,
        }
    }

    fn run_command(&self, host: &mut Host, command: Command) -> Result<Update, host::Error> {
        let device = self.device;
        Ok(match command {
            Command::ReadInfo => {
                let response = host.request(&Request::new(device, msg::GET_INFO, &[]))?;
                match check_status(&response) {
                    Ok(()) => Update::Info(DeviceInfo::decode(&response.payload)),
                    Err(error) => failed("GetInfo", error),
                }
            }
            Command::ReadStats => {
                let response = host.request(&Request::new(device, msg::GET_STATS, &[]))?;
                match check_status(&response) {
                    Ok(()) => Update::Stats(messages::decode_stats(&response.payload)),
                    Err(error) => failed("GetStats", error),
                }
            }
            Command::Ping(text) => {
                let started = Instant::now();
                let response = host.request(&Request::new(device, msg::PING, text.as_bytes()))?;
                let round_trip_ms = started.elapsed().as_secs_f64() * 1000.0;
                match check_status(&response) {
                    Ok(()) => Update::Pong { round_trip_ms, is_same: response.payload == text.as_bytes() },
                    Err(error) => failed("Ping", error),
                }
            }
            Command::ParamGet(param_id) => {
                let response = host.request(&Request::new(device, msg::PARAM_GET, &param_id.to_le_bytes()))?;
                param_update(param_id, &response)
            }
            Command::ParamSet { param_id, type_code, text } => {
                let value = match messages::encode_param_value(type_code, &text) {
                    Ok(value) => value,
                    Err(error) => return Ok(Update::ParamFailed { param_id, error }),
                };
                let mut payload = param_id.to_le_bytes().to_vec();
                payload.push(type_code);
                payload.extend(value);
                let response = host.request(&Request::new(device, msg::PARAM_SET, &payload))?;
                param_update(param_id, &response)
            }
            Command::Send { msg_id, payload } => {
                let started = Instant::now();
                let response = host.request(&Request::new(device, msg_id, &payload))?;
                Update::Reply {
                    msg_id,
                    status: response.status,
                    payload: response.payload,
                    round_trip_ms: started.elapsed().as_secs_f64() * 1000.0,
                }
            }
            Command::ArmWatchdog(timeout_ms) => {
                // Rule 6: the first arm is a Heartbeat that gets a response; feeding starts after it.
                let response = host.request(&Request::new(device, msg::HEARTBEAT, &timeout_ms.to_le_bytes()))?;
                match check_status(&response) {
                    Ok(()) => {
                        self.guard.start_feeding(timeout_ms);
                        Update::WatchdogArmed(timeout_ms)
                    }
                    Err(error) => failed("Heartbeat", error),
                }
            }
            Command::DisarmWatchdog => {
                self.guard.stop_feeding();
                let response = host.request(&Request::new(device, msg::HEARTBEAT, &0u16.to_le_bytes()))?;
                match check_status(&response) {
                    Ok(()) => Update::WatchdogDisarmed,
                    Err(error) => failed("Heartbeat 0", error),
                }
            }
        })
    }
}

fn describe_command(command: &Command) -> String {
    match command {
        Command::ReadInfo => "GetInfo".to_string(),
        Command::ReadStats => "GetStats".to_string(),
        Command::Ping(_) => "Ping".to_string(),
        Command::ParamGet(param_id) => format!("ParamGet 0x{param_id:04x}"),
        Command::ParamSet { param_id, .. } => format!("ParamSet 0x{param_id:04x}"),
        Command::Send { msg_id, .. } => messages::message_name(*msg_id),
        Command::ArmWatchdog(_) => "Heartbeat".to_string(),
        Command::DisarmWatchdog => "Heartbeat 0".to_string(),
    }
}

fn check_status(response: &host::Response) -> Result<(), String> {
    if response.status == status::OK {
        Ok(())
    } else {
        Err(format!("device answered {}", messages::status_name(response.status)))
    }
}

fn failed(action: &str, error: String) -> Update {
    Update::Failed { action: action.to_string(), error }
}

fn param_update(param_id: u16, response: &host::Response) -> Update {
    if let Err(error) = check_status(response) {
        return Update::ParamFailed { param_id, error };
    }
    let mut reader = FieldReader::new(&response.payload);
    let (_, type_code) = (reader.u16(), reader.u8());
    Update::Param { param_id, type_code, value_text: messages::show_param_value(type_code, &reader.rest()) }
}
