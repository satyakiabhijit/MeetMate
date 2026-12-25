use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use eframe::egui::{
    self, CentralPanel, Color32, CornerRadius, CursorIcon, Frame, Margin, Pos2, Rect,
    ResizeDirection, RichText, Sense, Stroke, ViewportCommand, ViewportId, WindowLevel,
};
use tokio::sync::mpsc;

use crate::audio::{
    AudioChunk, AudioCommand, AudioEvent, AudioHandle, AudioSource, AudioStreamStatus,
    HeadphoneStatus, StreamState, classify_output_device_headphone_status,
};
use crate::brain;
use crate::brain::answer::{AnswerCommand, AnswerConfig, AnswerEvent, AnswerHandle, CodeBlock};
use crate::brain::llm::{ModelInfo, default_models};
use crate::brain::speaker::{
    MAX_CONFIDENCE_THRESHOLD, MIN_CONFIDENCE_THRESHOLD, SpeakerCommand, SpeakerEngineState,
    SpeakerEvent, SpeakerHandle, ThemSpeakerLabel,
};
use crate::brain::transcript::{Speaker, TranscriptStore};
use crate::config::{AnswerProvider, AppConfig, HotkeyAction};
use crate::platform;
use crate::platform::capture_guard::{CaptureGuardStatus, EXPECTED_AFFINITY};
use crate::platform::credentials::{self, ApiKeySlot};
use crate::platform::hotkeys::{HotkeyListener, HotkeyRegistrationStatus};
use crate::platform::updater::{self, CURRENT_VERSION, UpdateCheckOutcome, UpdateStatus};
use crate::stt::gemini_live::GeminiLiveSttProvider;
use crate::stt::{SttCommand, SttConfig, SttConnectionState, SttEvent, SttHandle};
use crate::ui::theme::{
    ANSWER_CARD_BG, ANSWER_CARD_PADDING, BUTTON_HOVER, BUTTON_RADIUS, CARD_BORDER, CARD_RADIUS,
    CODE_BLOCK_BG, CONTROL_SPACING, ERROR_RED, HeaderIcon, LISTENING_GREEN, ME_SPEAKER,
    OUTER_PADDING, PAUSED_AMBER, PILL_RADIUS, PRIMARY_ACCENT, QUESTION_STRIP_BG,
    QUESTION_STRIP_HEIGHT, SECTION_SPACING, SETTINGS_CARD_BG, SETTINGS_INPUT_BG,
    SETTINGS_SIDEBAR_BG, SETTINGS_WINDOW_BG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    THEM_SPEAKER, TOOLBAR_BG, TOOLBAR_HEIGHT, TRANSCRIPT_CARD_BG, TRANSCRIPT_CARD_PADDING,
    WINDOW_BG, WINDOW_RADIUS, accent_button, answer_gradient_button, configure_glass_visuals,
    configure_settings_visuals, icon_button, icon_button_active, install_windows_fonts,
    paint_brand_icon, paint_bullet_dot, paint_chat_icon, paint_outline_icon,
    paint_question_waveform, paint_resize_grip, paint_sparkle_icon, segmented_level_meter,
    settings_nav_button, toggle_switch, toolbar_pill_button, with_alpha,
};

const RESIZE_BORDER: f32 = 5.0;
const RESIZE_CORNER: f32 = 10.0;
const AFFINITY_RECHECK_INTERVAL: Duration = Duration::from_secs(2);
const PAUSE_TRIGGER_SILENCE: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, PartialEq, Eq)]
enum AnswerEntryStatus {
    Streaming,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone)]
struct AnswerEntry {
    request_id: u64,
    question: String,
    raw_text: String,
    summary: Option<String>,
    code_blocks: Vec<CodeBlock>,
    bullets: Vec<String>,
    model: Option<String>,
    first_word_ms: Option<u64>,
    created_at_label: String,
    status: AnswerEntryStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    AiContext,
    Audio,
    General,
}

struct SettingsBridge {
    settings_tab: SettingsTab,
    overlay_opacity: f32,
    font_size: f32,
    exclude_from_capture: bool,
    show_in_taskbar: bool,
    prevent_focus_steal: bool,
    cursor_undetectable: bool,
    gemini_key_draft: String,
    show_gemini_key: bool,
    show_gemini_key_guide: bool,
    groq_key_draft: String,
    show_groq_key: bool,
    show_groq_key_guide: bool,
    language_draft: String,
    answer_provider: AnswerProvider,
    google_primary_model: String,
    google_backup_model: String,
    groq_primary_model: String,
    groq_backup_model: String,
    context_notes_draft: String,
    google_models: Vec<ModelInfo>,
    groq_models: Vec<ModelInfo>,
    models_status: String,
    apply_ai_requested: bool,
    apply_ai_status: Option<Result<String, String>>,
    apply_ai_saved_at: Option<Instant>,
    test_gemini_requested: bool,
    test_groq_requested: bool,
    test_answer_requested: bool,
    gemini_testing: bool,
    groq_testing: bool,
    answer_testing: bool,
    gemini_test_status: Option<Result<String, String>>,
    groq_test_status: Option<Result<String, String>>,
    answer_test_status: Option<Result<String, String>>,
    refresh_models_requested: bool,
    close_requested: bool,
    start_wav_requested: bool,
    add_sample_requested: bool,
    paused: bool,
    them_status: AudioStreamStatus,
    me_status: AudioStreamStatus,
    them_stt_state: SttConnectionState,
    me_stt_state: SttConnectionState,
    stt_model: String,
    wav_remaining_secs: Option<f32>,
    last_wav_paths: Option<(String, String)>,
    speaker_confidence_threshold: f32,
    headphones_override_confirmed: bool,
    speaker_engine_state: SpeakerEngineState,
    known_speakers: Vec<(usize, String)>,
    rename_requests: Vec<(usize, String)>,
    reset_speakers_requested: bool,
    echo_suppressed_count: usize,
    export_session_requested: bool,
    export_picking: bool,
    last_export_path: Option<String>,
    update_status: UpdateStatus,
    check_update_requested: bool,
    one_click_update_requested: bool,
    capture_status: CaptureGuardStatus,
    hotkey_statuses: Vec<HotkeyRegistrationStatus>,
    reset_settings_requested: bool,
}

pub struct OverlayApp {
    config: AppConfig,
    config_dirty: bool,
    last_config_save: Instant,
    tokio_handle: tokio::runtime::Handle,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
    gemini_api_key: String,
    groq_api_key: String,
    root_hwnd: Option<isize>,
    visible: bool,
    paused: bool,
    paused_flag: Arc<AtomicBool>,
    show_settings: bool,
    settings_viewport_taskbar: bool,
    exclude_from_capture: bool,
    capture_status: CaptureGuardStatus,
    last_affinity_check: Instant,
    needs_affinity_recheck: bool,
    hotkey_rx: mpsc::Receiver<HotkeyAction>,
    _hotkey_listener: HotkeyListener,
    hotkey_statuses: Vec<HotkeyRegistrationStatus>,
    audio_handle: AudioHandle,
    stt_handle: SttHandle,
    answer_handle: AnswerHandle,
    speaker_handle: SpeakerHandle,
    speaker_engine_state: SpeakerEngineState,
    update_tx: mpsc::Sender<UpdateStatus>,
    update_rx: mpsc::Receiver<UpdateStatus>,
    update_status: UpdateStatus,
    export_tx: mpsc::Sender<Result<Option<std::path::PathBuf>, String>>,
    export_rx: mpsc::Receiver<Result<Option<std::path::PathBuf>, String>>,
    export_dialog_open: bool,
    screen_tx: mpsc::Sender<Result<String, String>>,
    screen_rx: mpsc::Receiver<Result<String, String>>,
    screen_capturing: bool,
    active_them_start_sample: Option<u64>,
    editing_turn_id: Option<u64>,
    inline_rename_draft: String,
    them_status: AudioStreamStatus,
    me_status: AudioStreamStatus,
    them_stt_state: SttConnectionState,
    me_stt_state: SttConnectionState,
    wav_remaining_secs: Option<f32>,
    last_wav_paths: Option<(String, String)>,
    last_export_path: Option<String>,
    transcript_store: TranscriptStore,
    recent_questions: Vec<(String, Instant)>,
    answer_history: Vec<AnswerEntry>,
    active_answer_idx: usize,
    google_models: Vec<ModelInfo>,
    groq_models: Vec<ModelInfo>,
    models_status: String,
    transient_notice: Option<String>,
    transcript_collapsed: bool,
    transcript_follow_bottom: bool,
    transcript_scroll_to_bottom: bool,
    last_transcript_offset_y: f32,
    last_transcript_max_offset: f32,
    qa_expanded: bool,
    show_more_menu: bool,
    copied_feedback_at: Option<Instant>,
    manual_drag_anchor: Option<(i32, i32, i32, i32)>,
    manual_resize_anchor: Option<(ResizeDirection, i32, i32, (i32, i32, i32, i32))>,
    settings_bridge: Arc<Mutex<SettingsBridge>>,
}

impl OverlayApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        tokio_handle: tokio::runtime::Handle,
        hotkey_tx: mpsc::Sender<HotkeyAction>,
        hotkey_rx: mpsc::Receiver<HotkeyAction>,
    ) -> Self {
        install_windows_fonts(&cc.egui_ctx);
        configure_glass_visuals(&cc.egui_ctx);

        let root_hwnd = match platform::extract_hwnd(cc) {
            Ok(hwnd) => {
                tracing::info!(hwnd = format_args!("0x{hwnd:X}"), "Captured root HWND");
                Some(hwnd)
            }
            Err(err) => {
                tracing::error!(error = %err, "Failed to extract root HWND on startup");
                None
            }
        };

        let known = root_hwnd
            .map(|h| vec![(h, "Main Overlay".to_string())])
            .unwrap_or_default();
        let capture_status = platform::capture_guard::enforce_and_verify(&known);
        if capture_status.all_protected {
            tracing::info!("WDA_EXCLUDEFROMCAPTURE applied and verified on startup");
        } else {
            tracing::error!(
                summary = ?capture_status.failure_summary,
                "Capture exclusion verification failed on startup"
            );
        }

        let hotkey_listener =
            HotkeyListener::start(config.hotkeys.clone(), hotkey_tx, cc.egui_ctx.clone());
        let hotkey_statuses = hotkey_listener.statuses.clone();

        let paused_flag = Arc::new(AtomicBool::new(true));
        let repaint_ctx = cc.egui_ctx.clone();
        let repaint_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            repaint_ctx.request_repaint();
        });

        let (them_stt_tx, them_stt_rx) = mpsc::channel::<AudioChunk>(64);
        let (me_stt_tx, me_stt_rx) = mpsc::channel::<AudioChunk>(64);
        let (them_speaker_tx, them_speaker_rx) = mpsc::channel::<AudioChunk>(128);

        let speaker_handle = SpeakerHandle::start(them_speaker_rx, Arc::clone(&repaint_cb));

        let audio_handle = AudioHandle::start(
            &tokio_handle,
            Arc::clone(&paused_flag),
            them_stt_tx,
            me_stt_tx,
            them_speaker_tx,
            Arc::clone(&repaint_cb),
        );

        let gemini_api_key =
            credentials::load_api_key(ApiKeySlot::Gemini, &["GEMINI_API_KEY", "GOOGLE_API_KEY"]);
        let groq_api_key = credentials::load_api_key(ApiKeySlot::Groq, &["GROQ_API_KEY"]);

        let initial_stt_cfg = if gemini_api_key.trim().is_empty() {
            None
        } else {
            Some(SttConfig {
                api_key: gemini_api_key.clone(),
                model: config.stt_model.clone(),
                language_code: Some(config.language_code.clone()),
            })
        };

        let stt_handle = SttHandle::start(
            &tokio_handle,
            Arc::new(GeminiLiveSttProvider),
            initial_stt_cfg,
            them_stt_rx,
            me_stt_rx,
            Arc::clone(&repaint_cb),
        );

        let answer_handle = AnswerHandle::start(
            &tokio_handle,
            AnswerConfig {
                provider: config.answer_provider,
                gemini_api_key: gemini_api_key.clone(),
                groq_api_key: groq_api_key.clone(),
                google_primary_model: config.google_primary_model.clone(),
                google_backup_model: config.google_backup_model.clone(),
                groq_primary_model: config.groq_primary_model.clone(),
                groq_backup_model: config.groq_backup_model.clone(),
                context_notes: config.context_notes.clone(),
            },
            Arc::clone(&repaint_cb),
        );

        let initial_stt_state = if gemini_api_key.trim().is_empty() {
            SttConnectionState::NoApiKey
        } else {
            SttConnectionState::Connecting
        };

        let them_status = AudioStreamStatus::initial(AudioSource::Them);
        let me_status = AudioStreamStatus::initial(AudioSource::Me);
        let google_models = default_models(AnswerProvider::Google);
        let groq_models = default_models(AnswerProvider::Groq);
        let models_status = "Ready (free models)".to_string();

        let initial_speaker_engine = SpeakerEngineState::InitError("Initializing...".to_string());
        let (update_tx, update_rx) = mpsc::channel::<UpdateStatus>(16);
        let (export_tx, export_rx) = mpsc::channel::<Result<Option<std::path::PathBuf>, String>>(4);
        let (screen_tx, screen_rx) = mpsc::channel::<Result<String, String>>(4);
        let initial_update_status = UpdateStatus::Idle;
        spawn_update_check(
            &tokio_handle,
            update_tx.clone(),
            Arc::clone(&repaint_cb),
            false,
        );

        let settings_bridge = Arc::new(Mutex::new(SettingsBridge {
            settings_tab: SettingsTab::General,
            overlay_opacity: config.overlay_opacity,
            font_size: config.font_size,
            exclude_from_capture: true,
            show_in_taskbar: config.show_in_taskbar,
            prevent_focus_steal: config.prevent_focus_steal,
            cursor_undetectable: config.cursor_undetectable,
            gemini_key_draft: gemini_api_key.clone(),
            show_gemini_key: false,
            show_gemini_key_guide: false,
            groq_key_draft: groq_api_key.clone(),
            show_groq_key: false,
            show_groq_key_guide: false,
            language_draft: config.language_code.clone(),
            answer_provider: config.answer_provider,
            google_primary_model: config.google_primary_model.clone(),
            google_backup_model: config.google_backup_model.clone(),
            groq_primary_model: config.groq_primary_model.clone(),
            groq_backup_model: config.groq_backup_model.clone(),
            context_notes_draft: config.context_notes.clone(),
            google_models: google_models.clone(),
            groq_models: groq_models.clone(),
            models_status: models_status.clone(),
            apply_ai_requested: false,
            apply_ai_status: None,
            apply_ai_saved_at: None,
            test_gemini_requested: false,
            test_groq_requested: false,
            test_answer_requested: false,
            gemini_testing: false,
            groq_testing: false,
            answer_testing: false,
            gemini_test_status: None,
            groq_test_status: None,
            answer_test_status: None,
            refresh_models_requested: false,
            close_requested: false,
            start_wav_requested: false,
            add_sample_requested: false,
            paused: true,
            them_status: them_status.clone(),
            me_status: me_status.clone(),
            them_stt_state: initial_stt_state.clone(),
            me_stt_state: initial_stt_state.clone(),
            stt_model: config.stt_model.clone(),
            wav_remaining_secs: None,
            last_wav_paths: None,
            speaker_confidence_threshold: config.speaker_confidence_threshold,
            headphones_override_confirmed: config.headphones_override_confirmed,
            speaker_engine_state: initial_speaker_engine.clone(),
            known_speakers: Vec::new(),
            rename_requests: Vec::new(),
            reset_speakers_requested: false,
            echo_suppressed_count: 0,
            export_session_requested: false,
            export_picking: false,
            last_export_path: None,
            update_status: initial_update_status.clone(),
            check_update_requested: false,
            one_click_update_requested: false,
            capture_status: capture_status.clone(),
            hotkey_statuses: hotkey_statuses.clone(),
            reset_settings_requested: false,
        }));

        let settings_viewport_taskbar = config.show_in_taskbar;

        Self {
            config,
            config_dirty: false,
            last_config_save: Instant::now(),
            tokio_handle,
            repaint_cb,
            gemini_api_key,
            groq_api_key,
            root_hwnd,
            visible: true,
            paused: true,
            paused_flag,
            show_settings: false,
            settings_viewport_taskbar,
            exclude_from_capture: true,
            capture_status,
            last_affinity_check: Instant::now(),
            needs_affinity_recheck: true,
            hotkey_rx,
            _hotkey_listener: hotkey_listener,
            hotkey_statuses,
            audio_handle,
            stt_handle,
            answer_handle,
            speaker_handle,
            speaker_engine_state: initial_speaker_engine,
            update_tx,
            update_rx,
            update_status: initial_update_status,
            export_tx,
            export_rx,
            export_dialog_open: false,
            screen_tx,
            screen_rx,
            screen_capturing: false,
            active_them_start_sample: None,
            editing_turn_id: None,
            inline_rename_draft: String::new(),
            them_status,
            me_status,
            them_stt_state: initial_stt_state.clone(),
            me_stt_state: initial_stt_state,
            wav_remaining_secs: None,
            last_wav_paths: None,
            last_export_path: None,
            transcript_store: TranscriptStore::new(),
            recent_questions: Vec::new(),
            answer_history: Vec::new(),
            active_answer_idx: 0,
            google_models,
            groq_models,
            models_status,
            transient_notice: None,
            transcript_collapsed: false,
            transcript_follow_bottom: true,
            transcript_scroll_to_bottom: false,
            last_transcript_offset_y: 0.0,
            last_transcript_max_offset: 0.0,
            qa_expanded: false,
            show_more_menu: false,
            copied_feedback_at: None,
            manual_drag_anchor: None,
            manual_resize_anchor: None,
            settings_bridge,
        }
    }

    fn refresh_capture_guard(&mut self, frame: &eframe::Frame) {
        if self.root_hwnd.is_none()
            && let Ok(hwnd) = platform::extract_hwnd(frame)
        {
            self.root_hwnd = Some(hwnd);
        }

        let known = self
            .root_hwnd
            .map(|h| vec![(h, "Main Overlay".to_string())])
            .unwrap_or_default();
        let status =
            platform::capture_guard::set_capture_exclusion(&known, self.exclude_from_capture);
        platform::capture_guard::set_taskbar_visibility(&known, self.config.show_in_taskbar);
        if let Some(hwnd) = self.root_hwnd {
            platform::capture_guard::set_no_activate_mode(
                hwnd,
                self.config.prevent_focus_steal && self.editing_turn_id.is_none(),
            );
        }

        if !status.all_protected && self.capture_status.all_protected {
            tracing::warn!(
                exclusion_enabled = self.exclude_from_capture,
                summary = ?status.failure_summary,
                "Overlay is not capture-excluded"
            );
        }
        self.capture_status = status;
        self.last_affinity_check = Instant::now();
        self.needs_affinity_recheck = false;
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.paused_flag.store(paused, Ordering::Release);
        tracing::info!(paused = self.paused, "Toggled pause state");
    }

    fn process_hotkeys(&mut self, ctx: &egui::Context) {
        while let Ok(action) = self.hotkey_rx.try_recv() {
            match action {
                HotkeyAction::ToggleVisibility => {
                    self.visible = !self.visible;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(self.visible));
                    if self.visible {
                        self.needs_affinity_recheck = true;
                    } else {
                        self.show_settings = false;
                    }
                    tracing::info!(visible = self.visible, "Toggled overlay visibility");
                }
                HotkeyAction::TogglePause => {
                    self.set_paused(!self.paused);
                }
                HotkeyAction::Clear => {
                    self.clear_content();
                }
                HotkeyAction::AnswerNow => {
                    self.trigger_answer_now();
                }
                HotkeyAction::PrevAnswer => {
                    self.prev_answer();
                }
                HotkeyAction::NextAnswer => {
                    self.next_answer();
                }
                HotkeyAction::CopyAnswer => {
                    self.copy_current_answer(ctx);
                }
            }
        }
    }

    fn trigger_answer_now(&mut self) {
        if let Some(line) = self.transcript_store.latest_them_line() {
            self.trigger_answer(line, true);
        } else {
            self.transient_notice = Some("No 'Them' line available to answer".to_string());
        }
    }

    fn trigger_answer(&mut self, question: String, force: bool) {
        let trimmed = question.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let now = Instant::now();
        self.recent_questions
            .retain(|(_, ts)| now.saturating_duration_since(*ts) <= brain::detector::DUPLICATE_WINDOW);

        if !force && brain::detector::is_duplicate_question(&trimmed, &self.recent_questions, now) {
            tracing::debug!("Ignored repeated question");
            return;
        }

        self.recent_questions
            .push((brain::detector::normalize_question(&trimmed), now));

        let transcript_2min = self.transcript_store.recent_two_minutes(now);
        let _ = self.answer_handle.cmd_tx.try_send(AnswerCommand::Ask {
            question: trimmed,
            transcript_2min,
        });
    }

    fn prev_answer(&mut self) {
        if !self.answer_history.is_empty() && self.active_answer_idx > 0 {
            self.active_answer_idx -= 1;
        }
    }

    fn next_answer(&mut self) {
        if self.active_answer_idx + 1 < self.answer_history.len() {
            self.active_answer_idx += 1;
        }
    }

    fn copy_current_answer(&mut self, ctx: &egui::Context) {
        if let Some(entry) = self.answer_history.get(self.active_answer_idx) {
            let mut body = format!("Q: {}\n\n", entry.question);
            if let Some(summary) = &entry.summary {
                body.push_str(summary);
                body.push('\n');
            }
            for block in &entry.code_blocks {
                body.push_str(&format!("\n```{}\n{}\n```\n", block.language, block.code));
            }
            for b in &entry.bullets {
                body.push_str(&format!("- {b}\n"));
            }
            ctx.copy_text(body.trim_end().to_string());
            self.copied_feedback_at = Some(Instant::now());
            self.transient_notice = Some("Copied answer to clipboard".to_string());
        }
    }

    fn process_audio_events(&mut self) {
        while let Ok(event) = self.audio_handle.event_rx.try_recv() {
            match event {
                AudioEvent::StreamStatus(st) => match st.source {
                    AudioSource::Them => self.them_status = st,
                    AudioSource::Me => self.me_status = st,
                },
                AudioEvent::WavProgress { remaining_secs } => {
                    self.wav_remaining_secs = Some(remaining_secs);
                    self.transient_notice = Some(format!("Saving 10s WAV ({remaining_secs:.1}s)..."));
                }
                AudioEvent::WavSaved {
                    them_path,
                    me_path,
                    them_samples,
                    me_samples,
                } => {
                    self.wav_remaining_secs = None;
                    self.last_wav_paths = Some((them_path, me_path));
                    self.transient_notice = Some(format!(
                        "Saved 10s WAV ({them_samples} / {me_samples} samples)"
                    ));
                }
                AudioEvent::WavError(err) => {
                    self.wav_remaining_secs = None;
                    self.transient_notice = Some(err);
                }
            }
        }
    }

    fn process_stt_events(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.transcript_store.prune(now);

        while let Ok(event) = self.stt_handle.event_rx.try_recv() {
            match event {
                SttEvent::Status { source, state } => match source {
                    AudioSource::Them => self.them_stt_state = state,
                    AudioSource::Me => self.me_stt_state = state,
                },
                SttEvent::Interim { source, text } => {
                    let speaker = Speaker::from(source);
                    if speaker == Speaker::Them && self.active_them_start_sample.is_none() {
                        self.active_them_start_sample =
                            Some(self.audio_handle.them_sample_count().saturating_sub(16_000));
                    }
                    self.transcript_store
                        .apply_interim(speaker, text, Instant::now());
                    if self.transcript_follow_bottom {
                        self.transcript_scroll_to_bottom = true;
                        ctx.request_repaint();
                    }
                }
                SttEvent::Final {
                    source,
                    text,
                    end_of_speech_delay_ms,
                } => {
                    let speaker = Speaker::from(source);
                    if let Some((turn_id, final_text)) =
                        self.transcript_store
                            .apply_final(speaker, text, Instant::now())
                    {
                        if self.transcript_follow_bottom {
                            self.transcript_scroll_to_bottom = true;
                            ctx.request_repaint();
                        }
                        if let Some(ms) = end_of_speech_delay_ms {
                            self.transient_notice =
                                Some(format!("{} final ({ms} ms)", source.label()));
                        }
                        if speaker == Speaker::Them {
                            let end_sample = self.audio_handle.them_sample_count();
                            let start_sample = self
                                .active_them_start_sample
                                .take()
                                .unwrap_or_else(|| end_sample.saturating_sub(56_000));
                            // Identify local speaker asynchronously without delaying live text or answers.
                            let _ = self.speaker_handle.cmd_tx.try_send(
                                SpeakerCommand::IdentifyTurn {
                                    turn_id,
                                    start_sample,
                                    end_sample,
                                    threshold: self.config.speaker_confidence_threshold,
                                },
                            );

                            if brain::detector::is_question(&final_text) {
                                self.trigger_answer(final_text, false);
                            }
                        }
                    } else if speaker == Speaker::Them {
                        self.active_them_start_sample = None;
                    }
                }
                SttEvent::SessionRotated { source } => {
                    self.transient_notice =
                        Some(format!("{} session rotated seamlessly", source.label()));
                }
                SttEvent::TestResult(res) => {
                    if let Ok(mut bridge) = self.settings_bridge.lock() {
                        bridge.gemini_testing = false;
                        bridge.gemini_test_status = Some(match res {
                            Ok((model, ms)) => {
                                Ok(format!("Connected to {model} ({ms} ms)"))
                            }
                            Err(err) => Err(err),
                        });
                    }
                }
            }
        }

        // Trigger on "Them" speaker pause without waiting for the next line.
        if !self.paused
            && let Some(interim) = self.transcript_store.active_them_interim().cloned()
            && brain::detector::is_question(&interim.text)
        {
            let audio_silent = self
                .audio_handle
                .them_silence_elapsed()
                .is_some_and(|d| d >= PAUSE_TRIGGER_SILENCE);
            let text_stalled = now.saturating_duration_since(interim.timestamp) >= PAUSE_TRIGGER_SILENCE;
            if audio_silent || text_stalled {
                self.trigger_answer(interim.text, false);
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
    }

    fn process_answer_events(&mut self) {
        while let Ok(event) = self.answer_handle.event_rx.try_recv() {
            match event {
                AnswerEvent::ModelsLoaded { provider, models } => {
                    if !models.is_empty() {
                        match provider {
                            AnswerProvider::Google => {
                                if !models.iter().any(|m| m.id == self.config.google_primary_model) {
                                    self.config.google_primary_model = models[0].id.clone();
                                }
                                if !models.iter().any(|m| m.id == self.config.google_backup_model)
                                    || self.config.google_backup_model
                                        == self.config.google_primary_model
                                {
                                    let backup = models
                                        .iter()
                                        .find(|m| m.id != self.config.google_primary_model)
                                        .unwrap_or(&models[0]);
                                    self.config.google_backup_model = backup.id.clone();
                                }
                                self.google_models = models;
                            }
                            AnswerProvider::Groq => {
                                if !models.iter().any(|m| m.id == self.config.groq_primary_model) {
                                    self.config.groq_primary_model = models[0].id.clone();
                                }
                                if !models.iter().any(|m| m.id == self.config.groq_backup_model)
                                    || self.config.groq_backup_model
                                        == self.config.groq_primary_model
                                {
                                    let backup = models
                                        .iter()
                                        .find(|m| m.id != self.config.groq_primary_model)
                                        .unwrap_or(&models[0]);
                                    self.config.groq_backup_model = backup.id.clone();
                                }
                                self.groq_models = models;
                            }
                        }
                        if let Ok(mut bridge) = self.settings_bridge.lock() {
                            bridge.google_primary_model = self.config.google_primary_model.clone();
                            bridge.google_backup_model = self.config.google_backup_model.clone();
                            bridge.groq_primary_model = self.config.groq_primary_model.clone();
                            bridge.groq_backup_model = self.config.groq_backup_model.clone();
                        }
                        self.push_answer_config();
                    }
                    self.models_status = format!(
                        "{} Google • {} Groq",
                        self.google_models.len(),
                        self.groq_models.len()
                    );
                }
                AnswerEvent::ModelsLoadError { provider, error } => {
                    self.models_status = format!("{} models: {error}", provider.label());
                }
                AnswerEvent::TestResult { provider, result } => {
                    if let Ok(mut bridge) = self.settings_bridge.lock() {
                        let formatted = match result {
                            Ok((summary, ms)) => Ok(format!("{summary} ({ms} ms)")),
                            Err(err) => Err(err),
                        };
                        if provider == AnswerProvider::Groq {
                            bridge.groq_testing = false;
                            bridge.groq_test_status = Some(formatted.clone());
                        }
                        if bridge.answer_testing {
                            bridge.answer_testing = false;
                            bridge.answer_test_status = Some(formatted);
                        }
                    }
                }
                AnswerEvent::Started {
                    request_id,
                    question,
                } => {
                    self.answer_history.push(AnswerEntry {
                        request_id,
                        question,
                        raw_text: String::new(),
                        summary: None,
                        code_blocks: Vec::new(),
                        bullets: Vec::new(),
                        model: None,
                        first_word_ms: None,
                        created_at_label: format_hhmm_time(),
                        status: AnswerEntryStatus::Streaming,
                    });
                    if self.answer_history.len() > 30 {
                        self.answer_history.remove(0);
                    }
                    self.active_answer_idx = self.answer_history.len().saturating_sub(1);
                }
                AnswerEvent::Delta {
                    request_id,
                    model,
                    first_word_ms,
                    text,
                } => {
                    if let Some(entry) = self
                        .answer_history
                        .iter_mut()
                        .rev()
                        .find(|e| e.request_id == request_id)
                    {
                        entry.model = Some(model);
                        entry.first_word_ms = Some(first_word_ms);
                        entry.raw_text.push_str(&text);
                        let parsed = brain::answer::parse_structured_answer(&entry.raw_text);
                        entry.summary = parsed.summary;
                        entry.code_blocks = parsed.code_blocks;
                        entry.bullets = parsed.bullets;
                    }
                }
                AnswerEvent::Completed {
                    request_id,
                    model,
                    first_word_ms,
                } => {
                    if let Some(entry) = self
                        .answer_history
                        .iter_mut()
                        .rev()
                        .find(|e| e.request_id == request_id)
                    {
                        entry.model = Some(model);
                        entry.first_word_ms = Some(first_word_ms);
                        let parsed = brain::answer::parse_structured_answer(&entry.raw_text);
                        entry.summary = parsed.summary;
                        entry.code_blocks = parsed.code_blocks;
                        entry.bullets = parsed.bullets;
                        entry.status = AnswerEntryStatus::Completed;
                    }
                }
                AnswerEvent::ModelFailover {
                    request_id,
                    failed_model,
                    reason,
                    next_model,
                } => {
                    self.transient_notice = Some(format!(
                        "{failed_model} failed ({reason}) -> trying {next_model}"
                    ));
                    if let Some(entry) = self
                        .answer_history
                        .iter_mut()
                        .rev()
                        .find(|e| e.request_id == request_id)
                    {
                        entry.model = Some(format!("Retrying {next_model}..."));
                    }
                }
                AnswerEvent::Failed { request_id, error }
                | AnswerEvent::AuthError { request_id, error } => {
                    if let Some(entry) = self
                        .answer_history
                        .iter_mut()
                        .rev()
                        .find(|e| e.request_id == request_id)
                    {
                        entry.status = AnswerEntryStatus::Failed(error);
                    }
                }
            }
        }
    }

    fn is_listening(&self) -> bool {
        !self.paused
            && (self.them_status.state == StreamState::Listening
                || self.me_status.state == StreamState::Listening)
    }

    fn stt_warning_banner(&self) -> Option<(String, bool)> {
        for (label, state) in [
            ("Them", &self.them_stt_state),
            ("Me", &self.me_stt_state),
        ] {
            if let SttConnectionState::AuthError(msg) = state {
                return Some((
                    format!("{label} STT auth error — check Gemini API key in Settings ({msg})"),
                    true,
                ));
            }
        }
        for (label, state) in [
            ("Them", &self.them_stt_state),
            ("Me", &self.me_stt_state),
        ] {
            if let SttConnectionState::RateLimited(msg) = state {
                return Some((format!("{label} STT rate limit hit — {msg}"), false));
            }
        }
        None
    }

    fn process_speaker_events(&mut self) {
        while let Ok(event) = self.speaker_handle.event_rx.try_recv() {
            match event {
                SpeakerEvent::EngineStatus(state) => {
                    self.speaker_engine_state = state;
                }
                SpeakerEvent::TurnIdentified { turn_id, label } => {
                    self.transcript_store.apply_speaker_label(turn_id, label);
                }
            }
        }
    }

    fn process_update_events(&mut self, ctx: &egui::Context) {
        while let Ok(st) = self.update_rx.try_recv() {
            let should_exit = matches!(st, UpdateStatus::Installing(_));
            self.update_status = st;
            if should_exit {
                let _ = self.config.save();
                let _ = self
                    .speaker_handle
                    .cmd_tx
                    .try_send(SpeakerCommand::ResetMeeting);
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn clear_content(&mut self) {
        self.transcript_store.clear();
        self.transcript_follow_bottom = true;
        self.transcript_scroll_to_bottom = true;
        self.last_transcript_offset_y = 0.0;
        self.last_transcript_max_offset = 0.0;
        self.recent_questions.clear();
        self.answer_history.clear();
        self.active_answer_idx = 0;
        self.active_them_start_sample = None;
        self.editing_turn_id = None;
        self.inline_rename_draft.clear();
        self.transient_notice = None;
        let _ = self.answer_handle.cmd_tx.try_send(AnswerCommand::Cancel);
        let _ = self
            .speaker_handle
            .cmd_tx
            .try_send(SpeakerCommand::ResetMeeting);
        tracing::info!("Cleared overlay content, cancelled answers, and deleted voice embeddings");
    }

    fn export_interview_session(&mut self, ctx: &egui::Context) {
        if self.export_dialog_open {
            return;
        }
        let items: Vec<_> = self.transcript_store.items().iter().cloned().collect();
        if items.is_empty() && self.answer_history.is_empty() {
            self.transient_notice = Some("Nothing to export yet".to_string());
            return;
        }
        let timestamp = format_local_timestamp();
        let md = format_session_markdown(
            &timestamp,
            &self.config,
            &self.transcript_store,
            &items,
            &self.answer_history,
        );
        let default_dir = self
            .config
            .export_dir
            .as_deref()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(export_output_dir);
        let default_name = format!("MeetMate_Session_{timestamp}.md");

        self.export_dialog_open = true;
        if let Ok(mut bridge) = self.settings_bridge.lock() {
            bridge.export_picking = true;
        }
        // Temporarily lower AlwaysOnTop so the native Windows Save As dialog opens in front.
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
        self.transient_notice = Some("Choose where to save session export...".to_string());

        let tx = self.export_tx.clone();
        let repaint = Arc::clone(&self.repaint_cb);
        std::thread::Builder::new()
            .name("meetmate-export-dialog".to_string())
            .spawn(move || {
                let res = match platform::file_dialog::pick_export_markdown_path(
                    &default_dir,
                    &default_name,
                ) {
                    Ok(Some(chosen)) => write_session_export_to_path(&md, &chosen).map(Some),
                    Ok(None) => Ok(None),
                    Err(e) => Err(e),
                };
                let _ = tx.try_send(res);
                repaint();
            })
            .ok();
    }

    fn process_export_events(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.export_rx.try_recv() {
            self.export_dialog_open = false;
            if let Ok(mut bridge) = self.settings_bridge.lock() {
                bridge.export_picking = false;
            }
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));

            match res {
                Ok(Some(path)) => {
                    if let Some(parent) = path.parent() {
                        self.config.export_dir = Some(parent.display().to_string());
                        self.config_dirty = true;
                    }
                    let saved_path = path.display().to_string();
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("session.md")
                        .to_string();
                    self.last_export_path = Some(saved_path.clone());
                    self.transient_notice = Some(format!("Exported session: {fname}"));
                    tracing::info!(path = %saved_path, "Exported interview session Markdown");
                }
                Ok(None) => {
                    self.transient_notice = Some("Export cancelled".to_string());
                }
                Err(err) => {
                    self.transient_notice = Some(err);
                }
            }
        }
    }

    fn sync_settings_bridge(&mut self, ctx: &egui::Context) {
        let mut pending_sample_q: Option<String> = None;
        let mut pending_export = false;
        let mut flush_config_now = false;

        if let Ok(mut bridge) = self.settings_bridge.lock() {
            if (bridge.overlay_opacity - self.config.overlay_opacity).abs() > 0.001 {
                self.config.overlay_opacity = bridge.overlay_opacity;
                self.config_dirty = true;
            }
            if (bridge.font_size - self.config.font_size).abs() > 0.01 {
                self.config.font_size = bridge.font_size;
                self.config_dirty = true;
            }
            let clamped_thr = bridge
                .speaker_confidence_threshold
                .clamp(MIN_CONFIDENCE_THRESHOLD, MAX_CONFIDENCE_THRESHOLD);
            if (clamped_thr - self.config.speaker_confidence_threshold).abs() > 0.001 {
                self.config.speaker_confidence_threshold = clamped_thr;
                self.config_dirty = true;
            }
            if bridge.headphones_override_confirmed != self.config.headphones_override_confirmed {
                self.config.headphones_override_confirmed = bridge.headphones_override_confirmed;
                self.config_dirty = true;
            }
            if bridge.context_notes_draft != self.config.context_notes {
                self.config.context_notes = bridge.context_notes_draft.clone();
                self.config_dirty = true;
                self.push_answer_config();
            }
            if bridge.language_draft.trim() != self.config.language_code {
                self.config.language_code = bridge.language_draft.trim().to_string();
                self.config_dirty = true;
            }
            for (speaker_id, new_name) in bridge.rename_requests.drain(..) {
                self.transcript_store.rename_speaker(speaker_id, &new_name);
            }
            if bridge.reset_speakers_requested {
                bridge.reset_speakers_requested = false;
                let _ = self
                    .speaker_handle
                    .cmd_tx
                    .try_send(SpeakerCommand::ResetMeeting);
                self.transcript_store.clear();
                self.active_them_start_sample = None;
                self.editing_turn_id = None;
                self.transient_notice = Some("Ended meeting & deleted voice embeddings".to_string());
            }
            if bridge.answer_provider != self.config.answer_provider {
                self.config.answer_provider = bridge.answer_provider;
                self.config_dirty = true;
                self.push_answer_config();
            }
            if !bridge.google_primary_model.is_empty()
                && bridge.google_primary_model != self.config.google_primary_model
            {
                self.config.google_primary_model = bridge.google_primary_model.clone();
                self.config_dirty = true;
                self.push_answer_config();
            }
            if !bridge.google_backup_model.is_empty()
                && bridge.google_backup_model != self.config.google_backup_model
            {
                self.config.google_backup_model = bridge.google_backup_model.clone();
                self.config_dirty = true;
                self.push_answer_config();
            }
            if !bridge.groq_primary_model.is_empty()
                && bridge.groq_primary_model != self.config.groq_primary_model
            {
                self.config.groq_primary_model = bridge.groq_primary_model.clone();
                self.config_dirty = true;
                self.push_answer_config();
            }
            if !bridge.groq_backup_model.is_empty()
                && bridge.groq_backup_model != self.config.groq_backup_model
            {
                self.config.groq_backup_model = bridge.groq_backup_model.clone();
                self.config_dirty = true;
                self.push_answer_config();
            }
            if self.exclude_from_capture != bridge.exclude_from_capture {
                self.exclude_from_capture = bridge.exclude_from_capture;
                self.needs_affinity_recheck = true;
            }
            if bridge.show_in_taskbar != self.config.show_in_taskbar {
                self.config.show_in_taskbar = bridge.show_in_taskbar;
                self.config_dirty = true;
                self.needs_affinity_recheck = true;
            }
            if bridge.prevent_focus_steal != self.config.prevent_focus_steal {
                self.config.prevent_focus_steal = bridge.prevent_focus_steal;
                self.config_dirty = true;
                self.needs_affinity_recheck = true;
            }
            if bridge.cursor_undetectable != self.config.cursor_undetectable {
                self.config.cursor_undetectable = bridge.cursor_undetectable;
                self.config_dirty = true;
            }
            if bridge.refresh_models_requested {
                bridge.refresh_models_requested = false;
                let _ = self
                    .answer_handle
                    .cmd_tx
                    .try_send(AnswerCommand::RefreshModels);
            }
            if bridge.test_gemini_requested {
                bridge.test_gemini_requested = false;
                let lang = bridge.language_draft.trim().to_string();
                let _ = self
                    .stt_handle
                    .cmd_tx
                    .try_send(SttCommand::TestConnection(SttConfig {
                        api_key: bridge.gemini_key_draft.trim().to_string(),
                        model: self.config.stt_model.clone(),
                        language_code: if lang.is_empty() { None } else { Some(lang) },
                    }));
            }
            if bridge.test_groq_requested {
                bridge.test_groq_requested = false;
                let _ = self
                    .answer_handle
                    .cmd_tx
                    .try_send(AnswerCommand::TestConnection {
                        provider: AnswerProvider::Groq,
                        api_key: bridge.groq_key_draft.trim().to_string(),
                        primary_model: bridge.groq_primary_model.clone(),
                        backup_model: bridge.groq_backup_model.clone(),
                    });
            }
            if bridge.test_answer_requested {
                bridge.test_answer_requested = false;
                let (api_key, primary_model, backup_model) = match bridge.answer_provider {
                    AnswerProvider::Google => (
                        bridge.gemini_key_draft.trim().to_string(),
                        bridge.google_primary_model.clone(),
                        bridge.google_backup_model.clone(),
                    ),
                    AnswerProvider::Groq => (
                        bridge.groq_key_draft.trim().to_string(),
                        bridge.groq_primary_model.clone(),
                        bridge.groq_backup_model.clone(),
                    ),
                };
                let _ = self
                    .answer_handle
                    .cmd_tx
                    .try_send(AnswerCommand::TestConnection {
                        provider: bridge.answer_provider,
                        api_key,
                        primary_model,
                        backup_model,
                    });
            }
            if bridge.apply_ai_requested {
                bridge.apply_ai_requested = false;
                let new_gemini = bridge.gemini_key_draft.trim().to_string();
                let new_groq = bridge.groq_key_draft.trim().to_string();
                let new_lang = bridge.language_draft.trim().to_string();
                let new_stt_model = if bridge.stt_model.trim().is_empty() {
                    self.config.stt_model.clone()
                } else {
                    bridge.stt_model.trim().to_string()
                };

                if new_gemini != self.gemini_api_key
                    || new_lang != self.config.language_code
                    || new_stt_model != self.config.stt_model
                {
                    self.gemini_api_key = new_gemini;
                    self.config.language_code = new_lang;
                    self.config.stt_model = new_stt_model;
                    let new_stt_cfg = if self.gemini_api_key.is_empty() {
                        None
                    } else {
                        Some(SttConfig {
                            api_key: self.gemini_api_key.clone(),
                            model: self.config.stt_model.clone(),
                            language_code: if self.config.language_code.is_empty() {
                                None
                            } else {
                                Some(self.config.language_code.clone())
                            },
                        })
                    };
                    let _ = self
                        .stt_handle
                        .cmd_tx
                        .try_send(SttCommand::UpdateConfig(new_stt_cfg));
                }

                self.groq_api_key = new_groq;
                self.config.answer_provider = bridge.answer_provider;
                self.config.context_notes = bridge.context_notes_draft.clone();

                let save_gemini_res =
                    credentials::save_api_key(ApiKeySlot::Gemini, &self.gemini_api_key);
                let save_groq_res =
                    credentials::save_api_key(ApiKeySlot::Groq, &self.groq_api_key);
                let save_cfg_res = self.config.save();
                self.config_dirty = false;
                self.last_config_save = Instant::now();

                self.push_answer_config();

                match (save_gemini_res, save_groq_res, save_cfg_res) {
                    (Ok(()), Ok(()), Ok(())) => {
                        bridge.apply_ai_status =
                            Some(Ok("Saved — API keys & context applied.".to_string()));
                        bridge.apply_ai_saved_at = Some(Instant::now());
                        self.transient_notice =
                            Some("Saved API keys & context (persists across updates)".to_string());
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                        bridge.apply_ai_status = Some(Err(e.clone()));
                        bridge.apply_ai_saved_at = None;
                        self.transient_notice = Some(e);
                    }
                }
                (self.repaint_cb)();
            }
            if bridge.check_update_requested {
                bridge.check_update_requested = false;
                self.update_status = UpdateStatus::Checking;
                spawn_update_check(
                    &self.tokio_handle,
                    self.update_tx.clone(),
                    Arc::clone(&self.repaint_cb),
                    false,
                );
            }
            if bridge.one_click_update_requested {
                bridge.one_click_update_requested = false;
                let known_release = match &self.update_status {
                    UpdateStatus::Available(info) => Some(info.clone()),
                    _ => None,
                };
                if let Some(info) = known_release {
                    self.update_status = UpdateStatus::Downloading {
                        tag: info.tag_name.clone(),
                        downloaded: 0,
                        total: info.asset.size,
                    };
                    spawn_one_click_install(
                        &self.tokio_handle,
                        info,
                        self.update_tx.clone(),
                        Arc::clone(&self.repaint_cb),
                    );
                } else {
                    self.update_status = UpdateStatus::Checking;
                    spawn_update_check(
                        &self.tokio_handle,
                        self.update_tx.clone(),
                        Arc::clone(&self.repaint_cb),
                        true,
                    );
                }
            }
            if bridge.close_requested {
                bridge.close_requested = false;
                self.show_settings = false;
                flush_config_now = true;
            }
            if bridge.reset_settings_requested {
                bridge.reset_settings_requested = false;
                let preserved_context = self.config.context_notes.clone();
                let mut defaults = AppConfig::default();
                defaults.context_notes = preserved_context;
                self.config = defaults;
                self.exclude_from_capture = true;
                self.needs_affinity_recheck = true;
                self.config_dirty = true;
                flush_config_now = true;
                bridge.overlay_opacity = self.config.overlay_opacity;
                bridge.font_size = self.config.font_size;
                bridge.exclude_from_capture = true;
                bridge.show_in_taskbar = self.config.show_in_taskbar;
                bridge.prevent_focus_steal = self.config.prevent_focus_steal;
                bridge.cursor_undetectable = self.config.cursor_undetectable;
                bridge.language_draft = self.config.language_code.clone();
                bridge.answer_provider = self.config.answer_provider;
                bridge.google_primary_model = self.config.google_primary_model.clone();
                bridge.google_backup_model = self.config.google_backup_model.clone();
                bridge.groq_primary_model = self.config.groq_primary_model.clone();
                bridge.groq_backup_model = self.config.groq_backup_model.clone();
                bridge.speaker_confidence_threshold = self.config.speaker_confidence_threshold;
                bridge.headphones_override_confirmed = self.config.headphones_override_confirmed;
                self.push_answer_config();
                self.transient_notice = Some("Reset settings to defaults".to_string());
            }
            if bridge.export_session_requested {
                bridge.export_session_requested = false;
                pending_export = true;
            }
            if bridge.start_wav_requested {
                bridge.start_wav_requested = false;
                if self
                    .audio_handle
                    .cmd_tx
                    .try_send(AudioCommand::StartDebugWavCapture)
                    .is_ok()
                {
                    self.wav_remaining_secs = Some(10.0);
                    self.transient_notice = Some("Saving 10s WAV (10.0s)...".to_string());
                }
            }
            if bridge.add_sample_requested {
                bridge.add_sample_requested = false;
                let sample_q = "Can you walk me through our Q1 rollout plan?".to_string();
                self.transcript_store
                    .push_final(Speaker::Them, sample_q.clone(), true);
                self.transcript_store.push_final(
                    Speaker::Them,
                    "and what dependencies are still open?".to_string(),
                    false,
                );
                pending_sample_q = Some(sample_q);
            }

            bridge.paused = self.paused;
            bridge.them_status = self.them_status.clone();
            bridge.me_status = self.me_status.clone();
            bridge.them_stt_state = self.them_stt_state.clone();
            bridge.me_stt_state = self.me_stt_state.clone();
            bridge.google_models = self.google_models.clone();
            bridge.groq_models = self.groq_models.clone();
            bridge.models_status = self.models_status.clone();
            bridge.wav_remaining_secs = self.wav_remaining_secs;
            bridge.last_wav_paths = self.last_wav_paths.clone();
            bridge.last_export_path = self.last_export_path.clone();
            bridge.speaker_engine_state = self.speaker_engine_state.clone();
            bridge.known_speakers = self.transcript_store.known_speakers();
            bridge.echo_suppressed_count = self.transcript_store.echo_suppressed_count;
            bridge.update_status = self.update_status.clone();
            bridge.capture_status = self.capture_status.clone();
            bridge.hotkey_statuses = self.hotkey_statuses.clone();
        }

        if pending_export {
            self.export_interview_session(ctx);
            if let Ok(mut bridge) = self.settings_bridge.lock() {
                bridge.last_export_path = self.last_export_path.clone();
            }
        }
        if let Some(q) = pending_sample_q {
            self.trigger_answer(q, true);
        }

        if self.config_dirty
            && (flush_config_now || self.last_config_save.elapsed() >= Duration::from_secs(2))
        {
            if let Err(err) = self.config.save() {
                tracing::warn!(error = %err, "Failed auto-saving MeetMate config");
            } else {
                self.config_dirty = false;
                self.last_config_save = Instant::now();
            }
        }
    }

    fn push_answer_config(&self) {
        let _ = self
            .answer_handle
            .cmd_tx
            .try_send(AnswerCommand::UpdateConfig(AnswerConfig {
                provider: self.config.answer_provider,
                gemini_api_key: self.gemini_api_key.clone(),
                groq_api_key: self.groq_api_key.clone(),
                google_primary_model: self.config.google_primary_model.clone(),
                google_backup_model: self.config.google_backup_model.clone(),
                groq_primary_model: self.config.groq_primary_model.clone(),
                groq_backup_model: self.config.groq_backup_model.clone(),
                context_notes: self.config.context_notes.clone(),
            }));
    }

    fn hotkey_label(&self, action: HotkeyAction) -> String {
        self.config
            .hotkeys
            .iter()
            .find(|b| b.action == action)
            .map(|b| b.display())
            .unwrap_or_else(|| "Unbound".to_string())
    }

    fn start_window_drag(&mut self, ctx: &egui::Context) {
        if let Some(hwnd) = self.root_hwnd
            && let Some(((cx, cy), (l, t, _, _))) =
                platform::capture_guard::cursor_and_window_rect(hwnd)
        {
            self.manual_drag_anchor = Some((cx, cy, l, t));
            self.manual_resize_anchor = None;
            ctx.request_repaint();
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }

    fn start_window_resize(&mut self, ctx: &egui::Context, dir: ResizeDirection) {
        if let Some(hwnd) = self.root_hwnd
            && let Some(((cx, cy), rect)) = platform::capture_guard::cursor_and_window_rect(hwnd)
        {
            self.manual_resize_anchor = Some((dir, cx, cy, rect));
            self.manual_drag_anchor = None;
            ctx.request_repaint();
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

impl eframe::App for OverlayApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.process_hotkeys(ctx);
        self.process_audio_events();
        self.process_stt_events(ctx);
        self.process_speaker_events();
        self.process_update_events(ctx);
        self.process_export_events(ctx);
        self.process_screen_events();
        self.process_answer_events();
        self.sync_settings_bridge(ctx);

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Comma)) {
            self.show_settings = !self.show_settings;
            self.needs_affinity_recheck = true;
        }

        if self.needs_affinity_recheck
            || self.last_affinity_check.elapsed() >= AFFINITY_RECHECK_INTERVAL
        {
            self.refresh_capture_guard(frame);
            if let Ok(mut bridge) = self.settings_bridge.lock() {
                bridge.capture_status = self.capture_status.clone();
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(err) = self.config.save() {
            tracing::warn!(error = %err, "Failed saving MeetMate config on exit");
        }
        let _ = self
            .speaker_handle
            .cmd_tx
            .try_send(SpeakerCommand::ResetMeeting);
        let _ = self.speaker_handle.cmd_tx.try_send(SpeakerCommand::Shutdown);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        configure_glass_visuals(&ctx);

        if let Some((scx, scy, sx, sy)) = self.manual_drag_anchor {
            if !platform::capture_guard::is_left_mouse_down() {
                self.manual_drag_anchor = None;
            } else if let Some(hwnd) = self.root_hwnd
                && let Some((cx, cy)) = platform::capture_guard::cursor_screen_pos()
            {
                platform::capture_guard::set_window_pos_noactivate(
                    hwnd,
                    sx + (cx - scx),
                    sy + (cy - scy),
                    0,
                    0,
                    false,
                );
                ctx.request_repaint();
            }
        }

        if let Some((dir, scx, scy, start_rect)) = self.manual_resize_anchor {
            if !platform::capture_guard::is_left_mouse_down() {
                self.manual_resize_anchor = None;
            } else if let Some(hwnd) = self.root_hwnd
                && let Some((cx, cy)) = platform::capture_guard::cursor_screen_pos()
            {
                let ppp = ctx.pixels_per_point().max(1.0);
                let min_w = (360.0 * ppp).round() as i32;
                let min_h = (280.0 * ppp).round() as i32;
                let (west, east, north, south) = match dir {
                    ResizeDirection::West => (true, false, false, false),
                    ResizeDirection::East => (false, true, false, false),
                    ResizeDirection::North => (false, false, true, false),
                    ResizeDirection::South => (false, false, false, true),
                    ResizeDirection::NorthWest => (true, false, true, false),
                    ResizeDirection::NorthEast => (false, true, true, false),
                    ResizeDirection::SouthWest => (true, false, false, true),
                    ResizeDirection::SouthEast => (false, true, false, true),
                };
                let (nl, nt, nr, nb) = platform::capture_guard::compute_resized_window_rect(
                    west,
                    east,
                    north,
                    south,
                    start_rect,
                    cx - scx,
                    cy - scy,
                    min_w,
                    min_h,
                );
                platform::capture_guard::set_window_pos_noactivate(
                    hwnd,
                    nl,
                    nt,
                    nr - nl,
                    nb - nt,
                    true,
                );
                ctx.request_repaint();
            }
        }

        let outer_rect = ui.max_rect();
        let resize_dir = detect_resize_direction(&ctx, outer_rect);
        if let Some(dir) = resize_dir {
            if !self.config.cursor_undetectable {
                ctx.set_cursor_icon(resize_cursor(dir));
            }
            if ctx.input(|i| i.pointer.primary_pressed()) {
                self.start_window_resize(&ctx, dir);
            }
        }

        let bg_alpha = (self.config.overlay_opacity.clamp(0.35, 0.96) * 255.0).round() as u8;
        let panel_frame = Frame::new()
            .fill(with_alpha(WINDOW_BG, bg_alpha))
            .corner_radius(CornerRadius::same(WINDOW_RADIUS))
            .stroke(Stroke::new(1.0, with_alpha(CARD_BORDER, 165)))
            .inner_margin(Margin::same(OUTER_PADDING));

        CentralPanel::default().frame(panel_frame).show(ui, |ui| {
            self.render_toolbar(ui, &ctx, resize_dir.is_some());

            if !self.capture_status.all_protected {
                ui.add_space(SECTION_SPACING);
                self.render_capture_alert(ui);
            }

            if let Some((stt_warn, is_error)) = self.stt_warning_banner() {
                ui.add_space(SECTION_SPACING);
                render_stt_alert(ui, &stt_warn, is_error);
            }

            if self.config.require_headphones
                && !self.config.headphones_override_confirmed
                && classify_output_device_headphone_status(&self.them_status.device_name)
                    == HeadphoneStatus::SpeakersDetected
            {
                ui.add_space(SECTION_SPACING);
                render_stt_alert(
                    ui,
                    &format!(
                        "Headphones required: Output is '{}' — plug in headphones (or confirm 3.5mm jack in Settings → Audio).",
                        truncate_label(&self.them_status.device_name, 34)
                    ),
                    false,
                );
            }

            ui.add_space(SECTION_SPACING);
            self.render_question_strip(ui);
            ui.add_space(SECTION_SPACING);

            let avail = ui.available_rect_before_wrap();
            let footer_h = 18.0;
            let footer_gap = 6.0;
            let body_h = (avail.height() - footer_h - footer_gap).max(40.0);
            let body_rect = Rect::from_min_max(
                avail.min,
                Pos2::new(avail.right(), avail.top() + body_h),
            );
            let footer_rect = Rect::from_min_max(
                Pos2::new(avail.left(), (body_rect.bottom() + footer_gap).min(avail.bottom())),
                avail.right_bottom(),
            );
            ui.allocate_rect(avail, Sense::hover());

            let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
            body_ui.set_clip_rect(body_rect);
            self.render_body(&mut body_ui, &ctx);

            let mut footer_ui = ui.new_child(egui::UiBuilder::new().max_rect(footer_rect));
            footer_ui.set_clip_rect(footer_rect);
            self.render_footer(&mut footer_ui);
        });

        if self.show_settings {
            self.render_settings_window(&ctx);
        } else {
            self.settings_viewport_taskbar = self.config.show_in_taskbar;
        }

        if let Some(hwnd) = self.root_hwnd {
            platform::capture_guard::set_no_activate_mode(
                hwnd,
                self.config.prevent_focus_steal && self.editing_turn_id.is_none(),
            );
        }

        if self.config.cursor_undetectable {
            ctx.output_mut(|o| o.cursor_icon = CursorIcon::Default);
        }
    }
}

impl OverlayApp {
    fn current_question_preview(&self) -> Option<String> {
        if let Some(interim) = self.transcript_store.active_them_interim()
            && !interim.text.trim().is_empty()
        {
            return Some(interim.text.trim().to_string());
        }
        if let Some(entry) = self.answer_history.get(self.active_answer_idx) {
            return Some(entry.question.clone());
        }
        self.transcript_store.latest_them_line()
    }

    fn trigger_screenshot_answer(&mut self) {
        if self.screen_capturing {
            return;
        }
        self.screen_capturing = true;
        self.transient_notice = Some("Capturing background display...".to_string());

        // If Screenshot Debug Mode was ON, temporarily exclude MeetMate so it isn't in its own capture.
        let temporarily_excluded = !self.exclude_from_capture;
        if temporarily_excluded
            && let Some(hwnd) = self.root_hwnd
        {
            let _ = platform::capture_guard::set_capture_exclusion(
                &[(hwnd, "Main Overlay".to_string())],
                true,
            );
        }

        let hwnd_opt = self.root_hwnd;
        let tx = self.screen_tx.clone();
        let repaint = Arc::clone(&self.repaint_cb);
        std::thread::Builder::new()
            .name("meetmate-screen-capture".to_string())
            .spawn(move || {
                if temporarily_excluded {
                    std::thread::sleep(Duration::from_millis(55));
                }
                let res = platform::screen_capture::capture_background_display(hwnd_opt)
                    .map(|shot| {
                        tracing::debug!(
                            width = shot.width,
                            height = shot.height,
                            bytes = shot.jpeg_bytes.len(),
                            "Captured background display in memory"
                        );
                        BASE64_STANDARD.encode(&shot.jpeg_bytes)
                    });
                let _ = tx.try_send(res);
                repaint();
            })
            .ok();
    }

    fn process_screen_events(&mut self) {
        while let Ok(res) = self.screen_rx.try_recv() {
            self.screen_capturing = false;
            if !self.exclude_from_capture {
                // Restore Screenshot Debug Mode visibility if user had it toggled ON.
                self.needs_affinity_recheck = true;
            }
            match res {
                Ok(b64) => {
                    let transcript_2min = self.transcript_store.recent_two_minutes(Instant::now());
                    let _ = self.answer_handle.cmd_tx.try_send(AnswerCommand::AskScreen {
                        image_jpeg_b64: b64,
                        transcript_2min,
                    });
                    self.transient_notice =
                        Some("Analyzing background screen for question/task...".to_string());
                }
                Err(err) => {
                    self.transient_notice = Some(err);
                }
            }
        }
    }

    fn render_toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, on_resize_edge: bool) {
        let rect = Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(ui.available_width(), TOOLBAR_HEIGHT),
        );
        ui.allocate_rect(rect, Sense::hover());

        let surface_alpha = ((self.config.overlay_opacity.clamp(0.35, 0.96) * 0.96 + 0.04) * 248.0)
            .round() as u8;
        ui.painter().rect(
            rect,
            CornerRadius::same(CARD_RADIUS),
            with_alpha(TOOLBAR_BG, surface_alpha),
            Stroke::new(1.0, CARD_BORDER),
            egui::StrokeKind::Inside,
        );

        let inner_rect = rect.shrink2(egui::vec2(10.0, 6.0));
        let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect));
        bar_ui.set_clip_rect(inner_rect);

        let width = inner_rect.width();
        let show_screenshot_label = width >= 620.0;
        let show_move_btn = width >= 500.0;
        let show_expand_btn = width >= 440.0;
        let show_minimize_btn = width >= 395.0;
        let compact_title = width < 480.0;
        let mut more_anchor_rect: Option<Rect> = None;

        let mut brand_end_x = inner_rect.left() + 24.0;
        let header_resp = bar_ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = if width < 430.0 { 5.0 } else { CONTROL_SPACING };
            paint_brand_icon(ui);
            if !compact_title {
                let title_r = ui.label(
                    RichText::new("MeetMate")
                        .strong()
                        .size(15.0)
                        .color(TEXT_PRIMARY),
                );
                brand_end_x = title_r.rect.right();
            } else {
                brand_end_x = ui.cursor().min.x;
            }

            let (pill_label, dot_col, pill_fill, pill_txt) = if self.paused {
                (
                    "Paused",
                    PAUSED_AMBER,
                    with_alpha(PAUSED_AMBER, 32),
                    Color32::from_rgb(0xFD, 0xE6, 0x8A),
                )
            } else if self.is_listening() {
                (
                    if width < 430.0 { "Live" } else { "Listening" },
                    LISTENING_GREEN,
                    with_alpha(LISTENING_GREEN, 32),
                    Color32::from_rgb(0xBB, 0xF7, 0xD0),
                )
            } else {
                (
                    "Starting",
                    TEXT_MUTED,
                    with_alpha(CARD_BORDER, 90),
                    TEXT_PRIMARY,
                )
            };

            let pause_key = self.hotkey_label(HotkeyAction::TogglePause);
            let status_resp = clickable_status_pill(
                ui,
                pill_label,
                dot_col,
                pill_fill,
                pill_txt,
                &format!("Click to pause/resume listening ({pause_key})"),
            );
            if status_resp.clicked() {
                self.set_paused(!self.paused);
            }

            let vis_hovered = if !self.exclude_from_capture || !self.capture_status.all_protected {
                let (vis_lbl, vis_tip) = if !self.exclude_from_capture {
                    (
                        if width < 430.0 { "Vis" } else { "Visible" },
                        "Screenshot Debug Mode is ON (visible to capture) — click to re-enable stealth",
                    )
                } else {
                    (
                        if width < 430.0 { "Risk" } else { "Unprotected" },
                        "Capture exclusion attention required — click to open Stealth Settings",
                    )
                };
                let vis_resp = clickable_status_pill(
                    ui,
                    vis_lbl,
                    ERROR_RED,
                    with_alpha(ERROR_RED, 45),
                    Color32::WHITE,
                    vis_tip,
                );
                if vis_resp.clicked() {
                    if !self.exclude_from_capture {
                        self.exclude_from_capture = true;
                        self.needs_affinity_recheck = true;
                        if let Ok(mut bridge) = self.settings_bridge.lock() {
                            bridge.exclude_from_capture = true;
                        }
                    } else {
                        self.show_settings = true;
                    }
                }
                vis_resp.hovered()
            } else {
                false
            };

            if width >= 430.0 {
                let sep_rect = ui.allocate_exact_size(egui::vec2(1.0, 20.0), Sense::hover()).0;
                ui.painter().line_segment(
                    [sep_rect.center_top(), sep_rect.center_bottom()],
                    Stroke::new(1.0, CARD_BORDER),
                );
            }

            let ans_key = self.hotkey_label(HotkeyAction::AnswerNow);
            let ans_resp = answer_gradient_button(
                ui,
                "Answer",
                &format!("Generate suggested answer for latest 'Them' speech ({ans_key})"),
            );
            if ans_resp.clicked() {
                self.trigger_answer_now();
            }

            let ss_lbl = if self.screen_capturing {
                Some("Analyzing...")
            } else if show_screenshot_label {
                Some("Screenshot")
            } else {
                None
            };
            let ss_resp = toolbar_pill_button(
                ui,
                HeaderIcon::Screenshot,
                ss_lbl,
                self.screen_capturing,
                "Capture background display, detect visible question or coding task, and show answer",
            );
            if ss_resp.clicked() {
                self.trigger_screenshot_answer();
            }
            let left_end = ss_resp.rect.right();

            let right_start = ui
                .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = if width < 430.0 { 4.0 } else { 6.0 };
                    let mut right_start = ui.max_rect().right();

                    let close_resp = icon_button(
                        ui,
                        HeaderIcon::Close,
                        "Close / End MeetMate session",
                    );
                    right_start = right_start.min(close_resp.rect.left());
                    if close_resp.clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }

                    if show_minimize_btn {
                        let hide_key = self.hotkey_label(HotkeyAction::ToggleVisibility);
                        let min_resp = icon_button(
                            ui,
                            HeaderIcon::Minimize,
                            &format!("Minimize / Hide overlay ({hide_key})"),
                        );
                        right_start = right_start.min(min_resp.rect.left());
                        if min_resp.clicked() {
                            self.visible = false;
                            self.show_settings = false;
                            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                        }
                    }

                    let more_resp = icon_button_active(
                        ui,
                        HeaderIcon::More,
                        self.show_more_menu,
                        "More (Pause, Export, Debug Capture)",
                    );
                    right_start = right_start.min(more_resp.rect.left());
                    more_anchor_rect = Some(more_resp.rect);
                    if more_resp.clicked() {
                        self.show_more_menu = !self.show_more_menu;
                    }

                    let settings_resp = icon_button_active(
                        ui,
                        HeaderIcon::Gear,
                        self.show_settings,
                        "Settings (Ctrl+,)",
                    );
                    right_start = right_start.min(settings_resp.rect.left());
                    if settings_resp.clicked() {
                        self.show_settings = !self.show_settings;
                        self.needs_affinity_recheck = true;
                    }

                    if show_expand_btn {
                        let (exp_icon, exp_tip) = if self.qa_expanded {
                            (HeaderIcon::Collapse, "Restore Q&A & transcript split")
                        } else {
                            (HeaderIcon::Expand, "Expand Q&A workspace")
                        };
                        let exp_resp = icon_button_active(ui, exp_icon, self.qa_expanded, exp_tip);
                        right_start = right_start.min(exp_resp.rect.left());
                        if exp_resp.clicked() {
                            self.qa_expanded = !self.qa_expanded;
                            self.transcript_collapsed = self.qa_expanded;
                        }
                    }

                    let mut start_drag_now = false;
                    if show_move_btn {
                        let move_resp =
                            icon_button(ui, HeaderIcon::Move, "Drag to move MeetMate overlay")
                                .interact(Sense::click_and_drag());
                        right_start = right_start.min(move_resp.rect.left());
                        if move_resp.hovered() && !self.config.cursor_undetectable {
                            ctx.set_cursor_icon(CursorIcon::Grab);
                        }
                        if move_resp.drag_started_by(egui::PointerButton::Primary)
                            || (move_resp.hovered() && ctx.input(|i| i.pointer.primary_pressed()))
                        {
                            start_drag_now = true;
                        }
                    }

                    (right_start, start_drag_now)
                })
                .inner;

            let nav_hovered = status_resp.hovered()
                || vis_hovered
                || ans_resp.hovered()
                || ss_resp.hovered();
            (left_end, right_start.0, nav_hovered, right_start.1)
        });

        let (left_end, right_edge, nav_hovered, mut request_drag) = header_resp.inner;
        let drag_left = left_end + 8.0;
        let drag_right = right_edge - 8.0;
        if !on_resize_edge && !nav_hovered && drag_right > drag_left + 16.0 {
            let drag_rect = Rect::from_min_max(
                Pos2::new(drag_left, rect.top()),
                Pos2::new(drag_right, rect.bottom()),
            );
            let drag_sense = ui.interact(
                drag_rect,
                ui.scope_id().with("header_drag"),
                Sense::click_and_drag(),
            );
            if drag_sense.hovered()
                && !ctx.egui_is_using_pointer()
                && !self.config.cursor_undetectable
            {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }
            if drag_sense.drag_started_by(egui::PointerButton::Primary)
                || (drag_sense.hovered() && ctx.input(|i| i.pointer.primary_pressed()))
            {
                request_drag = true;
            }
        }
        if !on_resize_edge && !nav_hovered && brand_end_x > inner_rect.left() + 12.0 {
            let brand_rect = Rect::from_min_max(
                Pos2::new(inner_rect.left(), rect.top()),
                Pos2::new(brand_end_x, rect.bottom()),
            );
            let brand_drag = ui.interact(
                brand_rect,
                ui.scope_id().with("brand_drag"),
                Sense::click_and_drag(),
            );
            if brand_drag.hovered()
                && !ctx.egui_is_using_pointer()
                && !self.config.cursor_undetectable
            {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }
            if brand_drag.drag_started_by(egui::PointerButton::Primary)
                || (brand_drag.hovered() && ctx.input(|i| i.pointer.primary_pressed()))
            {
                request_drag = true;
            }
        }
        if request_drag {
            self.start_window_drag(ctx);
        }

        if self.show_more_menu {
            let anchor = more_anchor_rect.unwrap_or(rect);
            self.render_more_menu(ctx, anchor);
        }
    }

    fn render_more_menu(&mut self, ctx: &egui::Context, anchor: Rect) {
        let menu_pos = Pos2::new((anchor.right() - 220.0).max(8.0), anchor.bottom() + 6.0);
        let mut close_menu = false;
        let area_resp = egui::Area::new(egui::Id::from(ViewportId::from_hash_of("meetmate_more_menu")))
            .order(egui::Order::Foreground)
            .fixed_pos(menu_pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(with_alpha(TOOLBAR_BG, 252))
                    .corner_radius(CornerRadius::same(BUTTON_RADIUS))
                    .stroke(Stroke::new(1.0, CARD_BORDER))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_min_width(214.0);
                        ui.spacing_mut().item_spacing.y = 4.0;

                        if ui.button("Settings...  (Ctrl+,)").clicked() {
                            self.show_settings = !self.show_settings;
                            self.needs_affinity_recheck = true;
                            close_menu = true;
                        }

                        let pause_key = self.hotkey_label(HotkeyAction::TogglePause);
                        let pause_lbl = if self.paused {
                            format!("Resume Listening  ({pause_key})")
                        } else {
                            format!("Pause Listening  ({pause_key})")
                        };
                        if ui.button(pause_lbl).clicked() {
                            self.set_paused(!self.paused);
                            close_menu = true;
                        }

                        let ss_lbl = if self.exclude_from_capture {
                            "Screenshot Debug Mode: OFF"
                        } else {
                            "Screenshot Debug Mode: ON"
                        };
                        if ui.button(ss_lbl).clicked() {
                            self.exclude_from_capture = !self.exclude_from_capture;
                            self.needs_affinity_recheck = true;
                            if let Ok(mut bridge) = self.settings_bridge.lock() {
                                bridge.exclude_from_capture = self.exclude_from_capture;
                            }
                            close_menu = true;
                        }

                        let tr_lbl = if self.transcript_collapsed {
                            "Show Live Transcript"
                        } else {
                            "Collapse Live Transcript"
                        };
                        if ui.button(tr_lbl).clicked() {
                            self.transcript_collapsed = !self.transcript_collapsed;
                            if !self.transcript_collapsed {
                                self.qa_expanded = false;
                            }
                            close_menu = true;
                        }

                        if ui.button("Export Session (.md)...").clicked() {
                            self.export_interview_session(ctx);
                            close_menu = true;
                        }

                        if ui.button("Save 10s Debug WAV").clicked() {
                            if self
                                .audio_handle
                                .cmd_tx
                                .try_send(AudioCommand::StartDebugWavCapture)
                                .is_ok()
                            {
                                self.wav_remaining_secs = Some(10.0);
                                self.transient_notice =
                                    Some("Saving 10s WAV (10.0s)...".to_string());
                            }
                            close_menu = true;
                        }

                        let clear_key = self.hotkey_label(HotkeyAction::Clear);
                        if ui.button(format!("Clear All  ({clear_key})")).clicked() {
                            self.clear_content();
                            close_menu = true;
                        }

                        let hide_key = self.hotkey_label(HotkeyAction::ToggleVisibility);
                        if ui.button(format!("Hide Overlay  ({hide_key})")).clicked() {
                            self.visible = false;
                            self.show_settings = false;
                            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                            close_menu = true;
                        }
                    });
            });

        if close_menu
            || (ctx.input(|i| i.pointer.any_pressed())
                && !area_resp.response.rect.contains(
                    ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default(),
                )
                && !anchor.contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default()))
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.show_more_menu = false;
        }
    }

    fn render_question_strip(&mut self, ui: &mut egui::Ui) {
        let rect = Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(ui.available_width(), QUESTION_STRIP_HEIGHT),
        );
        ui.allocate_rect(rect, Sense::hover());

        let surface_alpha = ((self.config.overlay_opacity.clamp(0.35, 0.96) * 0.96 + 0.04) * 240.0)
            .round() as u8;
        ui.painter().rect(
            rect,
            CornerRadius::same(CARD_RADIUS),
            with_alpha(QUESTION_STRIP_BG, surface_alpha),
            Stroke::new(1.0, CARD_BORDER),
            egui::StrokeKind::Inside,
        );

        let inner_rect = rect.shrink2(egui::vec2(10.0, 6.0));
        let mut strip_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner_rect));
        strip_ui.set_clip_rect(inner_rect);

        let active_listening = !self.paused && self.is_listening();
        let preview_q = self.current_question_preview();
        let clear_key = self.hotkey_label(HotkeyAction::Clear);

        let strip_w = inner_rect.width();
        let show_clear_label = strip_w >= 460.0;
        let max_chips = if strip_w < 430.0 {
            2
        } else if strip_w < 560.0 {
            3
        } else {
            4
        };
        let chip_chars = if strip_w < 400.0 { 18 } else { 24 };

        strip_ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            paint_question_waveform(ui, active_listening);

            let right_reserve = if show_clear_label { 122.0 } else { 74.0 };
            let chips_w = (ui.available_width() - right_reserve).max(60.0);
            ui.allocate_ui_with_layout(
                egui::vec2(chips_w, 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(q) = &preview_q {
                        let chips = split_question_chips(q, max_chips, chip_chars);
                        for chip in &chips {
                            let chip_bg = with_alpha(ANSWER_CARD_BG, 225);
                            Frame::new()
                                .fill(chip_bg)
                                .corner_radius(CornerRadius::same(PILL_RADIUS))
                                .stroke(Stroke::new(1.0, with_alpha(CARD_BORDER, 185)))
                                .inner_margin(Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(chip)
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                        }
                    } else {
                        let empty_msg = if self.paused {
                            "Paused — resume listening for live questions"
                        } else {
                            "Waiting for next question..."
                        };
                        ui.label(
                            RichText::new(truncate_label(empty_msg, (chips_w / 6.5) as usize))
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    }
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (exp_icon, exp_tip) = if self.qa_expanded {
                    (HeaderIcon::Collapse, "Restore Q&A & transcript split")
                } else {
                    (HeaderIcon::Expand, "Expand Q&A workspace")
                };
                if icon_button_active(ui, exp_icon, self.qa_expanded, exp_tip).clicked() {
                    self.qa_expanded = !self.qa_expanded;
                    self.transcript_collapsed = self.qa_expanded;
                }

                if toolbar_pill_button(
                    ui,
                    HeaderIcon::Trash,
                    if show_clear_label { Some("Clear") } else { None },
                    false,
                    &format!("Clear transcript & answers ({clear_key})"),
                )
                .clicked()
                {
                    self.clear_content();
                }
            });
        });
    }

    fn render_capture_alert(&mut self, ui: &mut egui::Ui) {
        let title = if self.exclude_from_capture {
            "Capture exclusion failed — overlay may appear in screen shares."
        } else {
            "Screenshot Debug Mode is ON — overlay is visible to capture."
        };
        let detail = self.capture_status.failure_summary.as_deref();

        Frame::new()
            .fill(with_alpha(ERROR_RED, 38))
            .corner_radius(CornerRadius::same(10))
            .stroke(Stroke::new(1.0, with_alpha(ERROR_RED, 185)))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let btn_reserve = if self.exclude_from_capture { 0.0 } else { 88.0 };
                    let text_w = (ui.available_width() - btn_reserve).max(100.0);
                    ui.allocate_ui(egui::vec2(text_w, 0.0), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .strong()
                                    .color(Color32::from_rgb(0xFE, 0xCA, 0xCA))
                                    .size(11.5),
                            )
                            .wrap(),
                        );
                    });

                    if !self.exclude_from_capture {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn = egui::Button::new(
                                RichText::new("Re-enable").size(11.5).color(Color32::WHITE),
                            )
                            .fill(ERROR_RED)
                            .corner_radius(CornerRadius::same(PILL_RADIUS));
                            if ui.add(btn).clicked() {
                                self.exclude_from_capture = true;
                                self.needs_affinity_recheck = true;
                                if let Ok(mut bridge) = self.settings_bridge.lock() {
                                    bridge.exclude_from_capture = true;
                                }
                            }
                        });
                    }
                });

                if self.exclude_from_capture
                    && let Some(err_text) = detail
                {
                    ui.add(
                        egui::Label::new(
                            RichText::new(err_text)
                                .color(Color32::from_rgb(0xFC, 0xA5, 0xA5))
                                .size(11.0),
                        )
                        .wrap(),
                    );
                }
            });
    }

    fn render_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let answer_font_size = self.config.font_size.max(12.0);
        let answer_line_height = answer_font_size * 1.5;
        let transcript_font_size = (self.config.font_size - 2.0).clamp(13.0, 15.0);
        let answer_alpha = ((self.config.overlay_opacity.clamp(0.35, 0.96) * 0.95 + 0.05) * 246.0)
            .round() as u8;
        let transcript_alpha = ((self.config.overlay_opacity.clamp(0.35, 0.96) * 0.95 + 0.05)
            * 236.0)
            .round() as u8;

        let body_rect = ui.max_rect();
        let gap = SECTION_SPACING;
        let avail_cards_h = (body_rect.height() - gap).max(96.0);
        let (answer_h, transcript_h) = if self.transcript_collapsed {
            let collapsed_h = 40.0_f32.min(avail_cards_h * 0.35);
            ((avail_cards_h - collapsed_h).max(60.0), collapsed_h)
        } else {
            compute_overlay_card_heights(avail_cards_h)
        };

        let answer_rect = Rect::from_min_size(
            body_rect.min,
            egui::vec2(body_rect.width(), answer_h),
        );
        let transcript_rect = Rect::from_min_size(
            Pos2::new(body_rect.left(), answer_rect.bottom() + gap),
            egui::vec2(body_rect.width(), transcript_h),
        );
        let current_answer = self.answer_history.get(self.active_answer_idx).cloned();

        // Q&A / Suggested Answer Workspace (~72% default height)
        ui.painter().rect(
            answer_rect,
            CornerRadius::same(CARD_RADIUS),
            with_alpha(ANSWER_CARD_BG, answer_alpha),
            Stroke::new(1.0, CARD_BORDER),
            egui::StrokeKind::Inside,
        );
        let answer_inner_rect = answer_rect.shrink(ANSWER_CARD_PADDING as f32);
        {
            let mut ans_ui = ui.new_child(egui::UiBuilder::new().max_rect(answer_inner_rect));
            ans_ui.set_clip_rect(answer_inner_rect);
            let ui = &mut ans_ui;
            let is_streaming = current_answer
                .as_ref()
                .is_some_and(|e| e.status == AnswerEntryStatus::Streaming);
            let just_copied = self
                .copied_feedback_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
            if just_copied {
                ctx.request_repaint_after(Duration::from_millis(250));
            }

            // Pinned Q&A header
            ui.horizontal(|ui| {
                let card_w = ui.available_width();
                paint_sparkle_icon(ui, PRIMARY_ACCENT);
                let title = if card_w < 390.0 {
                    "Answer"
                } else {
                    "Suggested Answer"
                };
                ui.label(
                    RichText::new(title)
                        .strong()
                        .size(15.0)
                        .color(TEXT_PRIMARY),
                );
                if is_streaming || (!self.paused && self.is_listening()) {
                    let t = ui.input(|i| i.time);
                    let pulse = ((t * 4.0).sin() * 0.5 + 0.5) as f32;
                    let dot_alpha = (120.0 + pulse * 135.0) as u8;
                    let dot_color = if is_streaming {
                        PRIMARY_ACCENT
                    } else {
                        LISTENING_GREEN
                    };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(
                        dot_rect.center(),
                        3.5,
                        with_alpha(dot_color, dot_alpha),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if card_w >= 430.0 {
                        let (exp_lbl, exp_tip) = if self.qa_expanded {
                            ("Collapse", "Restore Q&A & transcript split")
                        } else {
                            ("Expand", "Expand Q&A workspace")
                        };
                        if ui.small_button(exp_lbl).on_hover_text(exp_tip).clicked() {
                            self.qa_expanded = !self.qa_expanded;
                            self.transcript_collapsed = self.qa_expanded;
                        }
                    }

                    let copy_key = self.hotkey_label(HotkeyAction::CopyAnswer);
                    let copy_lbl = if just_copied { "Copied" } else { "Copy" };
                    if ui
                        .add_enabled(
                            current_answer.is_some(),
                            egui::Button::new(copy_lbl).small(),
                        )
                        .on_hover_text(format!("Copy question & answer ({copy_key})"))
                        .clicked()
                    {
                        self.copy_current_answer(ctx);
                    }

                    if !self.answer_history.is_empty() {
                        let next_key = self.hotkey_label(HotkeyAction::NextAnswer);
                        let can_next = self.active_answer_idx + 1 < self.answer_history.len();
                        if ui
                            .add_enabled(can_next, egui::Button::new("›").small())
                            .on_hover_text(format!("Next answer ({next_key})"))
                            .clicked()
                        {
                            self.next_answer();
                        }

                        ui.label(
                            RichText::new(format!(
                                "{}/{}",
                                self.active_answer_idx + 1,
                                self.answer_history.len()
                            ))
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                        );

                        let prev_key = self.hotkey_label(HotkeyAction::PrevAnswer);
                        let can_prev = self.active_answer_idx > 0;
                        if ui
                            .add_enabled(can_prev, egui::Button::new("‹").small())
                            .on_hover_text(format!("Previous answer ({prev_key})"))
                            .clicked()
                        {
                            self.prev_answer();
                        }
                    }
                });
            });
            ui.add_space(6.0);

            // Split Q&A body and footer by exact coordinates so the footer never clips at the bottom.
            let body_avail = ui.available_rect_before_wrap();
            let has_footer_meta = current_answer.is_some();
            let meta_footer_h = if has_footer_meta { 28.0 } else { 0.0 };
            let footer_gap = if has_footer_meta { 4.0 } else { 0.0 };
            let scroll_h = (body_avail.height() - meta_footer_h - footer_gap).max(24.0);
            let scroll_rect = Rect::from_min_size(
                body_avail.min,
                egui::vec2(body_avail.width(), scroll_h),
            );
            let meta_rect = Rect::from_min_max(
                Pos2::new(body_avail.left(), (scroll_rect.bottom() + footer_gap).min(body_avail.bottom())),
                body_avail.right_bottom(),
            );
            ui.allocate_rect(body_avail, Sense::hover());

            let mut scroll_ui = ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
            scroll_ui.set_clip_rect(scroll_rect);
            egui::ScrollArea::vertical()
                .id_salt("answer_scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(&mut scroll_ui, |ui| {
                    ui.set_width(ui.available_width());
                    match &current_answer {
                        None => {
                            let active_key_empty = self.gemini_api_key.trim().is_empty()
                                && self.groq_api_key.trim().is_empty();
                            let hint = if self.paused {
                                "Paused — click Paused or press Alt+Shift+P to start listening."
                            } else if active_key_empty {
                                "Add your Gemini or Groq API key in Settings for live answers."
                            } else {
                                "Listening for questions..."
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(hint)
                                        .size(answer_font_size)
                                        .line_height(Some(answer_line_height))
                                        .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        }
                        Some(entry) => {
                            // Question block with message icon + subtle divider
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                paint_chat_icon(ui, TEXT_MUTED);
                                render_inline_bold_text(
                                    ui,
                                    &format!("Question: {}", entry.question.trim()),
                                    13.5,
                                    19.5,
                                    TEXT_SECONDARY,
                                );
                            });
                            ui.add_space(6.0);
                            let div_rect = ui
                                .allocate_exact_size(
                                    egui::vec2(ui.available_width(), 1.0),
                                    Sense::hover(),
                                )
                                .0;
                            ui.painter().line_segment(
                                [div_rect.left_center(), div_rect.right_center()],
                                Stroke::new(1.0, with_alpha(CARD_BORDER, 130)),
                            );
                            ui.add_space(8.0);

                            match &entry.status {
                                AnswerEntryStatus::Failed(err) => {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(err)
                                                .size(answer_font_size)
                                                .line_height(Some(answer_line_height))
                                                .color(ERROR_RED),
                                        )
                                        .wrap(),
                                    );
                                }
                                AnswerEntryStatus::Streaming
                                    if entry.summary.is_none()
                                        && entry.code_blocks.is_empty()
                                        && entry.bullets.is_empty() =>
                                {
                                    ui.label(
                                        RichText::new("Generating suggested answer...")
                                            .italics()
                                            .size(answer_font_size)
                                            .line_height(Some(answer_line_height))
                                            .color(TEXT_MUTED),
                                    );
                                }
                                _ => {
                                    if let Some(summary) = &entry.summary {
                                        render_inline_bold_text(
                                            ui,
                                            summary,
                                            answer_font_size,
                                            answer_line_height,
                                            TEXT_PRIMARY,
                                        );
                                        if !entry.code_blocks.is_empty()
                                            || !entry.bullets.is_empty()
                                        {
                                            ui.add_space(8.0);
                                        }
                                    }
                                    for (cb_idx, block) in entry.code_blocks.iter().enumerate() {
                                        Frame::new()
                                            .fill(CODE_BLOCK_BG)
                                            .corner_radius(CornerRadius::same(BUTTON_RADIUS))
                                            .stroke(Stroke::new(1.0, CARD_BORDER))
                                            .inner_margin(Margin::same(10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    let lang_label =
                                                        if block.language.is_empty() {
                                                            "code"
                                                        } else {
                                                            block.language.as_str()
                                                        };
                                                    ui.label(
                                                        RichText::new(lang_label)
                                                            .strong()
                                                            .size(11.5)
                                                            .color(BUTTON_HOVER),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if ui.small_button("Copy Code").clicked()
                                                            {
                                                                ctx.copy_text(block.code.clone());
                                                                self.transient_notice = Some(
                                                                    "Copied code to clipboard"
                                                                        .to_string(),
                                                                );
                                                            }
                                                        },
                                                    );
                                                });
                                                ui.add_space(4.0);
                                                egui::ScrollArea::horizontal()
                                                    .id_salt((
                                                        "ans_code",
                                                        entry.request_id,
                                                        cb_idx,
                                                    ))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            RichText::new(&block.code)
                                                                .monospace()
                                                                .size(13.5)
                                                                .line_height(Some(19.0))
                                                                .color(TEXT_PRIMARY),
                                                        );
                                                    });
                                            });
                                        ui.add_space(6.0);
                                    }
                                    for bullet in entry.bullets.iter().take(4) {
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            paint_bullet_dot(
                                                ui,
                                                answer_line_height,
                                                PRIMARY_ACCENT,
                                            );
                                            render_inline_bold_text(
                                                ui,
                                                bullet,
                                                answer_font_size,
                                                answer_line_height,
                                                TEXT_PRIMARY,
                                            );
                                        });
                                        ui.add_space(4.0);
                                    }
                                }
                            }
                        }
                    }
                });

            if let Some(entry) = &current_answer {
                let mut meta_ui = ui.new_child(egui::UiBuilder::new().max_rect(meta_rect));
                meta_ui.set_clip_rect(meta_rect);
                let card_w = meta_rect.width();
                meta_ui.painter().line_segment(
                    [meta_rect.left_top(), meta_rect.right_top()],
                    Stroke::new(1.0, with_alpha(CARD_BORDER, 110)),
                );
                let text_rect = meta_rect.shrink2(egui::vec2(0.0, 2.0));
                let mut row_ui = meta_ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
                row_ui.horizontal_centered(|ui| {
                    let left_meta = format!("Answer · {}", entry.created_at_label);
                    ui.label(RichText::new(left_meta).size(11.5).color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if card_w >= 430.0
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Copy").size(11.5).color(TEXT_SECONDARY),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                        {
                            self.copy_current_answer(ctx);
                        }
                        if let Some(model) = &entry.model {
                            let max_chars = if card_w < 430.0 { 18 } else { 32 };
                            let short_m = truncate_label(model, max_chars);
                            let right_meta = match entry.first_word_ms {
                                Some(ms) => format!("{short_m} · {ms} ms"),
                                None => short_m,
                            };
                            ui.label(RichText::new(right_meta).size(11.5).color(TEXT_MUTED));
                        }
                    });
                });
            }
        }

        // Live Transcript Panel (~28% default height, collapsible cleanly)
        ui.painter().rect(
            transcript_rect,
            CornerRadius::same(CARD_RADIUS),
            with_alpha(TRANSCRIPT_CARD_BG, transcript_alpha),
            Stroke::new(1.0, CARD_BORDER),
            egui::StrokeKind::Inside,
        );
        let tr_pad_y = if self.transcript_collapsed {
            8.0
        } else {
            TRANSCRIPT_CARD_PADDING as f32
        };
        let transcript_inner_rect =
            transcript_rect.shrink2(egui::vec2(TRANSCRIPT_CARD_PADDING as f32, tr_pad_y));
        {
            let mut tr_ui = ui.new_child(egui::UiBuilder::new().max_rect(transcript_inner_rect));
            tr_ui.set_clip_rect(transcript_inner_rect);
            let ui = &mut tr_ui;

            ui.horizontal(|ui| {
                paint_chat_icon(ui, TEXT_MUTED);
                ui.label(
                    RichText::new("Live Transcript")
                        .strong()
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
                if !self.paused && self.is_listening() {
                    status_pill(
                        ui,
                        "Live",
                        LISTENING_GREEN,
                        with_alpha(LISTENING_GREEN, 28),
                        Color32::from_rgb(0xBB, 0xF7, 0xD0),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (chev_icon, chev_tip) = if self.transcript_collapsed {
                        (HeaderIcon::ChevronDown, "Expand Live Transcript")
                    } else {
                        (HeaderIcon::ChevronUp, "Collapse Live Transcript")
                    };
                    if small_chevron_button(ui, chev_icon, chev_tip).clicked() {
                        self.transcript_collapsed = !self.transcript_collapsed;
                        if !self.transcript_collapsed {
                            self.qa_expanded = false;
                            if self.transcript_follow_bottom {
                                self.transcript_scroll_to_bottom = true;
                            }
                        }
                    }
                    if !self.transcript_collapsed && !self.transcript_follow_bottom {
                        let jump_btn = egui::Button::new(
                            RichText::new("↓ Latest")
                                .size(11.0)
                                .color(Color32::WHITE),
                        )
                        .fill(with_alpha(PRIMARY_ACCENT, 180))
                        .stroke(Stroke::new(1.0, BUTTON_HOVER))
                        .corner_radius(CornerRadius::same(PILL_RADIUS));
                        if ui
                            .add(jump_btn)
                            .on_hover_text("Resume auto-scrolling to live speech")
                            .clicked()
                        {
                            self.transcript_follow_bottom = true;
                            self.transcript_scroll_to_bottom = true;
                        }
                    }
                });
            });

            if !self.transcript_collapsed {
                ui.add_space(4.0);
                let scroll_h = ui.available_height().max(20.0);
                let snap_bottom =
                    self.transcript_follow_bottom && self.transcript_scroll_to_bottom;
                let scroll_out = egui::ScrollArea::vertical()
                    .id_salt("transcript_scroll")
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .animated(!snap_bottom)
                    .stick_to_bottom(self.transcript_follow_bottom)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if self.transcript_store.items().is_empty() {
                            let empty_hint = if self.gemini_api_key.is_empty() {
                                "Add your Gemini API key in Settings to start live transcription."
                            } else {
                                "Live transcript will appear here."
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(empty_hint)
                                        .size(transcript_font_size)
                                        .line_height(Some(transcript_font_size * 1.35))
                                        .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );
                        } else {
                            let items: Vec<_> =
                                self.transcript_store.items().iter().cloned().collect();
                            let editing_id = self.editing_turn_id;

                            for item in &items {
                                let (speaker_tag, badge_color, is_clickable) = match item.speaker {
                                    Speaker::Me => ("Me:".to_string(), ME_SPEAKER, false),
                                    Speaker::Them => {
                                        let tag =
                                            format!("{}:", self.transcript_store.format_them_badge(item));
                                        let color = match &item.them_label {
                                            Some(ThemSpeakerLabel::Unknown { .. }) => {
                                                Color32::from_rgb(0x64, 0x74, 0x8B)
                                            }
                                            _ => THEM_SPEAKER,
                                        };
                                        (tag, color, true)
                                    }
                                };

                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if is_clickable {
                                        let btn = egui::Button::new(
                                            RichText::new(&speaker_tag)
                                                .strong()
                                                .size(11.5)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(badge_color)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(PILL_RADIUS));
                                        let mut resp = ui.add(btn);
                                        if let Some(ThemSpeakerLabel::Unknown { reason }) =
                                            &item.them_label
                                        {
                                            resp = resp.on_hover_text(format!(
                                                "Unknown ({reason}) — click to assign or rename"
                                            ));
                                        } else {
                                            resp = resp.on_hover_text(
                                                "Click to rename this speaker or reassign line",
                                            );
                                        }
                                        if resp.clicked() {
                                            if self.editing_turn_id == Some(item.id) {
                                                self.editing_turn_id = None;
                                            } else {
                                                self.editing_turn_id = Some(item.id);
                                                self.inline_rename_draft = match &item.them_label {
                                                    Some(ThemSpeakerLabel::Identified {
                                                        speaker_id,
                                                        ..
                                                    }) => self
                                                        .transcript_store
                                                        .speaker_display_name(*speaker_id),
                                                    _ => String::new(),
                                                };
                                            }
                                        }
                                    } else {
                                        Frame::new()
                                            .fill(badge_color)
                                            .corner_radius(CornerRadius::same(PILL_RADIUS))
                                            .inner_margin(Margin::symmetric(8, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(&speaker_tag)
                                                        .strong()
                                                        .size(11.5)
                                                        .color(Color32::WHITE),
                                                );
                                            });
                                    }

                                    let mut text = RichText::new(&item.text)
                                        .size(transcript_font_size)
                                        .line_height(Some(transcript_font_size * 1.35));
                                    if item.is_final {
                                        text = text.color(TEXT_PRIMARY);
                                    } else {
                                        text = text.italics().color(TEXT_MUTED);
                                    }
                                    ui.add(egui::Label::new(text).wrap());
                                });

                                if editing_id == Some(item.id) && item.speaker == Speaker::Them {
                                    Frame::new()
                                        .fill(with_alpha(TOOLBAR_BG, 240))
                                        .corner_radius(CornerRadius::same(8))
                                        .stroke(Stroke::new(1.0, CARD_BORDER))
                                        .inner_margin(Margin::symmetric(8, 4))
                                        .show(ui, |ui| {
                                            if let Some(ThemSpeakerLabel::Identified {
                                                speaker_id,
                                                ..
                                            }) = &item.them_label
                                            {
                                                let sid = *speaker_id;
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new("Rename:")
                                                            .size(11.0)
                                                            .color(TEXT_MUTED),
                                                    );
                                                    let edit_resp = ui.add_sized(
                                                        [120.0, 20.0],
                                                        egui::TextEdit::singleline(
                                                            &mut self.inline_rename_draft,
                                                        )
                                                        .hint_text("Speaker name"),
                                                    );
                                                    let enter_pressed = edit_resp.lost_focus()
                                                        && ui.input(|i| {
                                                            i.key_pressed(egui::Key::Enter)
                                                        });
                                                    if ui.small_button("Apply").clicked()
                                                        || enter_pressed
                                                    {
                                                        self.transcript_store.rename_speaker(
                                                            sid,
                                                            &self.inline_rename_draft,
                                                        );
                                                        self.editing_turn_id = None;
                                                    }
                                                });
                                            }
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new("Assign line:")
                                                        .size(11.0)
                                                        .color(TEXT_MUTED),
                                                );
                                                for (sid, name) in
                                                    self.transcript_store.known_speakers()
                                                {
                                                    if ui.small_button(&name).clicked() {
                                                        self.transcript_store
                                                            .reassign_line_speaker(
                                                                item.id,
                                                                ThemSpeakerLabel::Identified {
                                                                    speaker_id: sid,
                                                                    confidence: 1.0,
                                                                },
                                                            );
                                                        self.editing_turn_id = None;
                                                    }
                                                }
                                                if ui.small_button("+ New Speaker").clicked() {
                                                    let sid = self
                                                        .transcript_store
                                                        .register_next_speaker_id();
                                                    self.transcript_store
                                                        .reassign_line_speaker(
                                                            item.id,
                                                            ThemSpeakerLabel::Identified {
                                                                speaker_id: sid,
                                                                confidence: 1.0,
                                                            },
                                                        );
                                                    self.editing_turn_id = None;
                                                }
                                                if ui.small_button("Unknown").clicked() {
                                                    self.transcript_store
                                                        .reassign_line_speaker(
                                                            item.id,
                                                            ThemSpeakerLabel::Unknown {
                                                                reason: "marked by user"
                                                                    .to_string(),
                                                            },
                                                        );
                                                    self.editing_turn_id = None;
                                                }
                                                if ui.small_button("Close").clicked() {
                                                    self.editing_turn_id = None;
                                                }
                                            });
                                        });
                                }
                                ui.add_space(3.0);
                            }
                        }
                        let (_, bottom_marker) =
                            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
                        if snap_bottom {
                            bottom_marker.scroll_to_me(Some(egui::Align::BOTTOM));
                        }
                    });

                let max_offset =
                    (scroll_out.content_size.y - scroll_out.inner_rect.height()).max(0.0);
                let cur_offset = scroll_out.state.clamped_offset().y;
                let at_bottom = max_offset <= 1.0 || cur_offset >= max_offset - 8.0;
                let (hover_pos, wheel_up) = ui.ctx().input(|i| {
                    (
                        i.pointer.hover_pos(),
                        i.smooth_scroll_delta.y > 0.5,
                    )
                });
                let over_scroll = hover_pos
                    .map(|p| scroll_out.inner_rect.contains(p))
                    .unwrap_or(false);
                let max_unchanged = (max_offset - self.last_transcript_max_offset).abs() <= 1.0;
                let user_moved_up = (over_scroll && wheel_up)
                    || (!snap_bottom
                        && max_unchanged
                        && cur_offset + 4.0 < self.last_transcript_offset_y);

                if user_moved_up {
                    self.transcript_follow_bottom = false;
                    self.transcript_scroll_to_bottom = false;
                } else if !self.transcript_follow_bottom && at_bottom && max_offset > 1.0 {
                    self.transcript_follow_bottom = true;
                }

                if self.transcript_follow_bottom && !max_unchanged {
                    self.transcript_scroll_to_bottom = true;
                    ui.ctx().request_repaint();
                } else if self.transcript_follow_bottom
                    && max_offset > 1.0
                    && cur_offset < max_offset - 2.0
                {
                    self.transcript_scroll_to_bottom = true;
                    ui.ctx().request_repaint();
                } else {
                    self.transcript_scroll_to_bottom = false;
                }

                self.last_transcript_offset_y = cur_offset;
                self.last_transcript_max_offset = max_offset;
            }
        }
    }

    fn render_footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (dot_color, status_text) = if let Some(notice) = &self.transient_notice {
                (LISTENING_GREEN, notice.as_str())
            } else if !self.capture_status.all_protected {
                (ERROR_RED, "Capture protection attention required")
            } else if self.paused {
                (PAUSED_AMBER, "Paused")
            } else if self.is_listening() {
                (LISTENING_GREEN, "Ready. Listening for speech...")
            } else {
                (TEXT_MUTED, "Initializing audio streams...")
            };

            let text_w = (ui.available_width() - 28.0).max(80.0);
            ui.allocate_ui(egui::vec2(text_w, 16.0), |ui| {
                ui.set_clip_rect(ui.max_rect());
                ui.horizontal(|ui| {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 12.0), Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 3.2, dot_color);
                    ui.label(RichText::new(status_text).size(12.0).color(TEXT_MUTED));
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                paint_resize_grip(ui);
            });
        });
    }

    fn render_settings_window(&mut self, ctx: &egui::Context) {
        let bridge = Arc::clone(&self.settings_bridge);
        let root_ctx = ctx.clone();

        let settings_level = if self.export_dialog_open {
            WindowLevel::Normal
        } else {
            WindowLevel::AlwaysOnTop
        };

        ctx.show_viewport_deferred(
            ViewportId::from_hash_of("copilot_settings_window"),
            egui::ViewportBuilder::default()
                .with_title("MeetMate Settings")
                .with_inner_size([760.0, 560.0])
                .with_min_inner_size([340.0, 320.0])
                .with_decorations(false)
                .with_transparent(true)
                .with_taskbar(self.settings_viewport_taskbar)
                .with_window_level(settings_level),
            move |ui, _class| {
                let popup_ctx = ui.ctx().clone();
                configure_settings_visuals(&popup_ctx);
                let cursor_lock = bridge
                    .lock()
                    .map(|s| s.cursor_undetectable)
                    .unwrap_or(false);

                let resize_dir = detect_resize_direction(&popup_ctx, ui.max_rect());
                if let Some(dir) = resize_dir {
                    if !cursor_lock {
                        popup_ctx.set_cursor_icon(resize_cursor(dir));
                    }
                    if popup_ctx.input(|i| i.pointer.primary_pressed()) {
                        popup_ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
                    }
                }

                // 94% surface opacity on #0B0F1A, crisp opaque text & icons.
                let frame = Frame::new()
                    .fill(with_alpha(SETTINGS_WINDOW_BG, 240))
                    .corner_radius(CornerRadius::same(WINDOW_RADIUS))
                    .stroke(Stroke::new(1.0, CARD_BORDER))
                    .inner_margin(Margin::ZERO);

                let mut need_root_repaint = false;

                CentralPanel::default().frame(frame).show(ui, |ui| {
                    let full_rect = ui.max_rect();
                    let header_h = 54.0;
                    let header_rect = Rect::from_min_size(
                        full_rect.min,
                        egui::vec2(full_rect.width(), header_h),
                    );
                    ui.allocate_rect(full_rect, Sense::hover());

                    // Header bar (waveform logo + MeetMate Settings on left, Close on right)
                    let mut close_min_x = header_rect.right();
                    {
                        let hdr_inner = header_rect.shrink2(egui::vec2(18.0, 8.0));
                        let mut hdr_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(hdr_inner));
                        hdr_ui.set_clip_rect(hdr_inner);
                        hdr_ui.horizontal_centered(|ui| {
                            let hdr_w = ui.available_width();
                            ui.spacing_mut().item_spacing.x = 10.0;
                            paint_brand_icon(ui);
                            ui.label(
                                RichText::new(if hdr_w < 370.0 {
                                    "Settings"
                                } else {
                                    "MeetMate Settings"
                                })
                                .strong()
                                .size(if hdr_w < 370.0 { 16.0 } else { 18.0 })
                                .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let close_btn = egui::Button::new(
                                        RichText::new("×  Close")
                                            .size(12.5)
                                            .color(TEXT_PRIMARY),
                                    )
                                    .fill(SETTINGS_INPUT_BG)
                                    .stroke(Stroke::new(1.0, CARD_BORDER))
                                    .corner_radius(CornerRadius::same(10))
                                    .min_size(egui::vec2(70.0, 32.0));
                                    let close_resp = ui.add(close_btn);
                                    close_min_x = close_resp.rect.left();
                                    if close_resp.clicked() {
                                        if let Ok(mut state) = bridge.lock() {
                                            state.close_requested = true;
                                        }
                                        popup_ctx.send_viewport_cmd(ViewportCommand::Close);
                                        need_root_repaint = true;
                                    }
                                },
                            );
                        });
                    }

                    // Header bottom divider
                    ui.painter().line_segment(
                        [
                            Pos2::new(full_rect.left() + 1.0, header_rect.bottom()),
                            Pos2::new(full_rect.right() - 1.0, header_rect.bottom()),
                        ],
                        Stroke::new(1.0, with_alpha(CARD_BORDER, 180)),
                    );

                    // Header drag region (keeps Close button clickable)
                    if resize_dir.is_none() {
                        let drag_right = (close_min_x - 10.0).max(header_rect.left() + 40.0);
                        let drag_rect = Rect::from_min_max(
                            header_rect.min,
                            Pos2::new(drag_right, header_rect.bottom()),
                        );
                        let drag = ui.interact(
                            drag_rect,
                            ui.scope_id().with("settings_drag"),
                            Sense::click_and_drag(),
                        );
                        if drag.hovered() && !popup_ctx.egui_is_using_pointer() && !cursor_lock {
                            popup_ctx.set_cursor_icon(CursorIcon::Grab);
                        }
                        if drag.drag_started_by(egui::PointerButton::Primary) {
                            popup_ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    }

                    let body_rect = Rect::from_min_max(
                        Pos2::new(full_rect.left(), header_rect.bottom() + 1.0),
                        full_rect.right_bottom(),
                    );

                    // Narrow layout switches sidebar -> horizontal tab bar
                    let wide_sidebar = body_rect.width() >= 560.0;
                    let content_rect = if wide_sidebar {
                        let sidebar_w = 160.0;
                        let sidebar_rect = Rect::from_min_max(
                            body_rect.min,
                            Pos2::new(body_rect.left() + sidebar_w, body_rect.bottom()),
                        );
                        ui.painter().rect_filled(
                            sidebar_rect,
                            CornerRadius {
                                nw: 0,
                                ne: 0,
                                sw: WINDOW_RADIUS,
                                se: 0,
                            },
                            with_alpha(SETTINGS_SIDEBAR_BG, 232),
                        );
                        ui.painter().line_segment(
                            [
                                Pos2::new(sidebar_rect.right(), sidebar_rect.top()),
                                Pos2::new(sidebar_rect.right(), sidebar_rect.bottom() - 1.0),
                            ],
                            Stroke::new(1.0, with_alpha(CARD_BORDER, 180)),
                        );

                        if let Ok(mut state) = bridge.lock() {
                            let sb_inner = sidebar_rect.shrink2(egui::vec2(12.0, 14.0));
                            let mut sb_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(sb_inner));
                            sb_ui.set_clip_rect(sb_inner);
                            sb_ui.spacing_mut().item_spacing.y = 6.0;
                            let btn_w = sb_inner.width();
                            for (tab, icon, label) in [
                                (SettingsTab::General, HeaderIcon::Gear, "General"),
                                (SettingsTab::Audio, HeaderIcon::Speaker, "Audio"),
                                (SettingsTab::AiContext, HeaderIcon::Chip, "AI & Context"),
                            ] {
                                let active = state.settings_tab == tab;
                                if settings_nav_button(&mut sb_ui, icon, label, active, btn_w)
                                    .clicked()
                                {
                                    state.settings_tab = tab;
                                }
                            }
                        }

                        Rect::from_min_max(
                            Pos2::new(sidebar_rect.right() + 1.0, body_rect.top()),
                            body_rect.right_bottom(),
                        )
                    } else {
                        let tabbar_h = 46.0;
                        let tabbar_rect = Rect::from_min_size(
                            body_rect.min,
                            egui::vec2(body_rect.width(), tabbar_h),
                        );
                        ui.painter().rect_filled(
                            tabbar_rect,
                            CornerRadius::ZERO,
                            with_alpha(SETTINGS_SIDEBAR_BG, 232),
                        );
                        ui.painter().line_segment(
                            [
                                Pos2::new(tabbar_rect.left() + 1.0, tabbar_rect.bottom()),
                                Pos2::new(tabbar_rect.right() - 1.0, tabbar_rect.bottom()),
                            ],
                            Stroke::new(1.0, with_alpha(CARD_BORDER, 180)),
                        );
                        if let Ok(mut state) = bridge.lock() {
                            let tb_inner = tabbar_rect.shrink2(egui::vec2(12.0, 5.0));
                            let mut tb_ui =
                                ui.new_child(egui::UiBuilder::new().max_rect(tb_inner));
                            tb_ui.set_clip_rect(tb_inner);
                            tb_ui.columns(3, |cols| {
                                for (idx, (tab, icon, label)) in [
                                    (SettingsTab::General, HeaderIcon::Gear, "General"),
                                    (SettingsTab::Audio, HeaderIcon::Speaker, "Audio"),
                                    (SettingsTab::AiContext, HeaderIcon::Chip, "AI & Context"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let active = state.settings_tab == tab;
                                    let w = cols[idx].available_width();
                                    if settings_nav_button(&mut cols[idx], icon, label, active, w)
                                        .clicked()
                                    {
                                        state.settings_tab = tab;
                                    }
                                }
                            });
                        }
                        Rect::from_min_max(
                            Pos2::new(body_rect.left(), tabbar_rect.bottom() + 1.0),
                            body_rect.right_bottom(),
                        )
                    };

                    // Right content area: 16px padding, 12px card gaps, independent vertical scrolling
                    let scroll_outer = content_rect.shrink2(egui::vec2(16.0, 14.0));
                    let footer_h = 14.0;
                    let scroll_rect = Rect::from_min_max(
                        scroll_outer.min,
                        Pos2::new(
                            scroll_outer.right(),
                            (scroll_outer.bottom() - footer_h - 4.0).max(scroll_outer.top() + 60.0),
                        ),
                    );
                    let grip_rect = Rect::from_min_max(
                        Pos2::new(scroll_outer.left(), scroll_rect.bottom() + 2.0),
                        scroll_outer.right_bottom(),
                    );

                    {
                        let mut scroll_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
                        scroll_ui.set_clip_rect(scroll_rect);
                        let ui = &mut scroll_ui;
                        egui::ScrollArea::vertical()
                            .id_salt("settings_scroll")
                            .max_height(scroll_rect.height().max(40.0))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Leave breathing room for the vertical scrollbar so card borders & keycaps never clip.
                                ui.set_width((ui.available_width() - 10.0).max(180.0));
                                let Ok(mut state_guard) = bridge.lock() else {
                                    return;
                                };
                                let state = &mut *state_guard;

                                match state.settings_tab {
                                    SettingsTab::General => {
                                        // Appearance card (Opacity 35-96% & Font Size 11-20px)
                                        settings_card(
                                            ui,
                                            HeaderIcon::Palette,
                                            PRIMARY_ACCENT,
                                            "Appearance",
                                            Some("Customize the look and feel"),
                                            |ui| {
                                                let avail_w = ui.available_width();
                                                let two_col = avail_w >= 470.0;
                                                let mut render_opacity = |ui: &mut egui::Ui, sw: f32| {
                                                    let mut chg = false;
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new("Opacity")
                                                                .size(13.0)
                                                                .color(TEXT_SECONDARY),
                                                        );
                                                        ui.spacing_mut().slider_width = sw;
                                                        if ui
                                                            .add(
                                                                egui::Slider::new(
                                                                    &mut state.overlay_opacity,
                                                                    0.35..=0.96,
                                                                )
                                                                .trailing_fill(true)
                                                                .show_value(false),
                                                            )
                                                            .changed()
                                                        {
                                                            chg = true;
                                                        }
                                                        value_chip(
                                                            ui,
                                                            &format!(
                                                                "{:.0}%",
                                                                state.overlay_opacity * 100.0
                                                            ),
                                                        );
                                                    });
                                                    chg
                                                };
                                                let mut render_font = |ui: &mut egui::Ui, sw: f32| {
                                                    let mut chg = false;
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new("Font Size")
                                                                .size(13.0)
                                                                .color(TEXT_SECONDARY),
                                                        );
                                                        ui.spacing_mut().slider_width = sw;
                                                        if ui
                                                            .add(
                                                                egui::Slider::new(
                                                                    &mut state.font_size,
                                                                    11.0..=20.0,
                                                                )
                                                                .step_by(0.5)
                                                                .trailing_fill(true)
                                                                .show_value(false),
                                                            )
                                                            .changed()
                                                        {
                                                            chg = true;
                                                        }
                                                        value_chip(
                                                            ui,
                                                            &format!("{:.0}px", state.font_size),
                                                        );
                                                    });
                                                    chg
                                                };
                                                if two_col {
                                                    ui.columns(2, |cols| {
                                                        let sw0 = (cols[0].available_width() - 122.0)
                                                            .max(54.0);
                                                        if render_opacity(&mut cols[0], sw0) {
                                                            need_root_repaint = true;
                                                        }
                                                        let sw1 = (cols[1].available_width() - 130.0)
                                                            .max(54.0);
                                                        if render_font(&mut cols[1], sw1) {
                                                            need_root_repaint = true;
                                                        }
                                                    });
                                                } else {
                                                    let sw = (avail_w - 130.0).max(70.0);
                                                    if render_opacity(ui, sw) {
                                                        need_root_repaint = true;
                                                    }
                                                    ui.add_space(6.0);
                                                    if render_font(ui, sw) {
                                                        need_root_repaint = true;
                                                    }
                                                }
                                            },
                                        );

                                        ui.add_space(12.0);

                                        // Stealth & Capture Protection card
                                        if render_capture_guard_card(
                                            ui,
                                            &mut state.exclude_from_capture,
                                            &mut state.show_in_taskbar,
                                            &mut state.prevent_focus_steal,
                                            &mut state.cursor_undetectable,
                                            &state.capture_status,
                                        ) {
                                            need_root_repaint = true;
                                        }

                                        ui.add_space(12.0);

                                        // Hotkeys card (2 columns on wide, 1 column on narrow)
                                        render_hotkeys_card(ui, &state.hotkey_statuses);

                                        ui.add_space(12.0);

                                        // App Updates & Reset row/card
                                        settings_card(
                                            ui,
                                            HeaderIcon::Reset,
                                            TEXT_SECONDARY,
                                            "Updates & Defaults",
                                            None,
                                            |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Current: v{CURRENT_VERSION}"
                                                        ))
                                                        .size(12.5)
                                                        .color(TEXT_MUTED),
                                                    );
                                                    let busy = matches!(
                                                        state.update_status,
                                                        UpdateStatus::Checking
                                                            | UpdateStatus::Downloading { .. }
                                                            | UpdateStatus::Installing(_)
                                                    );
                                                    let check_lbl = if matches!(
                                                        state.update_status,
                                                        UpdateStatus::Checking
                                                    ) {
                                                        "Checking..."
                                                    } else {
                                                        "Check Updates"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !busy,
                                                            egui::Button::new(check_lbl).small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        state.check_update_requested = true;
                                                        need_root_repaint = true;
                                                    }

                                                    let update_btn_label = match &state.update_status {
                                                        UpdateStatus::Available(info) => Some(
                                                            format!(
                                                                "One-Click Update ({})",
                                                                info.tag_name
                                                            ),
                                                        ),
                                                        UpdateStatus::Downloading {
                                                            tag,
                                                            downloaded,
                                                            total,
                                                        } => {
                                                            if *total > 0 {
                                                                let pct = ((*downloaded as f64
                                                                    / *total as f64)
                                                                    * 100.0)
                                                                    .min(100.0);
                                                                Some(format!(
                                                                    "Downloading {tag} ({pct:.0}%)"
                                                                ))
                                                            } else {
                                                                Some(format!(
                                                                    "Downloading {tag}..."
                                                                ))
                                                            }
                                                        }
                                                        UpdateStatus::Installing(tag) => {
                                                            Some(format!("Restarting {tag}..."))
                                                        }
                                                        _ => None,
                                                    };
                                                    if let Some(label) = update_btn_label
                                                        && accent_button(ui, &label, !busy)
                                                            .on_hover_text(
                                                                "Stream download & instant binary hot-swap",
                                                            )
                                                            .clicked()
                                                    {
                                                        state.one_click_update_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    let reset_btn = egui::Button::new(
                                                        RichText::new("↻  Reset Settings")
                                                            .size(12.5)
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .fill(SETTINGS_INPUT_BG)
                                                    .stroke(Stroke::new(1.0, CARD_BORDER))
                                                    .corner_radius(CornerRadius::same(10))
                                                    .min_size(egui::vec2(124.0, 32.0));
                                                    if ui
                                                        .add(reset_btn)
                                                        .on_hover_text(
                                                            "Reset UI, model, and speaker defaults (keeps saved API keys & context)",
                                                        )
                                                        .clicked()
                                                    {
                                                        state.reset_settings_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                });

                                                if let UpdateStatus::Downloading {
                                                    downloaded,
                                                    total,
                                                    ..
                                                } = &state.update_status
                                                {
                                                    ui.add_space(6.0);
                                                    let frac = if *total > 0 {
                                                        (*downloaded as f32 / *total as f32)
                                                            .clamp(0.0, 1.0)
                                                    } else {
                                                        0.0
                                                    };
                                                    ui.add(
                                                        egui::ProgressBar::new(frac)
                                                            .desired_width(ui.available_width())
                                                            .desired_height(6.0)
                                                            .fill(PRIMARY_ACCENT),
                                                    );
                                                }
                                                let (st_text, st_color) = match &state.update_status {
                                                    UpdateStatus::Idle => (
                                                        "Checks github.com/satyakiabhijit/MeetMate releases"
                                                            .to_string(),
                                                        TEXT_MUTED,
                                                    ),
                                                    UpdateStatus::Checking => (
                                                        "Checking GitHub Releases...".to_string(),
                                                        TEXT_MUTED,
                                                    ),
                                                    UpdateStatus::UpToDate(v) => (
                                                        format!(
                                                            "You are on the latest version (v{v})."
                                                        ),
                                                        LISTENING_GREEN,
                                                    ),
                                                    UpdateStatus::NoReleasesYet => (
                                                        "No GitHub releases published yet."
                                                            .to_string(),
                                                        TEXT_MUTED,
                                                    ),
                                                    UpdateStatus::Available(info) => {
                                                        let mb = info.asset.size as f64
                                                            / (1024.0 * 1024.0);
                                                        let summary = if info.notes.is_empty() {
                                                            format!(
                                                                "{} ready ({mb:.1} MB) — instant update.",
                                                                info.tag_name
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} ready ({mb:.1} MB):\n{}",
                                                                info.tag_name, info.notes
                                                            )
                                                        };
                                                        (summary, LISTENING_GREEN)
                                                    }
                                                    UpdateStatus::Downloading {
                                                        tag,
                                                        downloaded,
                                                        total,
                                                    } => {
                                                        let dl_mb =
                                                            *downloaded as f64 / (1024.0 * 1024.0);
                                                        if *total > 0 {
                                                            let tot_mb =
                                                                *total as f64 / (1024.0 * 1024.0);
                                                            (
                                                                format!(
                                                                    "Downloading {tag}: {dl_mb:.1} / {tot_mb:.1} MB"
                                                                ),
                                                                THEM_SPEAKER,
                                                            )
                                                        } else {
                                                            (
                                                                format!(
                                                                    "Downloading {tag}: {dl_mb:.1} MB..."
                                                                ),
                                                                THEM_SPEAKER,
                                                            )
                                                        }
                                                    }
                                                    UpdateStatus::Installing(tag) => (
                                                        format!(
                                                            "Installed {tag} — restarting now..."
                                                        ),
                                                        LISTENING_GREEN,
                                                    ),
                                                    UpdateStatus::Error(err) => {
                                                        (format!("Update failed: {err}"), ERROR_RED)
                                                    }
                                                };
                                                ui.add_space(4.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(st_text)
                                                            .size(12.0)
                                                            .color(st_color),
                                                    )
                                                    .wrap(),
                                                );
                                                if matches!(
                                                    state.update_status,
                                                    UpdateStatus::Error(_)
                                                ) {
                                                    ui.hyperlink_to(
                                                        RichText::new("Open GitHub Releases ↗")
                                                            .size(12.0)
                                                            .color(BUTTON_HOVER),
                                                        "https://github.com/satyakiabhijit/MeetMate/releases/latest",
                                                    );
                                                }
                                            },
                                        );
                                    }

                                    SettingsTab::Audio => {
                                        settings_card(
                                            ui,
                                            HeaderIcon::Speaker,
                                            THEM_SPEAKER,
                                            "Audio Devices",
                                            Some("WASAPI loopback (Them) and microphone (Me) with live levels"),
                                            |ui| {
                                                render_audio_device_meter(
                                                    ui,
                                                    "Them",
                                                    "Output Loopback",
                                                    THEM_SPEAKER,
                                                    &state.them_status,
                                                    state.paused,
                                                );
                                                ui.add_space(10.0);
                                                render_audio_device_meter(
                                                    ui,
                                                    "Me",
                                                    "Microphone Input",
                                                    ME_SPEAKER,
                                                    &state.me_status,
                                                    state.paused,
                                                );
                                                ui.add_space(12.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    let recording = state.wav_remaining_secs.is_some();
                                                    let btn_text = match state.wav_remaining_secs {
                                                        Some(rem) => format!("Recording {rem:.1}s..."),
                                                        None => "Save 10s WAV".to_string(),
                                                    };
                                                    let enabled = !recording && !state.paused;
                                                    if accent_button(ui, &btn_text, enabled)
                                                        .on_disabled_hover_text("Unpause to capture 10s WAV")
                                                        .clicked()
                                                    {
                                                        state.start_wav_requested = true;
                                                        need_root_repaint = true;
                                                    }

                                                    let sample_btn = egui::Button::new(
                                                        RichText::new("+ Sample")
                                                            .size(12.0)
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .fill(SETTINGS_INPUT_BG)
                                                    .stroke(Stroke::new(1.0, CARD_BORDER))
                                                    .corner_radius(CornerRadius::same(10));
                                                    if ui
                                                        .add(sample_btn)
                                                        .on_hover_text(
                                                            "Insert sample question & trigger answer test",
                                                        )
                                                        .clicked()
                                                    {
                                                        state.add_sample_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                });

                                                if let Some((them_path, me_path)) = &state.last_wav_paths {
                                                    ui.add_space(6.0);
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "Them: {them_path}\nMe: {me_path}"
                                                            ))
                                                            .size(12.0)
                                                            .color(LISTENING_GREEN),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            },
                                        );

                                        ui.add_space(12.0);

                                        settings_card(
                                            ui,
                                            HeaderIcon::Chat,
                                            ME_SPEAKER,
                                            "Speakers & Session",
                                            Some("Headphone echo guard, local speaker embeddings, and session export"),
                                            |ui| {
                                                let hp_status = classify_output_device_headphone_status(
                                                    &state.them_status.device_name,
                                                );
                                                let (hp_msg, hp_color) = match hp_status {
                                                    HeadphoneStatus::HeadphonesConnected => (
                                                        "Headphones detected — source separation clean",
                                                        LISTENING_GREEN,
                                                    ),
                                                    HeadphoneStatus::SpeakersDetected => (
                                                        "Speakers detected — plug in headphones to stop echo",
                                                        if state.headphones_override_confirmed {
                                                            PAUSED_AMBER
                                                        } else {
                                                            ERROR_RED
                                                        },
                                                    ),
                                                    HeadphoneStatus::Unverified => (
                                                        "Verify headphones are worn to prevent mic bleed",
                                                        PAUSED_AMBER,
                                                    ),
                                                };
                                                ui.label(RichText::new(hp_msg).size(12.5).color(hp_color));
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new("Using 3.5mm headphones (override)")
                                                            .size(12.5)
                                                            .color(TEXT_SECONDARY),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(egui::Align::Center),
                                                        |ui| {
                                                            if toggle_switch(
                                                                ui,
                                                                &mut state.headphones_override_confirmed,
                                                            )
                                                            .changed()
                                                            {
                                                                need_root_repaint = true;
                                                            }
                                                        },
                                                    );
                                                });
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Mic speaker-echo lines removed: {}",
                                                        state.echo_suppressed_count
                                                    ))
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                                );

                                                ui.add_space(6.0);
                                                let (eng_txt, eng_col) = match &state.speaker_engine_state {
                                                    SpeakerEngineState::Ready { model_name } => (
                                                        format!("Local CPU Embeddings: {model_name}"),
                                                        LISTENING_GREEN,
                                                    ),
                                                    SpeakerEngineState::ModelMissing { expected_path } => (
                                                        format!("Model missing: {expected_path}"),
                                                        ERROR_RED,
                                                    ),
                                                    SpeakerEngineState::InitError(e) => (
                                                        format!("Speaker engine: {e}"),
                                                        PAUSED_AMBER,
                                                    ),
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(eng_txt).size(12.0).color(eng_col),
                                                    )
                                                    .wrap(),
                                                );

                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new("Speaker Confidence:")
                                                            .size(13.0)
                                                            .color(TEXT_SECONDARY),
                                                    );
                                                    ui.spacing_mut().slider_width =
                                                        (ui.available_width() - 200.0).max(70.0);
                                                    if ui
                                                        .add(
                                                            egui::Slider::new(
                                                                &mut state.speaker_confidence_threshold,
                                                                MIN_CONFIDENCE_THRESHOLD
                                                                    ..=MAX_CONFIDENCE_THRESHOLD,
                                                            )
                                                            .trailing_fill(true)
                                                            .show_value(false),
                                                        )
                                                        .changed()
                                                    {
                                                        need_root_repaint = true;
                                                    }
                                                    value_chip(
                                                        ui,
                                                        &format!(
                                                            "{:.2}",
                                                            state.speaker_confidence_threshold
                                                        ),
                                                    );
                                                });

                                                if !state.known_speakers.is_empty() {
                                                    ui.add_space(6.0);
                                                    ui.label(
                                                        RichText::new("Active Them Speakers:")
                                                            .size(12.0)
                                                            .color(TEXT_MUTED),
                                                    );
                                                    let speakers_snapshot = state.known_speakers.clone();
                                                    for (sid, mut name) in speakers_snapshot {
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                RichText::new(format!("#{sid}:"))
                                                                    .size(12.5)
                                                                    .color(THEM_SPEAKER),
                                                            );
                                                            let name_w = (ui.available_width() - 40.0)
                                                                .clamp(90.0, 220.0);
                                                            let resp = ui.add_sized(
                                                                [name_w, 32.0],
                                                                egui::TextEdit::singleline(&mut name),
                                                            );
                                                            if resp.changed() {
                                                                state.rename_requests.push((sid, name));
                                                                need_root_repaint = true;
                                                            }
                                                        });
                                                    }
                                                }

                                                ui.add_space(8.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    let export_lbl = if state.export_picking {
                                                        "Choose Save Location..."
                                                    } else {
                                                        "Export Session (.md)"
                                                    };
                                                    if accent_button(
                                                        ui,
                                                        export_lbl,
                                                        !state.export_picking,
                                                    )
                                                    .on_hover_text(
                                                        "Choose where to save questions, answers, code blocks & speaker transcript (.md)",
                                                    )
                                                    .clicked()
                                                    {
                                                        state.export_session_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                    if ui
                                                        .small_button("End Meeting / Delete Voice Embeddings")
                                                        .on_hover_text(
                                                            "Clear transcript and delete all in-memory voice embeddings",
                                                        )
                                                        .clicked()
                                                    {
                                                        state.reset_speakers_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                });
                                                if let Some(export_path) = &state.last_export_path {
                                                    ui.add_space(4.0);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(format!(
                                                                    "Exported: {export_path}"
                                                                ))
                                                                .size(12.0)
                                                                .color(LISTENING_GREEN),
                                                            )
                                                            .wrap(),
                                                        );
                                                        if ui.small_button("Open Folder").clicked() {
                                                            platform::file_dialog::reveal_in_explorer(
                                                                export_path,
                                                            );
                                                        }
                                                    });
                                                }
                                            },
                                        );
                                    }

                                    SettingsTab::AiContext => {
                                        settings_card(
                                            ui,
                                            HeaderIcon::Chip,
                                            PRIMARY_ACCENT,
                                            "AI Keys & Models",
                                            Some("Configure Gemini Live transcription, answer models, and Groq failover"),
                                            |ui| {
                                                if render_api_key_row(
                                                    ui,
                                                    "Gemini Key",
                                                    "Gemini API key (STT & Answers)",
                                                    "Test Gemini Live STT WebSocket connection",
                                                    "How to get a free Gemini API key",
                                                    "Google AI Studio — Free Gemini Key",
                                                    "Open Google AI Studio ↗",
                                                    "https://aistudio.google.com/apikey",
                                                    &[
                                                        "1. Open Google AI Studio and sign in with Google.",
                                                        "2. Click 'Create API key' (free tier needs no billing).",
                                                        "3. Copy the key (AIza...), paste above, click Test then Save & Apply.",
                                                    ],
                                                    &mut state.gemini_key_draft,
                                                    &mut state.show_gemini_key,
                                                    &mut state.show_gemini_key_guide,
                                                    &mut state.apply_ai_status,
                                                    &mut state.apply_ai_saved_at,
                                                    &mut state.gemini_testing,
                                                    &mut state.gemini_test_status,
                                                    &mut state.test_gemini_requested,
                                                    "Testing Gemini Live connection...",
                                                    "Gemini",
                                                ) {
                                                    need_root_repaint = true;
                                                }
                                                ui.add_space(8.0);

                                                if render_api_key_row(
                                                    ui,
                                                    "Groq Key",
                                                    "Groq free key (console.groq.com)",
                                                    "Test Groq key with selected Groq model",
                                                    "How to get a free Groq API key",
                                                    "Groq Console — Free API Key",
                                                    "Open Groq Console ↗",
                                                    "https://console.groq.com/keys",
                                                    &[
                                                        "1. Open Groq Console and sign in (free tier included).",
                                                        "2. Click 'Create API Key', enter a name, and submit.",
                                                        "3. Copy the key (gsk_...), paste above, click Test then Save & Apply.",
                                                    ],
                                                    &mut state.groq_key_draft,
                                                    &mut state.show_groq_key,
                                                    &mut state.show_groq_key_guide,
                                                    &mut state.apply_ai_status,
                                                    &mut state.apply_ai_saved_at,
                                                    &mut state.groq_testing,
                                                    &mut state.groq_test_status,
                                                    &mut state.test_groq_requested,
                                                    "Testing Groq connection...",
                                                    "Groq",
                                                ) {
                                                    need_root_repaint = true;
                                                }
                                                ui.add_space(10.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new("Language:")
                                                            .size(13.0)
                                                            .color(TEXT_SECONDARY),
                                                    );
                                                    if ui
                                                        .add_sized(
                                                            [96.0, 36.0],
                                                            egui::TextEdit::singleline(
                                                                &mut state.language_draft,
                                                            )
                                                            .hint_text("en-US")
                                                            .align(egui::Align2::LEFT_CENTER),
                                                        )
                                                        .changed()
                                                    {
                                                        state.apply_ai_status = None;
                                                        state.apply_ai_saved_at = None;
                                                    }
                                                    ui.add_space(8.0);
                                                    ui.label(
                                                        RichText::new("STT Model:")
                                                            .size(13.0)
                                                            .color(TEXT_SECONDARY),
                                                    );
                                                    let stt_w =
                                                        (ui.available_width() - 8.0).max(140.0);
                                                    if ui
                                                        .add_sized(
                                                            [stt_w, 36.0],
                                                            egui::TextEdit::singleline(
                                                                &mut state.stt_model,
                                                            )
                                                            .hint_text("gemini-transcribe-live-1")
                                                            .align(egui::Align2::LEFT_CENTER),
                                                        )
                                                        .changed()
                                                    {
                                                        state.apply_ai_status = None;
                                                        state.apply_ai_saved_at = None;
                                                    }
                                                });
                                                ui.add_space(8.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label(
                                                        RichText::new("Answer By:")
                                                            .size(13.0)
                                                            .color(TEXT_SECONDARY),
                                                    );
                                                    for (prov, lbl) in [
                                                        (AnswerProvider::Google, "Google Gemini"),
                                                        (AnswerProvider::Groq, "Groq"),
                                                    ] {
                                                        let selected = state.answer_provider == prov;
                                                        let fill = if selected {
                                                            PRIMARY_ACCENT
                                                        } else {
                                                            SETTINGS_INPUT_BG
                                                        };
                                                        let txt = if selected {
                                                            Color32::WHITE
                                                        } else {
                                                            TEXT_PRIMARY
                                                        };
                                                        let btn = egui::Button::new(
                                                            RichText::new(lbl)
                                                                .size(12.5)
                                                                .color(txt),
                                                        )
                                                        .fill(fill)
                                                        .stroke(Stroke::new(1.0, CARD_BORDER))
                                                        .corner_radius(CornerRadius::same(10))
                                                        .min_size(egui::vec2(0.0, 32.0));
                                                        if ui.add(btn).clicked() {
                                                            state.answer_provider = prov;
                                                            state.answer_test_status = None;
                                                            need_root_repaint = true;
                                                        }
                                                    }
                                                    let ans_lbl = if state.answer_testing {
                                                        "..."
                                                    } else {
                                                        "Test"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !state.answer_testing,
                                                            egui::Button::new(ans_lbl).small(),
                                                        )
                                                        .on_hover_text(
                                                            "Test selected Answer Engine streaming response",
                                                        )
                                                        .clicked()
                                                    {
                                                        state.answer_testing = true;
                                                        state.answer_test_status = None;
                                                        state.test_answer_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                });
                                                if state.answer_testing {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Testing {} answers...",
                                                            state.answer_provider.label()
                                                        ))
                                                        .size(12.0)
                                                        .color(TEXT_MUTED),
                                                    );
                                                } else if let Some(res) = &state.answer_test_status {
                                                    let (msg, color) = match res {
                                                        Ok(ok) => (
                                                            format!(
                                                                "{}: {ok}",
                                                                state.answer_provider.label()
                                                            ),
                                                            LISTENING_GREEN,
                                                        ),
                                                        Err(err) => (
                                                            format!(
                                                                "{}: {err}",
                                                                state.answer_provider.label()
                                                            ),
                                                            ERROR_RED,
                                                        ),
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(msg)
                                                                .size(12.0)
                                                                .color(color),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                ui.add_space(6.0);

                                                let (primary_sel, backup_sel, model_list) =
                                                    match state.answer_provider {
                                                        AnswerProvider::Google => (
                                                            &mut state.google_primary_model,
                                                            &mut state.google_backup_model,
                                                            &state.google_models,
                                                        ),
                                                        AnswerProvider::Groq => (
                                                            &mut state.groq_primary_model,
                                                            &mut state.groq_backup_model,
                                                            &state.groq_models,
                                                        ),
                                                    };
                                                render_model_combo(
                                                    ui,
                                                    "primary_answer_combo",
                                                    "Main Model:",
                                                    primary_sel,
                                                    model_list,
                                                );
                                                ui.add_space(6.0);
                                                render_model_combo(
                                                    ui,
                                                    "backup_answer_combo",
                                                    "Backup Model:",
                                                    backup_sel,
                                                    model_list,
                                                );
                                            },
                                        );

                                        ui.add_space(12.0);

                                        settings_card(
                                            ui,
                                            HeaderIcon::Chat,
                                            BUTTON_HOVER,
                                            "Context Notes & Save",
                                            Some("Add your resume or role summary so answers stay grounded in your background"),
                                            |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    ui.label(
                                                        RichText::new("PDF → Context:")
                                                            .size(12.0)
                                                            .color(TEXT_MUTED),
                                                    );
                                                    ui.hyperlink_to(
                                                        RichText::new("Gemini ↗")
                                                            .size(12.0)
                                                            .color(BUTTON_HOVER),
                                                        "https://gemini.google.com",
                                                    );
                                                    ui.hyperlink_to(
                                                        RichText::new("ChatGPT ↗")
                                                            .size(12.0)
                                                            .color(BUTTON_HOVER),
                                                        "https://chatgpt.com",
                                                    );
                                                    ui.hyperlink_to(
                                                        RichText::new("Claude ↗")
                                                            .size(12.0)
                                                            .color(BUTTON_HOVER),
                                                        "https://claude.ai",
                                                    );
                                                    if ui
                                                        .small_button("Copy PDF Prompt")
                                                        .on_hover_text("Copy prompt to extract meeting context from your PDF/resume")
                                                        .clicked()
                                                    {
                                                        popup_ctx.copy_text(
                                                            "Summarize my attached PDF/resume into concise bullet points covering my role, skills, key projects, metrics, and background so I can paste it into my MeetMate context notes.".to_string(),
                                                        );
                                                    }
                                                });
                                                ui.add_space(6.0);
                                                if ui
                                                    .add_sized(
                                                        [ui.available_width(), 96.0],
                                                        egui::TextEdit::multiline(
                                                            &mut state.context_notes_draft,
                                                        )
                                                        .hint_text("Upload your PDF in Gemini/ChatGPT/Claude above, then paste the summary here..."),
                                                    )
                                                    .changed()
                                                {
                                                    state.apply_ai_status = None;
                                                    state.apply_ai_saved_at = None;
                                                }
                                                ui.add_space(10.0);

                                                let just_saved = state
                                                    .apply_ai_saved_at
                                                    .is_some_and(|t| {
                                                        t.elapsed() < Duration::from_secs(3)
                                                    });
                                                if just_saved {
                                                    popup_ctx.request_repaint_after(
                                                        Duration::from_millis(250),
                                                    );
                                                }

                                                ui.horizontal_wrapped(|ui| {
                                                    let save_label = if just_saved {
                                                        "✓ Saved"
                                                    } else {
                                                        "Save & Apply"
                                                    };
                                                    if accent_button(ui, save_label, true).clicked()
                                                    {
                                                        state.apply_ai_status = None;
                                                        state.apply_ai_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                    if ui.small_button("Refresh Models").clicked() {
                                                        state.refresh_models_requested = true;
                                                        need_root_repaint = true;
                                                    }
                                                    ui.label(
                                                        RichText::new(&state.models_status)
                                                            .size(12.0)
                                                            .color(TEXT_MUTED),
                                                    );
                                                });
                                                if let Some(res) = &state.apply_ai_status {
                                                    ui.add_space(4.0);
                                                    let (msg, color) = match res {
                                                        Ok(ok) => (ok.as_str(), LISTENING_GREEN),
                                                        Err(err) => (err.as_str(), ERROR_RED),
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(msg)
                                                                .size(12.0)
                                                                .color(color),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                                ui.add_space(6.0);
                                                render_stt_status_line(
                                                    ui,
                                                    "Them",
                                                    &state.them_stt_state,
                                                );
                                                render_stt_status_line(
                                                    ui,
                                                    "Me",
                                                    &state.me_stt_state,
                                                );
                                            },
                                        );
                                    }
                                }
                            });
                    }

                    {
                        let mut footer_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(grip_rect));
                        footer_ui.set_clip_rect(grip_rect);
                        footer_ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                paint_resize_grip(ui);
                            },
                        );
                    }
                });

                if popup_ctx.input(|i| i.viewport().close_requested()) {
                    if let Ok(mut state) = bridge.lock() {
                        state.close_requested = true;
                    }
                    need_root_repaint = true;
                }

                if need_root_repaint {
                    root_ctx.request_repaint();
                }

                if bridge.lock().map(|s| s.cursor_undetectable).unwrap_or(false) {
                    popup_ctx.output_mut(|o| o.cursor_icon = CursorIcon::Default);
                }
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_api_key_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    test_tooltip: &str,
    info_tooltip: &str,
    guide_title: &str,
    guide_link_label: &str,
    guide_url: &str,
    guide_steps: &[&str],
    draft: &mut String,
    show_key: &mut bool,
    show_guide: &mut bool,
    apply_status: &mut Option<Result<String, String>>,
    apply_saved_at: &mut Option<Instant>,
    testing: &mut bool,
    test_status: &mut Option<Result<String, String>>,
    test_requested: &mut bool,
    testing_label: &str,
    provider_prefix: &str,
) -> bool {
    let mut need_root_repaint = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.5).color(TEXT_SECONDARY));
        let edit_w = (ui.available_width() - 128.0).max(56.0);
        if ui
            .add_sized(
                [edit_w, 32.0],
                egui::TextEdit::singleline(draft)
                    .password(!*show_key)
                    .hint_text(hint)
                    .align(egui::Align2::LEFT_CENTER),
            )
            .changed()
        {
            *apply_status = None;
            *apply_saved_at = None;
        }
        if ui.small_button(if *show_key { "Hide" } else { "Show" }).clicked() {
            *show_key = !*show_key;
        }
        let test_lbl = if *testing { "..." } else { "Test" };
        if ui
            .add_enabled(!*testing, egui::Button::new(test_lbl).small())
            .on_hover_text(test_tooltip)
            .clicked()
        {
            *testing = true;
            *test_status = None;
            *test_requested = true;
            need_root_repaint = true;
        }
        let info_fill = if *show_guide {
            PRIMARY_ACCENT
        } else {
            with_alpha(ANSWER_CARD_BG, 220)
        };
        let info_txt = if *show_guide { Color32::WHITE } else { TEXT_PRIMARY };
        let info_btn = egui::Button::new(RichText::new("i").strong().size(11.0).color(info_txt))
            .fill(info_fill)
            .stroke(Stroke::new(1.0, CARD_BORDER))
            .corner_radius(CornerRadius::same(PILL_RADIUS))
            .min_size(egui::vec2(20.0, 20.0));
        if ui.add(info_btn).on_hover_text(info_tooltip).clicked() {
            *show_guide = !*show_guide;
        }
    });

    if *show_guide {
        ui.add_space(4.0);
        Frame::new()
            .fill(with_alpha(ANSWER_CARD_BG, 220))
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(1.0, with_alpha(PRIMARY_ACCENT, 140)))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(guide_title).strong().size(11.5).color(TEXT_PRIMARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.hyperlink_to(
                            RichText::new(guide_link_label).size(11.0).color(BUTTON_HOVER),
                            guide_url,
                        );
                    });
                });
                ui.add_space(3.0);
                for step in guide_steps {
                    ui.add(
                        egui::Label::new(RichText::new(*step).size(11.0).color(TEXT_MUTED)).wrap(),
                    );
                }
            });
    }

    if *testing {
        ui.label(RichText::new(testing_label).size(11.0).color(TEXT_MUTED));
    } else if let Some(res) = test_status {
        let (msg, color) = match res {
            Ok(ok) => (format!("{provider_prefix}: {ok}"), LISTENING_GREEN),
            Err(err) => (format!("{provider_prefix}: {err}"), ERROR_RED),
        };
        ui.add(egui::Label::new(RichText::new(msg).size(11.0).color(color)).wrap());
    }
    need_root_repaint
}

fn render_model_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    label: &str,
    selected: &mut String,
    models: &[ModelInfo],
) {
    let wide = ui.available_width() >= 360.0;
    if wide {
        ui.horizontal(|ui| {
            ui.allocate_ui(egui::vec2(88.0, 36.0), |ui| {
                ui.label(RichText::new(label).size(13.0).color(TEXT_SECONDARY));
            });
            let total_w = (ui.available_width() - 8.0).max(140.0);
            let edit_w = (total_w * 0.54).max(100.0);
            let combo_w = (total_w - edit_w - 6.0).max(80.0);
            ui.add_sized(
                [edit_w, 36.0],
                egui::TextEdit::singleline(selected).align(egui::Align2::LEFT_CENTER),
            );
            egui::ComboBox::from_id_salt(id_salt)
                .width(combo_w)
                .selected_text(truncate_label(selected, 20))
                .show_ui(ui, |ui| {
                    for m in models {
                        ui.selectable_value(selected, m.id.clone(), &m.id);
                    }
                });
        });
    } else {
        ui.label(RichText::new(label).size(12.5).color(TEXT_SECONDARY));
        ui.horizontal(|ui| {
            let total_w = ui.available_width().max(160.0);
            let edit_w = (total_w * 0.56).max(88.0);
            let combo_w = (total_w - edit_w - 6.0).max(66.0);
            ui.add_sized(
                [edit_w, 34.0],
                egui::TextEdit::singleline(selected).align(egui::Align2::LEFT_CENTER),
            );
            egui::ComboBox::from_id_salt(id_salt)
                .width(combo_w)
                .selected_text(truncate_label(selected, 14))
                .show_ui(ui, |ui| {
                    for m in models {
                        ui.selectable_value(selected, m.id.clone(), &m.id);
                    }
                });
        });
    }
}

fn render_stt_alert(ui: &mut egui::Ui, msg: &str, is_error: bool) {
    let accent = if is_error { ERROR_RED } else { PAUSED_AMBER };
    let text_color = if is_error {
        Color32::from_rgb(0xFE, 0xCA, 0xCA)
    } else {
        Color32::from_rgb(0xFD, 0xE6, 0x8A)
    };
    Frame::new()
        .fill(with_alpha(accent, 34))
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0, with_alpha(accent, 175)))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(msg).strong().color(text_color).size(11.5)).wrap(),
            );
        });
}

fn render_stt_status_line(ui: &mut egui::Ui, label: &str, state: &SttConnectionState) {
    let (text, color) = match state {
        SttConnectionState::NoApiKey => ("Waiting for API key".to_string(), TEXT_MUTED),
        SttConnectionState::Connecting => ("Connecting...".to_string(), TEXT_MUTED),
        SttConnectionState::Connected => ("Connected (Live)".to_string(), LISTENING_GREEN),
        SttConnectionState::Rotating => ("Rotating session...".to_string(), THEM_SPEAKER),
        SttConnectionState::RateLimited(r) => (format!("Rate limited: {r}"), PAUSED_AMBER),
        SttConnectionState::AuthError(e) => (format!("Auth error: {e}"), ERROR_RED),
        SttConnectionState::Reconnecting { attempt, reason } => (
            format!("Reconnecting (#{attempt}): {}", truncate_label(reason, 24)),
            PAUSED_AMBER,
        ),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{label} STT:"))
                .size(11.5)
                .color(TEXT_MUTED),
        );
        ui.label(RichText::new(text).size(11.5).color(color));
    });
}

fn render_hotkeys_card(ui: &mut egui::Ui, hotkey_statuses: &[HotkeyRegistrationStatus]) {
    settings_card(
        ui,
        HeaderIcon::Keyboard,
        BUTTON_HOVER,
        "Hotkeys",
        Some("Quick actions to control MeetMate"),
        |ui| {
            let two_col = ui.available_width() >= 470.0;
            let render_row = |ui: &mut egui::Ui, hk: &HotkeyRegistrationStatus| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(hk.binding.action.label())
                            .size(13.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let c = if hk.registered {
                            TEXT_PRIMARY
                        } else {
                            PAUSED_AMBER
                        };
                        let keycap = Frame::new()
                            .fill(SETTINGS_INPUT_BG)
                            .corner_radius(CornerRadius::same(8))
                            .stroke(Stroke::new(1.0, CARD_BORDER))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.label(RichText::new(hk.binding.display()).size(12.0).color(c));
                            });
                        if let Some(err) = &hk.error {
                            keycap.response.on_hover_text(err);
                        }
                    });
                });
                ui.add_space(4.0);
            };

            if two_col && hotkey_statuses.len() > 1 {
                let mid = hotkey_statuses.len().div_ceil(2);
                let (left, right) = hotkey_statuses.split_at(mid);
                ui.columns(2, |cols| {
                    for hk in left {
                        render_row(&mut cols[0], hk);
                    }
                    for hk in right {
                        render_row(&mut cols[1], hk);
                    }
                });
            } else {
                for hk in hotkey_statuses {
                    render_row(ui, hk);
                }
            }
        },
    );
}

fn render_stealth_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let label_w = (ui.available_width() - 52.0).max(120.0);
        ui.allocate_ui(egui::vec2(label_w, 0.0), |ui| {
            ui.label(RichText::new(title).size(13.0).color(TEXT_PRIMARY));
            ui.add(egui::Label::new(RichText::new(subtitle).size(11.5).color(TEXT_MUTED)).wrap());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, value).changed() {
                changed = true;
            }
        });
    });
    changed
}

fn render_capture_guard_card(
    ui: &mut egui::Ui,
    exclude_from_capture: &mut bool,
    show_in_taskbar: &mut bool,
    prevent_focus_steal: &mut bool,
    cursor_undetectable: &mut bool,
    capture_status: &CaptureGuardStatus,
) -> bool {
    let mut changed = false;
    settings_card(
        ui,
        HeaderIcon::Shield,
        PRIMARY_ACCENT,
        "Stealth & Capture Protection",
        Some("Control screen-share invisibility, taskbar visibility, focus behavior, and cursor"),
        |ui| {
            if render_stealth_toggle_row(
                ui,
                "Invisible on Screen Share",
                "Applies WDA_EXCLUDEFROMCAPTURE so screen shares and screenshots omit MeetMate",
                exclude_from_capture,
            ) {
                changed = true;
            }
            ui.add_space(6.0);

            // Recessed aggregate status banner matching mockup
            let (dot_col, summary_lbl, summary_col, detail_txt) = if !capture_status.exclusion_enabled {
                (
                    ERROR_RED,
                    "Visible (0x00)".to_string(),
                    ERROR_RED,
                    "Screenshot Debug Mode is ON — visible to capture.",
                )
            } else if capture_status.all_protected {
                (
                    LISTENING_GREEN,
                    format!("Active (0x{:02X})", EXPECTED_AFFINITY),
                    LISTENING_GREEN,
                    "OS affinity applied to all MeetMate windows.",
                )
            } else if capture_status.reports.is_empty() {
                (
                    PAUSED_AMBER,
                    "Unverified".to_string(),
                    PAUSED_AMBER,
                    "Waiting for window handle verification.",
                )
            } else {
                (
                    ERROR_RED,
                    "Attention Required".to_string(),
                    ERROR_RED,
                    "Capture exclusion failed on one or more windows.",
                )
            };

            Frame::new()
                .fill(SETTINGS_INPUT_BG)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, with_alpha(CARD_BORDER, 200)))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (dot_r, _) =
                            ui.allocate_exact_size(egui::vec2(8.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(dot_r.center(), 4.0, dot_col);
                        ui.label(RichText::new("Status:").size(13.0).color(TEXT_SECONDARY));
                        ui.label(RichText::new(summary_lbl).strong().size(13.0).color(summary_col));
                        ui.label(RichText::new("|").size(13.0).color(CARD_BORDER));
                        ui.label(RichText::new(detail_txt).size(12.5).color(TEXT_SECONDARY));
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for report in &capture_status.reports {
                            let short_label = if report.label.starts_with("Main") {
                                "Main Overlay"
                            } else {
                                "Settings Window"
                            };
                            let (status_str, color) = if report.is_ok() {
                                (
                                    format!("{short_label}: 0x{:02X} Applied", report.actual_affinity),
                                    LISTENING_GREEN,
                                )
                            } else if !capture_status.exclusion_enabled
                                && report.applied
                                && report.verified
                            {
                                (
                                    format!("{short_label}: 0x{:02X} Visible", report.actual_affinity),
                                    ERROR_RED,
                                )
                            } else if !report.verified {
                                (
                                    format!("{short_label}: 0x{:02X} Unverified", report.actual_affinity),
                                    PAUSED_AMBER,
                                )
                            } else {
                                (format!("{short_label}: Failed"), ERROR_RED)
                            };
                            ui.label(RichText::new(status_str).size(12.0).color(color));
                        }
                    });
                });

            ui.add_space(10.0);
            let mut hidden_in_taskbar = !*show_in_taskbar;
            if render_stealth_toggle_row(
                ui,
                "Invisible in Taskbar & Alt+Tab",
                "Hides MeetMate from Windows Taskbar and Alt+Tab switcher (use Alt+Shift+O to show/hide)",
                &mut hidden_in_taskbar,
            ) {
                *show_in_taskbar = !hidden_in_taskbar;
                changed = true;
            }

            ui.add_space(8.0);
            if render_stealth_toggle_row(
                ui,
                "Invisible to Tab Switching (No Focus Steal)",
                "Keeps your browser or meeting window active when clicking or scrolling MeetMate (WS_EX_NOACTIVATE)",
                prevent_focus_steal,
            ) {
                changed = true;
            }

            ui.add_space(8.0);
            if render_stealth_toggle_row(
                ui,
                "Cursor Undetectability",
                "Keeps the pointer shape unchanged while hovering, clicking, resizing, or adjusting settings",
                cursor_undetectable,
            ) {
                changed = true;
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                paint_outline_icon(ui, HeaderIcon::Info, BUTTON_HOVER);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Verify screen-share visibility in your meeting app. Note: Task Manager hiding is not supported safely on Windows (MeetMate.exe remains listed under Processes).",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    )
                    .wrap(),
                );
            });
        },
    );
    changed
}

fn settings_card(
    ui: &mut egui::Ui,
    icon: HeaderIcon,
    icon_color: Color32,
    title: &str,
    subtitle: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(with_alpha(SETTINGS_CARD_BG, 238))
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(1.0, CARD_BORDER))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                paint_outline_icon(ui, icon, icon_color);
                ui.label(
                    RichText::new(title)
                        .strong()
                        .size(15.0)
                        .color(TEXT_PRIMARY),
                );
            });
            if let Some(sub) = subtitle {
                ui.add_space(2.0);
                ui.label(RichText::new(sub).size(12.0).color(TEXT_MUTED));
            }
            ui.add_space(10.0);
            add_contents(ui);
        });
}

fn value_chip(ui: &mut egui::Ui, text: &str) {
    Frame::new()
        .fill(SETTINGS_INPUT_BG)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0, CARD_BORDER))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(TEXT_PRIMARY));
        });
}

fn render_audio_device_meter(
    ui: &mut egui::Ui,
    short_label: &str,
    role_desc: &str,
    accent: Color32,
    status: &AudioStreamStatus,
    paused: bool,
) {
    let device_display = match &status.state {
        StreamState::Listening => format!(
            "{} ({} Hz, {} ch)",
            status.device_name, status.sample_rate, status.channels
        ),
        StreamState::Starting => "Starting audio device...".to_string(),
        StreamState::Reconnecting(r) => format!("Reconnecting: {r}"),
        StreamState::Unavailable(err) => format!("Unavailable: {err}"),
    };
    let level = if paused {
        0.0
    } else {
        (status.rms * 5.5).clamp(0.0, 1.0)
    };
    let active = !paused && status.state == StreamState::Listening;

    let row_w = ui.available_width();
    let segs = if row_w < 340.0 { 12 } else { 18 };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(short_label).strong().size(13.0).color(accent));
        ui.label(RichText::new(role_desc).size(12.0).color(TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            segmented_level_meter(ui, level, active, segs);
        });
    });
    ui.add_space(4.0);
    let max_chars = ((row_w / 7.0) as usize).clamp(24, 68);
    egui::ComboBox::from_id_salt(format!("audio_dev_{short_label}"))
        .width(row_w.max(120.0))
        .selected_text(truncate_label(&device_display, max_chars))
        .show_ui(ui, |ui| {
            ui.label(
                RichText::new(format!("Active default: {device_display}"))
                    .size(12.0)
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new("Switch Windows default output/input device to change stream live.")
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
        });
}

fn clickable_status_pill(
    ui: &mut egui::Ui,
    label: &str,
    dot_color: Color32,
    fill: Color32,
    text_color: Color32,
    tooltip: &str,
) -> egui::Response {
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
    let w = galley.size().x + 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::click());
    let bg = if resp.hovered() {
        with_alpha(dot_color, 55)
    } else {
        fill
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(PILL_RADIUS), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(PILL_RADIUS),
        Stroke::new(1.0, with_alpha(dot_color, 145)),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(Pos2::new(rect.left() + 11.0, rect.center().y), 3.4, dot_color);
    ui.painter().galley(
        Pos2::new(rect.left() + 19.0, rect.center().y - galley.size().y * 0.5),
        galley,
        text_color,
    );
    resp.on_hover_text(tooltip)
}

fn small_chevron_button(ui: &mut egui::Ui, icon: HeaderIcon, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 20.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            with_alpha(CARD_BORDER, 120),
        );
    }
    let col = if resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    crate::ui::theme::draw_vector_icon(ui.painter(), rect.center(), icon, col);
    resp.on_hover_text(tooltip)
}

/// Split a detected question into compact phrase chips for the live question strip.
fn split_question_chips(question: &str, max_chips: usize, max_chars_per_chip: usize) -> Vec<String> {
    let words: Vec<&str> = question.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut chips = Vec::new();
    let mut cur = String::new();
    let mut words_in_chip = 0usize;

    for w in &words {
        let next_len = if cur.is_empty() {
            w.chars().count()
        } else {
            cur.chars().count() + 1 + w.chars().count()
        };
        if !cur.is_empty() && (words_in_chip >= 3 || next_len > max_chars_per_chip) {
            chips.push(truncate_label(&cur, max_chars_per_chip));
            cur.clear();
            words_in_chip = 0;
            if chips.len() >= max_chips {
                break;
            }
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
        words_in_chip += 1;
    }
    if !cur.is_empty() && chips.len() < max_chips {
        let was_truncated = chips.len() + 1 == max_chips
            && words.len() > chips.iter().map(|c| c.split_whitespace().count()).sum::<usize>() + words_in_chip;
        let text = if was_truncated {
            format!("{}…", truncate_label(&cur, max_chars_per_chip.saturating_sub(1)))
        } else {
            truncate_label(&cur, max_chars_per_chip)
        };
        chips.push(text);
    }
    chips
}

/// Render wrapped prose supporting inline `**bold**` spans cleanly without boxing paragraphs.
fn render_inline_bold_text(
    ui: &mut egui::Ui,
    text: &str,
    font_size: f32,
    line_height: f32,
    base_color: Color32,
) {
    let mut job = egui::text::LayoutJob::default();
    let normal_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(font_size),
        color: base_color,
        line_height: Some(line_height),
        ..Default::default()
    };
    let bold_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(font_size),
        color: TEXT_PRIMARY,
        line_height: Some(line_height),
        ..Default::default()
    };

    let mut rest = text;
    while let Some(open) = rest.find("**") {
        let before = &rest[..open];
        if !before.is_empty() {
            job.append(&before.replace('`', ""), 0.0, normal_fmt.clone());
        }
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find("**") {
            let bold_seg = &after_open[..close];
            if !bold_seg.is_empty() {
                job.append(&bold_seg.replace('`', ""), 0.0, bold_fmt.clone());
            }
            rest = &after_open[close + 2..];
        } else {
            job.append(&after_open.replace('`', ""), 0.0, normal_fmt.clone());
            rest = "";
            break;
        }
    }
    if !rest.is_empty() {
        job.append(&rest.replace('`', ""), 0.0, normal_fmt);
    }
    ui.add(egui::Label::new(job).wrap());
}

fn status_pill(
    ui: &mut egui::Ui,
    label: &str,
    dot_color: Color32,
    fill: Color32,
    text_color: Color32,
) {
    Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(PILL_RADIUS))
        .stroke(Stroke::new(1.0, with_alpha(dot_color, 130)))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(7.0, 10.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.2, dot_color);
                ui.label(RichText::new(label).strong().size(11.5).color(text_color));
            });
        });
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

fn detect_resize_direction(ctx: &egui::Context, rect: Rect) -> Option<ResizeDirection> {
    let pos: Pos2 = ctx.input(|i| i.pointer.hover_pos())?;
    if !rect.expand(2.0).contains(pos) {
        return None;
    }

    let left = pos.x - rect.left() <= RESIZE_BORDER;
    let right = rect.right() - pos.x <= RESIZE_BORDER;
    let top = pos.y - rect.top() <= RESIZE_BORDER;
    let bottom = rect.bottom() - pos.y <= RESIZE_BORDER;

    let left_c = pos.x - rect.left() <= RESIZE_CORNER;
    let right_c = rect.right() - pos.x <= RESIZE_CORNER;
    let top_c = pos.y - rect.top() <= RESIZE_CORNER;
    let bottom_c = rect.bottom() - pos.y <= RESIZE_CORNER;

    if top_c && left_c && (top || left) {
        Some(ResizeDirection::NorthWest)
    } else if top_c && right_c && (top || right) {
        Some(ResizeDirection::NorthEast)
    } else if bottom_c && left_c && (bottom || left) {
        Some(ResizeDirection::SouthWest)
    } else if bottom_c && right_c && (bottom || right) {
        Some(ResizeDirection::SouthEast)
    } else if left {
        Some(ResizeDirection::West)
    } else if right {
        Some(ResizeDirection::East)
    } else if top {
        Some(ResizeDirection::North)
    } else if bottom {
        Some(ResizeDirection::South)
    } else {
        None
    }
}

fn resize_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
    }
}

fn spawn_update_check(
    tokio_handle: &tokio::runtime::Handle,
    tx: mpsc::Sender<UpdateStatus>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    install_if_available: bool,
) {
    tokio_handle.spawn(async move {
        match updater::check_for_update().await {
            Ok(UpdateCheckOutcome::UpToDate { current }) => {
                let _ = tx.send(UpdateStatus::UpToDate(current)).await;
                repaint();
            }
            Ok(UpdateCheckOutcome::NoReleasesYet) => {
                let _ = tx.send(UpdateStatus::NoReleasesYet).await;
                repaint();
            }
            Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                if install_if_available {
                    let tag = info.tag_name.clone();
                    let _ = tx
                        .send(UpdateStatus::Downloading {
                            tag: tag.clone(),
                            downloaded: 0,
                            total: info.asset.size,
                        })
                        .await;
                    repaint();
                    let tx_prog = tx.clone();
                    let repaint_prog = Arc::clone(&repaint);
                    let tag_prog = tag.clone();
                    match updater::download_and_stage_update(&info, move |downloaded, total| {
                        let _ = tx_prog.try_send(UpdateStatus::Downloading {
                            tag: tag_prog.clone(),
                            downloaded,
                            total,
                        });
                        repaint_prog();
                    })
                    .await
                    {
                        Ok(()) => {
                            let _ = tx.send(UpdateStatus::Installing(tag)).await;
                        }
                        Err(err) => {
                            let _ = tx.send(UpdateStatus::Error(err)).await;
                        }
                    }
                    repaint();
                } else {
                    let _ = tx.send(UpdateStatus::Available(info)).await;
                    repaint();
                }
            }
            Err(err) => {
                let _ = tx.send(UpdateStatus::Error(err)).await;
                repaint();
            }
        }
    });
}

fn spawn_one_click_install(
    tokio_handle: &tokio::runtime::Handle,
    info: updater::ReleaseInfo,
    tx: mpsc::Sender<UpdateStatus>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    tokio_handle.spawn(async move {
        let tag = info.tag_name.clone();
        let tx_prog = tx.clone();
        let repaint_prog = Arc::clone(&repaint);
        let tag_prog = tag.clone();
        match updater::download_and_stage_update(&info, move |downloaded, total| {
            let _ = tx_prog.try_send(UpdateStatus::Downloading {
                tag: tag_prog.clone(),
                downloaded,
                total,
            });
            repaint_prog();
        })
        .await
        {
            Ok(()) => {
                let _ = tx.send(UpdateStatus::Installing(tag)).await;
            }
            Err(err) => {
                let _ = tx.send(UpdateStatus::Error(err)).await;
            }
        }
        repaint();
    });
}

/// Allocate ~72% to Q&A and ~28% to Live Transcript at default size,
/// directing additional resize height primarily to Q&A while keeping Transcript scrollable.
pub fn compute_overlay_card_heights(avail_cards_h: f32) -> (f32, f32) {
    const DEFAULT_CARDS_H: f32 = 362.0;
    const DEFAULT_TRANSCRIPT_H: f32 = 102.0;

    if avail_cards_h <= DEFAULT_CARDS_H {
        let min_t = 44.0f32.min(avail_cards_h * 0.28);
        let transcript_h = (avail_cards_h * 0.28).clamp(min_t, DEFAULT_TRANSCRIPT_H);
        let answer_h = (avail_cards_h - transcript_h).max(48.0);
        (answer_h, transcript_h)
    } else {
        let extra = avail_cards_h - DEFAULT_CARDS_H;
        let transcript_h = (DEFAULT_TRANSCRIPT_H + extra * 0.12).min(156.0);
        let answer_h = (avail_cards_h - transcript_h).max(48.0);
        (answer_h, transcript_h)
    }
}

#[cfg(windows)]
fn format_hhmm_time() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

#[cfg(not(windows))]
fn format_hhmm_time() -> String {
    "Now".to_string()
}

#[cfg(windows)]
fn format_local_timestamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

#[cfg(not(windows))]
fn format_local_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.to_string()
}

fn export_output_dir() -> std::path::PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()) {
        return std::path::PathBuf::from(profile)
            .join("Documents")
            .join("MeetMate Exports");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return std::path::PathBuf::from(home)
            .join("Documents")
            .join("MeetMate Exports");
    }
    std::path::PathBuf::from("exports")
}

fn format_session_markdown(
    timestamp: &str,
    config: &AppConfig,
    transcript_store: &TranscriptStore,
    items: &[crate::brain::transcript::TranscriptItem],
    answers: &[AnswerEntry],
) -> String {
    let mut out = String::new();
    out.push_str("# MeetMate Interview Session\n\n");
    out.push_str(&format!("- **Exported:** `{timestamp}`\n"));
    out.push_str(&format!("- **Answer Provider:** `{}`\n", config.answer_provider.label()));
    out.push_str(&format!(
        "- **Stats:** {} Q&As, {} transcript lines ({} mic-echo lines filtered)\n\n",
        answers.len(),
        items.len(),
        transcript_store.echo_suppressed_count
    ));

    if !config.context_notes.trim().is_empty() {
        out.push_str("## Context Notes\n\n");
        out.push_str(config.context_notes.trim());
        out.push_str("\n\n");
    }

    out.push_str("## Questions & Suggested Answers\n\n");
    if answers.is_empty() {
        out.push_str("_No answers generated in this session._\n\n");
    } else {
        for (idx, entry) in answers.iter().enumerate() {
            out.push_str(&format!("### Q{}: {}\n", idx + 1, entry.question.trim()));
            if let Some(model) = &entry.model {
                match entry.first_word_ms {
                    Some(ms) => out.push_str(&format!("_Model: `{model}` • {ms} ms first word_\n\n")),
                    None => out.push_str(&format!("_Model: `{model}`_\n\n")),
                }
            }
            if let AnswerEntryStatus::Failed(err) = &entry.status {
                out.push_str(&format!("**Error:** {err}\n\n"));
                continue;
            }
            if let Some(summary) = &entry.summary {
                out.push_str(summary);
                out.push_str("\n\n");
            }
            for block in &entry.code_blocks {
                out.push_str(&format!("```{}\n{}\n```\n\n", block.language, block.code));
            }
            for b in &entry.bullets {
                out.push_str(&format!("- {b}\n"));
            }
            out.push('\n');
        }
    }

    out.push_str("## Transcript\n\n");
    if items.is_empty() {
        out.push_str("_No transcript lines recorded._\n");
    } else {
        for item in items {
            let tag = match item.speaker {
                Speaker::Me => "Me".to_string(),
                Speaker::Them => transcript_store.format_them_badge(item),
            };
            let suffix = if item.is_final { "" } else { " _(interim)_" };
            out.push_str(&format!("- **{tag}**: {}{suffix}\n", item.text));
        }
    }
    out
}

fn write_session_export_to_path(
    markdown: &str,
    path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating export folder: {e}"))?;
    }
    std::fs::write(path, markdown).map_err(|e| format!("Failed writing session export: {e}"))?;
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_70_30_split_and_gives_resize_space_primarily_to_answer() {
        let (ans_small, tr_small) = compute_overlay_card_heights(180.0);
        assert!(ans_small >= 48.0);
        assert!(tr_small >= 44.0);
        assert!((ans_small + tr_small - 180.0).abs() < 0.01);

        let (ans_def, tr_def) = compute_overlay_card_heights(362.0);
        assert!(tr_def <= 104.0);
        assert!((ans_def / 362.0 - 0.72).abs() < 0.03);
        assert!((tr_def / 362.0 - 0.28).abs() < 0.03);

        let (ans_tall, tr_tall) = compute_overlay_card_heights(562.0);
        let ans_gain = ans_tall - ans_def;
        let tr_gain = tr_tall - tr_def;
        assert!(ans_gain > tr_gain * 5.0);
        assert!((ans_tall + tr_tall - 562.0).abs() < 0.01);
    }

    #[test]
    fn splits_question_into_compact_phrase_chips() {
        let chips = split_question_chips(
            "Walk me through a time you disagreed with your manager.",
            4,
            24,
        );
        assert_eq!(chips.len(), 4);
        assert!(chips[0].contains("Walk me through"));
    }

    #[test]
    fn formats_interview_session_markdown_with_speakers_and_code() {
        let mut store = TranscriptStore::new();
        let (t1, _) = store
            .apply_final(
                Speaker::Them,
                "Write a binary search function.".to_string(),
                Instant::now(),
            )
            .unwrap();
        store.apply_speaker_label(
            t1,
            ThemSpeakerLabel::Identified {
                speaker_id: 1,
                confidence: 0.9,
            },
        );
        store.rename_speaker(1, "Interviewer");
        let _ = store.apply_final(
            Speaker::Me,
            "Sure, I will iterate with low and high pointers.".to_string(),
            Instant::now(),
        );

        let answers = vec![AnswerEntry {
            request_id: 1,
            question: "Write a binary search function.".to_string(),
            raw_text: String::new(),
            summary: Some("Binary search runs in O(log n) time.".to_string()),
            code_blocks: vec![CodeBlock {
                language: "python".to_string(),
                code: "def bs(a, x):\n    return -1".to_string(),
            }],
            bullets: vec!["Check mid overflow safely.".to_string()],
            model: Some("gemini-3.5-flash-lite".to_string()),
            first_word_ms: Some(420),
            created_at_label: "20:55".to_string(),
            status: AnswerEntryStatus::Completed,
        }];

        let items: Vec<_> = store.items().iter().cloned().collect();
        let md = format_session_markdown(
            "2026-12-24_205500",
            &AppConfig::default(),
            &store,
            &items,
            &answers,
        );
        assert!(md.contains("# MeetMate Interview Session"));
        assert!(md.contains("```python\ndef bs(a, x):"));
        assert!(md.contains("- **Interviewer**: Write a binary search function."));
        assert!(md.contains("- **Me**: Sure, I will iterate with low and high pointers."));
    }
}
