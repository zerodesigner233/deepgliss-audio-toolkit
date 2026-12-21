use hermes_midi::{
    clamp_pb14, glide_pb14, glide_pb_norm, norm_to_pb14, pair_track_events, parse_smf,
    pb14_from_norm_offset, pb14_from_semitones, pb14_to_norm, raw_to_midly, rpn_bend_range_events,
    sample_s_curve, smootherstep, smoothstep, to_delta, validate_track_deltas, write_smf,
    MidiTiming, NotePairer, PairedNote, RawEvent, RawKind, RawTrack, MAX_VLQ_DELTA,
    PITCH_BEND_CENTER, PITCH_BEND_CENTER_I16, PITCH_BEND_MAX, PITCH_BEND_MIN,
};

#[test]
fn pitch_bend_constants_and_clamping() {
    assert_eq!(PITCH_BEND_MIN, 0);
    assert_eq!(PITCH_BEND_CENTER, 8192);
    assert_eq!(PITCH_BEND_MAX, 16383);
    assert_eq!(clamp_pb14(-500), 0);
    assert_eq!(clamp_pb14(8192), 8192);
    assert_eq!(clamp_pb14(99_999), 16383);

    assert_eq!(norm_to_pb14(0.0), 0);
    assert_eq!(norm_to_pb14(0.5), 8192);
    assert_eq!(norm_to_pb14(1.0), 16383);
    assert_eq!(norm_to_pb14(-1.0), 0);
    assert_eq!(norm_to_pb14(2.0), 16383);
    assert_eq!(norm_to_pb14(f32::NAN), PITCH_BEND_CENTER_I16);

    assert!((pb14_to_norm(0) - 0.0).abs() < 1e-6);
    assert!((pb14_to_norm(16383) - 1.0).abs() < 1e-6);
    assert!((pb14_to_norm(-10) - 0.0).abs() < 1e-6);
    assert!((pb14_to_norm(20000) - 1.0).abs() < 1e-6);
}

#[test]
fn s_curve_endpoints_midpoint_and_invalid_inputs() {
    for x in [-1.0f32, 0.0, 0.5, 1.0, 2.0] {
        let s3 = smoothstep(x);
        let s5 = smootherstep(x);
        assert!((0.0..=1.0).contains(&s3));
        assert!((0.0..=1.0).contains(&s5));
    }
    assert!((smoothstep(0.0) - 0.0).abs() < 1e-6);
    assert!((smoothstep(0.5) - 0.5).abs() < 1e-6);
    assert!((smoothstep(1.0) - 1.0).abs() < 1e-6);
    assert!((smoothstep(f32::NAN) - 0.0).abs() < 1e-6);

    assert!((smootherstep(0.0) - 0.0).abs() < 1e-6);
    assert!((smootherstep(0.5) - 0.5).abs() < 1e-6);
    assert!((smootherstep(1.0) - 1.0).abs() < 1e-6);
    assert!((smootherstep(f32::NAN) - 0.0).abs() < 1e-6);

    let samples = sample_s_curve(60.0, 62.0, 48.0, 3).expect("valid s-curve");
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0], (0.0, 7850));
    assert_eq!(samples[1], (0.5, 8021));
    assert_eq!(samples[2], (1.0, 8192));

    let (pb_start, done_start) = glide_pb14(60.0, 62.0, 48.0, 100, 1000, 100);
    let (pb_mid, done_mid) = glide_pb14(60.0, 62.0, 48.0, 100, 1000, 600);
    let (pb_end, done_end) = glide_pb14(60.0, 62.0, 48.0, 100, 1000, 1100);
    assert_eq!((pb_start, done_start), (7850, false));
    assert_eq!((pb_mid, done_mid), (8021, false));
    assert_eq!((pb_end, done_end), (8192, true));
    assert!((glide_pb_norm(60.0, 62.0, 48.0, 100, 1000, 1100) - pb14_to_norm(8192)).abs() < 1e-6);

    assert_eq!(pb14_from_norm_offset(f32::NAN, 48.0), 8192);
    assert_eq!(pb14_from_semitones(2.0, 12.0), 8192 + ((2.0f32 / 12.0f32) * 8192.0).round() as u16);
    assert_eq!(pb14_from_semitones(f32::INFINITY, 12.0), 8192);
    assert_eq!(pb14_from_semitones(0.0, 0.0), 8192);

    // Negative / invalid inputs
    assert!(sample_s_curve(60.0, 62.0, 12.0, 1).is_err());
    assert!(sample_s_curve(60.0, f32::NAN, 12.0, 5).is_err());
    assert!(sample_s_curve(60.0, 62.0, 0.0, 5).is_err());
    assert!(sample_s_curve(60.0, 62.0, -12.0, 5).is_err());
}

#[test]
fn note_pairing_handles_lifo_vel0_and_edge_cases() {
    let mut pairer = NotePairer::new();
    // Unmatched NoteOff and vel=0 NoteOn must safely return None.
    assert!(pairer.note_off(0, 60, 10, 0).is_none());
    assert!(pairer.note_on(0, 60, 0, 20, 0).is_none());
    assert_eq!(pairer.open_count(), 0);

    // Overlapping same-key notes pair LIFO.
    assert!(pairer.note_on(0, 60, 90, 100, 1).is_none());
    assert!(pairer.note_on(0, 60, 110, 120, 1).is_none());
    assert_eq!(pairer.open_count(), 2);

    // Zero-length / backward NoteOff clamps end_tick to start_tick + 1.
    let inner = pairer.note_on(0, 60, 0, 120, 1).expect("close inner note");
    assert_eq!(
        inner,
        PairedNote {
            pitch: 60,
            velocity: 110,
            start_tick: 120,
            end_tick: 121,
            channel: 0,
            track_index: 1,
        }
    );
    let outer = pairer.note_off(0, 60, 300, 1).expect("close outer note");
    assert_eq!(outer.start_tick, 100);
    assert_eq!(outer.end_tick, 300);
    assert_eq!(outer.velocity, 90);
    assert_eq!(pairer.open_count(), 0);

    // pair_track_events helper
    let events = vec![
        RawEvent {
            abs_tick: 0,
            kind: RawKind::NoteOn {
                channel: 2,
                key: 64,
                vel: 88,
            },
        },
        RawEvent {
            abs_tick: 240,
            kind: RawKind::NoteOff {
                channel: 2,
                key: 64,
                vel: 0,
            },
        },
        RawEvent {
            abs_tick: 300,
            kind: RawKind::NoteOn {
                channel: 2,
                key: 67,
                vel: 77,
            },
        },
    ];
    let paired = pair_track_events(0, &events);
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].pitch, 64);
    assert_eq!(paired[0].end_tick, 240);
}

#[test]
fn smf_roundtrip_and_invalid_inputs() {
    // Reject empty and corrupt SMF bytes.
    assert!(parse_smf(&[]).is_err());
    assert!(parse_smf(b"NOT_A_MIDI_FILE").is_err());

    // Reject invalid SMPTE fps.
    let bad_timing = MidiTiming::Timecode {
        fps: 99,
        subframe: 0,
    };
    assert!(bad_timing.validate().is_err());
    assert!(bad_timing.to_midly().is_err());

    // Reject oversized VLQ delta.
    let oversized_track = RawTrack {
        events: vec![
            RawEvent {
                abs_tick: 0,
                kind: RawKind::TrackName("T".into()),
            },
            RawEvent {
                abs_tick: MAX_VLQ_DELTA + 1,
                kind: RawKind::EndOfTrack,
            },
        ],
    };
    assert!(validate_track_deltas(0, &oversized_track).is_err());

    // Valid round-trip using raw_to_midly + to_delta + write_smf + parse_smf.
    let raw = RawTrack {
        events: vec![
            RawEvent {
                abs_tick: 0,
                kind: RawKind::TrackName("Shared".into()),
            },
            RawEvent {
                abs_tick: 0,
                kind: RawKind::NoteOn {
                    channel: 0,
                    key: 60,
                    vel: 100,
                },
            },
            RawEvent {
                abs_tick: 480,
                kind: RawKind::NoteOff {
                    channel: 0,
                    key: 60,
                    vel: 0,
                },
            },
            RawEvent {
                abs_tick: 480,
                kind: RawKind::EndOfTrack,
            },
        ],
    };
    assert!(validate_track_deltas(0, &raw).is_ok());

    let mut abs_events = Vec::new();
    for ev in &raw.events {
        if let Some(te) = raw_to_midly(ev) {
            abs_events.push((ev.abs_tick, te));
        }
    }
    let delta_track = to_delta(abs_events, true).expect("delta track");
    let bytes = write_smf(0, MidiTiming::Metrical(480), vec![delta_track]).expect("write smf");
    let parsed = parse_smf(&bytes).expect("parse smf");
    assert_eq!(parsed.ppq, 480);
    assert_eq!(parsed.track_names, vec!["Shared"]);
    assert_eq!(parsed.notes.len(), 1);
    assert_eq!(parsed.notes[0].pitch, 60);
    assert_eq!(parsed.notes[0].start_tick, 0);
    assert_eq!(parsed.notes[0].end_tick, 480);

    // RPN sequence helper produces 6 events closing with CC101/100=127.
    let rpn = rpn_bend_range_events(0, 12.0);
    assert_eq!(rpn.len(), 6);
}
