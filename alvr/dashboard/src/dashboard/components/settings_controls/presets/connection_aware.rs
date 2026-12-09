use super::{higher_order_choice, schema::ConnectionAwareChoiceSchema};
use alvr_packets::PathValuePair;
use eframe::egui::Ui;
use serde_json as json;

// Two variants of the same choice: one for Wi-Fi and one for a wired (USB/ADB) connection. Only
// the variant matching the detected connection is shown, so the applied values always match the
// available bandwidth.
pub struct Control {
    wifi: higher_order_choice::Control,
    usb: higher_order_choice::Control,
    usb_connection: bool,
}

impl Control {
    pub fn new(schema: ConnectionAwareChoiceSchema) -> Self {
        Self {
            wifi: higher_order_choice::Control::new(schema.wifi),
            usb: higher_order_choice::Control::new(schema.usb),
            usb_connection: false,
        }
    }

    // Only the variant matching the detected connection is shown, so the notice has to come from
    // that same variant: the Wi-Fi and the USB texts are different.
    pub fn notice(&self) -> Option<&str> {
        if self.usb_connection {
            self.usb.notice()
        } else {
            self.wifi.notice()
        }
    }

    pub fn update_session_settings(
        &mut self,
        session_settings_json: &json::Value,
        usb_connection: bool,
    ) {
        self.usb_connection = usb_connection;

        // Note: both variants are updated so that the selection is preserved when the client
        // reconnects using a different transport.
        self.wifi.update_session_settings(session_settings_json);
        self.usb.update_session_settings(session_settings_json);
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<PathValuePair> {
        if self.usb_connection {
            self.usb.ui(ui)
        } else {
            self.wifi.ui(ui)
        }
    }
}
