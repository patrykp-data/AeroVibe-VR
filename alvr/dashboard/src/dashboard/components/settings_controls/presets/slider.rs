use super::schema::SliderSchema;
use crate::dashboard::components::{NestingInfo, SettingControl};
use alvr_packets::{PathSegment, PathValuePair};
use alvr_session::settings_schema::{NumberType, NumericGuiType, SchemaEntry, SchemaNode};
use eframe::egui::Ui;
use serde_json as json;

pub struct Control {
    target_path: Vec<PathSegment>,
    variant_path: Option<Vec<PathSegment>>,
    forced_variant: Option<String>,
    leaf_name: String,
    control: SettingControl,
    // The notice of the schema entry. The settings tab draws it under the whole row, so it is taken
    // out of the strings handed to the section control, which would draw it inside the control
    // column instead.
    notice: Option<String>,
    fragment_json: json::Value,
}

impl Control {
    pub fn new(schema: SliderSchema) -> Self {
        let target_path = alvr_common::show_err(alvr_packets::parse_path(&schema.target_path))
            .unwrap_or_default();

        // Note: the last path segment is used as the entry name, because the section control
        // appends the entry name to the path of the nested control. This way the nested numeric
        // control produces requests with the full target path.
        let (leaf_name, base_path) = match target_path.split_last() {
            Some((PathSegment::Name(leaf_name), base_path)) => {
                (leaf_name.clone(), base_path.to_vec())
            }
            _ => (schema.name.clone(), target_path.clone()),
        };

        let mut strings = schema.strings;
        strings.insert("display_name".into(), schema.name.clone());
        let notice = strings.remove("notice");

        let control = SettingControl::new(
            NestingInfo {
                path: base_path,
                indentation_level: 0,
            },
            SchemaNode::Section {
                entries: vec![SchemaEntry {
                    name: leaf_name.clone(),
                    strings,
                    // The only slider preset is the bitrate, which is an image setting: it is
                    // applied by restarting SteamVR like the rest of the `video` section.
                    flags: ["steamvr-restart".into()].into_iter().collect(),
                    content: SchemaNode::Number {
                        default: schema.default,
                        ty: NumberType::UnsignedInteger,
                        gui: NumericGuiType::Slider {
                            range: schema.min..=schema.max,
                            step: Some(schema.step),
                            logarithmic: false,
                        },
                        suffix: schema.suffix,
                    },
                }],
                gui_collapsible: false,
            },
        );

        // Note: the section control indexes the fragment passed to it as an object, so the number
        // is wrapped in an object with a single entry.
        let mut fragment = json::Map::new();
        fragment.insert(leaf_name.clone(), json::Value::from(schema.default as u64));

        Self {
            target_path,
            variant_path: schema
                .forced_variant_path
                .as_ref()
                .and_then(|path| alvr_common::show_err(alvr_packets::parse_path(path))),
            forced_variant: schema.forced_variant,
            leaf_name,
            control,
            notice,
            fragment_json: json::Value::Object(fragment),
        }
    }

    // The notice of the row. Drawn by the settings tab below the row, at the full width of the
    // page, instead of beside the control.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn update_session_settings(
        &mut self,
        session_settings_json: &json::Value,
        _usb_connection: bool,
    ) {
        let mut session_ref = session_settings_json;

        // Note: the first path segment is the "session_settings" root. Skip that.
        for segment in self.target_path.iter().skip(1) {
            let next = match segment {
                PathSegment::Name(name) => session_ref.get(name),
                PathSegment::Index(index) => session_ref.get(index),
            };
            let Some(next) = next else {
                return;
            };
            session_ref = next;
        }

        if let Some(value) = session_ref.as_u64() {
            self.fragment_json[&self.leaf_name] = json::Value::from(value);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<PathValuePair> {
        let mut requests = vec![];

        if let Some(value_request) = self.control.ui(ui, &mut self.fragment_json, false) {
            // Moving the slider must also switch the mode, otherwise the value is not applied
            // (e.g. the "Adaptive" bitrate mode ignores the constant value).
            if let (Some(path), Some(variant)) = (&self.variant_path, &self.forced_variant) {
                requests.push(PathValuePair {
                    path: path.clone(),
                    value: json::Value::String(variant.clone()),
                });
            }

            requests.push(value_request);
        }

        requests
    }
}
