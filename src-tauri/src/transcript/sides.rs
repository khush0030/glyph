//! "You vs Them" labels for online calls (SPEC-speaker-labels.md, Mechanism 2).
//!
//! While recording, the sidecar reports each 100 ms frame's mic level and
//! system-audio level; Rust saves them as `rec-*.act` (two f32 LE per frame).
//! After transcription each line is matched to the frames it spans: mostly
//! mic → "You", mostly call audio → "Them". Whisper has no diarization, so
//! without this the notes model guessed who said what, and on Hindi calls
//! (main / aap) it often guessed wrong.
//!
//! Echo: on laptop speakers the mic also hears the other side, but quieter
//! than the clean system tap, so a frame only counts as "you" when the mic is
//! clearly louder than the call audio.

use crate::whisper::Seg;

const FRAME_MS: i64 = 100;
/// Below this RMS a track is silent.
const VOICE: f32 = 0.006;
/// Mic must beat system audio by this factor to count as you speaking.
const MIC_OVER_SYS: f32 = 2.0;
/// A line needs this many voiced frames, and this share for the winner.
const MIN_FRAMES: usize = 3;
const MIN_SHARE: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    You,
    Them,
}

fn frame_side(mic: f32, sys: f32) -> Option<Side> {
    if mic >= VOICE && mic > sys * MIC_OVER_SYS {
        Some(Side::You)
    } else if sys >= VOICE {
        Some(Side::Them)
    } else {
        None
    }
}

/// Parse an activity file's bytes into (mic, sys) per frame.
pub fn parse(bytes: &[u8]) -> Vec<(f32, f32)> {
    bytes
        .chunks_exact(8)
        .map(|c| {
            (
                f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                f32::from_le_bytes([c[4], c[5], c[6], c[7]]),
            )
        })
        .collect()
}

fn side_for(levels: &[(f32, f32)], start_ms: i64, end_ms: i64) -> Option<Side> {
    let a = (start_ms.max(0) / FRAME_MS) as usize;
    let b = ((end_ms.max(start_ms) + FRAME_MS - 1) / FRAME_MS) as usize;
    let (mut you, mut them) = (0usize, 0usize);
    for &(m, s) in levels.get(a..b.min(levels.len()))? {
        match frame_side(m, s) {
            Some(Side::You) => you += 1,
            Some(Side::Them) => them += 1,
            None => {}
        }
    }
    let total = you + them;
    if total < MIN_FRAMES {
        return None;
    }
    if you as f32 >= total as f32 * MIN_SHARE {
        Some(Side::You)
    } else if them as f32 >= total as f32 * MIN_SHARE {
        Some(Side::Them)
    } else {
        None
    }
}

/// Prefix unlabelled lines with "You: " / "Them: ". Leaves everything as is
/// when the call audio never carried speech (in-person / mic-only recording),
/// or when the STT already labelled speakers.
pub fn label(segs: Vec<Seg>, levels: &[(f32, f32)]) -> Vec<Seg> {
    let call_audio = levels.iter().filter(|&&(_, s)| s >= VOICE).count();
    if call_audio < 20 || segs.iter().any(|s| s.text.trim_start().starts_with("Speaker ")) {
        return segs;
    }
    segs.into_iter()
        .map(|mut s| {
            if let Some(side) = side_for(levels, s.start_ms, s.end_ms) {
                let tag = if side == Side::You { "You" } else { "Them" };
                s.text = format!("{tag}: {}", s.text.trim_start());
            }
            s
        })
        .collect()
}

/// Label using the `.act` file beside `wav_path`, if one exists.
pub fn label_from_file(segs: Vec<Seg>, wav_path: &str) -> Vec<Seg> {
    match std::fs::read(crate::audio::act_path(wav_path)) {
        Ok(bytes) => label(segs, &parse(&bytes)),
        Err(_) => segs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str, a: i64, b: i64) -> Seg {
        Seg { text: text.into(), lang: "en".into(), start_ms: a, end_ms: b, is_final: true, original_text: None }
    }

    // 0-2 s you talk (echo-free), 2-4 s they talk (mic hears echo), 4-6 s silence.
    fn levels() -> Vec<(f32, f32)> {
        let mut v = vec![(0.08, 0.0); 20];
        v.extend(vec![(0.02, 0.1); 20]);
        v.extend(vec![(0.0, 0.0); 20]);
        v
    }

    #[test]
    fn labels_you_and_them_with_echo() {
        let out = label(
            vec![seg("main kal bhej dunga", 0, 2000), seg("aap bhej do", 2000, 4000), seg("hmm", 4000, 6000)],
            &levels(),
        );
        assert_eq!(out[0].text, "You: main kal bhej dunga");
        assert_eq!(out[1].text, "Them: aap bhej do");
        assert_eq!(out[2].text, "hmm");
    }

    #[test]
    fn mic_only_recording_untouched() {
        let lv = vec![(0.08, 0.0); 60];
        let out = label(vec![seg("hello", 0, 2000)], &lv);
        assert_eq!(out[0].text, "hello");
    }

    #[test]
    fn existing_diarization_untouched() {
        let out = label(vec![seg("Speaker 1: hi", 2000, 4000)], &levels());
        assert_eq!(out[0].text, "Speaker 1: hi");
    }

    #[test]
    fn parse_roundtrip() {
        let mut b = Vec::new();
        b.extend_from_slice(&0.5f32.to_le_bytes());
        b.extend_from_slice(&0.25f32.to_le_bytes());
        assert_eq!(parse(&b), vec![(0.5, 0.25)]);
    }
}
