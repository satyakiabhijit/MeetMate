use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

/// Write a standard 16-bit signed PCM mono WAV file.
pub fn write_pcm16_mono_wav(path: &Path, sample_rate: u32, samples: &[i16]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let num_channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let block_align: u16 = num_channels * (bits_per_sample / 8);
    let byte_rate: u32 = sample_rate * (block_align as u32);
    let data_bytes: u32 = (samples.len() * 2) as u32;
    let riff_size: u32 = 36 + data_bytes;

    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);

    // RIFF header
    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVE")?;

    // fmt subchunk (PCM)
    writer.write_all(b"fmt ")?;
    writer.write_all(&16u32.to_le_bytes())?; // Subchunk1Size = 16 for PCM
    writer.write_all(&1u16.to_le_bytes())?; // AudioFormat = 1 (PCM)
    writer.write_all(&num_channels.to_le_bytes())?;
    writer.write_all(&sample_rate.to_le_bytes())?;
    writer.write_all(&byte_rate.to_le_bytes())?;
    writer.write_all(&block_align.to_le_bytes())?;
    writer.write_all(&bits_per_sample.to_le_bytes())?;

    // data subchunk
    writer.write_all(b"data")?;
    writer.write_all(&data_bytes.to_le_bytes())?;

    for &sample in samples {
        writer.write_all(&sample.to_le_bytes())?;
    }

    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_writer_writes_valid_pcm16_mono_header_and_samples() {
        let dir = std::env::temp_dir().join("meeting_copilot_wav_test");
        let path = dir.join("test_mono.wav");
        let samples = vec![0i16, 1000, -1000, 32767, -32768];
        write_pcm16_mono_wav(&path, 16_000, &samples).expect("write wav");

        let bytes = fs::read(&path).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1); // PCM
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1); // Mono
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            16_000
        );
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16); // 16-bit
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]),
            (samples.len() * 2) as u32
        );
        assert_eq!(bytes.len(), 44 + samples.len() * 2);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }
}
