use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};
use tokio::sync::mpsc;

use crate::audio::resampler::TARGET_SAMPLE_RATE;
use crate::audio::{AudioChunk, AudioSource};

pub const DEFAULT_SPEAKER_MODEL_FILENAME: &str = "wespeaker_en_voxceleb_CAM++.onnx";
pub const MIN_CONFIDENCE_THRESHOLD: f32 = 0.30;
pub const MAX_CONFIDENCE_THRESHOLD: f32 = 0.85;
const MAX_ROLLING_AUDIO_SAMPLES: usize = TARGET_SAMPLE_RATE * 25; // 25s @ 16 kHz in memory
const FRAME_SAMPLES_20MS: usize = TARGET_SAMPLE_RATE / 50; // 320 samples
const MIN_VOICED_SECS: f32 = 0.90;
const MIN_VOICED_SECS_NEW_SPEAKER: f32 = 1.05;
const OVERLAP_SPLIT_SECS: f32 = 1.80;
const MAX_EXEMPLARS_PER_SPEAKER: usize = 8;

/// Speaker identity assigned asynchronously to a `"Them"` transcript line.
#[derive(Debug, Clone, PartialEq)]
pub enum ThemSpeakerLabel {
    /// Still computing local CPU embedding; never blocks live text or answers.
    Pending,
    /// Confidently matched or newly enrolled `"Speaker K"` (K is 1-based).
    Identified { speaker_id: usize, confidence: f32 },
    /// Low confidence, too short, overlapped speech, or model unavailable.
    Unknown { reason: String },
}

/// Lifecycle state of the local CPU speaker embedding engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeakerEngineState {
    Ready { model_name: String },
    ModelMissing { expected_path: String },
    InitError(String),
}

#[derive(Debug, Clone)]
pub enum SpeakerCommand {
    IdentifyTurn {
        turn_id: u64,
        start_sample: u64,
        end_sample: u64,
        threshold: f32,
    },
    /// Delete all in-memory voice embeddings when a meeting ends or overlay is cleared.
    ResetMeeting,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum SpeakerEvent {
    EngineStatus(SpeakerEngineState),
    TurnIdentified {
        turn_id: u64,
        label: ThemSpeakerLabel,
    },
}

/// Locate the ONNX speaker embedding model in `./models/`, `<exe_dir>/models/`, or `%LOCALAPPDATA%/MeetMate/models/`.
pub fn find_speaker_model_path() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("models").join(DEFAULT_SPEAKER_MODEL_FILENAME)];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("models").join(DEFAULT_SPEAKER_MODEL_FILENAME));
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(&local_app_data)
                .join("MeetMate")
                .join("models")
                .join(DEFAULT_SPEAKER_MODEL_FILENAME),
        );
        candidates.push(
            PathBuf::from(local_app_data)
                .join("MeetingCopilot")
                .join("models")
                .join(DEFAULT_SPEAKER_MODEL_FILENAME),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn default_expected_model_path() -> PathBuf {
    PathBuf::from("models").join(DEFAULT_SPEAKER_MODEL_FILENAME)
}

#[derive(Debug, Clone)]
struct InMemorySpeakerProfile {
    speaker_id: usize,
    exemplars: Vec<Vec<f32>>,
}

impl InMemorySpeakerProfile {
    fn clear_zeroed(&mut self) {
        for emb in &mut self.exemplars {
            for v in emb.iter_mut() {
                *v = 0.0;
            }
            emb.clear();
        }
        self.exemplars.clear();
    }

    fn similarity(&self, query: &[f32]) -> f32 {
        if self.exemplars.is_empty() {
            return -1.0;
        }
        let mut scores: Vec<f32> = self
            .exemplars
            .iter()
            .map(|e| cosine_similarity(e, query))
            .collect();
        scores.sort_by(|a, b| b.total_cmp(a));
        if scores.len() == 1 {
            scores[0]
        } else {
            // Blend best match + second best match for robustness against single-clip variance.
            scores[0] * 0.65 + scores[1] * 0.35
        }
    }
}

/// Purely in-memory CPU speaker embedding extractor and clustering registry.
/// Never persists embeddings to disk.
pub struct LocalSpeakerRecognizer {
    extractor: SpeakerEmbeddingExtractor,
    profiles: Vec<InMemorySpeakerProfile>,
    next_speaker_id: usize,
}

impl Drop for LocalSpeakerRecognizer {
    fn drop(&mut self) {
        self.reset();
    }
}

impl LocalSpeakerRecognizer {
    pub fn load_cpu(model_path: &Path) -> Result<Self, String> {
        if !model_path.is_file() {
            return Err(format!("Model file not found: {}", model_path.display()));
        }
        let cfg = SpeakerEmbeddingExtractorConfig {
            model: Some(model_path.to_string_lossy().into_owned()),
            num_threads: 2,
            debug: false,
            provider: Some("cpu".to_string()),
        };
        let extractor = SpeakerEmbeddingExtractor::create(&cfg).ok_or_else(|| {
            format!(
                "sherpa-onnx failed to initialize CPU SpeakerEmbeddingExtractor for {}",
                model_path.display()
            )
        })?;
        Ok(Self {
            extractor,
            profiles: Vec::new(),
            next_speaker_id: 1,
        })
    }

    /// Clear and zero all voice embeddings stored in memory.
    pub fn reset(&mut self) {
        for p in &mut self.profiles {
            p.clear_zeroed();
        }
        self.profiles.clear();
        self.next_speaker_id = 1;
    }

    #[allow(dead_code)]
    pub fn speaker_count(&self) -> usize {
        self.profiles.len()
    }

    /// Compute an L2-normalized embedding for 16 kHz mono f32 speech samples.
    pub fn compute_embedding(&self, samples_16k: &[f32]) -> Option<Vec<f32>> {
        let stream = self.extractor.create_stream()?;
        stream.accept_waveform(TARGET_SAMPLE_RATE as i32, samples_16k);
        stream.input_finished();
        if !self.extractor.is_ready(&stream) {
            return None;
        }
        let mut emb = self.extractor.compute(&stream)?;
        normalize_l2(&mut emb);
        Some(emb)
    }

    /// Identify a `"Them"` audio segment against in-memory speaker profiles.
    /// Returns `Unknown` whenever confidence is low, clip is too short, or overlap is detected.
    pub fn identify_segment(&mut self, raw_16k: &[f32], threshold: f32) -> ThemSpeakerLabel {
        let threshold = threshold.clamp(MIN_CONFIDENCE_THRESHOLD, MAX_CONFIDENCE_THRESHOLD);
        let voiced = extract_voiced_samples(raw_16k);
        let voiced_secs = voiced.len() as f32 / TARGET_SAMPLE_RATE as f32;

        if voiced_secs < MIN_VOICED_SECS {
            return ThemSpeakerLabel::Unknown {
                reason: format!("clip too short ({voiced_secs:.2}s voiced)"),
            };
        }

        let Some(full_emb) = self.compute_embedding(&voiced) else {
            return ThemSpeakerLabel::Unknown {
                reason: "embedding stream not ready".to_string(),
            };
        };

        // Check for overlapped speech or mid-turn speaker switching on longer segments.
        let mut split_match_ids: Option<(usize, usize)> = None;
        if voiced_secs >= OVERLAP_SPLIT_SECS {
            let mid = voiced.len() / 2;
            if let (Some(e1), Some(e2)) = (
                self.compute_embedding(&voiced[..mid]),
                self.compute_embedding(&voiced[mid..]),
            ) {
                let self_sim = cosine_similarity(&e1, &e2);
                let min_consistency = (threshold - 0.24).clamp(0.20, 0.34);
                if self_sim < min_consistency {
                    return ThemSpeakerLabel::Unknown {
                        reason: format!("possible overlap/switch (split sim {self_sim:.2})"),
                    };
                }

                if self.profiles.len() >= 2 {
                    let (id1, s1, _) = self.score_profiles(&e1);
                    let (id2, s2, _) = self.score_profiles(&e2);
                    if s1 >= threshold && s2 >= threshold && id1 != id2 {
                        split_match_ids = Some((id1, id2));
                    }
                }
            }
        }
        if let Some((a, b)) = split_match_ids {
            return ThemSpeakerLabel::Unknown {
                reason: format!("overlapping speakers (Speaker {a} & Speaker {b})"),
            };
        }

        if self.profiles.is_empty() {
            if voiced_secs < MIN_VOICED_SECS_NEW_SPEAKER {
                return ThemSpeakerLabel::Unknown {
                    reason: format!("too short to enroll first speaker ({voiced_secs:.2}s)"),
                };
            }
            let id = self.next_speaker_id;
            self.next_speaker_id += 1;
            self.profiles.push(InMemorySpeakerProfile {
                speaker_id: id,
                exemplars: vec![full_emb],
            });
            return ThemSpeakerLabel::Identified {
                speaker_id: id,
                confidence: 1.0,
            };
        }

        let (best_id, best_score, second_score) = self.score_profiles(&full_emb);

        // Matched an existing speaker confidently.
        if best_score >= threshold {
            // If a second enrolled speaker also has substantial similarity and margin is tight,
            // treat as overlapped/ambiguous speech rather than guessing.
            let ambiguous_gap = (best_score - second_score) < 0.04;
            let overlap_interference =
                second_score >= 0.36 && (best_score - second_score) < 0.18;
            if self.profiles.len() >= 2 && (ambiguous_gap || overlap_interference) {
                return ThemSpeakerLabel::Unknown {
                    reason: format!(
                        "overlap/ambiguous match ({best_score:.2} vs {second_score:.2})"
                    ),
                };
            }
            if best_score >= (threshold + 0.06).min(0.82)
                && let Some(profile) = self.profiles.iter_mut().find(|p| p.speaker_id == best_id)
                && profile.exemplars.len() < MAX_EXEMPLARS_PER_SPEAKER
                && !profile
                    .exemplars
                    .iter()
                    .any(|ex| cosine_similarity(ex, &full_emb) > 0.94)
            {
                profile.exemplars.push(full_emb);
            }
            return ThemSpeakerLabel::Identified {
                speaker_id: best_id,
                confidence: best_score,
            };
        }

        // Grey zone between clearly-new and confident-match -> never guess.
        let new_speaker_ceiling = (threshold - 0.14).max(0.18);
        if best_score >= new_speaker_ceiling {
            return ThemSpeakerLabel::Unknown {
                reason: format!("low confidence ({best_score:.2} < {threshold:.2})"),
            };
        }

        // Distant from all existing speakers and long enough -> enroll new Speaker K.
        if voiced_secs < MIN_VOICED_SECS_NEW_SPEAKER {
            return ThemSpeakerLabel::Unknown {
                reason: format!("too short to enroll new speaker ({voiced_secs:.2}s)"),
            };
        }

        let id = self.next_speaker_id;
        self.next_speaker_id += 1;
        self.profiles.push(InMemorySpeakerProfile {
            speaker_id: id,
            exemplars: vec![full_emb],
        });
        ThemSpeakerLabel::Identified {
            speaker_id: id,
            confidence: 1.0 - best_score.max(0.0),
        }
    }

    fn score_profiles(&self, query: &[f32]) -> (usize, f32, f32) {
        let mut best_id = 0usize;
        let mut best_score = -1.0f32;
        let mut second_score = -1.0f32;
        for profile in &self.profiles {
            let s = profile.similarity(query);
            if s > best_score {
                second_score = best_score;
                best_score = s;
                best_id = profile.speaker_id;
            } else if s > second_score {
                second_score = s;
            }
        }
        (best_id, best_score, second_score)
    }
}

/// Asynchronous CPU worker handle for non-blocking `"Them"` speaker labeling.
pub struct SpeakerHandle {
    pub cmd_tx: mpsc::Sender<SpeakerCommand>,
    pub event_rx: mpsc::Receiver<SpeakerEvent>,
    shutdown: Arc<AtomicBool>,
}

impl SpeakerHandle {
    pub fn start(
        audio_rx: mpsc::Receiver<AudioChunk>,
        repaint_cb: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shutdown = Arc::new(AtomicBool::new(false));
        let (cmd_tx, cmd_rx) = mpsc::channel::<SpeakerCommand>(64);
        let (event_tx, event_rx) = mpsc::channel::<SpeakerEvent>(128);

        let worker_shutdown = Arc::clone(&shutdown);
        let _ = thread::Builder::new()
            .name("speaker-embed-cpu".to_string())
            .spawn(move || {
                run_speaker_worker(audio_rx, cmd_rx, event_tx, worker_shutdown, repaint_cb);
            });

        Self {
            cmd_tx,
            event_rx,
            shutdown,
        }
    }
}

impl Drop for SpeakerHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.cmd_tx.try_send(SpeakerCommand::ResetMeeting);
        let _ = self.cmd_tx.try_send(SpeakerCommand::Shutdown);
    }
}

fn run_speaker_worker(
    mut audio_rx: mpsc::Receiver<AudioChunk>,
    mut cmd_rx: mpsc::Receiver<SpeakerCommand>,
    event_tx: mpsc::Sender<SpeakerEvent>,
    shutdown: Arc<AtomicBool>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    let mut recognizer = match find_speaker_model_path() {
        Some(path) => match LocalSpeakerRecognizer::load_cpu(&path) {
            Ok(rec) => {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(DEFAULT_SPEAKER_MODEL_FILENAME)
                    .to_string();
                tracing::info!(model = %path.display(), "Loaded local CPU speaker embedding model");
                let _ = event_tx.try_send(SpeakerEvent::EngineStatus(
                    SpeakerEngineState::Ready { model_name: name },
                ));
                Some(rec)
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed initializing speaker embedding extractor");
                let _ = event_tx.try_send(SpeakerEvent::EngineStatus(
                    SpeakerEngineState::InitError(err),
                ));
                None
            }
        },
        None => {
            let expected = default_expected_model_path().display().to_string();
            tracing::warn!(expected = %expected, "Speaker embedding ONNX model not found");
            let _ = event_tx.try_send(SpeakerEvent::EngineStatus(
                SpeakerEngineState::ModelMissing {
                    expected_path: expected,
                },
            ));
            None
        }
    };
    repaint_cb();

    // Rolling in-memory audio ring buffer for "Them" 16 kHz samples.
    let mut ring: VecDeque<f32> = VecDeque::with_capacity(MAX_ROLLING_AUDIO_SAMPLES);
    let mut total_samples: u64 = 0;

    while !shutdown.load(Ordering::Acquire) {
        let mut did_work = false;

        while let Ok(chunk) = audio_rx.try_recv() {
            if chunk.source == AudioSource::Them {
                for s in chunk.samples {
                    if ring.len() >= MAX_ROLLING_AUDIO_SAMPLES {
                        ring.pop_front();
                    }
                    ring.push_back(s as f32 / 32768.0);
                    total_samples = total_samples.saturating_add(1);
                }
            }
            did_work = true;
        }

        while let Ok(cmd) = cmd_rx.try_recv() {
            did_work = true;
            match cmd {
                SpeakerCommand::IdentifyTurn {
                    turn_id,
                    start_sample,
                    end_sample,
                    threshold,
                } => {
                    let label = if let Some(rec) = recognizer.as_mut() {
                        let slice = slice_rolling_window(&ring, total_samples, start_sample, end_sample);
                        let lbl = rec.identify_segment(&slice, threshold);
                        tracing::debug!(turn_id, label = ?lbl, "Speaker identification complete");
                        lbl
                    } else {
                        ThemSpeakerLabel::Unknown {
                            reason: "speaker model unavailable".to_string(),
                        }
                    };
                    let _ = event_tx.try_send(SpeakerEvent::TurnIdentified { turn_id, label });
                    repaint_cb();
                }
                SpeakerCommand::ResetMeeting => {
                    if let Some(rec) = recognizer.as_mut() {
                        rec.reset();
                    }
                    for v in ring.iter_mut() {
                        *v = 0.0;
                    }
                    ring.clear();
                    tracing::info!("Cleared all in-memory voice embeddings for meeting end/reset");
                }
                SpeakerCommand::Shutdown => {
                    if let Some(rec) = recognizer.as_mut() {
                        rec.reset();
                    }
                    for v in ring.iter_mut() {
                        *v = 0.0;
                    }
                    ring.clear();
                    return;
                }
            }
        }

        if !did_work {
            thread::sleep(std::time::Duration::from_millis(15));
        }
    }

    if let Some(rec) = recognizer.as_mut() {
        rec.reset();
    }
}

fn slice_rolling_window(
    ring: &VecDeque<f32>,
    total_samples: u64,
    start_sample: u64,
    end_sample: u64,
) -> Vec<f32> {
    let buffer_start = total_samples.saturating_sub(ring.len() as u64);
    let clamped_end = if end_sample == 0 {
        total_samples
    } else {
        end_sample.min(total_samples)
    };
    let clamped_start = if start_sample >= clamped_end {
        clamped_end.saturating_sub((TARGET_SAMPLE_RATE * 4) as u64)
    } else {
        start_sample
    }
    .max(buffer_start);

    let from_idx = (clamped_start - buffer_start) as usize;
    let to_idx = (clamped_end - buffer_start) as usize;
    if from_idx >= to_idx || to_idx > ring.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(to_idx - from_idx);
    let (a, b) = ring.as_slices();
    if to_idx <= a.len() {
        out.extend_from_slice(&a[from_idx..to_idx]);
    } else if from_idx >= a.len() {
        out.extend_from_slice(&b[from_idx - a.len()..to_idx - a.len()]);
    } else {
        out.extend_from_slice(&a[from_idx..]);
        out.extend_from_slice(&b[..to_idx - a.len()]);
    }
    out
}

/// Simple energy VAD extracting voiced frames (with 1-frame hangover) so silence doesn't dilute embeddings.
pub fn extract_voiced_samples(samples: &[f32]) -> Vec<f32> {
    if samples.len() < FRAME_SAMPLES_20MS {
        return Vec::new();
    }
    let mut frame_rms: Vec<f32> = Vec::with_capacity(samples.len() / FRAME_SAMPLES_20MS);
    for frame in samples.chunks_exact(FRAME_SAMPLES_20MS) {
        let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
        frame_rms.push((sum_sq / frame.len() as f32).sqrt());
    }
    if frame_rms.is_empty() {
        return Vec::new();
    }

    let mut sorted = frame_rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted[sorted.len() / 5];
    let threshold = (noise_floor * 2.2).clamp(0.008, 0.045);

    let mut voiced_mask = vec![false; frame_rms.len()];
    for (idx, &rms) in frame_rms.iter().enumerate() {
        if rms >= threshold {
            if idx > 0 {
                voiced_mask[idx - 1] = true;
            }
            voiced_mask[idx] = true;
            if idx + 1 < voiced_mask.len() {
                voiced_mask[idx + 1] = true;
            }
        }
    }

    let mut out = Vec::with_capacity(samples.len());
    for (idx, frame) in samples.chunks_exact(FRAME_SAMPLES_20MS).enumerate() {
        if voiced_mask[idx] {
            out.extend_from_slice(frame);
        }
    }
    out
}

pub fn normalize_l2(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return -1.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na <= 1e-8 || nb <= 1e-8 {
        -1.0
    } else {
        (dot / (na * nb)).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_voiced_samples_filters_silence_and_keeps_speech() {
        let mut buf = vec![0.0f32; 16_000]; // 1s silence
        for i in 0..16_000 {
            let t = i as f32 / 16_000.0;
            buf.push(0.15 * (2.0 * std::f32::consts::PI * 220.0 * t).sin());
        }
        let voiced = extract_voiced_samples(&buf);
        assert!(voiced.len() >= 15_000 && voiced.len() <= 17_000);
    }

    #[test]
    fn short_clip_returns_unknown_when_model_loaded() {
        let Some(model_path) = find_speaker_model_path() else {
            return; // skip if model missing in offline environment
        };
        let mut rec = LocalSpeakerRecognizer::load_cpu(&model_path).expect("load model");
        let short = vec![0.1f32; 8_000]; // 0.5s voiced (< 0.9s minimum)
        assert!(matches!(
            rec.identify_segment(&short, 0.50),
            ThemSpeakerLabel::Unknown { .. }
        ));
    }

    #[test]
    #[ignore]
    fn eval_speaker_recordings() {
        use std::collections::HashMap;
        use sherpa_onnx::Wave;

        let eval_dir = PathBuf::from(
            r"C:\Users\abhij\.gemini\antigravity\brain\32d3e7ac-09bd-4239-bfa7-af5499b1241c\scratch\speaker_eval",
        );
        let model_path = find_speaker_model_path().expect("model exists");

        let load_16k = |name: &str| -> Vec<f32> {
            let p = eval_dir.join(name);
            let w = Wave::read(&p.to_string_lossy()).expect(name);
            assert_eq!(w.sample_rate(), 16000, "{name} expected 16kHz");
            w.samples().to_vec()
        };

        // Pause-based segmenter for multi-speaker WAVs (min silence 0.4s, min speech 1.2s).
        let split_utterances = |samples: &[f32]| -> Vec<Vec<f32>> {
            let frame_len = 320; // 20ms
            let mut segs = Vec::new();
            let mut cur: Vec<f32> = Vec::new();
            let mut silence_frames = 0usize;
            for ch in samples.chunks_exact(frame_len) {
                let rms = (ch.iter().map(|s| s * s).sum::<f32>() / frame_len as f32).sqrt();
                if rms >= 0.015 {
                    silence_frames = 0;
                    cur.extend_from_slice(ch);
                } else {
                    silence_frames += 1;
                    if !cur.is_empty() {
                        if silence_frames <= 18 {
                            cur.extend_from_slice(ch);
                        } else {
                            if cur.len() >= 16_000 {
                                segs.push(std::mem::take(&mut cur));
                            } else {
                                cur.clear();
                            }
                        }
                    }
                }
            }
            if cur.len() >= 16_000 {
                segs.push(cur);
            }
            segs
        };

        let fangjun = [
            load_16k("fangjun-sr-1.wav"),
            load_16k("fangjun-sr-2.wav"),
            load_16k("fangjun-sr-3.wav"),
            load_16k("fangjun-test-sr-1.wav"),
            load_16k("fangjun-test-sr-2.wav"),
        ];
        let leijun = [
            load_16k("leijun-sr-1.wav"),
            load_16k("leijun-sr-2.wav"),
            load_16k("leijun-test-sr-1.wav"),
            load_16k("leijun-test-sr-2.wav"),
            load_16k("leijun-test-sr-3.wav"),
        ];
        let liudehua = [
            load_16k("liudehua-sr-1.wav"),
            load_16k("liudehua-sr-2.wav"),
            load_16k("liudehua-test-sr-1.wav"),
            load_16k("liudehua-test-sr-2.wav"),
        ];

        // Inspect 1-two-speakers-en, 2-two-speakers-en, 0-four-speakers-zh segments
        let en1 = split_utterances(&load_16k("1-two-speakers-en.wav"));
        let en2 = split_utterances(&load_16k("2-two-speakers-en.wav"));
        let zh4 = split_utterances(&load_16k("0-four-speakers-zh.wav"));
        println!("Segmented utterances: en1={}, en2={}, zh4={}", en1.len(), en2.len(), zh4.len());
        for (i, s) in en1.iter().enumerate() {
            println!("  en1[{i}]: {:.2}s", s.len() as f32 / 16000.0);
        }
        for (i, s) in en2.iter().enumerate() {
            println!("  en2[{i}]: {:.2}s", s.len() as f32 / 16000.0);
        }
        for (i, s) in zh4.iter().enumerate() {
            println!("  zh4[{i}]: {:.2}s", s.len() as f32 / 16000.0);
        }

        // Helper to evaluate a labeled turn sequence with first-seen ground-truth mapping.
        let run_eval = |title: &str, turns: &[(&str, &[f32])], threshold: f32| {
            let mut rec = LocalSpeakerRecognizer::load_cpu(&model_path).expect("load model");
            let mut truth_to_pred: HashMap<&str, usize> = HashMap::new();
            let mut pred_to_truth: HashMap<usize, &str> = HashMap::new();
            let mut correct = 0usize;
            let mut wrong = 0usize;
            let mut unknown = 0usize;

            for (idx, (truth, audio)) in turns.iter().enumerate() {
                let lbl = rec.identify_segment(audio, threshold);
                match lbl {
                    ThemSpeakerLabel::Unknown { ref reason } => {
                        unknown += 1;
                        println!("  [{title}] turn {idx:02} truth={truth}: UNKNOWN ({reason})");
                    }
                    ThemSpeakerLabel::Identified { speaker_id, confidence } => {
                        let expected_id = *truth_to_pred.entry(*truth).or_insert_with(|| {
                            if pred_to_truth.contains_key(&speaker_id) {
                                // Collision on first appearance of a new truth speaker!
                                usize::MAX
                            } else {
                                pred_to_truth.insert(speaker_id, *truth);
                                speaker_id
                            }
                        });
                        if speaker_id == expected_id {
                            correct += 1;
                            println!(
                                "  [{title}] turn {idx:02} truth={truth}: OK -> Speaker {speaker_id} (conf={confidence:.2})"
                            );
                        } else {
                            wrong += 1;
                            println!(
                                "  [{title}] turn {idx:02} truth={truth}: WRONG -> Speaker {speaker_id} (expected {expected_id}, conf={confidence:.2})"
                            );
                        }
                    }
                    ThemSpeakerLabel::Pending => {}
                }
            }
            let total = turns.len();
            println!(
                "SUMMARY [{title} @ thr={threshold:.2}]: total={total}, correct={correct} ({:.1}%), wrong={wrong} ({:.1}%), unknown={unknown} ({:.1}%), enrolled={}",
                correct as f32 * 100.0 / total as f32,
                wrong as f32 * 100.0 / total as f32,
                unknown as f32 * 100.0 / total as f32,
                rec.speaker_count()
            );
        };

        let threshold = 0.56;
        // Test 2 speakers interleaved (10 turns)
        let turns_2 = [
            ("Fangjun", fangjun[0].as_slice()),
            ("Leijun", leijun[0].as_slice()),
            ("Fangjun", fangjun[1].as_slice()),
            ("Leijun", leijun[1].as_slice()),
            ("Fangjun", fangjun[2].as_slice()),
            ("Leijun", leijun[2].as_slice()),
            ("Fangjun", fangjun[3].as_slice()),
            ("Leijun", leijun[3].as_slice()),
            ("Fangjun", fangjun[4].as_slice()),
            ("Leijun", leijun[4].as_slice()),
        ];
        run_eval("2-speakers", &turns_2, threshold);

        // Test 3 speakers interleaved (14 turns)
        let turns_3 = [
            ("Fangjun", fangjun[0].as_slice()),
            ("Leijun", leijun[0].as_slice()),
            ("Liudehua", liudehua[0].as_slice()),
            ("Fangjun", fangjun[1].as_slice()),
            ("Leijun", leijun[1].as_slice()),
            ("Liudehua", liudehua[1].as_slice()),
            ("Fangjun", fangjun[2].as_slice()),
            ("Leijun", leijun[2].as_slice()),
            ("Liudehua", liudehua[2].as_slice()),
            ("Fangjun", fangjun[3].as_slice()),
            ("Leijun", leijun[3].as_slice()),
            ("Liudehua", liudehua[3].as_slice()),
            ("Fangjun", fangjun[4].as_slice()),
            ("Leijun", leijun[4].as_slice()),
        ];
        run_eval("3-speakers", &turns_3, threshold);

        // Verify distinctness inside en1 & en2 to pick pure single-speaker turns for SpeakerD & SpeakerE.
        {
            let probe = LocalSpeakerRecognizer::load_cpu(&model_path).expect("load model");
            let mut embs = Vec::new();
            for (i, seg) in en1.iter().enumerate() {
                let v = extract_voiced_samples(seg);
                embs.push((format!("en1[{i}]"), probe.compute_embedding(&v).unwrap()));
            }
            let e2_first = extract_voiced_samples(&en2[0][..en2[0].len() / 2]);
            embs.push(("en2_first".to_string(), probe.compute_embedding(&e2_first).unwrap()));
            for i in 0..embs.len() {
                let row: Vec<String> = (0..embs.len())
                    .map(|j| format!("{:.2}", cosine_similarity(&embs[i].1, &embs[j].1)))
                    .collect();
                println!("SIM {:9}: {}", embs[i].0, row.join(" "));
            }
        }

        // Test 5 genuine distinct human speakers using untouched natural recordings:
        // Fangjun (5 turns), Leijun (5 turns), Liudehua (4 turns),
        // EnglishA (en1[0], en1[1] - 2 turns), EnglishB (en1[2], en1[3] - 2 turns).
        let mut turns_5: Vec<(&str, Vec<f32>)> = Vec::new();
        for (k, v) in [
            ("Fangjun", fangjun.as_slice()),
            ("Leijun", leijun.as_slice()),
            ("Liudehua", liudehua.as_slice()),
        ] {
            for clip in v {
                turns_5.push((k, clip.clone()));
            }
        }
        turns_5.push(("EnglishA", en1[0].clone()));
        turns_5.push(("EnglishA", en1[1].clone()));
        turns_5.push(("EnglishB", en1[2].clone()));
        turns_5.push(("EnglishB", en1[3].clone()));

        // Interleave turns_5 in round-robin order
        let mut by_spk: HashMap<&str, Vec<Vec<f32>>> = HashMap::new();
        for (k, v) in turns_5 {
            by_spk.entry(k).or_default().push(v);
        }
        let keys = ["Fangjun", "Leijun", "Liudehua", "EnglishA", "EnglishB"];
        let max_len = keys
            .iter()
            .filter_map(|k| by_spk.get(k).map(|v| v.len()))
            .max()
            .unwrap_or(0);
        let mut interleaved_5: Vec<(&str, Vec<f32>)> = Vec::new();
        for round in 0..max_len {
            for k in keys {
                if let Some(list) = by_spk.get(k)
                    && let Some(seg) = list.get(round)
                {
                    interleaved_5.push((k, seg.clone()));
                }
            }
        }
        let refs_5: Vec<(&str, &[f32])> = interleaved_5
            .iter()
            .map(|(k, v)| (*k, v.as_slice()))
            .collect();
        run_eval("5-speakers", &refs_5, threshold);

        // Edge case: short (<0.9s) and synthetic 2-speaker overlap mix
        let mut rec = LocalSpeakerRecognizer::load_cpu(&model_path).expect("load model");
        let _ = rec.identify_segment(&fangjun[0], threshold);
        let _ = rec.identify_segment(&leijun[0], threshold);
        let short_res = rec.identify_segment(&fangjun[1][..8_000], threshold);
        let overlap_len = fangjun[1].len().min(leijun[1].len());
        let overlap: Vec<f32> = (0..overlap_len)
            .map(|i| (fangjun[1][i] + leijun[1][i]) * 0.5)
            .collect();
        let overlap_res = rec.identify_segment(&overlap, threshold);
        println!("EDGE short_clip -> {:?}", short_res);
        println!("EDGE overlap_mix -> {:?}", overlap_res);
    }
}
