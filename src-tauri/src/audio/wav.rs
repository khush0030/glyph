//! Streaming 16 kHz mono Int16 WAV writer (Rust side). The sidecar streams PCM
//! frames; Rust both forwards them to the Transcriber and persists them here so
//! the recording is saved locally (SPEC §11 `notes.audio_path`).

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// Re-patch the header every ~5 s of audio, so a crash (app or OS) leaves a
/// playable WAV with at most a few seconds unaccounted for.
const HEADER_SYNC_BYTES: u32 = 16_000 * 2 * 5;

pub struct WavWriter {
    file: File,
    data_bytes: u32,
    sample_rate: u32,
    since_sync: u32,
}

impl WavWriter {
    pub fn create(path: &Path, sample_rate: u32) -> std::io::Result<Self> {
        let mut file = File::create(path)?;
        let mut w = {
            // reserve the 44-byte header; patched in finalize()
            file.write_all(&[0u8; 44])?;
            Self {
                file,
                data_bytes: 0,
                sample_rate,
                since_sync: 0,
            }
        };
        w.write_header()?;
        // seek back to end of header for PCM appends
        w.file.seek(SeekFrom::Start(44))?;
        Ok(w)
    }

    /// Append little-endian Int16 PCM bytes.
    pub fn write_pcm(&mut self, pcm: &[u8]) -> std::io::Result<()> {
        self.file.write_all(pcm)?;
        let n = u32::try_from(pcm.len()).unwrap_or(u32::MAX);
        self.data_bytes = self.data_bytes.saturating_add(n);
        self.since_sync = self.since_sync.saturating_add(n);
        if self.since_sync >= HEADER_SYNC_BYTES {
            self.since_sync = 0;
            self.write_header()?;
        }
        Ok(())
    }

    /// Patch RIFF/data sizes and flush.
    pub fn finalize(mut self) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.write_header()?;
        self.file.flush()
    }

    fn write_header(&mut self) -> std::io::Result<()> {
        let channels: u16 = 1;
        let bits: u16 = 16;
        let byte_rate = self.sample_rate * u32::from(channels) * u32::from(bits / 8);
        let block_align = channels * (bits / 8);
        let pos = self.file.stream_position()?;
        self.file.seek(SeekFrom::Start(0))?;

        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&self.data_bytes.saturating_add(36).to_le_bytes());
        h.extend_from_slice(b"WAVE");
        h.extend_from_slice(b"fmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes()); // PCM
        h.extend_from_slice(&channels.to_le_bytes());
        h.extend_from_slice(&self.sample_rate.to_le_bytes());
        h.extend_from_slice(&byte_rate.to_le_bytes());
        h.extend_from_slice(&block_align.to_le_bytes());
        h.extend_from_slice(&bits.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&self.data_bytes.to_le_bytes());
        self.file.write_all(&h)?;

        // restore position (no-op during finalize since we flush after)
        if pos > 44 {
            self.file.seek(SeekFrom::Start(pos))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le32(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    #[test]
    fn header_is_patched_periodically_and_on_finalize() {
        let p = std::env::temp_dir().join(format!("glyph-wav-test-{}.wav", std::process::id()));
        let mut w = WavWriter::create(&p, 16_000).unwrap();
        let chunk = vec![0u8; HEADER_SYNC_BYTES as usize];
        w.write_pcm(&chunk).unwrap();
        // Not finalized yet (simulated crash): header already counts the data.
        let b = std::fs::read(&p).unwrap();
        assert_eq!(le32(&b, 40), HEADER_SYNC_BYTES);
        assert_eq!(b.len(), 44 + HEADER_SYNC_BYTES as usize);
        w.write_pcm(&[1, 2]).unwrap();
        w.finalize().unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(le32(&b, 40), HEADER_SYNC_BYTES + 2);
        assert_eq!(le32(&b, 4), HEADER_SYNC_BYTES + 2 + 36);
        assert_eq!(&b[b.len() - 2..], &[1, 2]);
        let _ = std::fs::remove_file(&p);
    }
}
