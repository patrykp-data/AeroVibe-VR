use super::{
    NestingInfo, SettingControl,
    presets::{PresetControl, builtin_schema},
};
use crate::dashboard::ServerRequest;
use alvr_common::ConnectionState;
use alvr_gui_common::{DisplayString, theme};
use alvr_packets::PathValuePair;
use alvr_session::{SessionConfig, Settings};
use alvr_sockets::WIRED_CLIENT_HOSTNAME;
use eframe::egui::{Align, Frame, Grid, Layout, RichText, ScrollArea, Ui};
#[cfg(target_arch = "wasm32")]
use instant::Instant;
use serde_json as json;
use settings_schema::SchemaNode;
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

const DATA_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const MIN_COLUMN_SIZE: f32 = 300.0;

// Shown right next to the mode switch, so it is always clear what the current mode hides.
const BASIC_MODE_HINT: &str = "Only the settings that matter for comfort.";
const ADVANCED_MODE_HINT: &str = "Full list of settings. Change with caution.";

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
    session_settings_json: Option<json::Value>,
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

impl SettingsTab {
    pub fn new() -> Self {
        let nesting_info = NestingInfo {
            path: vec!["session_settings".into()],
            indentation_level: 0,
        };
        let schema = Settings::schema(alvr_session::session_settings_default());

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
            session_settings_json: None,
            last_update_instant: Instant::now(),
        }
    }

    pub fn update_session(&mut self, session: &SessionConfig) {
        let settings_json = json::to_value(&session.session_settings).unwrap();
        let usb_connection = is_usb_connection(session);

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

    pub fn ui(&mut self, ui: &mut Ui, view_mode: &mut ViewMode) -> Vec<ServerRequest> {
        let mut requests = vec![];

        let now = Instant::now();
        if now > self.last_update_instant + DATA_UPDATE_INTERVAL {
            if self.session_settings_json.is_none() {
                requests.push(ServerRequest::GetSession);
            }

            self.last_update_instant = now;
        }

        let mut path_value_pairs = vec![];

        Self::view_mode_switch(ui, view_mode);

        if *view_mode == ViewMode::Basic {
            self.basic_settings_ui(ui, &mut path_value_pairs);
        } else {
            self.advanced_settings_ui(ui, &mut path_value_pairs);
        }

        if !path_value_pairs.is_empty() {
            requests.push(ServerRequest::SetSessionValues(path_value_pairs));
        }

        requests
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

    // The curated view: only these rows are reachable in Basic mode, so a setting that could break
    // the stream cannot be changed by accident. The hidden parameters (resolution, foveation,
    // encoder preset, network) are still applied, but by the quality preset row.
    fn basic_settings_ui(&mut self, ui: &mut Ui, path_value_pairs: &mut Vec<PathValuePair>) {
        ScrollArea::new([false, true])
            .id_salt("basic_settings_scroll")
            .show(ui, |ui| {
                Grid::new("basic_settings_grid")
                    .striped(true)
                    .num_columns(2)
                    .min_col_width(MIN_COLUMN_SIZE)
                    .show(ui, |ui| {
                        path_value_pairs.extend(self.quality_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.bitrate_slider.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.codec_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.framerate_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.game_audio_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.microphone_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.sharpening_preset.ui(ui));
                        ui.end_row();

                        path_value_pairs.extend(self.foveated_rendering_preset.ui(ui));
                        ui.end_row();
                    })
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
                            ui.selectable_value(
                                &mut self.selected_top_tab_id,
                                entry.id.id.clone(),
                                RichText::new(entry.id.display.clone()).raised().size(15.0),
                            );
                        }
                    })
                })
        });

        if self.selected_top_tab_id == "presets" {
            ScrollArea::new([false, true])
                .id_salt("presets_scroll")
                .show(ui, |ui| {
                    Grid::new("presets_grid")
                        .striped(true)
                        .num_columns(2)
                        .min_col_width(MIN_COLUMN_SIZE)
                        .show(ui, |ui| {
                            path_value_pairs.extend(self.quality_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.bitrate_slider.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.resolution_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.framerate_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.encoder_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.foveation_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.codec_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.game_audio_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.microphone_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.hand_tracking_interaction_preset.ui(ui));
                            ui.end_row();

                            path_value_pairs.extend(self.eye_face_tracking_preset.ui(ui));
                            ui.end_row();
                        })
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
