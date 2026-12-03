//! The window, driven like a user does (clicks, keys), against the C fake device.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use haolink_ui::app::{HaoLinkApp, LinkState, SavedSettings, Screen};

use common::FakeDevice;

fn harness(port: u16) -> Harness<'static, HaoLinkApp> {
    let settings = SavedSettings { tcp_address: format!("127.0.0.1:{port}"), ..SavedSettings::default() };
    Harness::builder()
        .with_size([1120.0, 720.0])
        .build_ui_state(|ui, app: &mut HaoLinkApp| app.show(ui), HaoLinkApp::new(settings))
}

/// Runs frames until `is_done`, the way a real window keeps repainting while the worker answers.
fn step_until(harness: &mut Harness<'_, HaoLinkApp>, what: &str, is_done: impl Fn(&Harness<'_, HaoLinkApp>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !is_done(harness) {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.step();
}

/// A text field found by its grey hint text (fields in a table row have no label of their own).
fn text_field_with_hint<'tree>(harness: &'tree Harness<'_, HaoLinkApp>, hint: &str) -> egui_kittest::Node<'tree> {
    harness
        .get_all_by_role(Role::TextInput)
        .find(|node| node.accesskit_node().placeholder() == Some(hint))
        .unwrap_or_else(|| panic!("no text field with hint '{hint}'"))
}

fn connect(harness: &mut Harness<'_, HaoLinkApp>) {
    harness.get_by_label("Connect").click();
    step_until(harness, "connected", |harness| harness.state().is_connected());
}

#[test]
fn stop_is_always_shown_and_off_until_connected() {
    let mut harness = harness(1);
    harness.step();
    let stop = harness.get_by_label("STOP");
    assert!(stop.accesskit_node().is_disabled(), "STOP must be visible but off with no device");
    assert_eq!(harness.state().screen, Screen::Connect);
    harness.get_by_label("Not connected");
    // Device screens need a device.
    assert!(harness.get_by_label("Parameters").accesskit_node().is_disabled());
}

#[test]
fn connect_shows_the_board_then_stop_and_esc_reach_it() {
    let device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    assert_eq!(harness.state().screen, Screen::Device, "connecting opens the Device screen");
    assert!(harness.query_all_by_label("linux-fake-device").count() >= 1);
    assert!(!harness.get_by_label("STOP").accesskit_node().is_disabled());
    step_until(&mut harness, "counters read", |harness| harness.query_by_label("uptime").is_some());

    device.drain_lines();
    harness.get_by_label("STOP").click();
    step_until(&mut harness, "STOP confirmed", |harness| {
        harness.query_by_label("Device confirmed STOP").is_some()
    });
    assert!(device.wait_for_line("SAFE STATE", Duration::from_millis(500)).is_some());

    // Esc is STOP too, even while typing in a field.
    device.drain_lines();
    harness.get_by_label("Text").focus();
    harness.key_press(Key::Escape);
    harness.step();
    assert!(device.wait_for_line("SAFE STATE", Duration::from_millis(500)).is_some(), "Esc did not stop");
}

#[test]
fn parameters_are_added_read_and_set() {
    let device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    harness.get_by_label("Parameters").click();
    harness.step();
    let field = harness.get_by_label("Parameter id");
    field.focus();
    field.type_text("0x0001");
    harness.step();
    harness.get_by_label("Add").click();
    step_until(&mut harness, "type shown", |harness| harness.query_by_label("u32").is_some());
    assert_eq!(harness.state().settings.param_ids, [1], "the id is kept for next time");

    let row_field = text_field_with_hint(&harness, "new value");
    row_field.focus();
    row_field.type_text("750");
    harness.step();
    harness.get_by_label("Set").click();
    step_until(&mut harness, "value 750 shown", |harness| harness.query_by_label("750").is_some());
}

#[test]
fn command_search_runs_actions_from_the_keyboard() {
    let device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.step();
    harness.step();
    assert!(harness.query_by_label_contains("Enter runs the first one").is_some(), "search did not open");
    text_field_with_hint(&harness, "Type a command…").type_text("events");
    harness.step();
    harness.key_press(Key::Enter);
    harness.step();
    harness.step();
    assert_eq!(harness.state().screen, Screen::Events);
    assert!(harness.query_by_label_contains("Enter runs the first one").is_none(), "search stayed open");
}

#[test]
fn a_lost_link_goes_back_to_connect_and_says_why() {
    let mut device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    device.child.kill().unwrap();
    step_until(&mut harness, "link lost", |harness| matches!(harness.state().link_state, LinkState::Lost(_)));
    assert_eq!(harness.state().screen, Screen::Connect);
    harness.get_by_label("Connection lost");
    assert!(harness.get_by_label("STOP").accesskit_node().is_disabled());
}

#[test]
fn a_wrong_address_explains_itself() {
    let free_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut harness = harness(free_port);
    harness.step();
    harness.get_by_label("Connect").click();
    step_until(&mut harness, "failure shown", |harness| {
        harness.query_by_label_contains("Nothing is listening").is_some()
    });
}

#[test]
fn a_long_job_is_accepted_then_reports_done() {
    let device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    harness.get_by_label("Messages").click();
    harness.step();
    harness.get_by_label("Message").click();
    harness.run_steps(2); // a new popup is measured on its first frame, placed on the second
    harness.get_by_label("Other id").click_accesskit();
    harness.run_steps(3); // the pick lands, then the id field appears
    let id_field = text_field_with_hint(&harness, "0x1000");
    id_field.focus();
    id_field.type_text("0x1000");
    harness.step();
    harness.get_by_label("Payload (hex)").focus();
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A); // select the sample payload, typing replaces it
    harness.get_by_label("Payload (hex)").type_text("c8 00 00 00"); // a 200 ms job
    harness.step();
    harness.get_by_label("Send").click();
    step_until(&mut harness, "job accepted", |harness| harness.query_by_label("accepted").is_some());
    step_until(&mut harness, "JobDone event", |harness| harness.query_by_label_contains("txn").is_some());
}

#[test]
fn disconnect_leaves_no_old_values_on_screen() {
    let device = FakeDevice::start();
    let mut harness = harness(device.port);
    connect(&mut harness);
    harness.get_by_label("STOP").click();
    step_until(&mut harness, "STOP confirmed", |harness| harness.query_by_label("Device confirmed STOP").is_some());
    harness.state_mut().disconnect();
    harness.step();
    assert_eq!(harness.state().screen, Screen::Connect, "the Device screen showed old counters as if live");
    assert!(harness.query_by_label("Device confirmed STOP").is_none(), "the STOP notice outlived the link");
    harness.get_by_label("Not connected");
}
