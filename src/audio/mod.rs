pub mod capture;
pub mod resampler;
pub mod wav;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc;

use crate::audio::resampler::{CHUNK_SAMPLES, TARGET_SAMPLE_RATE};

pub const DEBUG_WAV_SECONDS: usize = 10;
pub const DEBUG_WAV_TARGET_SAMPLES: usize = TARGET_SAMPLE_RATE * DEBUG_WAV_SECONDS; // 160_000

/// Audio source stream identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioSource {
    /// System output audio via WASAPI loopback.
    Them,
    /// Microphone input audio.
    Me,
}

impl AudioSource {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Them => "Them",
            Self::Me => "Me",
        }
    }
}

/// 100 ms chunk of 16 kHz mono 16-bit PCM audio.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub source: AudioSource,
    pub samples: Vec<i16>,
    #[allow(dead_code)]
    pub rms: f32,
}

/// Lifecycle state of an audio capture stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamState {
    Starting,
    Listening,
    Reconnecting(String),
    Unavailable(String),
}

/// Live status snapshot for one audio stream.
#[derive(Debug, Clone)]
pub struct AudioStreamStatus {
    pub source: AudioSource,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub state: StreamState,
    pub rms: f32,
}

impl AudioStreamStatus {
    pub fn initial(source: AudioSource) -> Self {
        Self {
            source,
            device_name: "Starting...".to_string(),
            sample_rate: 0,
            channels: 0,
            state: StreamState::Starting,
            rms: 0.0,
        }
    }
}

/// Events sent from the audio engine to the UI thread.
#[derive(Debug, Clone)]
pub enum AudioEvent {
    StreamStatus(AudioStreamStatus),
    WavProgress {
        remaining_secs: f32,
    },
    WavSaved {
        them_path: String,
        me_path: String,
        them_samples: usize,
        me_samples: usize,
    },
    WavError(String),
}

/// Commands sent from the UI thread to the audio coordinator.
#[derive(Debug, Clone)]
pub enum AudioCommand {
    StartDebugWavCapture,
    Shutdown,
}

/// Headphone enforcement state derived from the active system output endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadphoneStatus {
    HeadphonesConnected,
    SpeakersDetected,
    Unverified,
}

pub fn classify_output_device_headphone_status(device_name: &str) -> HeadphoneStatus {
    let lower = device_name.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "starting..." || lower == "initializing..." {
        return HeadphoneStatus::Unverified;
    }
    let headphone_keywords = [
        "headphone",
        "headset",
        "earbud",
        "earphone",
        "airpod",
        "buds",
        "hands-free",
        "jabra",
        "plantronics",
        "poly ",
        "sennheiser",
        "bose",
        "wh-1000",
        "wf-1000",
        "hyperx",
        "steelseries",
        "logitech g",
        "razer",
        "in-ear",
        "iem",
    ];
    if headphone_keywords.iter().any(|k| lower.contains(k)) {
        return HeadphoneStatus::HeadphonesConnected;
    }
    let speaker_keywords = [
        "speaker",
        "hdmi",
        "displayport",
        "monitor",
        "soundbar",
        "high definition audio",
    ];
    if speaker_keywords.iter().any(|k| lower.contains(k)) {
        return HeadphoneStatus::SpeakersDetected;
    }
    HeadphoneStatus::Unverified
}

/// Handle held by the UI to communicate with the audio engine.
pub struct AudioHandle {
    pub cmd_tx: mpsc::Sender<AudioCommand>,
    pub event_rx: mpsc::Receiver<AudioEvent>,
    shutdown: Arc<AtomicBool>,
    epoch: Instant,
    last_them_speech_ms: Arc<AtomicU64>,
    them_total_samples: Arc<AtomicU64>,
}

impl AudioHandle {
    pub fn start(
        tokio_handle: &tokio::runtime::Handle,
        paused: Arc<AtomicBool>,
        them_stt_tx: mpsc::Sender<AudioChunk>,
        me_stt_tx: mpsc::Sender<AudioChunk>,
        them_speaker_tx: mpsc::Sender<AudioChunk>,
        repaint_cb: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shutdown = Arc::new(AtomicBool::new(false));
        let epoch = Instant::now();
        let last_them_speech_ms = Arc::new(AtomicU64::new(0));
        let them_total_samples = Arc::new(AtomicU64::new(0));
        let (cmd_tx, cmd_rx) = mpsc::channel::<AudioCommand>(16);
        let (event_tx, event_rx) = mpsc::channel::<AudioEvent>(64);
        let (chunk_tx, chunk_rx) = mpsc::channel::<AudioChunk>(128);
        let (status_tx, status_rx) = mpsc::channel::<AudioStreamStatus>(32);

        capture::spawn_source_pipeline(
            tokio_handle,
            AudioSource::Them,
            Arc::clone(&paused),
            Arc::clone(&shutdown),
            chunk_tx.clone(),
            status_tx.clone(),
            Arc::clone(&repaint_cb),
        );

        capture::spawn_source_pipeline(
            tokio_handle,
            AudioSource::Me,
            Arc::clone(&paused),
            Arc::clone(&shutdown),
            chunk_tx,
            status_tx,
            Arc::clone(&repaint_cb),
        );

        let shutdown_coord = Arc::clone(&shutdown);
        let speech_ms_coord = Arc::clone(&last_them_speech_ms);
        let samples_coord = Arc::clone(&them_total_samples);
        tokio_handle.spawn(run_audio_coordinator(
            cmd_rx,
            chunk_rx,
            status_rx,
            event_tx,
            them_stt_tx,
            me_stt_tx,
            them_speaker_tx,
            shutdown_coord,
            epoch,
            speech_ms_coord,
            samples_coord,
            repaint_cb,
        ));

        Self {
            cmd_tx,
            event_rx,
            shutdown,
            epoch,
            last_them_speech_ms,
            them_total_samples,
        }
    }

    pub fn them_sample_count(&self) -> u64 {
        self.them_total_samples.load(Ordering::Acquire)
    }

    /// How long `"Them"` has been silent since the last speech chunk, if speech has been heard.
    pub fn them_silence_elapsed(&self) -> Option<Duration> {
        let last = self.last_them_speech_ms.load(Ordering::Acquire);
        if last == 0 {
            None
        } else {
            let now_ms = (self.epoch.elapsed().as_millis() as u64).max(1);
            Some(Duration::from_millis(now_ms.saturating_sub(last)))
        }
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.cmd_tx.try_send(AudioCommand::Shutdown);
    }
}

struct WavCaptureSession {
    them: Vec<i16>,
    me: Vec<i16>,
    ticks_elapsed: usize,
}

impl WavCaptureSession {
    fn new() -> Self {
        Self {
            them: Vec::with_capacity(DEBUG_WAV_TARGET_SAMPLES),
            me: Vec::with_capacity(DEBUG_WAV_TARGET_SAMPLES),
            ticks_elapsed: 0,
        }
    }

    fn push_chunk(&mut self, chunk: &AudioChunk) {
        let buf = match chunk.source {
            AudioSource::Them => &mut self.them,
            AudioSource::Me => &mut self.me,
        };
        if buf.len() < DEBUG_WAV_TARGET_SAMPLES {
            let remaining = DEBUG_WAV_TARGET_SAMPLES - buf.len();
            let take = remaining.min(chunk.samples.len());
            buf.extend_from_slice(&chunk.samples[..take]);
        }
    }

    /// Pad any missing samples up to the wall-clock tick so silent WASAPI loopback stays 10.0s aligned.
    fn advance_tick(&mut self) -> bool {
        self.ticks_elapsed += 1;
        let expected_samples = (self.ticks_elapsed * CHUNK_SAMPLES).min(DEBUG_WAV_TARGET_SAMPLES);
        if self.them.len() < expected_samples {
            self.them.resize(expected_samples, 0);
        }
        if self.me.len() < expected_samples {
            self.me.resize(expected_samples, 0);
        }
        self.ticks_elapsed >= DEBUG_WAV_SECONDS * 10
    }
}

async fn run_audio_coordinator(
    mut cmd_rx: mpsc::Receiver<AudioCommand>,
    mut chunk_rx: mpsc::Receiver<AudioChunk>,
    mut status_rx: mpsc::Receiver<AudioStreamStatus>,
    event_tx: mpsc::Sender<AudioEvent>,
    them_stt_tx: mpsc::Sender<AudioChunk>,
    me_stt_tx: mpsc::Sender<AudioChunk>,
    them_speaker_tx: mpsc::Sender<AudioChunk>,
    shutdown: Arc<AtomicBool>,
    epoch: Instant,
    last_them_speech_ms: Arc<AtomicU64>,
    them_total_samples: Arc<AtomicU64>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    let mut wav_capture: Option<WavCaptureSession> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while !shutdown.load(Ordering::Acquire) {
        tokio::select! {
            Some(status) = status_rx.recv() => {
                let _ = event_tx.try_send(AudioEvent::StreamStatus(status));
                repaint_cb();
            }
            Some(chunk) = chunk_rx.recv() => {
                if let Some(ref mut session) = wav_capture {
                    session.push_chunk(&chunk);
                }
                match chunk.source {
                    AudioSource::Them => {
                        if chunk.rms >= 0.008 {
                            let ms = (epoch.elapsed().as_millis() as u64).max(1);
                            last_them_speech_ms.store(ms, Ordering::Release);
                        }
                        them_total_samples.fetch_add(chunk.samples.len() as u64, Ordering::AcqRel);
                        let _ = them_speaker_tx.try_send(chunk.clone());
                        let _ = them_stt_tx.try_send(chunk);
                    }
                    AudioSource::Me => {
                        let _ = me_stt_tx.try_send(chunk);
                    }
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    AudioCommand::StartDebugWavCapture => {
                        if wav_capture.is_none() {
                            tracing::info!("Starting 10-second debug WAV capture for Them and Me");
                            wav_capture = Some(WavCaptureSession::new());
                            let _ = event_tx.try_send(AudioEvent::WavProgress { remaining_secs: 10.0 });
                            repaint_cb();
                        }
                    }
                    AudioCommand::Shutdown => {
                        shutdown.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            _ = tick.tick() => {
                if let Some(ref mut session) = wav_capture {
                    let done = session.advance_tick();
                    let remaining_secs =
                        ((DEBUG_WAV_SECONDS * 10).saturating_sub(session.ticks_elapsed) as f32) * 0.1;
                    if done {
                        let completed = wav_capture.take().expect("session exists");
                        let tx = event_tx.clone();
                        let repaint = Arc::clone(&repaint_cb);
                        tokio::task::spawn_blocking(move || {
                            save_debug_wavs(completed.them, completed.me, tx, repaint);
                        });
                    } else {
                        let _ = event_tx.try_send(AudioEvent::WavProgress { remaining_secs });
                        repaint_cb();
                    }
                }
            }
        }
    }
}

fn save_debug_wavs(
    mut them: Vec<i16>,
    mut me: Vec<i16>,
    event_tx: mpsc::Sender<AudioEvent>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    them.resize(DEBUG_WAV_TARGET_SAMPLES, 0);
    me.resize(DEBUG_WAV_TARGET_SAMPLES, 0);

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let base_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("debug_wav");

    let them_path = base_dir.join(format!("them_{ts}.wav"));
    let me_path = base_dir.join(format!("me_{ts}.wav"));

    let res_them = wav::write_pcm16_mono_wav(&them_path, TARGET_SAMPLE_RATE as u32, &them);
    let res_me = wav::write_pcm16_mono_wav(&me_path, TARGET_SAMPLE_RATE as u32, &me);

    match (res_them, res_me) {
        (Ok(()), Ok(())) => {
            let them_str = them_path.display().to_string();
            let me_str = me_path.display().to_string();
            tracing::info!(them = %them_str, me = %me_str, "Saved 10s debug WAV files");
            let _ = event_tx.try_send(AudioEvent::WavSaved {
                them_path: them_str,
                me_path: me_str,
                them_samples: them.len(),
                me_samples: me.len(),
            });
        }
        (Err(e), _) | (_, Err(e)) => {
            tracing::error!(error = %e, "Failed to save debug WAV files");
            let _ = event_tx.try_send(AudioEvent::WavError(format!("WAV write failed: {e}")));
        }
    }
    repaint_cb();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_headphones_vs_speakers() {
        assert_eq!(
            classify_output_device_headphone_status("Headphones (Sony WH-1000XM5)"),
            HeadphoneStatus::HeadphonesConnected
        );
        assert_eq!(
            classify_output_device_headphone_status("Headset Earphone (Jabra Evolve2)"),
            HeadphoneStatus::HeadphonesConnected
        );
        assert_eq!(
            classify_output_device_headphone_status("Speakers (Realtek(R) Audio)"),
            HeadphoneStatus::SpeakersDetected
        );
        assert_eq!(
            classify_output_device_headphone_status("LG ULTRAGEAR (NVIDIA High Definition Audio)"),
            HeadphoneStatus::SpeakersDetected
        );
    }
}
