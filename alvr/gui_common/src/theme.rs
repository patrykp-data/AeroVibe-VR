use egui::{self, Color32, Context, CornerRadius, Stroke, TextStyle, ThemePreference, Visuals};

// AeroVibe brand palette. The dark backgrounds (BG/LIGHTER_BG/DARKER_BG) stay untouched.
pub const ACCENT: Color32 = Color32::from_rgb(255, 51, 0); // #FF3300
pub const SECONDARY: Color32 = Color32::from_rgb(255, 153, 0); // #FF9900
pub const BG: Color32 = Color32::from_rgb(30, 30, 30);
pub const LIGHTER_BG: Color32 = Color32::from_rgb(36, 36, 36);
pub const SECTION_BG: Color32 = Color32::from_rgb(36, 36, 36);
pub const DARKER_BG: Color32 = Color32::from_rgb(26, 26, 26);
pub const SEPARATOR_BG: Color32 = Color32::from_rgb(69, 69, 69);
pub const FG: Color32 = Color32::from_rgb(250, 250, 250);
pub const SCROLLBAR_DOT_DIAMETER: f32 = 20.0;
pub const SWITCH_DOT_DIAMETER: f32 = SCROLLBAR_DOT_DIAMETER;
pub const FRAME_PADDING: f32 = 10.0;
pub const CORNER_RADIUS: u8 = 10;
pub const FRAME_TEXT_SPACING: f32 = 5.0;

pub const OK_GREEN: Color32 = Color32::GREEN;
pub const KO_RED: Color32 = ACCENT;

pub mod log_colors {
    use egui::epaint::Color32;

    use super::{ACCENT, SECONDARY};

    // These are used both as background colors (paired with black text, see notifications.rs) and
    // as text colors on the dark background (see logs.rs), so they have to stay bright.
    // Severity ladder: saturated red -> saturated orange -> pale peach.
    pub const ERROR_LIGHT: Color32 = ACCENT; // #FF3300
    pub const WARNING_LIGHT: Color32 = SECONDARY; // #FF9900
    pub const INFO_LIGHT: Color32 = Color32::from_rgb(255, 204, 153); // #FFCC99
    pub const DEBUG_LIGHT: Color32 = Color32::LIGHT_GRAY;
    pub const EVENT_LIGHT: Color32 = Color32::GRAY;
}

// Graph colors
pub mod graph_colors {
    use egui::Color32;

    use super::{ACCENT, SECONDARY};

    // AeroVibe palette for the charts. The brand accent (#FF3300) and secondary (#FF9900) are used
    // for the main series; series drawn in the same chart keep distinct hues.
    pub const RENDER_EXTERNAL: Color32 = Color32::from_rgb(77, 66, 61); // Warm dark gray
    pub const RENDER_EXTERNAL_LABEL: Color32 = Color32::GRAY;
    pub const RENDER: Color32 = ACCENT;
    pub const IDLE: Color32 = Color32::from_rgb(255, 217, 61);
    pub const TRANSCODE: Color32 = Color32::from_rgb(107, 203, 119);
    pub const NETWORK: Color32 = SECONDARY;

    pub const SERVER_FPS: Color32 = ACCENT;
    pub const CLIENT_FPS: Color32 = SECONDARY;

    pub const INITIAL_CALCULATED_THROUGHPUT: Color32 = Color32::GRAY;
    pub const ENCODER_DECODER_LATENCY_LIMITER: Color32 = TRANSCODE;
    pub const NETWORK_LATENCY_LIMITER: Color32 = NETWORK;
    pub const MIN_MAX_LATENCY_THROUGHPUT: Color32 = ACCENT;
    pub const REQUESTED_BITRATE: Color32 = Color32::GREEN;
    pub const RECORDED_THROUGHPUT: Color32 = SECONDARY;
    pub const RECORDED_BITRATE: Color32 = super::FG;
}

pub fn set_theme(ctx: &Context) {
    ctx.set_theme(ThemePreference::Dark);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.slider_width = 200_f32; // slider width can only be set globally
    style.spacing.interact_size.x = 35.0;
    style.spacing.interact_size.y = 35.0;

    style.spacing.item_spacing = egui::vec2(15.0, 15.0);
    style.spacing.button_padding = egui::vec2(10.0, 10.0);
    style.spacing.window_margin = egui::Margin::from(FRAME_PADDING);

    style.text_styles.get_mut(&TextStyle::Body).unwrap().size = 14.0;
    style.interaction.tooltip_delay = 0.0;

    ctx.set_global_style(style);

    let mut visuals = Visuals::dark();

    let corner_radius = CornerRadius::same(CORNER_RADIUS);

    visuals.widgets.active.bg_fill = ACCENT;
    // Dark foreground on the red accent for legibility (contrast 4.75:1 instead of 3.51:1)
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, DARKER_BG);
    visuals.widgets.active.corner_radius = corner_radius;

    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, FG);
    visuals.widgets.inactive.corner_radius = corner_radius;

    visuals.widgets.hovered.corner_radius = corner_radius;

    visuals.widgets.open.bg_fill = SEPARATOR_BG;
    visuals.widgets.open.corner_radius = corner_radius;

    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, DARKER_BG);

    visuals.faint_bg_color = DARKER_BG;

    visuals.widgets.noninteractive.bg_fill = BG;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, FG);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(0.5, SEPARATOR_BG);
    visuals.widgets.noninteractive.corner_radius =
        CornerRadius::same(CORNER_RADIUS + FRAME_PADDING as u8); // Frame corner radius

    ctx.set_visuals(visuals);
}
