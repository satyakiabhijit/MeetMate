use std::collections::VecDeque;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, Fft, FixedAsync, FixedSync, PolynomialDegree, Resampler};

pub const TARGET_SAMPLE_RATE: usize = 16_000;
pub const CHUNK_DURATION_MS: usize = 100;
pub const CHUNK_SAMPLES: usize = (TARGET_SAMPLE_RATE * CHUNK_DURATION_MS) / 1000; // 1600

/// Raw interleaved audio samples copied directly in the audio callback.
#[derive(Debug, Clone)]
pub enum RawSamples {
    F32(Vec<f32>),
    I16(Vec<i16>),
    U16(Vec<u16>),
    I32(Vec<i32>),
    F64(Vec<f64>),
}

enum ResamplerBackend {
    Bypass,
    SyncFft(Fft<f32>),
    AsyncPoly(Async<f32>),
}

impl ResamplerBackend {
    fn input_frames_next(&self) -> usize {
        match self {
            Self::Bypass => 0,
            Self::SyncFft(r) => r.input_frames_next(),
            Self::AsyncPoly(r) => r.input_frames_next(),
        }
    }

    fn output_frames_max(&self) -> usize {
        match self {
            Self::Bypass => 0,
            Self::SyncFft(r) => r.output_frames_max(),
            Self::AsyncPoly(r) => r.output_frames_max(),
        }
    }

    fn process_into_buffer(
        &mut self,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<usize, String> {
        let frames_in = input.len();
        let out_capacity = output.len();
        let in_adapter = InterleavedSlice::new(input, 1, frames_in)
            .map_err(|e| format!("Invalid input slice adapter: {e:?}"))?;
        let mut out_adapter = InterleavedSlice::new_mut(output, 1, out_capacity)
            .map_err(|e| format!("Invalid output slice adapter: {e:?}"))?;

        let (_read, written) = match self {
            Self::Bypass => (0, 0),
            Self::SyncFft(r) => r
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| e.to_string())?,
            Self::AsyncPoly(r) => r
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| e.to_string())?,
        };
        Ok(written)
    }
}

/// Converts multi-channel device audio into 16 kHz mono 16-bit PCM 100 ms chunks (1600 samples).
pub struct MonoChunkResampler {
    channels: usize,
    backend: ResamplerBackend,
    mono_in: VecDeque<f32>,
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
    mono_out: VecDeque<f32>,
}

impl MonoChunkResampler {
    pub fn new(input_sample_rate: u32, channels: u16) -> Result<Self, String> {
        let in_rate = input_sample_rate as usize;
        let channels = (channels as usize).max(1);
        if in_rate == 0 {
            return Err("Input sample rate cannot be 0".to_string());
        }

        let backend = if in_rate == TARGET_SAMPLE_RATE {
            ResamplerBackend::Bypass
        } else {
            let gcd = gcd_usize(in_rate, TARGET_SAMPLE_RATE);
            let min_fft_in = in_rate / gcd;
            if min_fft_in <= 2048 {
                let target_chunk = (in_rate / 100).max(min_fft_in);
                let fft = Fft::<f32>::new(in_rate, TARGET_SAMPLE_RATE, target_chunk, 1, FixedSync::Input)
                    .map_err(|e| format!("Failed to construct FFT resampler ({in_rate} -> {TARGET_SAMPLE_RATE}): {e}"))?;
                ResamplerBackend::SyncFft(fft)
            } else {
                let ratio = TARGET_SAMPLE_RATE as f64 / in_rate as f64;
                let chunk_size = (in_rate / 100).max(128);
                let poly = Async::<f32>::new_poly(
                    ratio,
                    1.1,
                    PolynomialDegree::Cubic,
                    chunk_size,
                    1,
                    FixedAsync::Input,
                )
                .map_err(|e| format!("Failed to construct Poly resampler ({in_rate} -> {TARGET_SAMPLE_RATE}): {e}"))?;
                ResamplerBackend::AsyncPoly(poly)
            }
        };

        let out_max = backend.output_frames_max().max(1024);
        let in_max = backend.input_frames_next().max(1024);

        Ok(Self {
            channels,
            backend,
            mono_in: VecDeque::with_capacity(in_max * 4),
            in_scratch: Vec::with_capacity(in_max),
            out_scratch: vec![0.0; out_max],
            mono_out: VecDeque::with_capacity(CHUNK_SAMPLES * 4),
        })
    }

    /// Push raw device samples and return any completed 100 ms (1600-sample) 16 kHz mono PCM chunks.
    pub fn push(&mut self, raw: &RawSamples) -> Vec<Vec<i16>> {
        self.downmix_to_mono(raw);

        match &mut self.backend {
            ResamplerBackend::Bypass => {
                while let Some(s) = self.mono_in.pop_front() {
                    self.mono_out.push_back(s);
                }
            }
            _ => {
                loop {
                    let needed = self.backend.input_frames_next();
                    if self.mono_in.len() < needed {
                        break;
                    }
                    self.in_scratch.clear();
                    for _ in 0..needed {
                        if let Some(s) = self.mono_in.pop_front() {
                            self.in_scratch.push(s);
                        }
                    }

                    let out_needed = self.backend.output_frames_max();
                    if self.out_scratch.len() < out_needed {
                        self.out_scratch.resize(out_needed, 0.0);
                    }

                    match self
                        .backend
                        .process_into_buffer(&self.in_scratch, &mut self.out_scratch)
                    {
                        Ok(written) => {
                            for &s in &self.out_scratch[..written] {
                                self.mono_out.push_back(s);
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "Resample chunk failed");
                            break;
                        }
                    }
                }
            }
        }

        let mut chunks = Vec::new();
        while self.mono_out.len() >= CHUNK_SAMPLES {
            let mut chunk = Vec::with_capacity(CHUNK_SAMPLES);
            for _ in 0..CHUNK_SAMPLES {
                let sample = self.mono_out.pop_front().unwrap_or(0.0);
                chunk.push(f32_to_i16(sample));
            }
            chunks.push(chunk);
        }
        chunks
    }

    fn downmix_to_mono(&mut self, raw: &RawSamples) {
        let ch = self.channels;
        let inv_ch = 1.0 / (ch as f32);

        match raw {
            RawSamples::F32(data) => {
                for frame in data.chunks_exact(ch) {
                    let sum: f32 = frame.iter().copied().sum();
                    self.mono_in.push_back(sum * inv_ch);
                }
            }
            RawSamples::I16(data) => {
                const SCALE: f32 = 1.0 / 32768.0;
                for frame in data.chunks_exact(ch) {
                    let sum: f32 = frame.iter().map(|&s| (s as f32) * SCALE).sum();
                    self.mono_in.push_back(sum * inv_ch);
                }
            }
            RawSamples::U16(data) => {
                const SCALE: f32 = 1.0 / 32768.0;
                for frame in data.chunks_exact(ch) {
                    let sum: f32 = frame
                        .iter()
                        .map(|&s| ((s as f32) - 32768.0) * SCALE)
                        .sum();
                    self.mono_in.push_back(sum * inv_ch);
                }
            }
            RawSamples::I32(data) => {
                const SCALE: f32 = 1.0 / 2_147_483_648.0;
                for frame in data.chunks_exact(ch) {
                    let sum: f32 = frame.iter().map(|&s| (s as f32) * SCALE).sum();
                    self.mono_in.push_back(sum * inv_ch);
                }
            }
            RawSamples::F64(data) => {
                for frame in data.chunks_exact(ch) {
                    let sum: f32 = frame.iter().map(|&s| s as f32).sum();
                    self.mono_in.push_back(sum * inv_ch);
                }
            }
        }
    }
}

#[inline]
pub fn f32_to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Compute normalized RMS amplitude in `[0.0, 1.0]` for a 16-bit PCM chunk.
pub fn compute_rms_i16(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = (s as f64) / 32768.0;
            v * v
        })
        .sum();
    ((sum_sq / (samples.len() as f64)).sqrt() as f32).clamp(0.0, 1.0)
}

fn gcd_usize(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn downmix_and_resample_48khz_stereo_to_16khz_mono_100ms_chunks() {
        let mut resampler = MonoChunkResampler::new(48_000, 2).expect("resampler");
        // Generate 0.5 seconds of 440 Hz sine wave at 48 kHz stereo (24_000 frames).
        let frames = 24_000;
        let mut stereo = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (TAU * 440.0 * (i as f32) / 48_000.0).sin() * 0.5;
            stereo.push(s);
            stereo.push(s);
        }

        let chunks = resampler.push(&RawSamples::F32(stereo));
        assert!(!chunks.is_empty());
        for chunk in &chunks {
            assert_eq!(chunk.len(), CHUNK_SAMPLES);
        }
        // 0.5s at 16 kHz = 8000 samples = 5 chunks (allowing 1 chunk startup FFT delay -> 4 or 5 chunks)
        assert!(chunks.len() >= 4 && chunks.len() <= 5);
        let rms = compute_rms_i16(&chunks[chunks.len() - 1]);
        assert!(rms > 0.25 && rms < 0.45, "unexpected rms {rms}");
    }

    #[test]
    fn resample_44100_mono_produces_exact_1600_sample_chunks() {
        let mut resampler = MonoChunkResampler::new(44_100, 1).expect("resampler");
        let frames = 22_050; // 0.5s
        let samples: Vec<i16> = (0..frames)
            .map(|i| {
                let s = (TAU * 1000.0 * (i as f32) / 44_100.0).sin() * 0.4;
                f32_to_i16(s)
            })
            .collect();

        let chunks = resampler.push(&RawSamples::I16(samples));
        assert!(chunks.len() >= 4);
        for chunk in chunks {
            assert_eq!(chunk.len(), CHUNK_SAMPLES);
        }
    }

    #[test]
    fn passthrough_16khz_mono_exact_chunking() {
        let mut resampler = MonoChunkResampler::new(16_000, 1).expect("resampler");
        let samples = vec![0.25f32; 3_200]; // 200 ms
        let chunks = resampler.push(&RawSamples::F32(samples));
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), CHUNK_SAMPLES);
        assert_eq!(chunks[1].len(), CHUNK_SAMPLES);
    }
}
