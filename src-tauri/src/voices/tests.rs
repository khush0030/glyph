use super::*;

fn unit(seed: &[f32]) -> Vec<f32> {
    let mut v = seed.to_vec();
    assert!(normalize(&mut v));
    v
}

fn lv(seed: &[f32]) -> LabelVoice {
    LabelVoice { emb: unit(seed), secs: 10.0, consistency: 0.9 }
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!("../../migrations/0004_voices.sql")).unwrap();
    conn
}

fn voice(conn: &Connection, name: &str) -> Option<Voice> {
    all_voices(conn).unwrap().into_iter().find(|v| v.name == name)
}

#[test]
fn cosine_and_normalize() {
    assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
    assert!(cosine(&[1.0, 0.0], &[0.0, 3.0]).abs() < 1e-6);
    assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
    assert_eq!(cosine(&[1.0], &[1.0, 0.0]), 0.0);
    assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    let mut z = vec![0.0, 0.0];
    assert!(!normalize(&mut z));
    let v = unit(&[3.0, 4.0]);
    assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
}

#[test]
fn mean_normalized_weights_each_vector_equally() {
    // Lengths must not matter: each input is normalised first.
    let m = mean_normalized(&[vec![10.0, 0.0], vec![0.0, 1.0]]).unwrap();
    assert!((m[0] - m[1]).abs() < 1e-6);
    assert!((m.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
    assert!(mean_normalized(&[]).is_none());
}

#[test]
fn running_mean_add_then_remove_is_exact() {
    let a = unit(&[1.0, 0.0, 0.0]);
    let b = unit(&[0.0, 1.0, 0.0]);
    let (m1, n1) = running_mean(&[], 0, &a, 1);
    assert_eq!((m1.clone(), n1), (a.clone(), 1));
    let (m2, n2) = running_mean(&m1, n1, &b, 1);
    assert_eq!(n2, 2);
    assert!((m2[0] - 0.5).abs() < 1e-6 && (m2[1] - 0.5).abs() < 1e-6);
    let (m3, n3) = running_mean(&m2, n2, &b, -1);
    assert_eq!(n3, 1);
    assert!((cosine(&m3, &a) - 1.0).abs() < 1e-5);
    assert_eq!(running_mean(&m3, 1, &a, -1).1, 0);
}

#[test]
fn threshold_and_margin() {
    let voices = vec![
        Voice { name: "Asha".into(), emb: unit(&[1.0, 0.0, 0.0]), n: 2 },
        Voice { name: "Ravi".into(), emb: unit(&[0.0, 1.0, 0.0]), n: 1 },
    ];
    let none = HashSet::new();
    // cos ≈ 0.95 to Asha, ~0.3 to Ravi → match.
    let mut labels = BTreeMap::new();
    labels.insert("Them".to_string(), lv(&[1.0, 0.33, 0.0]));
    let m = match_labels(&labels, &voices, &none, &none);
    assert_eq!(m.get("Them").map(|x| x.0.as_str()), Some("Asha"));
    // cos ≈ 0.6 → below threshold.
    labels.insert("Them".to_string(), lv(&[0.6, 0.0, 0.8]));
    assert!(match_labels(&labels, &voices, &none, &none).is_empty());
    // Equally close to both (cos 0.707 each) → ambiguous, no match.
    labels.insert("Them".to_string(), lv(&[1.0, 1.0, 0.0]));
    assert!(match_labels(&labels, &voices, &none, &none).is_empty());
    // Inconsistent (mixed) label → never matched.
    let mut mixed = lv(&[1.0, 0.0, 0.0]);
    mixed.consistency = 0.4;
    labels.insert("Them".to_string(), mixed);
    assert!(match_labels(&labels, &voices, &none, &none).is_empty());
}

#[test]
fn you_skips_and_one_label_per_name() {
    let voices = vec![Voice { name: "Asha".into(), emb: unit(&[1.0, 0.0]), n: 1 }];
    let mut labels = BTreeMap::new();
    labels.insert("You".to_string(), lv(&[1.0, 0.0]));
    labels.insert("Speaker 1".to_string(), lv(&[1.0, 0.1]));
    labels.insert("Speaker 2".to_string(), lv(&[1.0, 0.3]));
    let none = HashSet::new();
    let m = match_labels(&labels, &voices, &none, &none);
    assert_eq!(m.len(), 1);
    assert_eq!(m["Speaker 1"].0, "Asha");
    // Name already used by Meet in this recording → not given again.
    let used: HashSet<String> = ["Asha".to_string()].into();
    assert!(match_labels(&labels, &voices, &none, &used).is_empty());
    // Label already named → not matched.
    let named: HashSet<String> = ["Speaker 1".to_string(), "Speaker 2".to_string()].into();
    assert!(match_labels(&labels, &voices, &named, &none).is_empty());
}

#[test]
fn rename_enrols_then_later_recording_is_named() {
    let conn = db();
    // Recording 1: nobody known; user names "Them" → enrolled.
    let mut f1 = BTreeMap::new();
    f1.insert("Them".to_string(), lv(&[1.0, 0.1, 0.0]));
    let (names, mut rec1) = apply_recording(&conn, None, f1, BTreeMap::new()).unwrap();
    assert!(names.is_empty() && rec1.matched.is_empty());
    enrol(&conn, &mut rec1, "Them", Some("Rahul")).unwrap();
    assert_eq!(voice(&conn, "Rahul").unwrap().n, 1);
    // Renaming the same label to the same name again doesn't double count.
    enrol(&conn, &mut rec1, "Them", Some("Rahul")).unwrap();
    assert_eq!(voice(&conn, "Rahul").unwrap().n, 1);

    // Recording 2: same voice → auto-named and enrolled (n = 2).
    let mut f2 = BTreeMap::new();
    f2.insert("Them".to_string(), lv(&[1.0, 0.0, 0.1]));
    f2.insert("You".to_string(), lv(&[1.0, 0.0, 0.1]));
    let (names2, rec2) = apply_recording(&conn, None, f2, BTreeMap::new()).unwrap();
    assert_eq!(names2.get("Them").map(String::as_str), Some("Rahul"));
    assert!(!names2.contains_key("You"));
    assert!(rec2.matched.contains_key("Them"));
    assert_eq!(voice(&conn, "Rahul").unwrap().n, 2);

    // Wrong guess corrected by the user: moves to the new name.
    let mut rec2 = rec2;
    enrol(&conn, &mut rec2, "Them", Some("Rohit")).unwrap();
    assert_eq!(voice(&conn, "Rahul").unwrap().n, 1);
    assert_eq!(voice(&conn, "Rohit").unwrap().n, 1);
    // Clearing the name removes it; a person with no samples disappears.
    enrol(&conn, &mut rec2, "Them", None).unwrap();
    assert!(voice(&conn, "Rohit").is_none());
}

#[test]
fn meet_names_enrol_and_are_never_overridden() {
    let conn = db();
    adjust(&conn, "Asha", &unit(&[1.0, 0.0]), 1).unwrap();
    let mut fresh = BTreeMap::new();
    // Sounds like Asha, but Meet says it's Priya: Meet wins and Priya enrols.
    fresh.insert("Speaker 1".to_string(), lv(&[1.0, 0.05]));
    let mut names = BTreeMap::new();
    names.insert("Speaker 1".to_string(), "Priya".to_string());
    let (out, rec) = apply_recording(&conn, None, fresh, names).unwrap();
    assert_eq!(out["Speaker 1"], "Priya");
    assert!(rec.matched.is_empty());
    assert_eq!(voice(&conn, "Priya").unwrap().n, 1);
    assert_eq!(voice(&conn, "Asha").unwrap().n, 1);
}

#[test]
fn retranscribe_does_not_double_enrol() {
    let conn = db();
    adjust(&conn, "Asha", &unit(&[1.0, 0.0]), 1).unwrap();
    let mk = || {
        let mut f = BTreeMap::new();
        f.insert("Them".to_string(), lv(&[1.0, 0.05]));
        f
    };
    let (n1, rec) = apply_recording(&conn, None, mk(), BTreeMap::new()).unwrap();
    assert_eq!(n1["Them"], "Asha");
    let (n2, _) = apply_recording(&conn, Some(rec), mk(), n1).unwrap();
    assert_eq!(n2["Them"], "Asha");
    assert_eq!(voice(&conn, "Asha").unwrap().n, 2);
}

#[test]
fn label_parsing() {
    assert_eq!(label_of("Them: hi"), Some("Them"));
    assert_eq!(label_of("  Speaker 12: ok"), Some("Speaker 12"));
    assert_eq!(label_of("You: yes"), Some("You"));
    assert_eq!(label_of("Note: this"), None);
    assert_eq!(label_of("Speaker x: no"), None);
    assert_eq!(label_of("plain"), None);
}

#[test]
fn label_audio_prefers_call_frames() {
    // 1 s of audio: first 0.5 s mic-dominant, last 0.5 s call-dominant.
    let samples: Vec<f32> = (0..16_000).map(|i| i as f32).collect();
    let mut lv = vec![(0.1, 0.0); 5];
    lv.extend(vec![(0.01, 0.1); 5]);
    let a = embed::label_audio(&samples, Some(&lv), &[(0, 1000)]);
    assert_eq!(a.len(), 8_000);
    assert_eq!(a[0], 8_000.0);
    let all = embed::label_audio(&samples, None, &[(0, 1000)]);
    assert_eq!(all.len(), 16_000);
}

/// Real model on real audio. Point GLYPH_VOICE_MODEL at the CAM++ .onnx and
/// GLYPH_VOICE_WAVS at a directory of 16 kHz mono WAVs named <voice><n>.wav
/// (e.g. Rishi1.wav, Rishi2.wav); prints same-voice vs different-voice
/// cosines and checks the threshold separates them. Run:
///   GLYPH_VOICE_MODEL=... GLYPH_VOICE_WAVS=... \
///   cargo test voices_real_model -- --ignored --nocapture
#[test]
#[ignore]
fn voices_real_model() {
    let model = std::env::var("GLYPH_VOICE_MODEL").expect("GLYPH_VOICE_MODEL");
    let dir = std::env::var("GLYPH_VOICE_WAVS").expect("GLYPH_VOICE_WAVS");
    let mut e = embed::Embedder::load(std::path::Path::new(&model)).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|d| d.ok().map(|d| d.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    files.sort();
    let mut embs = Vec::new();
    for p in &files {
        let s = crate::whisper::read_wav_f32(&p.to_string_lossy()).unwrap();
        let chunks = e.embed_chunks(&s).unwrap();
        let v = LabelVoice::from_chunks(&chunks, s.len() as f32 / 16_000.0).unwrap();
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        let who = stem.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        println!("{stem}: {:.1}s consistency {:.2}", v.secs, v.consistency);
        embs.push((who, stem, v));
    }
    let (mut same_min, mut diff_max) = (1f32, -1f32);
    for i in 0..embs.len() {
        for j in i + 1..embs.len() {
            let c = cosine(&embs[i].2.emb, &embs[j].2.emb);
            let same = embs[i].0 == embs[j].0;
            println!("{:>14} {:>14} {} {c:.3}", embs[i].1, embs[j].1, if same { "SAME" } else { "diff" });
            if same {
                same_min = same_min.min(c);
            } else {
                diff_max = diff_max.max(c);
            }
        }
    }
    println!("same-voice min {same_min:.3}, different-voice max {diff_max:.3}, threshold {MATCH_THRESHOLD}");
    assert!(diff_max < MATCH_THRESHOLD, "different voices would match");
    assert!(same_min >= MATCH_THRESHOLD, "same voice would not match");
}
