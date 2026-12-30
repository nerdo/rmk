use std::collections::HashMap;

/// Resolved behavioral configuration.
pub struct Behavior {
    pub tri_layer: Option<[u8; 3]>,
    pub one_shot_timeout_ms: Option<u64>,
    pub one_shot_modifiers: Option<OneShot>,
    pub combos: Option<Combos>,
    pub macros: Option<Macros>,
    pub forks: Option<Forks>,
    pub morse: Option<Morse>,
    /// Time without a key press after which the keyboard no longer counts as typing.
    pub typing_pause_ms: u64,
    pub auto_mouse_layer: Vec<AutoMouseLayer>,
}

/// Default for `[behavior.typing] pause`, in milliseconds.
pub const DEFAULT_TYPING_PAUSE_MS: u64 = 250;

pub struct AutoMouseLayer {
    pub device_id: Option<u8>,
    pub target_layer: u8,
    pub timeout_ms: u64,
    pub threshold: u16,
    pub deactivate_on_key: bool,
    pub extra_mouse_keys: Vec<String>,
    pub reset_timeout_on_key: bool,
}

/// Default idle timeout (in milliseconds) for [`AutoMouseLayer`] when not specified in `keyboard.toml`.
pub const DEFAULT_AUTO_MOUSE_LAYER_TIMEOUT_MS: u64 = 500;

/// Default motion threshold for [`AutoMouseLayer`] when not specified.
pub const DEFAULT_AUTO_MOUSE_LAYER_THRESHOLD: u16 = 1;

/// Fallback for `auto_mouse_layer_max_num` when no `keyboard.toml` is loaded.
pub const DEFAULT_AUTO_MOUSE_LAYER_MAX_NUM: usize = 2;

pub struct OneShot {
    pub activate_on_keypress: Option<bool>,
    pub quick_release: Option<bool>,
}

pub struct Combos {
    pub combos: Vec<Combo>,
    pub timeout_ms: Option<u64>,
    pub prior_idle_time_ms: Option<u64>,
}

pub struct Combo {
    pub actions: Vec<String>,
    pub output: String,
    pub layer: Option<u8>,
    pub only_after_pause: bool,
}

pub struct Macros {
    pub macros: Vec<Macro>,
}

pub struct Macro {
    pub operations: Vec<MacroOperation>,
}

/// Resolved macro operation — all durations are plain milliseconds.
#[derive(Clone, Debug)]
pub enum MacroOperation {
    Tap { keycode: String },
    Down { keycode: String },
    Up { keycode: String },
    Delay { duration_ms: u64 },
    Text { text: String },
}

pub struct Forks {
    pub forks: Vec<Fork>,
}

pub struct Fork {
    pub trigger: String,
    pub negative_output: String,
    pub positive_output: String,
    pub match_any: Option<String>,
    pub match_none: Option<String>,
    pub kept_modifiers: Option<String>,
    pub bindable: bool,
}

pub struct Morse {
    pub enable_flow_tap: bool,
    pub prior_idle_time_ms: u64,
    pub default_profile: MorseProfile,
    pub profiles: HashMap<String, MorseProfile>,
    pub morses: Vec<MorseKey>,
}

#[derive(Clone)]
pub struct MorseProfile {
    pub enable_flow_tap: Option<bool>,
    pub unilateral_tap: Option<bool>,
    pub permissive_hold: Option<bool>,
    pub hold_on_other_press: Option<bool>,
    pub normal_mode: Option<bool>,
    pub hold_timeout_ms: Option<u64>,
    pub gap_timeout_ms: Option<u64>,
    pub quick_tap_timeout_ms: Option<u64>,
    pub press_before_resolved: Option<bool>,
    /// Set when the profile decides tap or hold from the typing state.
    pub typing: Option<TypingHold>,
    /// 0 when keys under this layer key never wait.
    pub leave_grace_ms: u16,
}

/// How a tap-hold key is decided from the typing state, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypingHold {
    pub hold_timeout_ms: u16,
    pub lead_ms: u16,
    pub overlap_ms: u16,
    pub pause_overlap_ms: u16,
}

pub struct MorseKey {
    pub profile: Option<String>,
    pub tap: Option<String>,
    pub hold: Option<String>,
    pub hold_after_tap: Option<String>,
    pub double_tap: Option<String>,
    pub tap_actions: Option<Vec<String>>,
    pub hold_actions: Option<Vec<String>>,
    pub morse_actions: Option<Vec<MorseActionPair>>,
}

pub struct MorseActionPair {
    pub pattern: String,
    pub action: String,
}

impl crate::KeyboardTomlConfig {
    /// Resolve behavioral configuration from TOML config.
    pub fn behavior(&self) -> Result<Behavior, String> {
        let toml_behavior = self.get_behavior_config()?;

        let tri_layer = toml_behavior.tri_layer.map(|t| [t.upper, t.lower, t.adjust]);

        let one_shot_timeout_ms = toml_behavior.one_shot.and_then(|o| o.timeout.map(|t| t.0));

        let one_shot_modifiers = toml_behavior.one_shot_modifiers.map(|o| OneShot {
            activate_on_keypress: o.activate_on_keypress,
            quick_release: o.quick_release,
        });

        let combos = toml_behavior.combo.map(|c| Combos {
            combos: c
                .combos
                .into_iter()
                .map(|combo| Combo {
                    actions: combo.actions,
                    output: combo.output,
                    layer: combo.layer,
                    only_after_pause: combo.only_after_pause.unwrap_or(false),
                })
                .collect(),
            timeout_ms: c.timeout.map(|t| t.0),
            prior_idle_time_ms: c.prior_idle_time.map(|t| t.0),
        });

        let macros = toml_behavior.macros.map(|m| Macros {
            macros: m
                .macros
                .into_iter()
                .map(|mc| Macro {
                    operations: mc.operations.into_iter().map(resolve_macro_operation).collect(),
                })
                .collect(),
        });

        let forks = toml_behavior.fork.map(|f| Forks {
            forks: f
                .forks
                .into_iter()
                .map(|fork| Fork {
                    trigger: fork.trigger,
                    negative_output: fork.negative_output,
                    positive_output: fork.positive_output,
                    match_any: fork.match_any,
                    match_none: fork.match_none,
                    kept_modifiers: fork.kept_modifiers,
                    bindable: fork.bindable.unwrap_or(false),
                })
                .collect(),
        });

        let morse = toml_behavior.morse.map(|m| -> Result<Morse, String> {
            let profiles = m
                .profiles
                .iter()
                .flatten()
                .map(|(name, p)| Ok((name.clone(), resolve_morse_profile(name, p)?)))
                .collect::<Result<HashMap<String, MorseProfile>, String>>()?;

            // Seeded rather than left `None` so the switch is stored and read
            // back over Rynk like the profile's other fields.
            let default_profile = MorseProfile {
                enable_flow_tap: Some(m.enable_flow_tap.unwrap_or(false)),
                unilateral_tap: m.unilateral_tap,
                permissive_hold: m.permissive_hold,
                hold_on_other_press: m.hold_on_other_press,
                normal_mode: m.normal_mode,
                hold_timeout_ms: Some(m.hold_timeout.as_ref().map(|t| t.0).unwrap_or(250)),
                gap_timeout_ms: Some(m.gap_timeout.as_ref().map(|t| t.0).unwrap_or(250)),
                quick_tap_timeout_ms: m.quick_tap_timeout.as_ref().map(|t| t.0),
                press_before_resolved: m.press_before_resolved,
                typing: None,
                leave_grace_ms: 0,
            };

            let morses = m
                .morses
                .unwrap_or_default()
                .into_iter()
                .map(|mk| MorseKey {
                    profile: mk.profile,
                    tap: mk.tap,
                    hold: mk.hold,
                    hold_after_tap: mk.hold_after_tap,
                    double_tap: mk.double_tap,
                    tap_actions: mk.tap_actions,
                    hold_actions: mk.hold_actions,
                    morse_actions: mk.morse_actions.map(|pairs| {
                        pairs
                            .into_iter()
                            .map(|p| MorseActionPair {
                                pattern: p.pattern,
                                action: p.action,
                            })
                            .collect()
                    }),
                })
                .collect();

            Ok(Morse {
                enable_flow_tap: m.enable_flow_tap.unwrap_or(false),
                prior_idle_time_ms: m.prior_idle_time.map(|t| t.0).unwrap_or(120),
                default_profile,
                profiles,
                morses,
            })
        });
        let morse = morse.transpose()?;

        if let Some(m) = &morse {
            for (i, key) in m.morses.iter().enumerate() {
                if let Some(name) = &key.profile
                    && m.profiles.get(name).is_some_and(|p| p.typing.is_some())
                {
                    return Err(format!(
                        "keyboard.toml: morse key {i} uses profile {name}, whose typing_hold_timeout works only on tap-hold keys such as MT and LT"
                    ));
                }
            }
        }

        // Named profiles are interned into the fixed-capacity morse profile
        // table; overflowing it would silently drop profiles at runtime.
        if let Some(m) = &morse
            && m.profiles.len() > self.rmk.morse_profile_max_num
        {
            return Err(format!(
                "behavior.morse.profiles defines {} profiles, but `[rmk] morse_profile_max_num` is {}. Raise it in keyboard.toml",
                m.profiles.len(),
                self.rmk.morse_profile_max_num
            ));
        }

        let auto_mouse_layer = toml_behavior
            .auto_mouse_layer
            .unwrap_or_default()
            .into_iter()
            .map(|a| AutoMouseLayer {
                device_id: a.device_id,
                target_layer: a.target_layer,
                timeout_ms: a.timeout.map(|t| t.0).unwrap_or(DEFAULT_AUTO_MOUSE_LAYER_TIMEOUT_MS),
                threshold: a.threshold.unwrap_or(DEFAULT_AUTO_MOUSE_LAYER_THRESHOLD),
                deactivate_on_key: a.deactivate_on_key.unwrap_or(false),
                extra_mouse_keys: a.extra_mouse_keys.unwrap_or_default(),
                reset_timeout_on_key: a.reset_timeout_on_key.unwrap_or(false),
            })
            .collect();

        Ok(Behavior {
            tri_layer,
            one_shot_timeout_ms,
            one_shot_modifiers,
            combos,
            macros,
            forks,
            morse,
            typing_pause_ms: toml_behavior
                .typing
                .and_then(|t| t.pause)
                .map_or(DEFAULT_TYPING_PAUSE_MS, |t| t.0),
            auto_mouse_layer,
        })
    }
}

fn resolve_macro_operation(op: crate::MacroOperation) -> MacroOperation {
    match op {
        crate::MacroOperation::Tap { keycode } => MacroOperation::Tap { keycode },
        crate::MacroOperation::Down { keycode } => MacroOperation::Down { keycode },
        crate::MacroOperation::Up { keycode } => MacroOperation::Up { keycode },
        crate::MacroOperation::Delay { duration } => MacroOperation::Delay {
            duration_ms: duration.0,
        },
        crate::MacroOperation::Text { text } => MacroOperation::Text { text },
    }
}

/// The longest time a typing setting may give, the same as the other morse times.
const TYPING_TIME_MAX_MS: u64 = 8191;

fn typing_time(profile: &str, setting: &str, time: &crate::DurationMillis) -> Result<u16, String> {
    if time.0 > TYPING_TIME_MAX_MS {
        return Err(format!(
            "keyboard.toml: behavior.morse.profiles.{profile}.{setting} is {} ms; the longest is {TYPING_TIME_MAX_MS} ms",
            time.0
        ));
    }
    Ok(time.0 as u16)
}

fn resolve_typing_hold(name: &str, p: &crate::MorseProfile) -> Result<Option<TypingHold>, String> {
    let extras = [
        ("typing_lead", &p.typing_lead, 100),
        ("typing_overlap", &p.typing_overlap, 40),
        ("pause_overlap", &p.pause_overlap, 20),
    ];
    let Some(hold_timeout) = &p.typing_hold_timeout else {
        return match extras.iter().find(|(_, time, _)| time.is_some()) {
            Some((setting, ..)) => Err(format!(
                "keyboard.toml: behavior.morse.profiles.{name} sets {setting} without typing_hold_timeout, so it would do nothing"
            )),
            None => Ok(None),
        };
    };
    let replaced = [
        ("enable_flow_tap", p.enable_flow_tap),
        ("unilateral_tap", p.unilateral_tap),
        ("permissive_hold", p.permissive_hold),
        ("hold_on_other_press", p.hold_on_other_press),
        ("normal_mode", p.normal_mode),
    ];
    if let Some((setting, _)) = replaced.iter().find(|(_, set)| set.is_some()) {
        return Err(format!(
            "keyboard.toml: behavior.morse.profiles.{name} sets {setting} beside typing_hold_timeout, which replaces it"
        ));
    }
    let [lead_ms, overlap_ms, pause_overlap_ms] = extras.map(|(setting, time, default)| match time {
        Some(time) => typing_time(name, setting, time),
        None => Ok(default),
    });
    Ok(Some(TypingHold {
        hold_timeout_ms: typing_time(name, "typing_hold_timeout", hold_timeout)?,
        lead_ms: lead_ms?,
        overlap_ms: overlap_ms?,
        pause_overlap_ms: pause_overlap_ms?,
    }))
}

fn resolve_morse_profile(name: &str, p: &crate::MorseProfile) -> Result<MorseProfile, String> {
    Ok(MorseProfile {
        enable_flow_tap: p.enable_flow_tap,
        unilateral_tap: p.unilateral_tap,
        permissive_hold: p.permissive_hold,
        hold_on_other_press: p.hold_on_other_press,
        normal_mode: p.normal_mode,
        hold_timeout_ms: p.hold_timeout.as_ref().map(|t| t.0),
        gap_timeout_ms: p.gap_timeout.as_ref().map(|t| t.0),
        quick_tap_timeout_ms: p.quick_tap_timeout.as_ref().map(|t| t.0),
        press_before_resolved: p.press_before_resolved,
        typing: resolve_typing_hold(name, p)?,
        leave_grace_ms: match &p.leave_grace {
            Some(time) => typing_time(name, "leave_grace", time)?,
            None => 0,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::TypingHold;
    use crate::KeyboardTomlConfig;

    #[test]
    fn morse_profiles_resolve_the_press_before_resolved_they_set() {
        let toml = r#"
[layout]
rows = 1
cols = 1
map = "(0,0)"

[keymap]
layers = 1

[[keymap.layer]]
keys = "A"

[behavior.morse]
press_before_resolved = true

[behavior.morse.profiles.on]
press_before_resolved = true

[behavior.morse.profiles.off]
press_before_resolved = false

[behavior.morse.profiles.inherit]
hold_timeout = "200ms"
"#;

        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rmk-config-press-before-resolved-{}-{}.toml",
            std::process::id(),
            unique
        ));

        fs::write(&path, toml).unwrap();
        let config = KeyboardTomlConfig::new_from_toml_path_with_event_defaults(&path);
        let _ = fs::remove_file(&path);

        let morse = config.behavior().unwrap().morse.unwrap();
        let resolved = [
            morse.default_profile.press_before_resolved,
            morse.profiles["on"].press_before_resolved,
            morse.profiles["off"].press_before_resolved,
            morse.profiles["inherit"].press_before_resolved,
        ];
        assert_eq!(resolved, [Some(true), Some(true), Some(false), None]);
    }

    #[test]
    fn morse_profile_enable_flow_tap_resolves_as_override() {
        let toml = r#"
[layout]
rows = 1
cols = 1
map = "(0,0)"

[keymap]
layers = 1

[[keymap.layer]]
keys = "A"

[behavior.morse]
enable_flow_tap = true

[behavior.morse.profiles.flow_on]
enable_flow_tap = true

[behavior.morse.profiles.flow_off]
enable_flow_tap = false

[behavior.morse.profiles.inherit]
hold_timeout = "200ms"
"#;

        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("rmk-config-flow-tap-{}-{}.toml", std::process::id(), unique));

        fs::write(&path, toml).unwrap();
        let config = KeyboardTomlConfig::new_from_toml_path_with_event_defaults(&path);
        let _ = fs::remove_file(&path);

        let behavior = config.behavior().unwrap();
        let morse = behavior.morse.unwrap();
        assert!(morse.enable_flow_tap);
        assert_eq!(morse.default_profile.enable_flow_tap, Some(true));
        assert_eq!(morse.profiles["flow_on"].enable_flow_tap, Some(true));
        assert_eq!(morse.profiles["flow_off"].enable_flow_tap, Some(false));
        assert_eq!(morse.profiles["inherit"].enable_flow_tap, None);
    }

    #[test]
    fn morse_profiles_overflowing_morse_profile_max_num_is_an_error() {
        let toml = r#"
[rmk]
morse_profile_max_num = 1

[layout]
rows = 1
cols = 1
map = "(0,0)"

[keymap]
layers = 1

[[keymap.layer]]
keys = "A"

[behavior.morse.profiles.p1]
hold_timeout = "200ms"

[behavior.morse.profiles.p2]
hold_timeout = "300ms"
"#;

        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rmk-config-profile-overflow-{}-{}.toml",
            std::process::id(),
            unique
        ));

        fs::write(&path, toml).unwrap();
        let config = KeyboardTomlConfig::new_from_toml_path_with_event_defaults(&path);
        let _ = fs::remove_file(&path);

        let err = match config.behavior() {
            Ok(_) => panic!("expected the profile-overflow error"),
            Err(e) => e,
        };
        assert!(err.contains("morse_profile_max_num"), "unexpected error: {err}");
    }

    /// One key, with `behavior` as the rest of the file.
    fn load(name: &str, behavior: &str) -> KeyboardTomlConfig {
        let toml = format!(
            "[layout]\nrows = 1\ncols = 1\nmap = \"(0,0)\"\n\n[keymap]\nlayers = 1\n\n[[keymap.layer]]\nkeys = \"A\"\n\n{behavior}"
        );
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("rmk-config-{name}-{}-{unique}.toml", std::process::id()));
        fs::write(&path, toml).unwrap();
        let config = std::panic::catch_unwind(|| KeyboardTomlConfig::new_from_toml_path_with_event_defaults(&path));
        let _ = fs::remove_file(&path);
        config.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    fn error(name: &str, behavior: &str) -> String {
        match load(name, behavior).behavior() {
            Ok(_) => "no error".to_string(),
            Err(e) => e,
        }
    }

    #[test]
    fn a_profile_resolves_the_typing_settings_it_sets() {
        let config = load(
            "typing-set",
            r#"
[behavior.morse.profiles]
hrm = { typing_hold_timeout = "250ms", typing_lead = "90ms", typing_overlap = "30ms", pause_overlap = "10ms" }
"#,
        );
        assert_eq!(
            config.behavior().unwrap().morse.unwrap().profiles["hrm"].typing,
            Some(TypingHold {
                hold_timeout_ms: 250,
                lead_ms: 90,
                overlap_ms: 30,
                pause_overlap_ms: 10
            })
        );
    }

    #[test]
    fn typing_settings_left_out_take_their_defaults() {
        let config = load(
            "typing-default",
            "[behavior.morse.profiles]\nhrm = { typing_hold_timeout = \"250ms\" }\n",
        );
        assert_eq!(
            config.behavior().unwrap().morse.unwrap().profiles["hrm"].typing,
            Some(TypingHold {
                hold_timeout_ms: 250,
                lead_ms: 100,
                overlap_ms: 40,
                pause_overlap_ms: 20
            })
        );
    }

    #[test]
    fn a_layer_key_profile_resolves_its_leave_grace() {
        let config = load(
            "leave-grace",
            "[behavior.morse.profiles]\ntd = { leave_grace = \"25ms\" }\n",
        );
        assert_eq!(
            config.behavior().unwrap().morse.unwrap().profiles["td"].leave_grace_ms,
            25
        );
    }

    #[test]
    fn the_typing_pause_resolves_to_the_time_set() {
        let config = load("pause-set", "[behavior.typing]\npause = \"300ms\"\n");
        assert_eq!(config.behavior().unwrap().typing_pause_ms, 300);
    }

    #[test]
    fn the_typing_pause_defaults_to_250_ms() {
        let config = load("pause-default", "");
        assert_eq!(config.behavior().unwrap().typing_pause_ms, 250);
    }

    #[test]
    fn a_combo_marked_only_after_pause_resolves_marked() {
        let config = load(
            "combo-mark",
            r#"
[behavior.combo]
combos = [{ actions = ["A", "B"], output = "C", only_after_pause = true }]
"#,
        );
        assert!(config.behavior().unwrap().combos.unwrap().combos[0].only_after_pause);
    }

    #[test]
    fn a_typing_setting_without_a_typing_hold_timeout_is_an_error() {
        let err = error(
            "typing-orphan",
            "[behavior.morse.profiles]\nhrm = { typing_lead = \"90ms\" }\n",
        );
        assert_eq!(
            err,
            "keyboard.toml: behavior.morse.profiles.hrm sets typing_lead without typing_hold_timeout, so it would do nothing"
        );
    }

    #[test]
    fn a_decision_mode_beside_a_typing_hold_timeout_is_an_error() {
        let err = error(
            "typing-mode",
            "[behavior.morse.profiles]\nhrm = { typing_hold_timeout = \"250ms\", permissive_hold = true }\n",
        );
        assert_eq!(
            err,
            "keyboard.toml: behavior.morse.profiles.hrm sets permissive_hold beside typing_hold_timeout, which replaces it"
        );
    }

    #[test]
    fn a_typing_time_too_long_to_store_is_an_error() {
        let err = error(
            "typing-long",
            "[behavior.morse.profiles]\nhrm = { typing_hold_timeout = \"70s\" }\n",
        );
        assert_eq!(
            err,
            "keyboard.toml: behavior.morse.profiles.hrm.typing_hold_timeout is 70000 ms; the longest is 8191 ms"
        );
    }

    #[test]
    fn a_morse_key_with_a_typing_profile_is_an_error() {
        let err = error(
            "typing-morse",
            r#"
[behavior.morse]
morses = [{ tap = "A", hold = "LShift", profile = "hrm" }]

[behavior.morse.profiles]
hrm = { typing_hold_timeout = "250ms" }
"#,
        );
        assert_eq!(
            err,
            "keyboard.toml: morse key 0 uses profile hrm, whose typing_hold_timeout works only on tap-hold keys such as MT and LT"
        );
    }

    #[test]
    fn a_hold_time_that_is_not_a_duration_names_the_setting_and_its_profile() {
        let toml = "[behavior.morse.profiles]\nhrm = { typing_hold_timeout = \"fast\" }\n";
        let panic = std::panic::catch_unwind(|| load("typing-fast", toml))
            .err()
            .expect("the file loaded");
        let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(
            message.contains("for key `behavior.morse.profiles.hrm.typing_hold_timeout`"),
            "unexpected error: {message}"
        );
    }
}
