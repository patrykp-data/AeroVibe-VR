use super::schema::{
    ConnectionAwareChoiceSchema, HigherOrderChoiceOption, HigherOrderChoiceSchema, PresetModifier,
    PresetSchemaNode, SliderSchema,
};
use crate::dashboard::components::presets::schema::PresetModifierOperation;
use settings_schema::ChoiceControlType;
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

fn string_modifier(target_path: &str, value: &str) -> PresetModifier {
    PresetModifier {
        target_path: target_path.into(),
        operation: PresetModifierOperation::Assign(serde_json::Value::String(value.into())),
    }
}
fn num_modifier(target_path: &str, value: &str) -> PresetModifier {
    PresetModifier {
        target_path: target_path.into(),
        operation: PresetModifierOperation::Assign(serde_json::Value::Number(
            serde_json::Number::from_str(value).unwrap(),
        )),
    }
}
fn bool_modifier(target_path: &str, value: bool) -> PresetModifier {
    PresetModifier {
        target_path: target_path.into(),
        operation: PresetModifierOperation::Assign(serde_json::Value::Bool(value)),
    }
}

const FOVEATION_PREFIX: &str = "session_settings.video.foveated_encoding";

// The foveation levels are shared by the "Foveation preset" row (Advanced mode) and the
// "Foveated Rendering" row (Basic mode), so both of them write exactly the same values.
const FOVEATION_LEVELS: [(&str, [f32; 2], [f32; 2]); 3] = [
    ("Light", [0.80, 0.80], [8.0, 8.0]),
    ("Medium", [0.66, 0.60], [6.0, 6.0]),
    ("High", [0.45, 0.40], [4.0, 5.0]),
];

// Modifiers that enable foveated encoding with the given center region and edge compression.
fn foveation_modifiers(center_size: [f32; 2], edge_ratio: [f32; 2]) -> Vec<PresetModifier> {
    let [center_size_x, center_size_y] = center_size;
    let [edge_ratio_x, edge_ratio_y] = edge_ratio;

    vec![
        bool_modifier(&format!("{FOVEATION_PREFIX}.enabled"), true),
        num_modifier(
            &format!("{FOVEATION_PREFIX}.content.center_size.content[0]"),
            &center_size_x.to_string(),
        ),
        num_modifier(
            &format!("{FOVEATION_PREFIX}.content.center_size.content[1]"),
            &center_size_y.to_string(),
        ),
        num_modifier(
            &format!("{FOVEATION_PREFIX}.content.edge_ratio.content[0]"),
            &edge_ratio_x.to_string(),
        ),
        num_modifier(
            &format!("{FOVEATION_PREFIX}.content.edge_ratio.content[1]"),
            &edge_ratio_y.to_string(),
        ),
    ]
}

pub fn resolution_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Resolution".into(),
        strings: [(
            "help".into(),
            "Choosing too high resolution (commonly 'High (width: 5184)') may result in high latency or black screen.".into(),
        )]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: [
            ("Very Low (width: 3072)", "1536"),
            ("Low (width: 3712)", "1856"),
            ("Medium (width: 4288)", "2144"),
            ("High (width: 5184)", "2592"),
            ("Ultra (width: 5632)", "2816"),
            ("Extreme (width: 6080)", "3040"),
        ]
        .into_iter()
        .map(|(key, value)| HigherOrderChoiceOption {
            display_name: key.into(),
            modifiers: [
                string_modifier(
                    "session_settings.video.transcoding_view_resolution.variant",
                    "Absolute",
                ),
                num_modifier(
                    "session_settings.video.transcoding_view_resolution.Absolute.width",
                    value,
                ),
                bool_modifier(
                    "session_settings.video.transcoding_view_resolution.Absolute.height.set",
                    false,
                ),
                string_modifier(
                    "session_settings.video.emulated_headset_view_resolution.variant",
                    "Absolute",
                ),
                num_modifier(
                    "session_settings.video.emulated_headset_view_resolution.Absolute.width",
                    value,
                ),
                bool_modifier(
                    "session_settings.video.emulated_headset_view_resolution.Absolute.height.set",
                    false,
                ),
            ]
            .into_iter()
            .collect(),
            content: None,
        })
        .collect(),
        default_option_display_name: "Medium (width: 4288)".into(),
        gui: ChoiceControlType::Dropdown,
    })
}

pub fn framerate_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Preferred framerate".into(),
        strings: HashMap::new(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: [60, 72, 80, 90, 120]
            .into_iter()
            .map(|framerate| HigherOrderChoiceOption {
                display_name: format!("{framerate}Hz"),
                modifiers: [num_modifier(
                    "session_settings.video.preferred_fps",
                    &format!("{:?}", framerate as f32),
                )]
                .into_iter()
                .collect(),
                content: None,
            })
            .collect(),
        default_option_display_name: "72Hz".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

// One preset sets every visual parameter at once. Bitrate is picked from the list matching the
// detected transport, so a wired connection can use the higher values.
//
// The codec and the encoder preset (`session_settings.video.preferred_codec` and
// `session_settings.video.encoder_config`) are deliberately NOT part of a preset: both depend on
// the GPU, not on the quality level, and both are picked by the user in their own rows. Nothing
// in here may touch them.
struct QualityPreset {
    name: &'static str,
    width: &'static str,
    framerate: u32,
    wifi_bitrate: u32,
    usb_bitrate: u32,
    foveation: ([f32; 2], [f32; 2]),
}

const QUALITY_PRESETS: [QualityPreset; 4] = [
    QualityPreset {
        name: "Low",
        width: "1856",
        framerate: 72,
        wifi_bitrate: 40,
        usb_bitrate: 80,
        foveation: ([0.45, 0.40], [4.0, 5.0]),
    },
    QualityPreset {
        name: "Medium",
        width: "2144",
        framerate: 80,
        wifi_bitrate: 80,
        usb_bitrate: 160,
        foveation: ([0.66, 0.60], [6.0, 6.0]),
    },
    QualityPreset {
        name: "High",
        width: "2592",
        framerate: 90,
        wifi_bitrate: 150,
        usb_bitrate: 300,
        foveation: ([0.66, 0.60], [6.0, 6.0]),
    },
    QualityPreset {
        name: "Ultra",
        width: "2816",
        framerate: 90,
        wifi_bitrate: 250,
        usb_bitrate: 600,
        foveation: ([0.80, 0.80], [8.0, 8.0]),
    },
];

// Modifiers applied when a quality preset is clicked.
//
// IMPORTANT: the codec (`session_settings.video.preferred_codec`) and the encoder preset
// (`session_settings.video.encoder_config`) are deliberately NOT set here and must never be added
// back. A preset forcing a codec overrides the manual choice made in the "Codec preset" row,
// which crashed NVENC with "This GPU does not support H.265 encoding" on GPUs without HEVC
// support. Presets only change resolution, framerate, bitrate and foveation; the codec and the
// encoder preset depend on the GPU, not on the quality level.
//
// A preset may still ask for a frame that a codec cannot encode (H.264 stops at 4096 px, HEVC and
// AV1 at 8192 px). The server clamps the foveated frame to the negotiated codec, so the codec
// picked in the "Codec preset" row always wins over the preset.
fn quality_modifiers(
    resolution_width: &str,
    framerate: u32,
    bitrate_mbps: u32,
    foveation: ([f32; 2], [f32; 2]),
) -> Vec<PresetModifier> {
    let mut modifiers = vec![
        string_modifier(
            "session_settings.video.transcoding_view_resolution.variant",
            "Absolute",
        ),
        num_modifier(
            "session_settings.video.transcoding_view_resolution.Absolute.width",
            resolution_width,
        ),
        bool_modifier(
            "session_settings.video.transcoding_view_resolution.Absolute.height.set",
            false,
        ),
        string_modifier(
            "session_settings.video.emulated_headset_view_resolution.variant",
            "Absolute",
        ),
        num_modifier(
            "session_settings.video.emulated_headset_view_resolution.Absolute.width",
            resolution_width,
        ),
        bool_modifier(
            "session_settings.video.emulated_headset_view_resolution.Absolute.height.set",
            false,
        ),
        num_modifier(
            "session_settings.video.preferred_fps",
            &format!("{:?}", framerate as f32),
        ),
        string_modifier(
            "session_settings.video.bitrate.mode.variant",
            "ConstantMbps",
        ),
        num_modifier(
            "session_settings.video.bitrate.mode.ConstantMbps",
            &bitrate_mbps.to_string(),
        ),
    ];

    modifiers.extend(foveation_modifiers(foveation.0, foveation.1));

    modifiers
}

fn quality_choice_schema(
    name: &str,
    help: &str,
    notice: &str,
    usb_connection: bool,
) -> HigherOrderChoiceSchema {
    HigherOrderChoiceSchema {
        name: name.into(),
        strings: [
            ("help".into(), help.into()),
            ("notice".into(), notice.into()),
        ]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: QUALITY_PRESETS
            .into_iter()
            .map(|preset| HigherOrderChoiceOption {
                display_name: preset.name.into(),
                modifiers: quality_modifiers(
                    preset.width,
                    preset.framerate,
                    if usb_connection {
                        preset.usb_bitrate
                    } else {
                        preset.wifi_bitrate
                    },
                    preset.foveation,
                ),
                content: None,
            })
            .collect(),
        default_option_display_name: "Medium".into(),
        gui: ChoiceControlType::ButtonGroup,
    }
}

pub fn quality_preset_schema() -> PresetSchemaNode {
    const NAME: &str = "Quality preset";
    const HELP: &str = "A preset sets resolution, framerate, bitrate and foveation at once, overwriting manual values.\n\
The codec and the encoder preset are NOT part of the preset, because they depend on the GPU, not on the quality level - use the 'Codec preset' and 'Encoder preset' rows instead.\n\
When the selected codec cannot encode the frame a preset asks for (H.264: 4096 px, HEVC/AV1: 8192 px), the foveation center is reduced automatically, so the codec always wins.";
    const WIFI_NOTICE: &str = "Wi-Fi mode: 40/80/150/250 Mbps. Connect via USB to unlock 2x higher bitrates (80/160/300/600 Mbps).";
    const USB_NOTICE: &str = "USB (ADB) connection detected: USB bitrates are used (80 / 160 / 300 / 600 Mbps).\n\
Wireless bitrates are restored automatically when the headset connects over Wi-Fi.";

    PresetSchemaNode::ConnectionAwareChoice(ConnectionAwareChoiceSchema {
        wifi: quality_choice_schema(NAME, HELP, WIFI_NOTICE, false),
        usb: quality_choice_schema(NAME, HELP, USB_NOTICE, true),
    })
}

pub fn bitrate_slider_schema() -> PresetSchemaNode {
    PresetSchemaNode::Slider(SliderSchema {
        name: "Bitrate".into(),
        strings: [(
            "help".into(),
            "Target constant bitrate: 1-700 Mbps.\n\
Moving the slider switches the bitrate mode to 'Constant' (the Adaptive mode ignores this value).\n\
Wireless (Wi-Fi 5): 40-80 Mbps. Wi-Fi 6/6E/7: 100-250 Mbps. USB (ADB) cable: up to 500-700 Mbps.\n\
A value set here stays in effect until a quality preset is clicked."
                .into(),
        )]
        .into_iter()
        .collect(),
        target_path: "session_settings.video.bitrate.mode.ConstantMbps".into(),
        forced_variant_path: Some("session_settings.video.bitrate.mode.variant".into()),
        forced_variant: Some("ConstantMbps".into()),
        // Note: same as the session settings default, so that the reset button restores it.
        default: 30.0,
        min: 1.0,
        max: 700.0,
        step: 1.0,
        suffix: Some("Mbps".into()),
    })
}

pub fn codec_preset_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Codec preset".into(),
        strings: [
            (
                "help".into(),
                "The codec depends on the GPU and on the headset decoder, not on the quality preset - pick the one matching your hardware.".into(),
            ),
            (
                "notice".into(),
                "AV1: Requires RTX 40xx / RX 7000+ / Intel ARC & Quest 3/Pico 4 Ultra. HEVC: Best for older GPUs. H.264: Most compatible (lowest quality). Note: H.264 doesn't work on Intel ARC."
                    .into(),
            ),
        ]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: [("H.264", "H264"), ("HEVC", "Hevc"), ("AV1", "AV1")]
            .into_iter()
            .map(|(key, val_codec)| HigherOrderChoiceOption {
                display_name: key.into(),
                modifiers: [string_modifier(
                    "session_settings.video.preferred_codec.variant",
                    val_codec,
                )]
                .into_iter()
                .collect(),
                content: None,
            })
            .collect(),
        default_option_display_name: "H.264".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

pub fn encoder_preset_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Encoder preset".into(),
        strings: [(
            "help".into(),
            "Selecting a quality too high may result in stuttering or still image!".into(),
        )]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: [
            ("Speed", "Speed", "P1"),
            ("Balanced", "Balanced", "P3"),
            ("Quality", "Quality", "P5"),
        ]
        .into_iter()
        .map(|(key, val_amd, val_nv)| HigherOrderChoiceOption {
            display_name: key.into(),
            modifiers: [
                string_modifier(
                    "session_settings.video.encoder_config.nvenc.quality_preset.variant",
                    val_nv,
                ),
                string_modifier(
                    "session_settings.video.encoder_config.quality_preset.variant",
                    val_amd,
                ),
            ]
            .into_iter()
            .collect(),
            content: None,
        })
        .collect(),
        default_option_display_name: "Speed".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

pub fn foveation_preset_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Foveation preset".into(),
        strings: [(
            "help".into(),
            "Foveation affects pixelation on the edges of \
            the screen and significantly reduces codec latency. 
It is not recommended to fully disable it, as it may cause \
shutterring and high encode/decode latency!"
                .into(),
        )]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: FOVEATION_LEVELS
            .into_iter()
            .map(|(key, center_size, edge_ratio)| HigherOrderChoiceOption {
                display_name: key.into(),
                modifiers: foveation_modifiers(center_size, edge_ratio),
                content: None,
            })
            .collect(),
        default_option_display_name: "High".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

// The Basic mode row for the same setting: the three levels above plus an explicit "Off", so the
// foveated encoding can be disabled without switching to the Advanced mode. The values written to
// the session settings are identical to the "Foveation preset" row.
pub fn foveated_rendering_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Foveated Rendering".into(),
        strings: [(
            "help".into(),
            "Reduces resolution at the edges of the screen to improve performance. Set to Off for the sharpest image."
                .into(),
        )]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: std::iter::once(HigherOrderChoiceOption {
            display_name: "Off".into(),
            modifiers: vec![bool_modifier(&format!("{FOVEATION_PREFIX}.enabled"), false)],
            content: None,
        })
        .chain(FOVEATION_LEVELS.into_iter().map(
            |(level, center_size, edge_ratio)| HigherOrderChoiceOption {
                display_name: level.into(),
                modifiers: foveation_modifiers(center_size, edge_ratio),
                content: None,
            },
        ))
        .collect(),
        // Note: same as the session settings default, so that the reset button restores it.
        default_option_display_name: "High".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

// Client-side sharpening. Unlike the server-side color correction
// (session_settings.video.color_correction), this one runs on the headset GPU. It is still part of
// the "no live changes" rule: the whole `video` section is applied by restarting SteamVR, so the
// flag stays on and the row warns like every other image setting.
pub fn sharpening_schema() -> PresetSchemaNode {
    const PREFIX: &str = "session_settings.video.clientside_post_processing";

    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Sharpening".into(),
        strings: [(
            "help".into(),
            "Improves clarity of high contrast edges and counteracts blur.\n\
Useful when the input resolution is low compared to the headset display.\n\
Available on Quest and Pico headsets; like every image setting it is applied by restarting SteamVR.\n\
Enabling sharpening also enables the client-side post-processing pass as a whole, which includes hardware super sampling (flicker reduction)."
                .into(),
        )]
        .into_iter()
        .collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: ["Disabled", "Normal", "Quality"]
            .into_iter()
            .map(|mode| HigherOrderChoiceOption {
                display_name: mode.into(),
                modifiers: if mode == "Disabled" {
                    vec![bool_modifier(&format!("{PREFIX}.enabled"), false)]
                } else {
                    vec![
                        bool_modifier(&format!("{PREFIX}.enabled"), true),
                        string_modifier(&format!("{PREFIX}.content.sharpening.variant"), mode),
                    ]
                },
                content: None,
            })
            .collect(),
        default_option_display_name: "Disabled".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

#[cfg(target_os = "linux")]
pub fn game_audio_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Headset speaker".into(),
        strings: HashMap::new(),
        flags: HashSet::new(),
        options: [
            HigherOrderChoiceOption {
                display_name: "Disabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.audio.game_audio.enabled",
                    false,
                )],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "Enabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.audio.game_audio.enabled",
                    true,
                )],
                content: None,
            },
        ]
        .into_iter()
        .collect(),
        default_option_display_name: "Enabled".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

#[cfg(target_os = "linux")]
pub fn microphone_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Headset microphone".into(),
        strings: HashMap::new(),
        flags: HashSet::new(),
        options: [
            HigherOrderChoiceOption {
                display_name: "Disabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.audio.microphone.enabled",
                    false,
                )],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "Enabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.audio.microphone.enabled",
                    true,
                )],
                content: None,
            },
        ]
        .into_iter()
        .collect(),
        default_option_display_name: "Enabled".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn game_audio_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Headset speaker".into(),
        strings: [(
            "notice".into(),
            "You can change the default audio device from the system taskbar tray (bottom right)"
                .into(),
        )]
        .into_iter()
        .collect(),
        flags: HashSet::new(),
        options: vec![
            HigherOrderChoiceOption {
                display_name: "Disabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.audio.game_audio.enabled",
                    false,
                )],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "System Default".to_owned(),
                modifiers: vec![
                    bool_modifier("session_settings.audio.game_audio.enabled", true),
                    bool_modifier(
                        "session_settings.audio.game_audio.content.device.set",
                        false,
                    ),
                ],
                content: None,
            },
        ]
        .into_iter()
        .collect(),
        default_option_display_name: "System Default".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn microphone_schema() -> PresetSchemaNode {
    let mut microhone_options = vec![HigherOrderChoiceOption {
        display_name: "Disabled".to_owned(),
        modifiers: vec![bool_modifier(
            "session_settings.audio.microphone.enabled",
            false,
        )],
        content: None,
    }];

    if cfg!(windows) {
        for (key, display_name) in [
            ("Automatic", "Automatic"),
            ("VAC", "Virtual Audio Cable"),
            ("VBCable", "VB Cable"),
            ("VoiceMeeter", "VoiceMeeter"),
            ("VoiceMeeterAux", "VoiceMeeter Aux"),
            ("VoiceMeeterVaio3", "VoiceMeeter VAIO3"),
        ] {
            microhone_options.push(HigherOrderChoiceOption {
                display_name: display_name.into(),
                modifiers: vec![
                    bool_modifier("session_settings.audio.microphone.enabled", true),
                    string_modifier(
                        "session_settings.audio.microphone.content.devices.variant",
                        key,
                    ),
                ],
                content: None,
            })
        }
    }

    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Headset microphone".into(),
        strings: HashMap::new(),
        flags: HashSet::new(),
        options: microhone_options.into_iter().collect(),
        default_option_display_name: "Disabled".into(),
        gui: ChoiceControlType::Dropdown,
    })
}

pub fn hand_tracking_interaction_schema() -> PresetSchemaNode {
    const HELP: &str = r"Disabled: hands cannot emulate buttons. Useful for using Joy-Cons or other non-native controllers.
SteamVR Input 2.0: create separate SteamVR devices for hand tracking.
ALVR bindings: use ALVR hand tracking button bindings. Check the wiki for help.
";

    const PREFIX: &str = "session_settings.headset.controllers.content";

    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Hand tracking interaction".into(),
        strings: [("help".into(), HELP.into())].into_iter().collect(),
        flags: ["steamvr-restart".into()].into_iter().collect(),
        options: [
            HigherOrderChoiceOption {
                display_name: "Disabled".into(),
                modifiers: vec![
                    bool_modifier("session_settings.headset.controllers.enabled", true),
                    bool_modifier(
                        &format!("{PREFIX}.hand_skeleton.content.steamvr_input_2_0"),
                        false,
                    ),
                    bool_modifier(
                        &format!("{PREFIX}.hand_tracking_interaction.enabled"),
                        false,
                    ),
                ],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "SteamVR Input 2.0".into(),
                modifiers: vec![
                    bool_modifier("session_settings.headset.controllers.enabled", true),
                    bool_modifier(&format!("{PREFIX}.hand_skeleton.enabled"), true),
                    bool_modifier(
                        &format!("{PREFIX}.hand_skeleton.content.steamvr_input_2_0"),
                        true,
                    ),
                    bool_modifier(
                        &format!("{PREFIX}.hand_tracking_interaction.enabled"),
                        false,
                    ),
                ],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "ALVR bindings".into(),
                modifiers: vec![
                    bool_modifier("session_settings.headset.controllers.enabled", true),
                    bool_modifier(
                        &format!("{PREFIX}.hand_skeleton.content.steamvr_input_2_0"),
                        false,
                    ),
                    bool_modifier(&format!("{PREFIX}.hand_tracking_interaction.enabled"), true),
                ],
                content: None,
            },
        ]
        .into_iter()
        .collect(),
        default_option_display_name: "SteamVR Input 2.0".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

pub fn eye_face_tracking_schema() -> PresetSchemaNode {
    PresetSchemaNode::HigherOrderChoice(HigherOrderChoiceSchema {
        name: "Eye and face tracking".into(),
        strings: HashMap::new(),
        flags: HashSet::new(),
        options: [
            HigherOrderChoiceOption {
                display_name: "Disabled".into(),
                modifiers: vec![bool_modifier(
                    "session_settings.headset.face_tracking.enabled",
                    false,
                )],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "VRChat Eye OSC".into(),
                modifiers: vec![
                    bool_modifier("session_settings.headset.face_tracking.enabled", true),
                    bool_modifier(
                        "session_settings.headset.face_tracking.content.sink.social_presence.enabled",
                        true,
                    ),
                    string_modifier(
                        "session_settings.headset.face_tracking.content.sink.social_presence.content.variant",
                        "VrchatEyeOsc",
                    ),
                ],
                content: None,
            },
            HigherOrderChoiceOption {
                display_name: "VRCFaceTracking".into(),
                modifiers: vec![
                    bool_modifier("session_settings.headset.face_tracking.enabled", true),
                    bool_modifier(
                        "session_settings.headset.face_tracking.content.sink.social_presence.enabled",
                        true,
                    ),
                    string_modifier(
                        "session_settings.headset.face_tracking.content.sink.social_presence.content.variant",
                        "VrcFaceTracking",
                    ),
                ],
                content: None,
            },
        ]
        .into_iter()
        .collect(),
        default_option_display_name: "Disabled".into(),
        gui: ChoiceControlType::ButtonGroup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_paths(modifiers: &[PresetModifier]) -> Vec<&str> {
        modifiers
            .iter()
            .map(|modifier| modifier.target_path.as_str())
            .collect()
    }

    fn constant_bitrate(modifiers: &[PresetModifier]) -> u64 {
        modifiers
            .iter()
            .find_map(|modifier| {
                if modifier.target_path.ends_with("bitrate.mode.ConstantMbps") {
                    match &modifier.operation {
                        PresetModifierOperation::Assign(serde_json::Value::Number(number)) => {
                            number.as_u64()
                        }
                        PresetModifierOperation::Assign(_) => None,
                    }
                } else {
                    None
                }
            })
            .expect("every quality preset must set a constant bitrate")
    }

    fn quality_choice_schemas() -> [HigherOrderChoiceSchema; 2] {
        let PresetSchemaNode::ConnectionAwareChoice(choice) = quality_preset_schema() else {
            panic!("the quality preset must stay connection aware (Wi-Fi/USB)");
        };

        [choice.wifi, choice.usb]
    }

    // Regression test: a codec decided by a quality preset overrides the manual "Codec preset"
    // choice and made NVENC fail with "This GPU does not support H.265 encoding".
    #[test]
    fn quality_presets_never_change_the_codec() {
        for schema in quality_choice_schemas() {
            for option in &schema.options {
                for path in target_paths(&option.modifiers) {
                    assert!(
                        !path.contains("preferred_codec"),
                        "quality preset \"{}\" must not change the codec (found \"{path}\")",
                        option.display_name
                    );
                }
            }
        }
    }

    // The NVENC/AMF encoder preset is a hardware dependent choice as well, so the manual
    // "Encoder preset" row must stay authoritative too.
    #[test]
    fn quality_presets_never_change_the_encoder_preset() {
        for schema in quality_choice_schemas() {
            for option in &schema.options {
                for path in target_paths(&option.modifiers) {
                    assert!(
                        !path.contains("encoder_config"),
                        "quality preset \"{}\" must not change the encoder config (found \"{path}\")",
                        option.display_name
                    );
                }
            }
        }
    }

    #[test]
    fn quality_presets_set_resolution_fps_bitrate_and_foveation() {
        // The preset is allowed to change exactly those four settings.
        const REQUIRED_SUFFIXES: [&str; 5] = [
            "transcoding_view_resolution.Absolute.width",
            "emulated_headset_view_resolution.Absolute.width",
            "preferred_fps",
            "bitrate.mode.ConstantMbps",
            "foveated_encoding.content.center_size.content[0]",
        ];

        for schema in quality_choice_schemas() {
            for option in &schema.options {
                let paths = target_paths(&option.modifiers);

                for suffix in REQUIRED_SUFFIXES {
                    assert!(
                        paths.iter().any(|path| path.ends_with(suffix)),
                        "quality preset \"{}\" does not set \"{suffix}\"",
                        option.display_name
                    );
                }
            }
        }
    }

    fn foveated_rendering_options() -> Vec<HigherOrderChoiceOption> {
        let PresetSchemaNode::HigherOrderChoice(schema) = foveated_rendering_schema() else {
            panic!("the foveated rendering row must be a choice");
        };

        schema.options
    }

    #[test]
    fn foveated_rendering_offers_off_light_medium_and_high() {
        let options = foveated_rendering_options();

        let display_names: Vec<&str> = options
            .iter()
            .map(|option| option.display_name.as_str())
            .collect();
        assert_eq!(display_names, ["Off", "Light", "Medium", "High"]);

        // "Off" only disables the feature, so the levels above can be re-applied unchanged.
        let off = &options[0];
        assert_eq!(off.modifiers.len(), 1);
        assert!(off.modifiers[0].target_path.ends_with(".enabled"));
        assert!(matches!(
            off.modifiers[0].operation,
            PresetModifierOperation::Assign(serde_json::Value::Bool(false))
        ));

        for option in &options[1..] {
            let paths = target_paths(&option.modifiers);
            assert_eq!(
                paths.len(),
                5,
                "\"{}\" must set all foveation values",
                option.display_name
            );
            assert!(paths.iter().any(|path| path.ends_with(".enabled")));
            assert!(
                paths
                    .iter()
                    .any(|path| path.ends_with("center_size.content[0]"))
            );
            assert!(
                paths
                    .iter()
                    .any(|path| path.ends_with("edge_ratio.content[1]"))
            );
        }
    }

    // The Basic mode row must write exactly the same values as the Advanced mode row, otherwise
    // the same level would look different depending on the selected mode.
    #[test]
    fn foveated_rendering_levels_match_the_foveation_preset_row() {
        let PresetSchemaNode::HigherOrderChoice(preset_row) = foveation_preset_schema() else {
            panic!("the foveation preset row must be a choice");
        };

        let levels = &foveated_rendering_options()[1..];

        assert_eq!(levels.len(), preset_row.options.len());

        for (level, preset_level) in levels.iter().zip(&preset_row.options) {
            assert_eq!(level.display_name, preset_level.display_name);
            assert_eq!(
                serde_json::to_value(&level.modifiers).unwrap(),
                serde_json::to_value(&preset_level.modifiers).unwrap(),
                "level \"{}\" must write the same values as the foveation preset row",
                level.display_name
            );
        }
    }

    #[test]
    fn usb_quality_presets_use_higher_bitrate_than_wifi() {
        let [wifi, usb] = quality_choice_schemas();

        let usb_bitrates: HashMap<String, u64> = usb
            .options
            .iter()
            .map(|option| {
                (
                    option.display_name.clone(),
                    constant_bitrate(&option.modifiers),
                )
            })
            .collect();

        for option in &wifi.options {
            let wifi_bitrate = constant_bitrate(&option.modifiers);
            let usb_bitrate = usb_bitrates
                .get(&option.display_name)
                .unwrap_or_else(|| panic!("preset \"{}\" is missing for USB", option.display_name));

            assert!(
                usb_bitrate > &wifi_bitrate,
                "preset \"{}\": USB bitrate ({usb_bitrate} Mbps) should be higher than the Wi-Fi one ({wifi_bitrate} Mbps)",
                option.display_name
            );
        }
    }
}
