pub mod gemini_live;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::mpsc;

use crate::audio::{AudioChunk, AudioSource};

/// Configuration for a live STT session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SttConfig {
    pub api_key: String,
    pub model: String,
    pub language_code: Option<String>,
}

/// Connection lifecycle state reported per audio source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SttConnectionState {
    NoApiKey,
    Connecting,
    Connected,
    Rotating,
    RateLimited(String),
    AuthError(String),
    Reconnecting { attempt: u32, reason: String },
}

/// Events emitted by an STT provider back to the UI / brain layer.
#[derive(Debug, Clone)]
pub enum SttEvent {
    Status {
        source: AudioSource,
        state: SttConnectionState,
    },
    Interim {
        source: AudioSource,
        text: String,
    },
    Final {
        source: AudioSource,
        text: String,
        end_of_speech_delay_ms: Option<u64>,
    },
    SessionRotated {
        source: AudioSource,
    },
    TestResult(Result<(String, u64), String>),
}

/// Commands sent from the UI to the STT coordinator.
#[derive(Debug, Clone)]
pub enum SttCommand {
    UpdateConfig(Option<SttConfig>),
    TestConnection(SttConfig),
    Shutdown,
}

/// Provider abstraction for live streaming speech-to-text.
pub trait SttProvider: Send + Sync {
    fn name(&self) -> &'static str;

    fn spawn_stream(
        &self,
        source: AudioSource,
        config: SttConfig,
        audio_rx: mpsc::Receiver<AudioChunk>,
        event_tx: mpsc::Sender<SttEvent>,
        shutdown: Arc<AtomicBool>,
    ) -> tokio::task::JoinHandle<()>;
}

/// Handle held by the UI to control and receive events from the STT coordinator.
pub struct SttHandle {
    pub cmd_tx: mpsc::Sender<SttCommand>,
    pub event_rx: mpsc::Receiver<SttEvent>,
    shutdown: Arc<AtomicBool>,
}

impl SttHandle {
    pub fn start(
        tokio_handle: &tokio::runtime::Handle,
        provider: Arc<dyn SttProvider>,
        initial_config: Option<SttConfig>,
        them_audio_rx: mpsc::Receiver<AudioChunk>,
        me_audio_rx: mpsc::Receiver<AudioChunk>,
        repaint_cb: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shutdown = Arc::new(AtomicBool::new(false));
        let (cmd_tx, cmd_rx) = mpsc::channel::<SttCommand>(16);
        let (raw_event_tx, raw_event_rx) = mpsc::channel::<SttEvent>(128);
        let (ui_event_tx, ui_event_rx) = mpsc::channel::<SttEvent>(128);

        // Event forwarder wakes the UI immediately on every STT event.
        let repaint_fwd = Arc::clone(&repaint_cb);
        tokio_handle.spawn(async move {
            let mut rx = raw_event_rx;
            while let Some(ev) = rx.recv().await {
                let _ = ui_event_tx.try_send(ev);
                repaint_fwd();
            }
        });

        let shutdown_mgr = Arc::clone(&shutdown);
        tokio_handle.spawn(run_stt_coordinator(
            provider,
            initial_config,
            cmd_rx,
            them_audio_rx,
            me_audio_rx,
            raw_event_tx,
            shutdown_mgr,
            repaint_cb,
        ));

        Self {
            cmd_tx,
            event_rx: ui_event_rx,
            shutdown,
        }
    }
}

impl Drop for SttHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.cmd_tx.try_send(SttCommand::Shutdown);
    }
}

struct ActiveSessions {
    stop_flag: Arc<AtomicBool>,
    them_tx: mpsc::Sender<AudioChunk>,
    me_tx: mpsc::Sender<AudioChunk>,
    them_task: tokio::task::JoinHandle<()>,
    me_task: tokio::task::JoinHandle<()>,
}

impl ActiveSessions {
    fn start(
        provider: &Arc<dyn SttProvider>,
        config: SttConfig,
        event_tx: &mpsc::Sender<SttEvent>,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (them_tx, them_rx) = mpsc::channel::<AudioChunk>(64);
        let (me_tx, me_rx) = mpsc::channel::<AudioChunk>(64);

        tracing::info!(provider = provider.name(), "Starting separate STT sessions for Them and Me");

        let them_task = provider.spawn_stream(
            AudioSource::Them,
            config.clone(),
            them_rx,
            event_tx.clone(),
            Arc::clone(&stop_flag),
        );
        let me_task = provider.spawn_stream(
            AudioSource::Me,
            config,
            me_rx,
            event_tx.clone(),
            Arc::clone(&stop_flag),
        );

        Self {
            stop_flag,
            them_tx,
            me_tx,
            them_task,
            me_task,
        }
    }

    fn stop(self) {
        self.stop_flag.store(true, Ordering::Release);
        self.them_task.abort();
        self.me_task.abort();
    }
}

async fn run_stt_coordinator(
    provider: Arc<dyn SttProvider>,
    initial_config: Option<SttConfig>,
    mut cmd_rx: mpsc::Receiver<SttCommand>,
    mut them_audio_rx: mpsc::Receiver<AudioChunk>,
    mut me_audio_rx: mpsc::Receiver<AudioChunk>,
    event_tx: mpsc::Sender<SttEvent>,
    shutdown: Arc<AtomicBool>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    let mut sessions = if let Some(cfg) = initial_config {
        Some(ActiveSessions::start(&provider, cfg, &event_tx))
    } else {
        let _ = event_tx.try_send(SttEvent::Status {
            source: AudioSource::Them,
            state: SttConnectionState::NoApiKey,
        });
        let _ = event_tx.try_send(SttEvent::Status {
            source: AudioSource::Me,
            state: SttConnectionState::NoApiKey,
        });
        repaint_cb();
        None
    };

    while !shutdown.load(Ordering::Acquire) {
        tokio::select! {
            Some(chunk) = them_audio_rx.recv() => {
                if let Some(ref s) = sessions {
                    let _ = s.them_tx.try_send(chunk);
                }
            }
            Some(chunk) = me_audio_rx.recv() => {
                if let Some(ref s) = sessions {
                    let _ = s.me_tx.try_send(chunk);
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    SttCommand::UpdateConfig(new_cfg) => {
                        if let Some(old) = sessions.take() {
                            old.stop();
                        }
                        if let Some(cfg) = new_cfg.filter(|c| !c.api_key.trim().is_empty()) {
                            sessions = Some(ActiveSessions::start(&provider, cfg, &event_tx));
                        } else {
                            let _ = event_tx.try_send(SttEvent::Status {
                                source: AudioSource::Them,
                                state: SttConnectionState::NoApiKey,
                            });
                            let _ = event_tx.try_send(SttEvent::Status {
                                source: AudioSource::Me,
                                state: SttConnectionState::NoApiKey,
                            });
                            repaint_cb();
                        }
                    }
                    SttCommand::TestConnection(cfg) => {
                        let tx = event_tx.clone();
                        let repaint = Arc::clone(&repaint_cb);
                        tokio::spawn(async move {
                            let res = gemini_live::test_connection(&cfg).await;
                            let _ = tx.send(SttEvent::TestResult(res)).await;
                            repaint();
                        });
                    }
                    SttCommand::Shutdown => {
                        if let Some(old) = sessions.take() {
                            old.stop();
                        }
                        shutdown.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            else => break,
        }
    }
}
