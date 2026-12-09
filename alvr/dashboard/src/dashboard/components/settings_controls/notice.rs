use alvr_gui_common::theme::{self, log_colors};
use eframe::{
    egui::{Frame, Label, RichText, Ui},
    epaint::Color32,
};

pub fn notice(ui: &mut Ui, text: &str) {
    Frame::group(ui.style())
        .fill(log_colors::WARNING_LIGHT)
        .corner_radius(theme::CORNER_RADIUS)
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).size(11.0).color(Color32::BLACK)).wrap());
        });
}

// A notice spanning the whole page, drawn under the settings row it belongs to. The preset rows
// are drawn one at a time, so the notice of a row can be placed below it instead of inside the
// control column, where it made the row taller than the control and pulled the label out of line
// with it.
pub fn full_width_notice(ui: &mut Ui, text: &str) {
    Frame::group(ui.style())
        .fill(log_colors::WARNING_LIGHT)
        .corner_radius(theme::CORNER_RADIUS)
        .inner_margin(theme::FRAME_PADDING)
        .show(ui, |ui| {
            // Fill the page width: the frame shrinks to the text otherwise, and the notice reads
            // as a floating bubble instead of a band under the row.
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).size(11.0).color(Color32::BLACK)).wrap());
        });
}
