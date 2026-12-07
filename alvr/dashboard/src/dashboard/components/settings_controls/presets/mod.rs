mod connection_aware;
mod higher_order_choice;
mod mirror;
mod slider;

pub mod builtin_schema;
pub mod schema;

use self::schema::PresetSchemaNode;
use alvr_packets::PathValuePair;
use eframe::egui::Ui;
use serde_json as json;

pub enum PresetControl {
    HigherOrderChoice(higher_order_choice::Control),
    ConnectionAwareChoice(connection_aware::Control),
    Slider(slider::Control),
    // Mirror(...)
}

impl PresetControl {
    pub fn new(schema: PresetSchemaNode) -> Self {
        match schema {
            PresetSchemaNode::HigherOrderChoice(schema) => {
                Self::HigherOrderChoice(higher_order_choice::Control::new(schema))
            }
            PresetSchemaNode::ConnectionAwareChoice(schema) => {
                Self::ConnectionAwareChoice(connection_aware::Control::new(schema))
            }
            PresetSchemaNode::Slider(schema) => Self::Slider(slider::Control::new(schema)),
            PresetSchemaNode::Mirror(_) => unimplemented!(),
        }
    }

    pub fn update_session_settings(
        &mut self,
        session_settings_json: &json::Value,
        usb_connection: bool,
    ) {
        match self {
            Self::HigherOrderChoice(control) => {
                control.update_session_settings(session_settings_json)
            }
            Self::ConnectionAwareChoice(control) => {
                control.update_session_settings(session_settings_json, usb_connection)
            }
            Self::Slider(control) => {
                control.update_session_settings(session_settings_json, usb_connection)
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<PathValuePair> {
        match self {
            Self::HigherOrderChoice(control) => control.ui(ui),
            Self::ConnectionAwareChoice(control) => control.ui(ui),
            Self::Slider(control) => control.ui(ui),
        }
    }
}
