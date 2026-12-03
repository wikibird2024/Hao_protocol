//! `haolink-ui`: the HaoLink desktop app.

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HaoLink")
            .with_app_id("haolink")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([860.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HaoLink",
        options,
        Box::new(|creation| Ok(Box::new(haolink_ui::app::HaoLinkApp::from_creation(creation)))),
    )
}
