use crate::dashboard::AEROVIBE_VERSION;
use alvr_gui_common::theme;
use eframe::egui::{Frame, RichText, ScrollArea, Ui};

pub fn about_tab_ui(ui: &mut Ui) {
    ui.label(RichText::new(format!("AeroVibe VR streamer v{AEROVIBE_VERSION}")).size(30.0));
    ui.add_space(10.0);
    ui.hyperlink_to(
        "Visit us on GitHub",
        "https://github.com/patrykp-data/AeroVibe-VR",
    );
    ui.hyperlink_to(
        "Latest release",
        "https://github.com/patrykp-data/AeroVibe-VR/releases",
    );
    // Both support links share one row. The AeroVibe one is not a real link yet, so it is drawn as
    // a hyperlink-styled label: a "#" URL would make the OS try to open a bogus target.
    // TODO: switch it back to `hyperlink_to` once the AeroVibe donation URL exists.
    ui.horizontal_wrapped(|ui| {
        ui.hyperlink_to(
            "Support original ALVR developers",
            "https://opencollective.com/alvr",
        );
        ui.label(
            RichText::new("Support AeroVibe VR developers")
                .color(ui.visuals().hyperlink_color)
                .underline(),
        )
        .on_hover_text("Donation link coming soon");
    });
    ui.add_space(10.0);
    ui.label("License:");
    Frame::group(ui.style())
        .fill(theme::DARKER_BG)
        .inner_margin(theme::FRAME_PADDING)
        .show(ui, |ui| {
            ScrollArea::new([false, true])
                .id_salt("license_scroll")
                .show(ui, |ui| ui.label(include_str!("../../../../../LICENSE")))
        });
}
