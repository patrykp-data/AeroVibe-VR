use super::{
    NestingInfo, SettingControl, notice,
    presets::{PresetControl, builtin_schema},
};
use crate::dashboard::ServerRequest;
use alvr_common::ConnectionState;
use alvr_gui_common::{DisplayString, theme};
use alvr_packets::{PathSegment, PathValuePair};
use alvr_session::{SessionConfig, Settings};
use alvr_sockets::WIRED_CLIENT_HOSTNAME;
use eframe::egui::{
    Align, Button, CornerRadius, Frame, Grid, Layout, RichText, ScrollArea, Stroke, Ui, vec2,
};
#[cfg(target_arch = "wasm32")]
use instant::Instant;
use serde_json as json;
use settings_schema::SchemaNode;
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

const DATA_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const MIN_COLUMN_SIZE: f32 = 300.0;
// Vertical space between two settings rows. Every row is a grid of its own, so the space between
// rows has to be added by hand; a little more than the default keeps the list from reading as one
// glued block.
const ROW_SPACING: f32 = theme::FRAME_TEXT_SPACING;

// Shown right next to the mode switch, so it is always clear what the current mode hides.
const BASIC_MODE_HINT: &str = "Only the settings that matter for comfort.";
const ADVANCED_MODE_HINT: &str = "Full list of settings. Change with caution.";

// Settings carrying this schema flag cannot be applied to a running stream: the server reads them
// once, when SteamVR starts, so a change is written to the session and SteamVR has to be restarted
// for it to take effect. The flag is inherited by the whole subtree, which is how the entire `video`
// section is marked.
const STEAMVR_RESTART_FLAG: &str = "steamvr-restart";

// Shown above the settings while a client is connected: a change no longer restarts SteamVR under
// the user's feet, it waits for the button below to be pressed.
const RESTART_NOTICE: &str =
    "These settings are applied by restarting SteamVR. Changes are collected until you apply them.";

// Shown in place of the notice once a change is waiting to be applied. Restarting SteamVR ends the
// running game session, so it is the user who decides when that happens.
const PENDING_RESTART_NOTICE: &str = "New settings are waiting to be applied.";
const APPLY_RESTART_BUTTON: &str = "Apply Changes & Restart SteamVR";

// Two levels of detail for the same settings. "Basic" deliberately keeps the dangerous and
// hardware dependent parameters out of reach; they are still applied, but by the quality preset
// instead of the user. "Advanced" is the full, unmodified schema tree.
//
// The mode is owned by the dashboard, not by this tab: it also decides which tabs the sidebar
// lists (Logs, Debug and Installation are development tools and stay hidden in Basic mode). The
// derived ordering is meaningful: a tab declares the lowest mode it is visible in, so
// `Basic < Advanced` is what the sidebar filter compares.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViewMode {
    Basic,
    Advanced,
}

struct TopLevelEntry {
    id: DisplayString,
    // The section itself is marked with the `steamvr-restart` flag (the whole `video` tree is), so
    // the tab has to warn even though the individual rows may not carry the flag themselves.
    steamvr_restart: bool,
    control: SettingControl,
}

pub struct SettingsTab {
    selected_top_tab_id: String,
    quality_preset: PresetControl,
    bitrate_slider: PresetControl,
    resolution_preset: PresetControl,
    framerate_preset: PresetControl,
    encoder_preset: PresetControl,
    foveation_preset: PresetControl,
    codec_preset: PresetControl,
    game_audio_preset: PresetControl,
    microphone_preset: PresetControl,
    // Client-side sharpening. It runs on the headset GPU, so unlike the server-side color
    // correction it applies in real-time, without restarting SteamVR.
    sharpening_preset: PresetControl,
    // Basic mode version of the "Foveation preset" row, with an explicit "Off".
    foveated_rendering_preset: PresetControl,
    hand_tracking_interaction_preset: PresetControl,
    eye_face_tracking_preset: PresetControl,
    top_level_entries: Vec<TopLevelEntry>,
    // Kept because the controls take ownership of the entries below: the paths they produce have to
    // be resolved against the schema to know whether a change needs a SteamVR restart.
    root_schema: SchemaNode,
    session_settings_json: Option<json::Value>,
    // Whether a client is connected. Then a change needs a SteamVR restart, and the tab has to warn
    // about it instead of applying it live.
    client_connected: bool,
    // Set when a value that is only read at SteamVR start was changed while a client is connected.
    // Nothing is restarted until the user presses the apply button: a restart ends the running game
    // session, so it must never happen by accident.
    pending_restart: bool,
    last_update_instant: Instant,
}

// The wired (USB/ADB) mode streams through a forwarded local port, so the client is always seen
// on the loopback address. A Wi-Fi client has its LAN address, so this check tells the two apart.
fn is_usb_connection(session: &SessionConfig) -> bool {
    session.client_connections.iter().any(|(hostname, config)| {
        let active = matches!(
            config.connection_state,
            ConnectionState::Connecting | ConnectionState::Connected | ConnectionState::Streaming
        );

        active
            && (hostname.as_str() == WIRED_CLIENT_HOSTNAME
                || config.current_ip.is_some_and(|ip| ip.is_loopback()))
    })
}

// A client that is only handshaking already receives image settings, so any active client makes a
// change a "restart now" change.
fn has_active_client(session: &SessionConfig) -> bool {
    session.client_connections.values().any(|config| {
        matches!(
            config.connection_state,
            ConnectionState::Connecting | ConnectionState::Connected | ConnectionState::Streaming
        )
    })
}

// Resolves a session settings path against the settings schema and reports whether the target, or
// any of its ancestors, carries the `steamvr-restart` flag. A flag on an ancestor covers everything
// below it, which is how whole sections are marked (e.g. all of `video`).
fn needs_steamvr_restart(node: &SchemaNode, path: &[PathSegment]) -> bool {
    // Folding a section is UI state. It is stored in the session like any other value, but it never
    // changes the stream, not even below a flagged section.
    if matches!(path.last(), Some(PathSegment::Name(name)) if name == "gui_collapsed") {
        return false;
    }

    match node {
        SchemaNode::Section { entries, .. } => {
            let Some(PathSegment::Name(name)) = path.first() else {
                return false;
            };

            entries
                .iter()
                .find(|entry| entry.name == *name)
                .is_some_and(|entry| {
                    entry.flags.contains(STEAMVR_RESTART_FLAG)
                        || needs_steamvr_restart(&entry.content, &path[1..])
                })
        }
        // A choice keeps the selection in `variant` and the data of the selected variant in a field
        // named after it.
        SchemaNode::Choice { variants, .. } => {
            let Some(PathSegment::Name(name)) = path.first() else {
                return false;
            };

            variants
                .iter()
                .find(|variant| variant.name == *name)
                .is_some_and(|variant| {
                    variant.flags.contains(STEAMVR_RESTART_FLAG)
                        || variant
                            .content
                            .as_ref()
                            .is_some_and(|content| needs_steamvr_restart(content, &path[1..]))
                })
        }
        // The wrappers store their own values (`enabled`, `set`, `key`, `value`, `element`) beside
        // the editable content, which always lives below `content`. Flags on the wrapper are
        // already checked by the section above.
        SchemaNode::Optional { content, .. } | SchemaNode::Switch { content, .. } => {
            named_below(path, "content").is_some_and(|rest| needs_steamvr_restart(content, rest))
        }
        SchemaNode::Array(elements) => match path {
            [
                PathSegment::Name(name),
                PathSegment::Index(index),
                rest @ ..,
            ] if name == "content" => elements
                .get(*index)
                .is_some_and(|element| needs_steamvr_restart(element, rest)),
            _ => false,
        },
        // Every element of a vector has the same schema, so the concrete index does not matter.
        SchemaNode::Vector {
            default_element, ..
        } => match path {
            [PathSegment::Name(name), PathSegment::Index(_), rest @ ..] if name == "content" => {
                needs_steamvr_restart(default_element, rest)
            }
            // `element` is the template of a single entry, edited like a regular value.
            _ => named_below(path, "element")
                .is_some_and(|rest| needs_steamvr_restart(default_element, rest)),
        },
        SchemaNode::Dictionary { default_value, .. } => match path {
            // The dashboard stores an entry as a [key, value] pair.
            [
                PathSegment::Name(name),
                PathSegment::Index(_),
                PathSegment::Index(1),
                rest @ ..,
            ] if name == "content" => needs_steamvr_restart(default_value, rest),
            _ => false,
        },
        // Leaves, plus every node type this dashboard does not render.
        _ => false,
    }
}

fn named_below<'a>(path: &'a [PathSegment], name: &str) -> Option<&'a [PathSegment]> {
    match path {
        [PathSegment::Name(segment), rest @ ..] if segment == name => Some(rest),
        _ => None,
    }
}

impl SettingsTab {
    pub fn new() -> Self {
        let nesting_info = NestingInfo {
            path: vec!["session_settings".into()],
            indentation_level: 0,
        };
        let schema = Settings::schema(alvr_session::session_settings_default());
        // The controls below take ownership of the entries, so the tree is kept separately for the
        // restart-flag lookups.
        let root_schema = schema.clone();

        // Top level node must be a section
        let SchemaNode::Section { entries, .. } = schema else {
            unreachable!();
        };

        let top_level_entries = entries
            .into_iter()
            .map(|entry| {
                let id = entry.name;
                let display = super::get_display_name(&id, &entry.strings);

                let mut nesting_info = nesting_info.clone();
                nesting_info.path.push(id.clone().into());

                TopLevelEntry {
                    id: DisplayString { id, display },
                    steamvr_restart: entry.flags.contains(STEAMVR_RESTART_FLAG),
                    control: SettingControl::new(nesting_info, entry.content),
                }
            })
            .collect();

        Self {
            selected_top_tab_id: "presets".into(),
            quality_preset: PresetControl::new(builtin_schema::quality_preset_schema()),
            bitrate_slider: PresetControl::new(builtin_schema::bitrate_slider_schema()),
            resolution_preset: PresetControl::new(builtin_schema::resolution_schema()),
            framerate_preset: PresetControl::new(builtin_schema::framerate_schema()),
            encoder_preset: PresetControl::new(builtin_schema::encoder_preset_schema()),
            foveation_preset: PresetControl::new(builtin_schema::foveation_preset_schema()),
            codec_preset: PresetControl::new(builtin_schema::codec_preset_schema()),
            game_audio_preset: PresetControl::new(builtin_schema::game_audio_schema()),
            microphone_preset: PresetControl::new(builtin_schema::microphone_schema()),
            sharpening_preset: PresetControl::new(builtin_schema::sharpening_schema()),
            foveated_rendering_preset: PresetControl::new(
                builtin_schema::foveated_rendering_schema(),
            ),
            hand_tracking_interaction_preset: PresetControl::new(
                builtin_schema::hand_tracking_interaction_schema(),
            ),
            eye_face_tracking_preset: PresetControl::new(builtin_schema::eye_face_tracking_schema()),
            top_level_entries,
            root_schema,
            session_settings_json: None,
            client_connected: false,
            pending_restart: false,
            last_update_instant: Instant::now(),
        }
    }

    pub fn update_session(&mut self, session: &SessionConfig) {
        let settings_json = json::to_value(&session.session_settings).unwrap();
        let usb_connection = is_usb_connection(session);
        self.client_connected = has_active_client(session);

        self.quality_preset
            .update_session_settings(&settings_json, usb_connection);
        self.bitrate_slider
            .update_session_settings(&settings_json, usb_connection);
        self.resolution_preset
            .update_session_settings(&settings_json, usb_connection);
        self.framerate_preset
            .update_session_settings(&settings_json, usb_connection);
        self.encoder_preset
            .update_session_settings(&settings_json, usb_connection);
        self.foveation_preset
            .update_session_settings(&settings_json, usb_connection);
        self.codec_preset
            .update_session_settings(&settings_json, usb_connection);
        self.game_audio_preset
            .update_session_settings(&settings_json, usb_connection);
        self.microphone_preset
            .update_session_settings(&settings_json, usb_connection);
        self.sharpening_preset
            .update_session_settings(&settings_json, usb_connection);
        self.foveated_rendering_preset
            .update_session_settings(&settings_json, usb_connection);
        self.hand_tracking_interaction_preset
            .update_session_settings(&settings_json, usb_connection);
        self.eye_face_tracking_preset
            .update_session_settings(&settings_json, usb_connection);

        self.session_settings_json = Some(settings_json);
    }

    // Returns the requests to dispatch plus whether the user just pressed the apply button, which
    // is the only thing allowed to restart SteamVR.
    pub fn ui(&mut self, ui: &mut Ui, view_mode: &mut ViewMode) -> (Vec<ServerRequest>, bool) {
        let mut requests = vec![];

        let now = Instant::now();
        if now > self.last_update_instant + DATA_UPDATE_INTERVAL {
            if self.session_settings_json.is_none() {
                requests.push(ServerRequest::GetSession);
            }

            self.last_update_instant = now;
        }

        let mut path_value_pairs = vec![];

        // Drawn first: when a restart is pending, the button has to be the first thing on the tab,
        // without scrolling past the settings that caused it.
        let restart_requested = self.pending_restart_banner(ui);

        // The plain notice only explains the rule; the button already says it when it is shown.
        if !self.pending_restart {
            Self::restart_notice(ui, self.client_connected);
        }

        Self::view_mode_switch(ui, view_mode);

        if *view_mode == ViewMode::Basic {
            self.basic_settings_ui(ui, &mut path_value_pairs);
        } else {
            self.advanced_settings_ui(ui, &mut path_value_pairs);
        }

        // Values without the flag (audio device, eye tracking, UI preferences) are still safe to
        // apply live; everything that changes the stream is only read when SteamVR starts, so it is
        // collected for the apply button instead of being forced into the running session.
        if self.track_pending_restart(&path_value_pairs) {
            // The banner is drawn at the top of the tab, which has already happened this frame.
            ui.ctx().request_repaint();
        }

        if !path_value_pairs.is_empty() {
            requests.push(ServerRequest::SetSessionValues(path_value_pairs));
        }

        (requests, restart_requested)
    }

    // The controls build paths from the `session_settings` root of the session file, which is this
    // schema, so the first segment is not a schema entry and is skipped.
    fn path_needs_steamvr_restart(&self, path: &[PathSegment]) -> bool {
        needs_steamvr_restart(&self.root_schema, path.get(1..).unwrap_or_default())
    }

    // Marks the tab as waiting for a restart instead of restarting right away. Without a connected
    // client there is nothing to restart: the values are already in the session and the next
    // SteamVR start reads them. Returns true when the flag was just raised, so the caller can
    // repaint and show the apply button.
    fn track_pending_restart(&mut self, path_value_pairs: &[PathValuePair]) -> bool {
        if self.pending_restart || !self.client_connected {
            return false;
        }

        if path_value_pairs
            .iter()
            .any(|pair| self.path_needs_steamvr_restart(&pair.path))
        {
            self.pending_restart = true;

            return true;
        }

        false
    }

    // Called by the dashboard whenever SteamVR is restarted, no matter who asked for it (this tab,
    // the sidebar button or the server), because any restart applies the pending values.
    pub fn clear_pending_restart(&mut self) {
        self.pending_restart = false;
    }

    // The call to action. Returns true only on the frame the button was pressed, and drops the
    // pending flag here so that a restart which fails is not retried by itself.
    fn pending_restart_banner(&mut self, ui: &mut Ui) -> bool {
        if !self.pending_restart {
            return false;
        }

        let mut clicked = false;

        Frame::group(ui.style())
            .fill(theme::DARKER_BG)
            .stroke(Stroke::new(2.0, theme::SECONDARY))
            .inner_margin(theme::FRAME_PADDING)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Explicit color: `strong()` would resolve to the theme's active foreground,
                    // which is the dark DARKER_BG used on the accent buttons.
                    ui.label(
                        RichText::new(PENDING_RESTART_NOTICE)
                            .color(theme::SECONDARY)
                            .size(14.0)
                            .strong(),
                    );
                    ui.add_space(theme::FRAME_TEXT_SPACING);

                    // Dark label on the accent fill, the same contrast pairing as the theme's
                    // active widgets and the call-to-action cards on the Devices tab.
                    let button = Button::new(
                        RichText::new(APPLY_RESTART_BUTTON)
                            .size(17.0)
                            .strong()
                            .color(theme::DARKER_BG),
                    )
                    .fill(theme::ACCENT)
                    .min_size(vec2(300.0, 44.0))
                    .corner_radius(CornerRadius::same(theme::CORNER_RADIUS));

                    clicked = ui.add(button).clicked();
                });
            });

        ui.add_space(theme::FRAME_TEXT_SPACING);

        if clicked {
            self.clear_pending_restart();
        }

        clicked
    }

    // While a client is connected, every image setting can only be applied by a SteamVR restart, so
    // the user is told how it works before touching anything.
    fn restart_notice(ui: &mut Ui, client_connected: bool) {
        if !client_connected {
            return;
        }

        Frame::group(ui.style())
            .fill(theme::DARKER_BG)
            .stroke(Stroke::new(1.0, theme::SECONDARY))
            .inner_margin(theme::FRAME_PADDING)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(RESTART_NOTICE)
                        .color(theme::SECONDARY)
                        .size(14.0)
                        .strong(),
                );
            });

        ui.add_space(theme::FRAME_TEXT_SPACING);
    }

    // The mode switch sits above everything else in the tab, so the active mode is always visible
    // and switching is a single click, without hunting through menus. The mode belongs to the
    // dashboard (it also filters the sidebar), hence the `&mut` parameter instead of a field.
    fn view_mode_switch(ui: &mut Ui, view_mode: &mut ViewMode) {
        Frame::group(ui.style())
            .fill(theme::DARKER_BG)
            .inner_margin(theme::FRAME_PADDING)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        view_mode,
                        ViewMode::Basic,
                        RichText::new("Basic").raised().size(15.0),
                    );
                    ui.selectable_value(
                        view_mode,
                        ViewMode::Advanced,
                        RichText::new("Advanced").raised().size(15.0),
                    );
                    ui.add_space(theme::FRAME_TEXT_SPACING);
                    ui.label(
                        RichText::new(match view_mode {
                            ViewMode::Basic => BASIC_MODE_HINT,
                            ViewMode::Advanced => ADVANCED_MODE_HINT,
                        })
                        .size(11.0),
                    );
                })
            });

        ui.add_space(theme::FRAME_TEXT_SPACING);
    }

    // One row of a settings list: the label on the left, the control on the right, and the notice of
    // the row below both, at the full width of the page.
    //
    // Every row gets a grid of its own. A shared grid can only place a notice inside one of its
    // columns, which made the row taller than the control and pulled the label out of line with it;
    // drawn one row at a time, each row keeps the same columns, the same height and its own spacing,
    // and the notice goes under the row instead of between the label and the control.
    fn preset_row(
        ui: &mut Ui,
        id: &str,
        preset: &mut PresetControl,
        path_value_pairs: &mut Vec<PathValuePair>,
    ) {
        Grid::new(("settings_row", id))
            .num_columns(2)
            .min_col_width(MIN_COLUMN_SIZE)
            .show(ui, |ui| {
                path_value_pairs.extend(preset.ui(ui));

                ui.end_row();
            });

        if let Some(text) = preset.notice() {
            notice::full_width_notice(ui, text);
        }

        ui.add_space(ROW_SPACING);
    }

    // The curated view: only these rows are reachable in Basic mode, so a setting that could break
    // the stream cannot be changed by accident. The hidden parameters (resolution, foveation,
    // encoder preset, network) are still applied, but by the quality preset row.
    fn basic_settings_ui(&mut self, ui: &mut Ui, path_value_pairs: &mut Vec<PathValuePair>) {
        ScrollArea::new([false, true])
            .id_salt("basic_settings_scroll")
            .show(ui, |ui| {
                Self::preset_row(ui, "quality", &mut self.quality_preset, path_value_pairs);
                Self::preset_row(ui, "bitrate", &mut self.bitrate_slider, path_value_pairs);
                Self::preset_row(ui, "codec", &mut self.codec_preset, path_value_pairs);
                Self::preset_row(
                    ui,
                    "framerate",
                    &mut self.framerate_preset,
                    path_value_pairs,
                );
                Self::preset_row(
                    ui,
                    "game_audio",
                    &mut self.game_audio_preset,
                    path_value_pairs,
                );
                Self::preset_row(
                    ui,
                    "microphone",
                    &mut self.microphone_preset,
                    path_value_pairs,
                );
                Self::preset_row(
                    ui,
                    "sharpening",
                    &mut self.sharpening_preset,
                    path_value_pairs,
                );
                Self::preset_row(
                    ui,
                    "foveated_rendering",
                    &mut self.foveated_rendering_preset,
                    path_value_pairs,
                );
            });
    }

    // The full settings tree: the presets tab plus every top level section, exactly as declared in
    // the session settings schema.
    fn advanced_settings_ui(&mut self, ui: &mut Ui, path_value_pairs: &mut Vec<PathValuePair>) {
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            Frame::group(ui.style())
                .fill(theme::DARKER_BG)
                .inner_margin(theme::FRAME_PADDING)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(
                            &mut self.selected_top_tab_id,
                            "presets".into(),
                            RichText::new("Presets").raised().size(15.0),
                        );
                        for entry in &mut self.top_level_entries {
                            // The sections flagged as a whole (the image pipeline) are marked here,
                            // because their rows inherit the flag instead of carrying it.
                            let label = if entry.steamvr_restart {
                                format!("{} ⚠", entry.id.display)
                            } else {
                                entry.id.display.clone()
                            };
                            let response = ui.selectable_value(
                                &mut self.selected_top_tab_id,
                                entry.id.id.clone(),
                                RichText::new(label).raised().size(15.0),
                            );
                            if entry.steamvr_restart {
                                response.on_hover_text_at_pointer(
                                    "Changing a setting in this section will restart SteamVR!",
                                );
                            }
                        }
                    })
                })
        });

        if self.selected_top_tab_id == "presets" {
            ScrollArea::new([false, true])
                .id_salt("presets_scroll")
                .show(ui, |ui| {
                    Self::preset_row(ui, "quality", &mut self.quality_preset, path_value_pairs);
                    Self::preset_row(ui, "bitrate", &mut self.bitrate_slider, path_value_pairs);
                    Self::preset_row(
                        ui,
                        "resolution",
                        &mut self.resolution_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(
                        ui,
                        "framerate",
                        &mut self.framerate_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(ui, "encoder", &mut self.encoder_preset, path_value_pairs);
                    Self::preset_row(
                        ui,
                        "foveation",
                        &mut self.foveation_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(ui, "codec", &mut self.codec_preset, path_value_pairs);
                    Self::preset_row(
                        ui,
                        "game_audio",
                        &mut self.game_audio_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(
                        ui,
                        "microphone",
                        &mut self.microphone_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(
                        ui,
                        "hand_tracking",
                        &mut self.hand_tracking_interaction_preset,
                        path_value_pairs,
                    );
                    Self::preset_row(
                        ui,
                        "eye_face_tracking",
                        &mut self.eye_face_tracking_preset,
                        path_value_pairs,
                    );
                });
        } else {
            ScrollArea::new([false, true])
                .id_salt(format!("{}_scroll", self.selected_top_tab_id))
                .show(ui, |ui| {
                    Grid::new(format!("{}_grid", self.selected_top_tab_id))
                        .striped(true)
                        .num_columns(2)
                        .min_col_width(MIN_COLUMN_SIZE)
                        .show(ui, |ui| {
                            if let Some(session_fragment) = &mut self.session_settings_json {
                                let session_fragments_mut =
                                    session_fragment.as_object_mut().unwrap();

                                let entry = self
                                    .top_level_entries
                                    .iter_mut()
                                    .find(|entry: &&mut TopLevelEntry| {
                                        entry.id.id == self.selected_top_tab_id
                                    })
                                    .unwrap();

                                let response = entry.control.ui(
                                    ui,
                                    &mut session_fragments_mut[&entry.id.id],
                                    false,
                                );

                                if let Some(response) = response {
                                    path_value_pairs.push(response);
                                }

                                ui.end_row();
                            }
                        })
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alvr_packets::parse_path;

    fn root_schema() -> SchemaNode {
        Settings::schema(alvr_session::session_settings_default())
    }

    // Mirrors `SettingsTab::path_needs_steamvr_restart`: the controls build paths from the
    // `session_settings` root, which is the schema itself, so the first segment is skipped.
    fn needs_restart(path: &str) -> bool {
        let segments = parse_path(path).unwrap();

        needs_steamvr_restart(&root_schema(), &segments[1..])
    }

    #[test]
    fn image_settings_restart_steamvr() {
        for path in [
            "session_settings.video.preferred_codec.variant",
            "session_settings.video.bitrate.mode.variant",
            "session_settings.video.bitrate.mode.ConstantMbps",
            "session_settings.video.bitrate.history_size",
            "session_settings.video.clientside_post_processing.enabled",
            "session_settings.video.clientside_post_processing.content.sharpening.variant",
            "session_settings.video.foveated_encoding.enabled",
            "session_settings.video.foveated_encoding.content.edge_ratio.content[0]",
            "session_settings.video.encoder_config.nvenc.quality_preset.variant",
            "session_settings.video.transcoding_view_resolution.Absolute.width",
            "session_settings.video.preferred_fps",
        ] {
            assert!(needs_restart(path), "{path} must restart SteamVR");
        }
    }

    #[test]
    fn other_settings_are_applied_without_a_restart() {
        for path in [
            "session_settings.audio.game_audio.enabled",
            "session_settings.extra.logging.notification_level",
        ] {
            assert!(!needs_restart(path), "{path} must not restart SteamVR");
        }
    }

    #[test]
    fn folding_a_section_never_restarts_steamvr() {
        // The fold state is stored below the flagged `video` section but only affects the layout.
        assert!(!needs_restart(
            "session_settings.video.encoder_config.gui_collapsed"
        ));
    }

    fn pair(path: &str) -> PathValuePair {
        PathValuePair {
            path: parse_path(path).unwrap(),
            value: json::json!(1),
        }
    }

    #[test]
    fn image_changes_only_ask_for_a_restart() {
        let mut tab = SettingsTab::new();
        tab.client_connected = true;

        // Changing a value must not restart anything by itself: the button is the only trigger, so
        // the running game session survives until the user is ready.
        assert!(tab.track_pending_restart(&[pair("session_settings.video.preferred_fps")]));
        assert!(tab.pending_restart);

        // Only the change that raises the flag has to force a repaint to show the button.
        assert!(
            !tab.track_pending_restart(&[pair("session_settings.video.preferred_codec.variant")])
        );

        // Pressing the button (or any other restart) drops the flag.
        tab.clear_pending_restart();
        assert!(!tab.pending_restart);
    }

    #[test]
    fn safe_changes_never_ask_for_a_restart() {
        let mut tab = SettingsTab::new();
        tab.client_connected = true;

        // Audio and UI preferences are applied to the running stream, so they must not nag with an
        // apply button.
        tab.track_pending_restart(&[
            pair("session_settings.audio.game_audio.enabled"),
            pair("session_settings.extra.logging.notification_level"),
        ]);
        assert!(!tab.pending_restart);
    }

    #[test]
    fn without_a_client_image_changes_apply_on_the_next_launch() {
        let mut tab = SettingsTab::new();
        tab.client_connected = false;

        // Nothing is streaming, so there is no session to restart: the value is already stored and
        // the next SteamVR start picks it up.
        tab.track_pending_restart(&[pair("session_settings.video.preferred_fps")]);
        assert!(!tab.pending_restart);
    }
}
