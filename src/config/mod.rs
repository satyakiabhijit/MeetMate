use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Hotkey identifier for global overlay actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HotkeyAction {
    ToggleVisibility,
    TogglePause,
    Clear,
    AnswerNow,
    PrevAnswer,
    NextAnswer,
    CopyAnswer,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleVisibility => "Show / Hide",
            Self::TogglePause => "Pause / Resume",
            Self::Clear => "Clear",
            Self::AnswerNow => "Answer Now",
            Self::PrevAnswer => "Prev Answer",
            Self::NextAnswer => "Next Answer",
            Self::CopyAnswer => "Copy Answer",
        }
    }
}

/// Definition of a global keyboard shortcut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub action: HotkeyAction,
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub key: char,
}

impl HotkeyBinding {
    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        parts.push(self.key.to_ascii_uppercase().to_string());
        parts.join("+")
    }

    pub fn win32_vk(&self) -> u32 {
        match self.key {
            '[' => 0xDB, // VK_OEM_4
            ']' => 0xDD, // VK_OEM_6
            other => other.to_ascii_uppercase() as u32,
        }
    }
}

/// Selectable free-tier answer generation provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnswerProvider {
    Google,
    Groq,
}

impl AnswerProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google Gemini",
            Self::Groq => "Groq",
        }
    }
}

/// Application configuration stored in `%APPDATA%\MeetMate\config.json` so non-secret
/// settings and context notes persist across restarts and app updates.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub overlay_opacity: f32,
    pub font_size: f32,
    pub default_width: f32,
    pub default_height: f32,
    pub stt_model: String,
    pub language_code: String,
    pub answer_provider: AnswerProvider,
    pub google_primary_model: String,
    pub google_backup_model: String,
    pub groq_primary_model: String,
    pub groq_backup_model: String,
    pub context_notes: String,
    pub speaker_confidence_threshold: f32,
    pub require_headphones: bool,
    pub headphones_override_confirmed: bool,
    pub show_in_taskbar: bool,
    pub prevent_focus_steal: bool,
    pub cursor_undetectable: bool,
    pub export_dir: Option<String>,
    pub hotkeys: Vec<HotkeyBinding>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            overlay_opacity: 0.92,
            font_size: 16.0,
            default_width: 760.0,
            default_height: 520.0,
            stt_model: "gemini-transcribe-live-1".to_string(),
            language_code: "en-US".to_string(),
            answer_provider: AnswerProvider::Google,
            google_primary_model: "gemini-3.5-flash-lite".to_string(),
            google_backup_model: "gemini-3.5-flash".to_string(),
            groq_primary_model: "llama-3.1-8b-instant".to_string(),
            groq_backup_model: "llama-3.3-70b-versatile".to_string(),
            context_notes: String::new(),
            speaker_confidence_threshold: 0.56,
            require_headphones: true,
            headphones_override_confirmed: false,
            show_in_taskbar: false,
            prevent_focus_steal: true,
            cursor_undetectable: true,
            export_dir: None,
            hotkeys: vec![
                HotkeyBinding {
                    action: HotkeyAction::ToggleVisibility,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: 'O',
                },
                HotkeyBinding {
                    action: HotkeyAction::TogglePause,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: 'P',
                },
                HotkeyBinding {
                    action: HotkeyAction::Clear,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: 'C',
                },
                HotkeyBinding {
                    action: HotkeyAction::AnswerNow,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: 'A',
                },
                HotkeyBinding {
                    action: HotkeyAction::PrevAnswer,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: '[',
                },
                HotkeyBinding {
                    action: HotkeyAction::NextAnswer,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: ']',
                },
                HotkeyBinding {
                    action: HotkeyAction::CopyAnswer,
                    alt: true,
                    ctrl: false,
                    shift: true,
                    key: 'Y',
                },
            ],
        }
    }
}

impl AppConfig {
    /// Persistent user config file path outside the installation folder (`%APPDATA%\MeetMate\config.json`).
    pub fn config_path() -> PathBuf {
        if let Some(appdata) = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .filter(|s| !s.is_empty())
        {
            return PathBuf::from(appdata).join("MeetMate").join("config.json");
        }
        PathBuf::from("meetmate_config.json")
    }

    fn legacy_config_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .filter(|s| !s.is_empty())
            .map(|dir| PathBuf::from(dir).join("MeetingCopilot").join("config.json"))
    }

    pub fn load() -> Self {
        let primary = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&primary)
            && let Ok(mut cfg) = serde_json::from_str::<Self>(&raw)
        {
            if (cfg.default_width - 520.0).abs() < 1.0 && (cfg.default_height - 440.0).abs() < 1.0
            {
                cfg.default_width = 760.0;
                cfg.default_height = 520.0;
            }
            return cfg;
        }
        if let Some(legacy) = Self::legacy_config_path()
            && let Ok(raw) = std::fs::read_to_string(&legacy)
            && let Ok(mut cfg) = serde_json::from_str::<Self>(&raw)
        {
            if (cfg.default_width - 520.0).abs() < 1.0 && (cfg.default_height - 440.0).abs() < 1.0
            {
                cfg.default_width = 760.0;
                cfg.default_height = 520.0;
            }
            let _ = cfg.save();
            return cfg;
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating MeetMate config folder: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing MeetMate settings: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)
            .map_err(|e| format!("Failed writing MeetMate settings: {e}"))?;
        std::fs::rename(&tmp, path)
            .or_else(|_| std::fs::copy(&tmp, path).map(|_| ()).inspect(|_| {
                let _ = std::fs::remove_file(&tmp);
            }))
            .map_err(|e| format!("Failed saving MeetMate settings: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_preserves_context_and_defaults_new_fields() {
        let mut cfg = AppConfig::default();
        cfg.context_notes = "Staff Rust & ML engineer with 7 years experience.".to_string();
        cfg.overlay_opacity = 0.72;
        cfg.speaker_confidence_threshold = 0.62;
        cfg.show_in_taskbar = true;

        let dir = std::env::temp_dir().join("meetmate_cfg_unit_test");
        let path = dir.join("config.json");
        cfg.save_to(&path).expect("save config");

        let raw = std::fs::read_to_string(&path).expect("read saved config");
        let loaded: AppConfig = serde_json::from_str(&raw).expect("deserialize config");
        assert_eq!(loaded.context_notes, cfg.context_notes);
        assert!((loaded.overlay_opacity - 0.72).abs() < 1e-6);
        assert!((loaded.speaker_confidence_threshold - 0.62).abs() < 1e-6);
        assert!(loaded.show_in_taskbar);

        // Partial older JSON from an earlier version still preserves context and fills defaults.
        let partial: AppConfig =
            serde_json::from_str(r#"{"context_notes":"Keep this across updates"}"#)
                .expect("partial deserialize");
        assert_eq!(partial.context_notes, "Keep this across updates");
        assert_eq!(partial.font_size, 16.0);
        assert!(!partial.show_in_taskbar);
        assert!(partial.prevent_focus_steal);
        assert!(partial.cursor_undetectable);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
