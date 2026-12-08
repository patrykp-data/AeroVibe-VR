mod components;

use self::components::{
    DevicesTab, LogsTab, NotificationBar, SettingsTab, SetupWizard, SetupWizardRequest, ViewMode,
};
use crate::{
    DataSources,
    dashboard::components::{CloseAction, NewVersionPopup, StatisticsTab},
};
use alvr_common::{
    LogEntry,
    parking_lot::{Condvar, Mutex},
};
use alvr_events::EventType;
use alvr_gui_common::theme;
use alvr_packets::{ClientConnectionsAction, PathValuePair};
use alvr_session::SessionConfig;
use eframe::egui::{
    self, Align, CentralPanel, Color32, CornerRadius, Direction, Frame, Layout, Margin, Panel,
    Rect, RichText, TextureHandle, TextureOptions, Ui, pos2,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

// AeroVibe release version, shown in the window title and in the About tab. Kept separate from
// `ALVR_VERSION` on purpose: that one is the upstream ALVR version and doubles as the streaming
// protocol ID (it is hashed in `alvr_common::protocol_id`), so renumbering it would break
// compatibility with the client app.
pub const AEROVIBE_VERSION: &str = "1.0";

#[derive(Serialize, Deserialize, Debug)]
pub enum ServerRequest {
    Log(LogEntry),
    GetSession,
    UpdateSession(Box<SessionConfig>),
    SetSessionValues(Vec<PathValuePair>),
    UpdateClientList {
        hostname: String,
        action: ClientConnectionsAction,
    },
    CaptureFrame,
    InsertIdr,
    StartRecording,
    StopRecording,
    AddFirewallRules,
    RemoveFirewallRules,
    GetDriverList,
    RegisterAlvrDriver,
    UnregisterDriver(PathBuf),
    RestartSteamvr,
    ShutdownSteamvr,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Tab {
    Devices,
    Statistics,
    Settings,
    #[cfg(not(target_arch = "wasm32"))]
    Installation,
    Logs,
    Debug,
    About,
}

// The background photo is compiled into the binary: the web build has no filesystem to read it
// from, and the desktop app ships as a single executable (the same approach as the window icon).
const BACKGROUND_PNG: &[u8] = include_bytes!("../../resources/background.png");

// The "AeroVibe VR" wordmark for the top of the sidebar, embedded the same way. It replaces the
// RichText heading that used to sit there, so the accent colour now comes from the PNG itself.
const LOGO_PNG: &[u8] = include_bytes!("../../resources/AeroVibe_Text.png");

// Drawn width of the wordmark. The sidebar is 160 px wide with 7 px margins, so 132 px leaves a
// small gap on both sides and keeps the logo centred in the column. The PNG has ~7% transparent
// padding on each side, which is why the visible glyphs end up slightly narrower than this.
const LOGO_WIDTH: f32 = 132.0;

// Twice the drawn width. The source PNG is 2172 px wide, and pointing the GPU sampler straight at
// it while drawing a 132 px quad makes bilinear filtering read only four texels per pixel (thin
// strokes get dropped or doubled). Downscaling once at startup, with a proper filter, keeps the
// wordmark crisp without costing anything per frame.
const LOGO_TEXTURE_WIDTH: u32 = 264;

// The photo sits under every panel, so it is dimmed with a black overlay instead of being hidden
// behind opaque panels: roughly 45% coverage keeps it clearly visible while labels and the
// SECTION_BG cards keep their contrast.
const BACKGROUND_DIM_ALPHA: u8 = 115;

// Everything left of the old LIGHTER_BG sidebar: a faint white wash that still reads as a separate
// column without covering the photo.
const SIDEBAR_VEIL_ALPHA: u8 = 22;

pub struct Dashboard {
    data_sources: DataSources,
    // Decoded once in `new` and kept alive here: `load_texture` uploads the pixels to the GPU, so
    // drawing the background every frame is a single quad instead of a PNG decode.
    background: Option<TextureHandle>,
    // Same idea for the sidebar wordmark. `None` only if the embedded PNG fails to decode.
    logo: Option<TextureHandle>,
    just_opened: bool,
    server_restarting: Arc<Mutex<bool>>,
    server_restarting_condvar: Arc<Condvar>,
    // Owned here rather than inside the settings tab: Basic mode also trims the sidebar, so the
    // dashboard itself needs to know the mode to decide which tabs to list.
    view_mode: ViewMode,
    selected_tab: Tab,
    // Tab -> (sidebar label, lowest view mode the tab is listed in). Logs, Debug and Installation
    // require Advanced because they are development tools, not part of the streaming workflow.
    tab_labels: BTreeMap<Tab, (&'static str, ViewMode)>,
    connections_tab: DevicesTab,
    statistics_tab: StatisticsTab,
    settings_tab: SettingsTab,
    #[cfg(not(target_arch = "wasm32"))]
    installation_tab: components::InstallationTab,
    logs_tab: LogsTab,
    notification_bar: NotificationBar,
    setup_wizard: SetupWizard,
    new_version_popup: Option<components::NewVersionPopup>,
    setup_wizard_open: bool,
    session: Option<SessionConfig>,
}

impl Dashboard {
    pub fn new(creation_context: &eframe::CreationContext<'_>, data_sources: DataSources) -> Self {
        alvr_gui_common::theme::set_theme(&creation_context.egui_ctx);

        data_sources.request(ServerRequest::GetSession);

        Self {
            data_sources,
            background: load_background_texture(&creation_context.egui_ctx),
            logo: load_logo_texture(&creation_context.egui_ctx),
            just_opened: true,
            server_restarting: Arc::new(Mutex::new(false)),
            server_restarting_condvar: Arc::new(Condvar::new()),
            // A fresh dashboard always starts in the safe mode; Advanced is opt-in and the choice
            // is intentionally not persisted, so every launch starts safe again.
            view_mode: ViewMode::Basic,
            selected_tab: Tab::Devices,
            tab_labels: [
                (Tab::Devices, ("🔌  Devices", ViewMode::Basic)),
                (Tab::Statistics, ("📈  Statistics", ViewMode::Basic)),
                (Tab::Settings, ("🔧  Settings", ViewMode::Basic)),
                #[cfg(not(target_arch = "wasm32"))]
                (Tab::Installation, ("💾  Installation", ViewMode::Advanced)),
                (Tab::Logs, ("📝  Logs", ViewMode::Advanced)),
                (Tab::Debug, ("🐞  Debug", ViewMode::Advanced)),
                (Tab::About, ("ℹ  About", ViewMode::Basic)),
            ]
            .into_iter()
            .collect(),
            connections_tab: DevicesTab::new(),
            statistics_tab: StatisticsTab::new(),
            settings_tab: SettingsTab::new(),
            #[cfg(not(target_arch = "wasm32"))]
            installation_tab: components::InstallationTab::new(),
            logs_tab: LogsTab::new(),
            notification_bar: NotificationBar::new(),
            setup_wizard: SetupWizard::new(),
            setup_wizard_open: false,
            session: None,
            new_version_popup: None,
        }
    }

    // Painted before any panel is created: panels are child UIs of the same layer, so everything
    // they draw afterwards ends up on top of the photo.
    fn paint_background(&self, ui: &Ui) {
        let Some(texture) = &self.background else {
            return;
        };

        let rect = ui.max_rect();
        let uv = background_uv(rect.size(), texture.size_vec2());

        let painter = ui.painter();
        painter.image(texture.id(), rect, uv, Color32::WHITE);
        painter.rect_filled(
            rect,
            CornerRadius::ZERO,
            Color32::from_black_alpha(BACKGROUND_DIM_ALPHA),
        );
    }

    // This call may block
    fn restart_steamvr(&mut self, requests: &mut Vec<ServerRequest>) {
        // Any restart applies the settings that are waiting behind the apply button, so the tab is
        // told about it here instead of at every call site (apply button, sidebar, server).
        self.settings_tab.clear_pending_restart();

        requests.push(ServerRequest::RestartSteamvr);

        let mut server_restarting_lock = self.server_restarting.lock();

        if *server_restarting_lock {
            self.server_restarting_condvar
                .wait(&mut server_restarting_lock);
        }

        *server_restarting_lock = true;

        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn({
            let server_restarting = Arc::clone(&self.server_restarting);
            let condvar = Arc::clone(&self.server_restarting_condvar);
            move || {
                crate::steamvr_launcher::LAUNCHER.lock().restart_steamvr();

                *server_restarting.lock() = false;
                condvar.notify_one();
            }
        });
    }
}

// "Cover" scaling: the photo fills the window without being distorted, and the overflowing axis is
// cropped by shrinking the sampled uv rectangle instead of the quad.
fn background_uv(rect_size: egui::Vec2, image_size: egui::Vec2) -> Rect {
    let scale = (rect_size.x / image_size.x).max(rect_size.y / image_size.y);

    Rect::from_center_size(pos2(0.5, 0.5), rect_size / (image_size * scale))
}

fn load_background_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let image = image::load_from_memory(BACKGROUND_PNG).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];

    Some(ctx.load_texture(
        "dashboard_background",
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        TextureOptions::LINEAR,
    ))
}

fn load_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let image = image::load_from_memory(LOGO_PNG).ok()?.into_rgba8();
    let aspect_ratio = image.height() as f32 / image.width() as f32;
    let texture_height = (LOGO_TEXTURE_WIDTH as f32 * aspect_ratio).round().max(1.0) as u32;

    // Shrink the wordmark once here rather than letting the GPU sample the 2172 px wide source
    // down to a 132 px quad: see the comment on `LOGO_TEXTURE_WIDTH`.
    let image = image::imageops::resize(
        &image,
        LOGO_TEXTURE_WIDTH,
        texture_height,
        image::imageops::FilterType::Lanczos3,
    );

    Some(ctx.load_texture(
        "dashboard_logo",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        TextureOptions::LINEAR,
    ))
}

// Pins the drawn width while keeping the aspect ratio of the (pre-scaled) texture, so the wordmark
// can never be stretched by a change of the source image.
fn logo_size(logo: &TextureHandle) -> egui::Vec2 {
    let texture_size = logo.size_vec2();

    let height = if texture_size.x > 0.0 {
        LOGO_WIDTH * texture_size.y / texture_size.x
    } else {
        LOGO_WIDTH
    };

    egui::vec2(LOGO_WIDTH, height)
}

impl eframe::App for Dashboard {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        // Has to happen before the panels: they are drawn later in the same layer and would
        // otherwise cover the photo with their own fills.
        self.paint_background(ui);

        let mut requests = vec![];

        let connected_to_server = self.data_sources.server_connected();

        // Safety net for a tab that is not listed in the current mode (e.g. the user went back to
        // Basic while sitting on Logs): a tab the sidebar does not offer must never be rendered.
        if self
            .tab_labels
            .get(&self.selected_tab)
            .is_none_or(|(_, min_mode)| self.view_mode < *min_mode)
        {
            self.selected_tab = Tab::Devices;
        }

        while let Some(event) = self.data_sources.poll_event() {
            self.logs_tab.push_event(event.inner.clone());

            match event.inner.event_type {
                EventType::Log(log_event) => {
                    self.notification_bar
                        .push_notification(log_event, event.from_dashboard);
                }
                EventType::GraphStatistics(graph_statistics) => self
                    .statistics_tab
                    .update_graph_statistics(graph_statistics),
                EventType::StatisticsSummary(statistics) => {
                    self.statistics_tab.update_statistics(statistics)
                }
                EventType::Session(session) => {
                    let settings = session.to_settings();

                    self.connections_tab.update_client_list(&session);
                    self.settings_tab.update_session(&session);
                    self.logs_tab.update_settings(&settings);
                    self.notification_bar.update_settings(&settings);
                    if self.just_opened {
                        if settings.extra.open_setup_wizard {
                            self.setup_wizard_open = true;
                        }

                        self.just_opened = false;
                    }

                    self.session = Some(*session);
                }
                EventType::ServerRequestsSelfRestart => self.restart_steamvr(&mut requests),
                #[cfg(not(target_arch = "wasm32"))]
                EventType::DriversList(list) => self.installation_tab.update_drivers(list),
                EventType::Adb(adb_event) => self
                    .connections_tab
                    .update_adb_download_progress(adb_event.download_progress),
                EventType::NewVersionFound { version, message } => {
                    self.new_version_popup = Some(NewVersionPopup::new(version, message));
                }
                EventType::DebugGroup { .. }
                | EventType::Tracking(_)
                | EventType::Buttons(_)
                | EventType::Haptics(_) => (),
            }
        }

        // Driver registration lives in the Installation tab, which Basic mode hides. Keep the
        // driver list fresh even then, so the Devices tab can offer to register the driver.
        #[cfg(not(target_arch = "wasm32"))]
        if self.view_mode == ViewMode::Basic
            && let Some(request) = self.installation_tab.request_driver_list()
        {
            requests.push(request);
        }

        // Offered from the Devices tab when Basic mode hides the Installation tab and no driver is
        // registered yet; without a registered driver the headset never shows up in SteamVR.
        #[cfg(not(target_arch = "wasm32"))]
        let driver_registration_needed =
            self.view_mode == ViewMode::Basic && self.installation_tab.missing_driver();
        #[cfg(target_arch = "wasm32")]
        let driver_registration_needed = false;

        if *self.server_restarting.lock() {
            CentralPanel::default().show(ui, |ui| {
                // todo: find a way to center both vertically and horizontally
                ui.vertical_centered(|ui| {
                    ui.add_space(100.0);
                    ui.heading(RichText::new("SteamVR is restarting").size(30.0));
                });
            });

            return;
        }

        self.notification_bar.ui(ui);

        if self.setup_wizard_open {
            // Matches the main content area, so opening the wizard does not black out the photo.
            CentralPanel::default()
                .frame(Frame::new().inner_margin(Margin::same(20)))
                .show(ui, |ui| {
                    if let Some(request) = self.setup_wizard.ui(ui) {
                        match request {
                            SetupWizardRequest::ServerRequest(request) => {
                                requests.push(request);
                            }
                            SetupWizardRequest::Close { finished } => {
                                if finished {
                                    requests.push(ServerRequest::SetSessionValues(vec![
                                        PathValuePair {
                                            path: alvr_packets::parse_path(
                                                "session_settings.extra.open_setup_wizard",
                                            )
                                            .unwrap(),
                                            value: serde_json::Value::Bool(false),
                                        },
                                    ]))
                                }

                                self.setup_wizard_open = false;
                            }
                        }
                    }
                });
        } else {
            Panel::left("side_panel")
                .resizable(false)
                .frame(
                    Frame::new()
                        // Opaque fills would hide the photo again; the wash keeps the sidebar
                        // readable as a lighter column instead.
                        .fill(Color32::from_white_alpha(SIDEBAR_VEIL_ALPHA))
                        .inner_margin(Margin::same(7)),
                )
                .exact_size(160.0)
                .show(ui, |ui| {
                    ui.with_layout(Layout::top_down_justified(Align::Center), |ui| {
                        ui.add_space(13.0);
                        // The wordmark replaced the "AeroVibe VR" RichText heading that used to sit
                        // here: the accent colour and the typeface are part of the PNG now.
                        if let Some(logo) = &self.logo {
                            // `vertical_centered` because the surrounding layout justifies its
                            // children to the full sidebar width, which would left-align the image.
                            ui.vertical_centered(|ui| {
                                ui.add(egui::Image::new(logo).fit_to_exact_size(logo_size(logo)));
                            });
                        } else {
                            // Only reached if the embedded PNG cannot be decoded: keep a usable
                            // header instead of an empty panel. The color must be set explicitly,
                            // otherwise strong text uses the dark `DARKER_BG` from
                            // `visuals.widgets.active.fg_stroke`.
                            ui.heading(
                                RichText::new("AeroVibe VR")
                                    .size(25.0)
                                    .strong()
                                    .color(theme::ACCENT),
                            );
                        }
                        egui::warn_if_debug_build(ui);
                    });

                    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                        for (tab, (label, min_mode)) in &self.tab_labels {
                            // Basic mode lists only the tabs needed for streaming; the rest are
                            // development tools and appear after switching to Advanced.
                            if self.view_mode < *min_mode {
                                continue;
                            }

                            ui.selectable_value(&mut self.selected_tab, *tab, *label);
                        }
                    });

                    #[cfg(not(target_arch = "wasm32"))]
                    ui.with_layout(
                        Layout::bottom_up(Align::Center).with_cross_justify(true),
                        |ui| {
                            ui.add_space(5.0);

                            if connected_to_server {
                                if ui.button("Restart SteamVR").clicked() {
                                    self.restart_steamvr(&mut requests);
                                }
                            } else if ui.button("Launch SteamVR").clicked() {
                                crate::steamvr_launcher::LAUNCHER.lock().launch_steamvr();
                            }

                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                ui.label(RichText::new("SteamVR:").size(13.0));
                                ui.add_space(-10.0);
                                ui.with_layout(
                                    Layout::centered_and_justified(Direction::LeftToRight),
                                    |ui| {
                                        ui.label(
                                            if connected_to_server {
                                                RichText::new("Connected").color(theme::OK_GREEN)
                                            } else {
                                                RichText::new("Disconnected").color(theme::KO_RED)
                                            }
                                            .size(13.0),
                                        )
                                    },
                                );
                            })
                        },
                    )
                });

            // No fill here either: the dimmed photo is the background of the content area too.
            CentralPanel::default()
                .frame(Frame::new().inner_margin(Margin::same(20)))
                .show(ui, |ui| {
                    ui.with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
                        ui.heading(RichText::new(self.tab_labels[&self.selected_tab].0).size(25.0));
                        match self.selected_tab {
                            Tab::Devices => {
                                requests.extend(self.connections_tab.ui(
                                    ui,
                                    connected_to_server,
                                    driver_registration_needed,
                                ));
                            }
                            Tab::Statistics => {
                                if let Some(request) = self.statistics_tab.ui(ui) {
                                    requests.push(request);
                                }
                            }
                            Tab::Settings => {
                                let (tab_requests, restart_requested) =
                                    self.settings_tab.ui(ui, &mut self.view_mode);
                                requests.extend(tab_requests);

                                // A setting with the `steamvr-restart` flag (the whole image
                                // pipeline) is written to the session, but only a fresh SteamVR
                                // reads it. Pushing it into the running stream desynced the
                                // compositor, so the change is applied by restarting instead -
                                // never live, and only when the user presses the apply button.
                                if restart_requested {
                                    self.restart_steamvr(&mut requests);
                                }
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            Tab::Installation => {
                                for request in self.installation_tab.ui(ui) {
                                    match request {
                                        components::InstallationTabRequest::OpenSetupWizard => {
                                            self.setup_wizard_open = true
                                        }
                                        components::InstallationTabRequest::ServerRequest(
                                            request,
                                        ) => {
                                            requests.push(request);
                                        }
                                    }
                                }
                            }
                            Tab::Logs => self.logs_tab.ui(ui),
                            Tab::Debug => {
                                if let Some(request) = components::debug_tab_ui(ui) {
                                    requests.push(request);
                                }
                            }
                            Tab::About => components::about_tab_ui(ui),
                        }
                    })
                });
        }

        let shutdown_alvr = || {
            self.data_sources.request(ServerRequest::ShutdownSteamvr);

            crate::steamvr_launcher::LAUNCHER
                .lock()
                .ensure_steamvr_shutdown();
        };

        if let Some(popup) = &self.new_version_popup
            && let Some(action) = popup.ui(ui, shutdown_alvr)
        {
            if let CloseAction::CloseWithRequest(request) = action {
                requests.push(request);
            }

            self.new_version_popup = None;
        }

        for request in requests {
            self.data_sources.request(request);
        }

        if ui.input(|state| state.viewport().close_requested())
            && self.session.as_ref().is_some_and(|s| {
                s.to_settings()
                    .extra
                    .steamvr_launcher
                    .open_close_steamvr_with_dashboard
            })
        {
            shutdown_alvr();
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::vec2;

    use super::*;

    #[test]
    fn background_uv_covers_and_crops_without_distorting() {
        // The photo is wider than the window, so the cover crop has to happen horizontally.
        let uv = background_uv(vec2(900.0, 600.0), vec2(1672.0, 941.0));

        assert!((uv.height() - 1.0).abs() < 1e-4, "height must stay full");
        assert!(uv.width() < 1.0, "the sides must be cropped");
        // Sampling outside the texture would clamp and smear the border pixels.
        assert!(uv.min.x >= 0.0 && uv.max.x <= 1.0 && uv.min.y >= 0.0 && uv.max.y <= 1.0);

        // A window taller than the photo crops vertically instead.
        let uv = background_uv(vec2(900.0, 600.0), vec2(1000.0, 1000.0));
        assert!((uv.width() - 1.0).abs() < 1e-4);
        assert!(uv.height() < 1.0);
    }

    #[test]
    fn background_image_decodes() {
        let image = image::load_from_memory(BACKGROUND_PNG)
            .expect("the embedded background must be a valid image")
            .into_rgba8();

        assert!(image.width() > 0 && image.height() > 0);
        assert_eq!(
            image.as_raw().len(),
            image.width() as usize * image.height() as usize * 4
        );
    }
}
