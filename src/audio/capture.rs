use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{HostId, SampleFormat, StreamConfig};
use tokio::sync::mpsc;

use crate::audio::resampler::{
    CHUNK_SAMPLES, MonoChunkResampler, RawSamples, compute_rms_i16,
};
use crate::audio::{AudioChunk, AudioSource, AudioStreamStatus, StreamState};

/// Packet sent from the audio callback or supervisor to the Tokio resampler task.
pub enum RawAudioPacket {
    StreamConfigured {
        device_name: String,
        sample_rate: u32,
        channels: u16,
    },
    Samples(RawSamples),
    StatusUpdate {
        device_name: String,
        sample_rate: u32,
        channels: u16,
        state: StreamState,
    },
}

pub fn spawn_source_pipeline(
    tokio_handle: &tokio::runtime::Handle,
    source: AudioSource,
    paused: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    chunk_tx: mpsc::Sender<AudioChunk>,
    status_tx: mpsc::Sender<AudioStreamStatus>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    let (raw_tx, raw_rx) = mpsc::channel::<RawAudioPacket>(64);

    // Tokio task: converts raw copied samples -> 16 kHz mono 16-bit PCM 100 ms chunks.
    let paused_worker = Arc::clone(&paused);
    let repaint_worker = Arc::clone(&repaint_cb);
    tokio_handle.spawn(async move {
        run_resampler_worker(
            source,
            raw_rx,
            paused_worker,
            chunk_tx,
            status_tx,
            repaint_worker,
        )
        .await;
    });

    // Dedicated OS thread owns the cpal::Stream (COM apartment + !Send safety) and handles device changes.
    let thread_name = match source {
        AudioSource::Them => "audio-wasapi-them",
        AudioSource::Me => "audio-wasapi-me",
    };
    let _ = thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            run_device_supervisor(source, raw_tx, shutdown);
        });
}

async fn run_resampler_worker(
    source: AudioSource,
    mut raw_rx: mpsc::Receiver<RawAudioPacket>,
    paused: Arc<AtomicBool>,
    chunk_tx: mpsc::Sender<AudioChunk>,
    status_tx: mpsc::Sender<AudioStreamStatus>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) {
    let mut resampler: Option<MonoChunkResampler> = None;
    let mut current_device = String::from("Initializing...");
    let mut current_rate = 0u32;
    let mut current_channels = 0u16;
    let mut last_rms_emit = std::time::Instant::now();

    while let Some(pkt) = raw_rx.recv().await {
        match pkt {
            RawAudioPacket::StreamConfigured {
                device_name,
                sample_rate,
                channels,
            } => {
                current_device = device_name;
                current_rate = sample_rate;
                current_channels = channels;
                match MonoChunkResampler::new(sample_rate, channels) {
                    Ok(r) => {
                        resampler = Some(r);
                        let _ = status_tx.try_send(AudioStreamStatus {
                            source,
                            device_name: current_device.clone(),
                            sample_rate,
                            channels,
                            state: StreamState::Listening,
                            rms: 0.0,
                        });
                        repaint_cb();
                    }
                    Err(err) => {
                        resampler = None;
                        let _ = status_tx.try_send(AudioStreamStatus {
                            source,
                            device_name: current_device.clone(),
                            sample_rate,
                            channels,
                            state: StreamState::Unavailable(err),
                            rms: 0.0,
                        });
                        repaint_cb();
                    }
                }
            }
            RawAudioPacket::StatusUpdate {
                device_name,
                sample_rate,
                channels,
                state,
            } => {
                current_device = device_name;
                current_rate = sample_rate;
                current_channels = channels;
                let _ = status_tx.try_send(AudioStreamStatus {
                    source,
                    device_name: current_device.clone(),
                    sample_rate,
                    channels,
                    state,
                    rms: 0.0,
                });
                repaint_cb();
            }
            RawAudioPacket::Samples(raw) => {
                if paused.load(Ordering::Acquire) {
                    continue;
                }
                let Some(ref mut r) = resampler else {
                    continue;
                };
                let chunks = r.push(&raw);
                for samples in chunks {
                    debug_assert_eq!(samples.len(), CHUNK_SAMPLES);
                    let rms = compute_rms_i16(&samples);
                    let _ = chunk_tx.try_send(AudioChunk {
                        source,
                        samples,
                        rms,
                    });
                    if last_rms_emit.elapsed() >= Duration::from_millis(90) {
                        last_rms_emit = std::time::Instant::now();
                        let _ = status_tx.try_send(AudioStreamStatus {
                            source,
                            device_name: current_device.clone(),
                            sample_rate: current_rate,
                            channels: current_channels,
                            state: StreamState::Listening,
                            rms,
                        });
                        repaint_cb();
                    }
                }
            }
        }
    }
}

fn run_device_supervisor(
    source: AudioSource,
    raw_tx: mpsc::Sender<RawAudioPacket>,
    shutdown: Arc<AtomicBool>,
) {
    let host = cpal::host_from_id(HostId::Wasapi).unwrap_or_else(|_| cpal::default_host());
    let mut backoff_ms = 300u64;

    while !shutdown.load(Ordering::Acquire) {
        match open_default_stream(&host, source, raw_tx.clone()) {
            Ok((stream, err_rx, active_device_name)) => {
                backoff_ms = 300;
                tracing::info!(?source, device = %active_device_name, "Started WASAPI audio capture");

                let mut last_default_check = std::time::Instant::now();
                loop {
                    if shutdown.load(Ordering::Acquire) {
                        drop(stream);
                        return;
                    }

                    match err_rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(err) => {
                            tracing::warn!(
                                ?source,
                                device = %active_device_name,
                                error = %err,
                                "Audio stream error / device change detected; reopening"
                            );
                            let _ = raw_tx.try_send(RawAudioPacket::StatusUpdate {
                                device_name: active_device_name.clone(),
                                sample_rate: 0,
                                channels: 0,
                                state: StreamState::Reconnecting(format!("Device changed/lost: {err}")),
                            });
                            drop(stream);
                            break;
                        }
                        Err(std_mpsc::RecvTimeoutError::Timeout) => {
                            // Belt-and-suspenders check every 2s in case default endpoint switched silently.
                            if last_default_check.elapsed() >= Duration::from_secs(2) {
                                last_default_check = std::time::Instant::now();
                                if let Some(current_default) = current_default_name(&host, source)
                                    && current_default != active_device_name
                                {
                                    tracing::info!(
                                        ?source,
                                        old = %active_device_name,
                                        new = %current_default,
                                        "Default audio device changed; switching stream"
                                    );
                                    let _ = raw_tx.try_send(RawAudioPacket::StatusUpdate {
                                        device_name: current_default,
                                        sample_rate: 0,
                                        channels: 0,
                                        state: StreamState::Reconnecting("Switching default device".into()),
                                    });
                                    drop(stream);
                                    break;
                                }
                            }
                        }
                        Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                            drop(stream);
                            break;
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(?source, error = %err, "Audio device unavailable; retrying");
                let _ = raw_tx.try_send(RawAudioPacket::StatusUpdate {
                    device_name: "None".to_string(),
                    sample_rate: 0,
                    channels: 0,
                    state: StreamState::Unavailable(err),
                });
            }
        }

        // Wait before retry/reopen while watching shutdown flag.
        let deadline = std::time::Instant::now() + Duration::from_millis(backoff_ms);
        while std::time::Instant::now() < deadline {
            if shutdown.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        backoff_ms = (backoff_ms * 2).min(2_000);
    }
}

fn current_default_name(host: &cpal::Host, source: AudioSource) -> Option<String> {
    let device = match source {
        AudioSource::Them => host.default_output_device()?,
        AudioSource::Me => host.default_input_device()?,
    };
    device.description().ok().map(|d| d.name().to_string())
}

fn open_default_stream(
    host: &cpal::Host,
    source: AudioSource,
    raw_tx: mpsc::Sender<RawAudioPacket>,
) -> Result<(cpal::Stream, std_mpsc::Receiver<cpal::Error>, String), String> {
    let (device, supported_cfg) = match source {
        AudioSource::Them => {
            let dev = host
                .default_output_device()
                .ok_or_else(|| "No default output device found for loopback".to_string())?;
            let cfg = dev
                .default_output_config()
                .map_err(|e| format!("Failed to query output config: {e}"))?;
            (dev, cfg)
        }
        AudioSource::Me => {
            let dev = host
                .default_input_device()
                .ok_or_else(|| "No default microphone input device found".to_string())?;
            let cfg = dev
                .default_input_config()
                .map_err(|e| format!("Failed to query input config: {e}"))?;
            (dev, cfg)
        }
    };

    let device_name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Unknown WASAPI device".to_string());

    let sample_format = supported_cfg.sample_format();
    let stream_cfg: StreamConfig = supported_cfg.into();
    let sample_rate = stream_cfg.sample_rate;
    let channels = stream_cfg.channels;

    let _ = raw_tx.try_send(RawAudioPacket::StreamConfigured {
        device_name: device_name.clone(),
        sample_rate,
        channels,
    });

    let (err_tx, err_rx) = std_mpsc::sync_channel::<cpal::Error>(8);
    let data_tx = raw_tx;

    // Audio callback ONLY copies samples into the bounded channel.
    let stream = device
        .build_input_stream_raw(
            stream_cfg,
            sample_format,
            move |data: &cpal::Data, _info| {
                let raw = match sample_format {
                    SampleFormat::F32 => data.as_slice::<f32>().map(|s| RawSamples::F32(s.to_vec())),
                    SampleFormat::I16 => data.as_slice::<i16>().map(|s| RawSamples::I16(s.to_vec())),
                    SampleFormat::U16 => data.as_slice::<u16>().map(|s| RawSamples::U16(s.to_vec())),
                    SampleFormat::I32 => data.as_slice::<i32>().map(|s| RawSamples::I32(s.to_vec())),
                    SampleFormat::F64 => data.as_slice::<f64>().map(|s| RawSamples::F64(s.to_vec())),
                    _ => None,
                };
                if let Some(samples) = raw {
                    let _ = data_tx.try_send(RawAudioPacket::Samples(samples));
                }
            },
            move |err| {
                // WASAPI loopback emits `Xrun` (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY)
                // normally when playback starts/stops between silent gaps; the stream stays valid.
                if err.kind() != cpal::ErrorKind::Xrun {
                    let _ = err_tx.try_send(err);
                }
            },
            None,
        )
        .map_err(|e| format!("Failed to build WASAPI input stream ({device_name}): {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Failed to start WASAPI stream ({device_name}): {e}"))?;

    Ok((stream, err_rx, device_name))
}
