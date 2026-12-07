use crate::dashboard::ServerRequest;
use alvr_gui_common::theme;
use eframe::egui::{Frame, Grid, RichText, ScrollArea, Ui};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const DRIVER_UPDATE_INTERVAL: Duration = Duration::from_secs(1);

pub enum InstallationTabRequest {
    OpenSetupWizard,
    ServerRequest(ServerRequest),
}

pub struct InstallationTab {
    // `None` until the first list arrives, so the Devices tab does not flash a "driver missing"
    // card on every launch while the request is still in flight.
    drivers: Option<Vec<PathBuf>>,
    last_update_instant: Instant,
}

impl InstallationTab {
    pub fn new() -> Self {
        Self {
            drivers: None,
            last_update_instant: Instant::now(),
        }
    }

    pub fn update_drivers(&mut self, list: Vec<PathBuf>) {
        self.drivers = Some(list);
    }

    // True only once the driver list is known and empty. Used by the Devices tab, which is the
    // only place a Basic mode user can register the driver: in Basic mode this tab is hidden, so
    // the registration has to be reachable from somewhere else.
    pub fn missing_driver(&self) -> bool {
        self.drivers
            .as_ref()
            .is_some_and(|drivers| drivers.is_empty())
    }

    // Throttled request for the driver list. Split out of `ui` so the dashboard can keep the list
    // up to date even while this tab is not being drawn (Basic mode hides it).
    pub fn request_driver_list(&mut self) -> Option<ServerRequest> {
        let now = Instant::now();
        if now > self.last_update_instant + DRIVER_UPDATE_INTERVAL {
            self.last_update_instant = now;

            Some(ServerRequest::GetDriverList)
        } else {
            None
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<InstallationTabRequest> {
        let mut requests = vec![];

        if let Some(request) = self.request_driver_list() {
            requests.push(InstallationTabRequest::ServerRequest(request));
        }

        ui.vertical_centered_justified(|ui| {
            if ui.button("Run setup wizard").clicked() {
                requests.push(InstallationTabRequest::OpenSetupWizard);
            }
            ui.columns(2, |ui| {
                if ui[0].button("Add firewall rules").clicked() {
                    requests.push(InstallationTabRequest::ServerRequest(
                        ServerRequest::AddFirewallRules,
                    ));
                }
                if ui[1].button("Remove firewall rules").clicked() {
                    requests.push(InstallationTabRequest::ServerRequest(
                        ServerRequest::RemoveFirewallRules,
                    ));
                }
            });

            Frame::group(ui.style())
                .fill(theme::SECTION_BG)
                .inner_margin(theme::FRAME_PADDING)
                .show(ui, |ui| {
                    ui.vertical_centered_justified(|ui| {
                        ui.label(RichText::new("Registered drivers").size(18.0));
                    });

                    Grid::new(0).num_columns(2).show(ui, |ui| {
                        for driver_path in self.drivers.iter().flatten() {
                            if ui.button("Remove").clicked() {
                                requests.push(InstallationTabRequest::ServerRequest(
                                    ServerRequest::UnregisterDriver(driver_path.clone()),
                                ));
                            }

                            ScrollArea::new([true, false])
                                .auto_shrink([false, false])
                                .id_salt(driver_path)
                                .show(ui, |ui| {
                                    ui.label(driver_path.to_string_lossy());
                                });
                            ui.end_row();
                        }
                    });

                    if ui.button("Register AeroVibe driver").clicked() {
                        requests.push(InstallationTabRequest::ServerRequest(
                            ServerRequest::RegisterAlvrDriver,
                        ));
                    }
                });
        });

        requests
    }
}
