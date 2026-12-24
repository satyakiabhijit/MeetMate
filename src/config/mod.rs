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

/// Application configuration (expanded with persistence in Phase 5).
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub hotkeys: Vec<HotkeyBinding>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            overlay_opacity: 0.80,
            font_size: 14.0,
            default_width: 520.0,
            default_height: 440.0,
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
