//! The window: a status bar with STOP on top, screens on the left, the latest event at the bottom.
//! All device work goes through `worker::Connection`; this file only draws and keeps UI state.

use std::collections::VecDeque;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Align, Button, ComboBox, Key, Layout, Modifiers, RichText, ScrollArea, TextEdit, ThemePreference,
};
use haolink::messages::{self, msg, status, DeviceInfo, PARAM_TYPES};
use serde::{Deserialize, Serialize};

use crate::ports::{find_serial_ports, SerialPort};
use crate::theme;
use crate::worker::{Command, ConnectSettings, Connection, EventLine, Target, Update};

const BAUD_RATES: [u32; 8] = [9_600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600];
const MAX_EVENTS: usize = 2_000;
const STATS_REFRESH: Duration = Duration::from_secs(1);
const NOTICE_SHOWN: Duration = Duration::from_secs(8);
/// A command waiting longer than this shows the spinner.
const SLOW_ANSWER: Duration = Duration::from_millis(300);

/// Requests the Messages screen can send (events are never sent by a host).
const REQUESTS: [u16; 12] = [
    msg::PING,
    msg::GET_INFO,
    msg::HEARTBEAT,
    msg::GET_STATS,
    msg::RESET,
    msg::STOP_ALL,
    msg::PARAM_GET,
    msg::PARAM_SET,
    msg::UPGRADE_BEGIN,
    msg::UPGRADE_WRITE,
    msg::UPGRADE_COMMIT,
    msg::UPGRADE_ABORT,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
}

/// What is kept between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSettings {
    pub is_serial: bool,
    pub tcp_address: String,
    pub serial_path: String,
    pub baud: u32,
    pub device_address: u8,
    pub watchdog_timeout_ms: u16,
    pub param_ids: Vec<u16>,
    pub theme: ThemeChoice,
}

impl Default for SavedSettings {
    fn default() -> Self {
        SavedSettings {
            is_serial: false,
            tcp_address: "127.0.0.1:7720".to_string(),
            serial_path: String::new(),
            baud: 115_200,
            device_address: 0x01,
            watchdog_timeout_ms: 500,
            param_ids: Vec::new(),
            theme: ThemeChoice::System,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Connect,
    Device,
    Params,
    Events,
    Messages,
}

impl Screen {
    const ALL: [Screen; 5] = [Screen::Connect, Screen::Device, Screen::Params, Screen::Events, Screen::Messages];

    fn title(self) -> &'static str {
        match self {
            Screen::Connect => "Connection",
            Screen::Device => "Device",
            Screen::Params => "Parameters",
            Screen::Events => "Events",
            Screen::Messages => "Messages",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkState {
    Disconnected,
    Connecting,
    Connected,
    Lost(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watchdog {
    Off,
    Arming,
    Armed(u16),
    Disarming,
}

#[derive(Clone, Debug)]
pub struct StopNotice {
    pub pressed_at: Instant,
    pub is_confirmed: bool,
    pub cancelled: Vec<String>,
}

#[derive(Clone, Debug)]
struct Notice {
    text: String,
    is_error: bool,
    shown_at: Instant,
}

#[derive(Clone, Debug, PartialEq)]
enum RowState {
    Idle,
    Busy,
    Error(String),
}

#[derive(Clone, Debug)]
struct ParamRow {
    param_id: u16,
    type_code: Option<u8>,
    /// The type came from the user (a write-only parameter), not from a read.
    is_type_picked: bool,
    value_text: String,
    new_value: String,
    state: RowState,
}

#[derive(Clone, Debug, Default)]
struct MessageForm {
    msg_id: u16,
    custom_id_text: String,
    payload_text: String,
    reply: Option<(u16, u8, Vec<u8>, f64)>,
    error: String,
}

#[derive(Clone, Debug, Default)]
struct Palette {
    is_open: bool,
    query: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Show(Screen),
    Connect,
    Disconnect,
    ReadInfo,
    ReadStats,
    Ping,
    ArmWatchdog,
    DisarmWatchdog,
    ReadAllParams,
    ClearEvents,
    Theme(ThemeChoice),
}

pub struct HaoLinkApp {
    pub settings: SavedSettings,
    pub screen: Screen,
    pub link_state: LinkState,
    pub watchdog: Watchdog,
    pub stop: Option<StopNotice>,
    pub device: Option<DeviceInfo>,
    connection: Option<Connection>,
    connected_at: Option<SystemTime>,
    stats: Vec<(&'static str, u32)>,
    stats_read_at: Option<Instant>,
    is_auto_refresh: bool,
    ping_text: String,
    ping_result: Option<(String, bool)>,
    params: Vec<ParamRow>,
    new_param_id_text: String,
    events: VecDeque<EventLine>,
    event_filter: String,
    is_faults_only: bool,
    message: MessageForm,
    notice: Option<Notice>,
    palette: Palette,
    serial_ports: Vec<SerialPort>,
    device_address_text: String,
    busy_since: Option<Instant>,
    ctx: Option<egui::Context>,
}

fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// "01 02 ff", "0102ff" or "01,02" → bytes.
pub fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    let digits = digits.strip_prefix("0x").unwrap_or(&digits);
    if !digits.len().is_multiple_of(2) {
        return Err("hex needs two digits per byte".to_string());
    }
    (0..digits.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&digits[index..index + 2], 16).map_err(|_| format!("'{}' is not hex", &digits[index..index + 2])))
        .collect()
}

/// "16 h 41 min", "3 min 05 s", "12 s".
pub fn format_uptime(uptime_ms: u32) -> String {
    let seconds = uptime_ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds} s"),
        (0, _) => format!("{minutes} min {seconds:02} s"),
        _ => format!("{hours} h {minutes:02} min"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" ")
}

fn status_light(ui: &mut egui::Ui, color: egui::Color32, text: impl Into<String>) {
    // Painted, not a font glyph: the default fonts have no "●".
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, color);
    ui.label(text.into());
}

impl HaoLinkApp {
    pub fn new(settings: SavedSettings) -> Self {
        let serial_ports = find_serial_ports();
        let params = settings
            .param_ids
            .iter()
            .map(|&param_id| ParamRow {
                param_id,
                type_code: None,
                is_type_picked: false,
                value_text: String::new(),
                new_value: String::new(),
                state: RowState::Idle,
            })
            .collect();
        HaoLinkApp {
            device_address_text: format!("0x{:02x}", settings.device_address),
            settings,
            screen: Screen::Connect,
            link_state: LinkState::Disconnected,
            watchdog: Watchdog::Off,
            stop: None,
            device: None,
            connection: None,
            connected_at: None,
            stats: Vec::new(),
            stats_read_at: None,
            is_auto_refresh: true,
            ping_text: "hello".to_string(),
            ping_result: None,
            params,
            new_param_id_text: String::new(),
            events: VecDeque::new(),
            event_filter: String::new(),
            is_faults_only: false,
            message: MessageForm { msg_id: msg::PING, payload_text: "68 69".to_string(), ..MessageForm::default() },
            notice: None,
            palette: Palette::default(),
            serial_ports,
            busy_since: None,
            ctx: None,
        }
    }

    /// For eframe: settings from the last run, theme applied.
    pub fn from_creation(creation: &eframe::CreationContext<'_>) -> Self {
        let saved = creation.storage.and_then(|storage| eframe::get_value(storage, eframe::APP_KEY));
        let is_first_run = saved.is_none();
        let mut app = HaoLinkApp::new(saved.unwrap_or_default());
        if is_first_run && !app.serial_ports.is_empty() {
            app.settings.is_serial = true;
            app.settings.serial_path = app.serial_ports[0].path.clone();
        }
        theme::apply(&creation.egui_ctx);
        app.apply_theme(&creation.egui_ctx);
        app
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.settings.theme {
            ThemeChoice::System => ThemePreference::System,
            ThemeChoice::Dark => ThemePreference::Dark,
            ThemeChoice::Light => ThemePreference::Light,
        });
    }

    pub fn is_connected(&self) -> bool {
        self.link_state == LinkState::Connected
    }

    fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), is_error: false, shown_at: Instant::now() });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), is_error: true, shown_at: Instant::now() });
    }

    fn send(&mut self, command: Command) {
        if let Some(connection) = &self.connection {
            connection.send(command);
        }
    }

    // ── Actions ────────────────────────────────────────────────────────────────────────────────

    pub fn press_stop(&mut self) {
        if let Some(connection) = &self.connection {
            connection.stop();
            self.stop = Some(StopNotice { pressed_at: Instant::now(), is_confirmed: false, cancelled: Vec::new() });
        }
    }

    fn connect_settings(&mut self) -> Result<ConnectSettings, String> {
        let device = parse_number(&self.device_address_text)
            .filter(|address| (0x01..=0xDF).contains(address))
            .ok_or("The device address must be 0x01 to 0xDF.")? as u8;
        self.settings.device_address = device;
        let target = if self.settings.is_serial {
            if self.settings.serial_path.is_empty() {
                return Err("Pick a serial port first.".to_string());
            }
            Target::Serial { path: self.settings.serial_path.clone(), baud: self.settings.baud }
        } else {
            Target::Tcp(self.settings.tcp_address.trim().to_string())
        };
        Ok(ConnectSettings { target, device, host_address: 0x00, timing: None })
    }

    pub fn connect(&mut self) {
        if self.connection.is_some() {
            return;
        }
        let settings = match self.connect_settings() {
            Ok(settings) => settings,
            Err(text) => return self.error(text),
        };
        let wake_ctx = self.ctx.clone();
        let connection = Connection::open(settings, move || {
            if let Some(ctx) = &wake_ctx {
                ctx.request_repaint();
            }
        });
        self.connection = Some(connection);
        self.link_state = LinkState::Connecting;
        self.notice = None;
    }

    pub fn disconnect(&mut self) {
        if self.watchdog != Watchdog::Off {
            self.info("Disconnected while the watchdog was armed: the device goes to its safe state.");
        }
        self.connection = None; // closes the link; the worker ends
        self.link_state = LinkState::Disconnected;
        self.watchdog = Watchdog::Off;
        self.stop = None; // "Device confirmed STOP" is about a link that is gone
        if matches!(self.screen, Screen::Device | Screen::Params | Screen::Messages) {
            self.screen = Screen::Connect; // never leave old values on screen as if they were live
        }
    }

    fn run_action(&mut self, action: Action) {
        match action {
            Action::Show(screen) => self.screen = screen,
            Action::Connect => self.connect(),
            Action::Disconnect => self.disconnect(),
            Action::ReadInfo => self.send(Command::ReadInfo),
            Action::ReadStats => {
                self.send(Command::ReadStats);
                self.stats_read_at = Some(Instant::now());
            }
            Action::Ping => self.send(Command::Ping(self.ping_text.clone())),
            Action::ArmWatchdog => {
                self.watchdog = Watchdog::Arming;
                self.send(Command::ArmWatchdog(self.settings.watchdog_timeout_ms));
            }
            Action::DisarmWatchdog => {
                self.watchdog = Watchdog::Disarming;
                self.send(Command::DisarmWatchdog);
            }
            Action::ReadAllParams => {
                let ids: Vec<u16> = self.params.iter().map(|row| row.param_id).collect();
                for row in &mut self.params {
                    row.state = RowState::Busy;
                }
                for param_id in ids {
                    self.send(Command::ParamGet(param_id));
                }
            }
            Action::ClearEvents => self.events.clear(),
            Action::Theme(choice) => {
                self.settings.theme = choice;
                if let Some(ctx) = self.ctx.clone() {
                    self.apply_theme(&ctx);
                }
            }
        }
    }

    fn actions(&self) -> Vec<(String, Action)> {
        let mut list: Vec<(String, Action)> =
            Screen::ALL.iter().map(|screen| (format!("Go to {}", screen.title()), Action::Show(*screen))).collect();
        if self.connection.is_none() {
            list.push(("Connect".to_string(), Action::Connect));
        } else {
            list.push(("Disconnect".to_string(), Action::Disconnect));
        }
        if self.is_connected() {
            list.push(("Read device info".to_string(), Action::ReadInfo));
            list.push(("Read counters".to_string(), Action::ReadStats));
            list.push(("Ping".to_string(), Action::Ping));
            list.push(("Read all parameters".to_string(), Action::ReadAllParams));
            if self.watchdog == Watchdog::Off {
                list.push(("Arm watchdog".to_string(), Action::ArmWatchdog));
            } else {
                list.push(("Disarm watchdog".to_string(), Action::DisarmWatchdog));
            }
        }
        list.push(("Clear events".to_string(), Action::ClearEvents));
        list.push(("Theme: dark".to_string(), Action::Theme(ThemeChoice::Dark)));
        list.push(("Theme: light".to_string(), Action::Theme(ThemeChoice::Light)));
        list.push(("Theme: follow system".to_string(), Action::Theme(ThemeChoice::System)));
        list
    }

    // ── Updates from the worker ────────────────────────────────────────────────────────────────

    pub fn take_updates(&mut self) {
        let updates = match &self.connection {
            Some(connection) => connection.take_updates(),
            None => return,
        };
        for update in updates {
            self.apply_update(update);
        }
    }

    fn param_row(&mut self, param_id: u16) -> Option<&mut ParamRow> {
        self.params.iter_mut().find(|row| row.param_id == param_id)
    }

    fn apply_update(&mut self, update: Update) {
        match update {
            Update::Connected(info) => {
                self.link_state = LinkState::Connected;
                self.connected_at = Some(SystemTime::now());
                self.device = Some(info);
                self.stats.clear();
                self.screen = Screen::Device;
                self.run_action(Action::ReadAllParams);
            }
            Update::Info(info) => self.device = Some(info),
            Update::Stats(stats) => self.stats = stats,
            Update::Pong { round_trip_ms, is_same } => {
                let text = if is_same {
                    format!("Echo matches · {round_trip_ms:.1} ms")
                } else {
                    format!("Echo DIFFERENT · {round_trip_ms:.1} ms")
                };
                self.ping_result = Some((text, is_same));
            }
            Update::Param { param_id, type_code, value_text } => {
                if let Some(row) = self.param_row(param_id) {
                    row.type_code = Some(type_code);
                    row.is_type_picked = false;
                    row.value_text = value_text;
                    row.state = RowState::Idle;
                }
            }
            Update::ParamFailed { param_id, error } => {
                if let Some(row) = self.param_row(param_id) {
                    row.state = RowState::Error(error);
                }
            }
            Update::Reply { msg_id, status, payload, round_trip_ms } => {
                self.message.reply = Some((msg_id, status, payload, round_trip_ms));
                self.message.error.clear();
            }
            Update::WatchdogArmed(timeout_ms) => self.watchdog = Watchdog::Armed(timeout_ms),
            Update::WatchdogDisarmed => self.watchdog = Watchdog::Off,
            Update::StopConfirmed => {
                if let Some(stop) = &mut self.stop {
                    stop.is_confirmed = true;
                }
            }
            Update::Event(event) => {
                if event.is_fault && event.text.starts_with(&format!("code 0x{:04x} raised", messages::FAULT_LINK_LOST)) {
                    self.watchdog = Watchdog::Off; // the device disarmed it when it ran out (§5.3 rule 4)
                }
                self.events.push_back(event);
                while self.events.len() > MAX_EVENTS {
                    self.events.pop_front();
                }
            }
            Update::Failed { action, error } => {
                if action.starts_with("Heartbeat") {
                    self.watchdog = if action == "Heartbeat" { Watchdog::Off } else { self.watchdog };
                }
                self.error(format!("{action}: {error}"));
            }
            Update::Cancelled { action } => {
                if let Some(stop) = &mut self.stop {
                    stop.cancelled.push(action.clone());
                }
                if action == "Heartbeat" {
                    self.watchdog = Watchdog::Off;
                }
                for row in &mut self.params {
                    if row.state == RowState::Busy {
                        row.state = RowState::Error("cancelled by STOP".to_string());
                    }
                }
            }
            Update::Disconnected(reason) => {
                // Shown once, under the Connect button: the screen goes back there.
                self.connection = None;
                self.watchdog = Watchdog::Off;
                self.link_state = LinkState::Lost(reason);
                self.stop = None;
                self.screen = Screen::Connect;
            }
        }
    }

    // ── Drawing ────────────────────────────────────────────────────────────────────────────────

    /// The whole window. Called every frame by eframe, and by the UI tests.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        self.take_updates();
        let is_busy = self.connection.as_ref().is_some_and(Connection::is_busy);
        self.busy_since = if is_busy { Some(self.busy_since.unwrap_or_else(Instant::now)) } else { None };
        self.handle_keys(&ctx);
        self.refresh_stats();

        egui::Panel::top("status_bar").show(ui, |ui| self.status_bar(ui));
        egui::Panel::bottom("event_strip").show(ui, |ui| self.event_strip(ui));
        egui::Panel::left("navigation").exact_size(theme::NAV_WIDTH).resizable(false).show(ui, |ui| {
            self.navigation(ui)
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.screen {
                Screen::Connect => self.connect_screen(ui),
                Screen::Device => self.device_screen(ui),
                Screen::Params => self.params_screen(ui),
                Screen::Events => self.events_screen(ui),
                Screen::Messages => self.messages_screen(ui),
            });
        });
        if self.palette.is_open {
            self.palette_window(&ctx);
        }
        if self.connection.is_some() || self.notice.is_some() || self.stop.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250)); // timers, auto refresh
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        // Esc always means STOP, even in a text field or the command search.
        if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            self.press_stop();
            self.palette.is_open = false;
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::K)) {
            self.palette.is_open = !self.palette.is_open;
            self.palette.query.clear();
        }
    }

    fn refresh_stats(&mut self) {
        let is_due = self.stats_read_at.is_none_or(|read_at| read_at.elapsed() >= STATS_REFRESH);
        let is_idle = self.connection.as_ref().is_some_and(|connection| !connection.is_busy());
        if self.is_auto_refresh && self.is_connected() && self.screen == Screen::Device && is_due && is_idle {
            self.run_action(Action::ReadStats);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            match &self.link_state {
                LinkState::Disconnected => status_light(ui, theme::IDLE, "Not connected"),
                LinkState::Connecting => {
                    status_light(ui, theme::WARN, "Connecting…");
                }
                LinkState::Connected => {
                    let place = self.connection.as_ref().map(|connection| connection.target().describe());
                    status_light(ui, theme::GOOD, format!("Connected · {}", place.unwrap_or_default()));
                }
                LinkState::Lost(_) => status_light(ui, theme::BAD, "Connection lost"),
            }
            if let (true, Some(info)) = (self.is_connected(), &self.device) {
                ui.separator();
                let (major, minor, patch) = info.fw_version;
                ui.label(RichText::new(&info.name).strong());
                ui.label(RichText::new(format!("fw {major}.{minor}.{patch}")).weak());
            }
            if self.is_connected() {
                ui.separator();
                match self.watchdog {
                    Watchdog::Off => status_light(ui, theme::IDLE, "Watchdog off"),
                    Watchdog::Arming => status_light(ui, theme::WARN, "Watchdog arming…"),
                    Watchdog::Disarming => status_light(ui, theme::WARN, "Watchdog disarming…"),
                    Watchdog::Armed(timeout_ms) => status_light(ui, theme::GOOD, format!("Watchdog {timeout_ms} ms")),
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let stop_button = Button::new(RichText::new("STOP").strong().size(17.0).color(theme::STOP_TEXT))
                    .fill(theme::STOP_FILL)
                    .min_size(egui::vec2(116.0, 34.0));
                let response = ui.add_enabled(self.connection.is_some(), stop_button);
                let response = response.on_hover_text("StopAll: every output to its safe state (key: Esc)");
                if response.clicked() {
                    self.press_stop();
                }
                ui.label(RichText::new("Esc").weak().small());
                // Only for slow answers: the counters refresh every second and would keep it spinning.
                if self.busy_since.is_some_and(|since| since.elapsed() >= SLOW_ANSWER) {
                    ui.spinner().on_hover_text("Waiting for the board");
                }
                if let Some(stop) = &self.stop {
                    let age = stop.pressed_at.elapsed();
                    if age < Duration::from_secs(10) {
                        let (color, text) = if stop.is_confirmed {
                            (theme::GOOD, "Device confirmed STOP".to_string())
                        } else {
                            (theme::WARN, "STOP sent…".to_string())
                        };
                        ui.label(RichText::new(text).color(color).strong());
                    }
                }
            });
        });
        ui.add_space(6.0);
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.label(RichText::new("HaoLink").size(20.0).strong());
        ui.add_space(10.0);
        for screen in Screen::ALL {
            let needs_device = matches!(screen, Screen::Device | Screen::Params | Screen::Messages);
            let text = match screen {
                Screen::Events if !self.events.is_empty() => format!("{}  ({})", screen.title(), self.events.len()),
                _ => screen.title().to_string(),
            };
            let button = Button::selectable(self.screen == screen, RichText::new(text).size(15.0))
                .min_size(egui::vec2(ui.available_width(), 32.0));
            let response = ui.add_enabled(!needs_device || self.is_connected(), button);
            if response.clicked() {
                self.screen = screen;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            if ui.add(Button::new(RichText::new("Ctrl+K  Search commands").small()).frame(false)).clicked() {
                self.palette.is_open = true;
            }
        });
    }

    fn event_strip(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let notice_is_fresh = self.notice.as_ref().is_some_and(|notice| notice.is_error || notice.shown_at.elapsed() < NOTICE_SHOWN);
            if let (true, Some(notice)) = (notice_is_fresh, self.notice.clone()) {
                let color = if notice.is_error { theme::BAD } else { theme::ACCENT };
                ui.label(RichText::new(&notice.text).color(color));
                if ui.small_button("Hide").clicked() {
                    self.notice = None;
                }
            } else if let Some(event) = self.events.back() {
                let color = if event.is_fault { theme::BAD } else { theme::IDLE };
                ui.label(RichText::new("Last event").weak());
                ui.label(RichText::new(&event.name).color(color).strong());
                ui.label(&event.text);
            } else {
                ui.label(RichText::new("No events yet").weak());
            }
        });
        ui.add_space(4.0);
    }

    fn heading(ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(22.0).strong());
        ui.label(RichText::new(subtitle).weak());
        ui.add_space(10.0);
    }

    fn connect_screen(&mut self, ui: &mut egui::Ui) {
        Self::heading(ui, "Connection", "Pick the link to the board. Settings are kept for next time.");
        let is_locked = self.connection.is_some();
        theme::card(ui).show(ui, |ui| {
            ui.set_max_width(560.0);
            ui.add_enabled_ui(!is_locked, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings.is_serial, true, "Serial (USB, UART)");
                    ui.selectable_value(&mut self.settings.is_serial, false, "Network (TCP)");
                });
                ui.add_space(8.0);
                egui::Grid::new("connect_grid").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                    if self.settings.is_serial {
                        ui.label("Port");
                        ui.horizontal(|ui| {
                            let selected = self
                                .serial_ports
                                .iter()
                                .find(|port| port.path == self.settings.serial_path)
                                .map(SerialPort::label)
                                .unwrap_or_else(|| self.settings.serial_path.clone());
                            ComboBox::from_id_salt("port").width(320.0).selected_text(selected).show_ui(ui, |ui| {
                                for port in &self.serial_ports {
                                    ui.selectable_value(&mut self.settings.serial_path, port.path.clone(), port.label());
                                }
                            });
                            if ui.button("Refresh").on_hover_text("Look for ports again").clicked() {
                                self.serial_ports = find_serial_ports();
                            }
                        });
                        ui.end_row();
                        if self.serial_ports.is_empty() {
                            ui.label("");
                            ui.label(RichText::new("No USB serial port found. Plug in the board, then press Refresh.").color(theme::WARN));
                            ui.end_row();
                        }
                        ui.label("Baud");
                        ComboBox::from_id_salt("baud").selected_text(self.settings.baud.to_string()).show_ui(ui, |ui| {
                            for baud in BAUD_RATES {
                                ui.selectable_value(&mut self.settings.baud, baud, baud.to_string());
                            }
                        });
                        ui.end_row();
                    } else {
                        let label = ui.label("Address");
                        ui.add(TextEdit::singleline(&mut self.settings.tcp_address).hint_text("host:port").desired_width(260.0))
                            .labelled_by(label.id);
                        ui.end_row();
                    }
                    let label = ui.label("Device address");
                    ui.add(TextEdit::singleline(&mut self.device_address_text).desired_width(80.0))
                        .labelled_by(label.id)
                        .on_hover_text("0x01 for a single board; each board on a shared bus has its own");
                    ui.end_row();
                });
            });
            ui.add_space(10.0);
            match self.link_state {
                LinkState::Connected | LinkState::Connecting => {
                    if ui.button("Disconnect").clicked() {
                        self.disconnect();
                    }
                }
                _ => {
                    let connect = Button::new(RichText::new("Connect").strong().color(egui::Color32::WHITE))
                        .fill(theme::ACCENT)
                        .min_size(egui::vec2(120.0, 32.0));
                    if ui.add(connect).clicked() {
                        self.connect();
                    }
                }
            }
            if let LinkState::Lost(reason) = &self.link_state {
                ui.add_space(6.0);
                ui.label(RichText::new(reason).color(theme::BAD));
            }
        });
    }

    fn device_screen(&mut self, ui: &mut egui::Ui) {
        Self::heading(ui, "Device", "What the board says about itself, its counters, and the link watchdog.");
        ui.columns(2, |columns| {
            theme::card(&columns[0]).show(&mut columns[0], |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Board").strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Read again").clicked() {
                            self.run_action(Action::ReadInfo);
                        }
                    });
                });
                if let Some(info) = &self.device {
                    egui::Grid::new("info_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                        let (major, minor, patch) = info.fw_version;
                        for (name, value) in [
                            ("Name", info.name.clone()),
                            ("Firmware", format!("{major}.{minor}.{patch}")),
                            ("Protocol", info.proto_version.to_string()),
                            ("Max payload", format!("{} bytes", info.max_payload)),
                            ("Device type", format!("0x{:04x}", info.device_type)),
                            ("Schema CRC", format!("0x{:08x}", info.schema_crc)),
                            ("Chip id", info.uid.iter().map(|byte| format!("{byte:02x}")).collect()),
                        ] {
                            ui.label(RichText::new(name).weak());
                            ui.label(RichText::new(value).monospace());
                            ui.end_row();
                        }
                    });
                }
            });
            theme::card(&columns[1]).show(&mut columns[1], |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Counters").strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.checkbox(&mut self.is_auto_refresh, "Every second");
                    });
                });
                egui::Grid::new("stats_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (name, value) in &self.stats {
                        let is_problem = name.starts_with("rx_") && *name != "rx_frames" && *value > 0
                            || *name == "dropped_events" && *value > 0;
                        if *name == "uptime_ms" {
                            ui.label(RichText::new("uptime").weak());
                            ui.label(RichText::new(format_uptime(*value)).monospace())
                                .on_hover_text(format!("{value} ms (wraps after 49.7 days)"));
                        } else {
                            ui.label(RichText::new(name.replace('_', " ")).weak());
                            let text = RichText::new(value.to_string()).monospace();
                            ui.label(if is_problem { text.color(theme::WARN) } else { text });
                        }
                        ui.end_row();
                    }
                });
                if self.stats.is_empty() {
                    ui.label(RichText::new("Reading…").weak());
                }
            });
        });
        ui.add_space(10.0);
        ui.columns(2, |columns| {
            theme::card(&columns[0]).show(&mut columns[0], |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Ping").strong());
                ui.horizontal(|ui| {
                    let label = ui.label("Text");
                    ui.add(TextEdit::singleline(&mut self.ping_text).desired_width(160.0)).labelled_by(label.id);
                    if ui.button("Ping").clicked() {
                        self.run_action(Action::Ping);
                    }
                });
                if let Some((text, is_same)) = &self.ping_result {
                    ui.label(RichText::new(text).color(if *is_same { theme::GOOD } else { theme::BAD }));
                }
            });
            theme::card(&columns[1]).show(&mut columns[1], |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Link watchdog").strong());
                ui.label(
                    RichText::new(
                        "While armed, the board goes to its safe state if this app stops talking to it \
                         for the timeout (app crash, cable pulled).",
                    )
                    .weak(),
                );
                ui.horizontal(|ui| {
                    ui.add_enabled(
                        self.watchdog == Watchdog::Off,
                        egui::DragValue::new(&mut self.settings.watchdog_timeout_ms).range(50..=60_000).suffix(" ms"),
                    );
                    match self.watchdog {
                        Watchdog::Off => {
                            if ui.button("Arm").clicked() {
                                self.run_action(Action::ArmWatchdog);
                            }
                        }
                        Watchdog::Armed(_) => {
                            if ui.button("Disarm").clicked() {
                                self.run_action(Action::DisarmWatchdog);
                            }
                        }
                        Watchdog::Arming | Watchdog::Disarming => {
                            ui.spinner();
                        }
                    }
                });
            });
        });
    }

    fn params_screen(&mut self, ui: &mut egui::Ui) {
        Self::heading(ui, "Parameters", "Settings stored on the board. Add an id to read it; the board tells its type.");
        ui.horizontal(|ui| {
            let label = ui.label("Parameter id");
            let field = ui
                .add(TextEdit::singleline(&mut self.new_param_id_text).hint_text("0x0001").desired_width(90.0))
                .labelled_by(label.id);
            let is_enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if ui.button("Add").clicked() || is_enter {
                self.add_param();
            }
            ui.separator();
            if ui.add_enabled(!self.params.is_empty(), Button::new("Read all")).clicked() {
                self.run_action(Action::ReadAllParams);
            }
        });
        ui.add_space(8.0);
        if self.params.is_empty() {
            ui.label(RichText::new("No parameters yet. Add one by its id (from the board's documentation).").weak());
            return;
        }
        let mut removed = None;
        let mut commands = Vec::new();
        theme::card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::Grid::new("params_grid").num_columns(6).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                for title in ["Id", "Type", "Value", "New value", "", ""] {
                    ui.label(RichText::new(title).weak());
                }
                ui.end_row();
                for (index, row) in self.params.iter_mut().enumerate() {
                    ui.label(RichText::new(format!("0x{:04x}", row.param_id)).monospace());
                    match row.type_code {
                        Some(code) if !row.is_type_picked => {
                            ui.label(RichText::new(PARAM_TYPES.get(usize::from(code)).copied().unwrap_or("?")).weak());
                        }
                        _ => {
                            // Not readable (write-only): the user picks the type to set it.
                            let shown = row.type_code.and_then(|code| PARAM_TYPES.get(usize::from(code))).copied();
                            ComboBox::from_id_salt(("param_type", row.param_id))
                                .width(70.0)
                                .selected_text(shown.unwrap_or("type?"))
                                .show_ui(ui, |ui| {
                                    for (code, name) in PARAM_TYPES.iter().enumerate() {
                                        if ui.selectable_label(row.type_code == Some(code as u8), *name).clicked() {
                                            row.type_code = Some(code as u8);
                                            row.is_type_picked = true;
                                        }
                                    }
                                });
                        }
                    }
                    match &row.state {
                        RowState::Busy => {
                            ui.spinner();
                        }
                        RowState::Error(error) if error.contains("not_allowed") => {
                            ui.label(RichText::new("not readable (write-only)").weak())
                                .on_hover_text("The board does not send this value back. Pick its type to set it.");
                        }
                        RowState::Error(error) => {
                            ui.label(RichText::new(error).color(theme::BAD));
                        }
                        RowState::Idle => {
                            ui.label(RichText::new(&row.value_text).monospace().strong());
                        }
                    }
                    let field = ui.add_enabled_ui(row.type_code.is_some(), |ui| {
                        ui.add_sized([150.0, 24.0], TextEdit::singleline(&mut row.new_value).hint_text("new value"))
                    }).inner;
                    let is_enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(row.type_code.is_some() && !row.new_value.is_empty(), Button::new("Set")).clicked()
                            || (is_enter && !row.new_value.is_empty())
                        {
                            if let Some(type_code) = row.type_code {
                                row.state = RowState::Busy;
                                commands.push(Command::ParamSet {
                                    param_id: row.param_id,
                                    type_code,
                                    text: row.new_value.trim().to_string(),
                                });
                            }
                        }
                        if ui.button("Read").clicked() {
                            row.state = RowState::Busy;
                            commands.push(Command::ParamGet(row.param_id));
                        }
                    });
                    if ui.small_button("Remove").on_hover_text("Remove from this list (the board keeps it)").clicked() {
                        removed = Some(index);
                    }
                    ui.end_row();
                }
            });
        });
        for command in commands {
            self.send(command);
        }
        if let Some(index) = removed {
            self.params.remove(index);
            self.settings.param_ids = self.params.iter().map(|row| row.param_id).collect();
        }
    }

    fn add_param(&mut self) {
        let Some(param_id) = parse_number(&self.new_param_id_text).filter(|id| *id <= 0xFFFF).map(|id| id as u16) else {
            return self.error("A parameter id is a number from 0 to 0xFFFF.");
        };
        self.new_param_id_text.clear();
        if self.params.iter().all(|row| row.param_id != param_id) {
            self.params.push(ParamRow {
                param_id,
                type_code: None,
                is_type_picked: false,
                value_text: String::new(),
                new_value: String::new(),
                state: RowState::Busy,
            });
            self.settings.param_ids.push(param_id);
            self.send(Command::ParamGet(param_id));
        }
    }

    fn events_screen(&mut self, ui: &mut egui::Ui) {
        Self::heading(ui, "Events", "Everything the board reported: logs, faults, finished jobs, restarts.");
        ui.horizontal(|ui| {
            let label = ui.label("Filter");
            ui.add(TextEdit::singleline(&mut self.event_filter).hint_text("text to find").desired_width(200.0))
                .labelled_by(label.id);
            ui.checkbox(&mut self.is_faults_only, "Faults only");
            if ui.button("Clear").clicked() {
                self.run_action(Action::ClearEvents);
            }
        });
        ui.add_space(8.0);
        let filter = self.event_filter.to_lowercase();
        let shown: Vec<&EventLine> = self
            .events
            .iter()
            .filter(|event| !self.is_faults_only || event.is_fault)
            .filter(|event| filter.is_empty() || format!("{} {}", event.name, event.text).to_lowercase().contains(&filter))
            .collect();
        if shown.is_empty() {
            ui.label(RichText::new("No events to show.").weak());
            return;
        }
        let start = self.connected_at.unwrap_or(SystemTime::UNIX_EPOCH);
        theme::card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ScrollArea::vertical().id_salt("events_scroll").stick_to_bottom(true).max_height(ui.available_height()).show(ui, |ui| {
                egui::Grid::new("events_grid").num_columns(4).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                    for title in ["Time (s)", "From", "Event", "Details"] {
                        ui.label(RichText::new(title).weak());
                    }
                    ui.end_row();
                    for event in shown {
                        let seconds = event.received.duration_since(start).unwrap_or_default().as_secs_f64();
                        ui.label(RichText::new(format!("{seconds:.3}")).monospace());
                        ui.label(RichText::new(format!("0x{:02x}", event.src)).monospace());
                        let name = RichText::new(&event.name).strong();
                        ui.label(if event.is_fault { name.color(theme::BAD) } else { name });
                        ui.label(&event.text);
                        ui.end_row();
                    }
                });
            });
        });
    }

    fn messages_screen(&mut self, ui: &mut egui::Ui) {
        Self::heading(ui, "Messages", "Send any request by hand and see the raw answer. For testing new firmware.");
        theme::card(ui).show(ui, |ui| {
            ui.set_max_width(640.0);
            egui::Grid::new("message_grid").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                let message_label = ui.label("Message");
                ui.horizontal(|ui| {
                    let selected = if REQUESTS.contains(&self.message.msg_id) {
                        messages::message_name(self.message.msg_id)
                    } else {
                        "Other id".to_string()
                    };
                    ComboBox::from_id_salt("message_kind").selected_text(selected).show_ui(ui, |ui| {
                        for msg_id in REQUESTS {
                            ui.selectable_value(&mut self.message.msg_id, msg_id, format!("{}  0x{msg_id:04x}", messages::message_name(msg_id)));
                        }
                        ui.selectable_value(&mut self.message.msg_id, 0, "Other id");
                    })
                    .response
                    .labelled_by(message_label.id);
                    if !REQUESTS.contains(&self.message.msg_id) {
                        ui.add(TextEdit::singleline(&mut self.message.custom_id_text).hint_text("0x1000").desired_width(90.0));
                    }
                });
                ui.end_row();
                let label = ui.label("Payload (hex)");
                ui.add(TextEdit::singleline(&mut self.message.payload_text).hint_text("01 02 ff").desired_width(380.0).font(egui::TextStyle::Monospace))
                    .labelled_by(label.id);
                ui.end_row();
            });
            ui.add_space(8.0);
            if ui.button("Send").clicked() {
                self.send_message();
            }
            if !self.message.error.is_empty() {
                ui.label(RichText::new(&self.message.error).color(theme::BAD));
            }
            if let Some((msg_id, status_code, payload, round_trip_ms)) = &self.message.reply {
                ui.separator();
                let color = if *status_code == status::OK { theme::GOOD } else { theme::WARN };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(messages::message_name(*msg_id)).strong());
                    ui.label(RichText::new(messages::status_name(*status_code)).color(color).strong());
                    ui.label(RichText::new(format!("{round_trip_ms:.1} ms")).weak());
                });
                let shown = if payload.is_empty() { "(empty payload)".to_string() } else { hex(payload) };
                ui.label(RichText::new(shown).monospace());
            }
        });
    }

    fn send_message(&mut self) {
        let msg_id = if REQUESTS.contains(&self.message.msg_id) {
            self.message.msg_id
        } else {
            match parse_number(&self.message.custom_id_text).filter(|id| *id <= 0xFFFF) {
                Some(id) => id as u16,
                None => {
                    self.message.error = "The message id is a number from 0 to 0xFFFF.".to_string();
                    return;
                }
            }
        };
        match parse_hex(&self.message.payload_text) {
            Ok(payload) => {
                self.message.error.clear();
                if msg_id == msg::STOP_ALL {
                    self.press_stop(); // the same path as the STOP button, never queued
                } else {
                    self.send(Command::Send { msg_id, payload });
                }
            }
            Err(error) => self.message.error = error,
        }
    }

    fn palette_window(&mut self, ctx: &egui::Context) {
        let mut chosen = None;
        let modal = egui::Modal::new(egui::Id::new("command_search")).show(ctx, |ui| {
            ui.set_width(420.0);
            let field = ui.add(
                TextEdit::singleline(&mut self.palette.query).hint_text("Type a command…").desired_width(f32::INFINITY),
            );
            field.request_focus();
            let query = self.palette.query.to_lowercase();
            let matches: Vec<(String, Action)> =
                self.actions().into_iter().filter(|(label, _)| label.to_lowercase().contains(&query)).collect();
            if ui.input(|input| input.key_pressed(Key::Enter)) {
                chosen = matches.first().map(|(_, action)| action.clone());
            }
            ui.add_space(4.0);
            for (label, action) in matches.iter().take(12) {
                if ui.add(Button::new(label).frame(false).min_size(egui::vec2(400.0, 24.0))).clicked() {
                    chosen = Some(action.clone());
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Enter runs the first one · Ctrl+K closes · Esc is STOP").weak().small());
        });
        if modal.should_close() {
            self.palette.is_open = false;
        }
        if let Some(action) = chosen {
            self.palette.is_open = false;
            self.run_action(action);
        }
    }
}

impl eframe::App for HaoLinkApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_payloads() {
        assert_eq!(parse_hex("01 02 ff").unwrap(), [1, 2, 255]);
        assert_eq!(parse_hex("0102FF").unwrap(), [1, 2, 255]);
        assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
        assert!(parse_hex("123").is_err());
        assert!(parse_hex("zz").is_err());
    }

    #[test]
    fn uptime_reads_like_a_clock() {
        assert_eq!(format_uptime(12_345), "12 s");
        assert_eq!(format_uptime(185_000), "3 min 05 s");
        assert_eq!(format_uptime(60_100_186), "16 h 41 min");
    }

    #[test]
    fn numbers_in_hex_or_decimal() {
        assert_eq!(parse_number("0x10"), Some(16));
        assert_eq!(parse_number(" 16 "), Some(16));
        assert_eq!(parse_number("x"), None);
    }

    #[derive(Default)]
    struct MemoryStorage(std::collections::HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_string(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let settings = SavedSettings { param_ids: vec![1, 4], theme: ThemeChoice::Dark, baud: 921_600, ..SavedSettings::default() };
        let mut storage = MemoryStorage::default();
        eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
        let loaded: SavedSettings = eframe::get_value(&storage, eframe::APP_KEY).expect("saved");
        assert_eq!(loaded, settings);
    }
}
