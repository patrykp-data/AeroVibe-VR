use serde::{Deserialize, Serialize};
use serde_json as json;
use settings_schema::ChoiceControlType;
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone)]
pub enum PresetModifierOperation {
    Assign(json::Value),
}

#[derive(Serialize, Deserialize)]
pub struct PresetModifier {
    // session-style path
    pub target_path: String,
    pub operation: PresetModifierOperation,
}

#[derive(Serialize, Deserialize)]
pub struct HigherOrderChoiceOption {
    pub display_name: String,
    pub modifiers: Vec<PresetModifier>,
    pub content: Option<PresetSchemaNode>,
}

#[derive(Serialize, Deserialize)]
pub struct HigherOrderChoiceSchema {
    pub name: String,
    pub strings: HashMap<String, String>,
    pub flags: HashSet<String>,
    pub options: Vec<HigherOrderChoiceOption>,
    pub default_option_display_name: String,
    pub gui: ChoiceControlType,
}

// A single numeric setting (e.g. bitrate) edited with a slider, in the same style as the
// higher-order choices above.
#[derive(Serialize, Deserialize)]
pub struct SliderSchema {
    pub name: String,
    pub strings: HashMap<String, String>,
    // session-style path of the numeric leaf, e.g.
    // "session_settings.video.bitrate.mode.ConstantMbps"
    pub target_path: String,
    // session-style path of an enum variant that is forced when the slider is moved, e.g.
    // "session_settings.video.bitrate.mode.variant"
    pub forced_variant_path: Option<String>,
    // variant name to assign with forced_variant_path
    pub forced_variant: Option<String>,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub suffix: Option<String>,
}

// A higher-order choice with a separate set of modifiers for Wi-Fi and for a wired (ADB)
// connection. Selecting an option applies the list matching the detected connection.
#[derive(Serialize, Deserialize)]
pub struct ConnectionAwareChoiceSchema {
    pub wifi: HigherOrderChoiceSchema,
    pub usb: HigherOrderChoiceSchema,
}

#[derive(Serialize, Deserialize)]
pub enum PresetSchemaNode {
    HigherOrderChoice(HigherOrderChoiceSchema),

    ConnectionAwareChoice(ConnectionAwareChoiceSchema),

    Slider(SliderSchema),

    // session-style path
    Mirror(String),
}
