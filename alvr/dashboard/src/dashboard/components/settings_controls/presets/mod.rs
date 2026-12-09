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
    HigherOrderChoice(Box<higher_order_choice::Control>),
    // Boxed: these controls hold the whole nested schema and every preset option with its
    // `PathValuePair`s, which made the enum variants very uneven in size (clippy
    // `large_enum_variant`).
    ConnectionAwareChoice(Box<connection_aware::Control>),
    Slider(Box<slider::Control>),
    // Mirror(...)
}

impl PresetControl {
    pub fn new(schema: PresetSchemaNode) -> Self {
        match schema {
            PresetSchemaNode::HigherOrderChoice(schema) => {
                Self::HigherOrderChoice(Box::new(higher_order_choice::Control::new(schema)))
            }
            PresetSchemaNode::ConnectionAwareChoice(schema) => {
                Self::ConnectionAwareChoice(Box::new(connection_aware::Control::new(schema)))
            }
            PresetSchemaNode::Slider(schema) => {
                Self::Slider(Box::new(slider::Control::new(schema)))
            }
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

    // The notice of the row, taken out of the schema when the control was built: the settings tab
    // draws it below the row, at the full width of the page.
    pub fn notice(&self) -> Option<&str> {
        match self {
            Self::HigherOrderChoice(control) => control.notice(),
            Self::ConnectionAwareChoice(control) => control.notice(),
            Self::Slider(control) => control.notice(),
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
