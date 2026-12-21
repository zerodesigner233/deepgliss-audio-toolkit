use slide_core::{
    apply_slides, bend_value_14, generate_pitch_bend_points, CurveType, MidiNote, SlideConfig,
    SlideNote,
};
use slide_midi::{export_smf, MidiProject, MidiTiming, RawEvent, RawKind, RawTrack};

fn base_note() -> MidiNote {
    MidiNote {
        id: 1,
        pitch: 60,
        velocity: 100,
        start_tick: 480,
        end_tick: 960,
        channel: 0,
        track_index: 0,
    }
}

#[test]
fn apply_slides_rejects_overlapping_note_on_same_channel() {
    let n1 = base_note();
    let n2 = MidiNote {
        id: 2,
        pitch: 64,
        velocity: 100,
        start_tick: 700, // overlaps n1 slide/PB window
        end_tick: 1000,
        channel: 0,
        track_index: 0,
    };
    let notes = vec![n1.clone(), n2];
    let slide = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig::default();
    let (pts, issues) = apply_slides(&notes, &[slide], &cfg);
    assert!(pts.is_empty(), "no points should be produced on conflict");
    assert!(!issues.is_empty());
    assert!(issues
        .iter()
        .any(|i| i.message.contains("Channel conflict")));
}

#[test]
fn apply_slides_rejects_out_of_range_target() {
    let n = base_note();
    let slide = SlideNote {
        source_note_id: 1,
        target_pitch: 100, // way out of 12st range
        duration_ticks: 120,
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig::default();
    let (pts, issues) = apply_slides(&[n], &[slide], &cfg);
    assert!(pts.is_empty());
    assert!(issues
        .iter()
        .any(|i| i.message.contains("exceeds bend range")));
}

#[test]
fn generates_expected_point_count_and_ordering() {
    let n = base_note();
    let slide = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 100,
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig {
        bend_range_semitones: 12.0,
        step_ticks: 24,
        send_rpn: false,
    };
    let pts = generate_pitch_bend_points(&n, &slide, &cfg);

    // t = 0,24,48,72,96 => 5 points during loop (all different for linear) + end point (100) + recenter (960) = 7
    // but 96 gives same? 96/100=0.96 => ~+1.92st; 1.0 gives +2st; different. So 5 loop + end + recenter = 7
    assert_eq!(pts.len(), 7, "points: {:?}", pts);
    // ticks strictly non-decreasing and ordered
    for w in pts.windows(2) {
        assert!(w[0].tick <= w[1].tick);
    }
    // expected tick sequence
    let ticks: Vec<u64> = pts.iter().map(|p| p.tick).collect();
    assert_eq!(ticks, vec![480, 504, 528, 552, 576, 580, 960]);

    // first is center, last is center, end-of-slide is target
    assert_eq!(pts.first().unwrap().value_14, 8192);
    assert_eq!(pts.last().unwrap().value_14, 8192);
    let target = bend_value_14(60, 62, 12.0, CurveType::Linear, 1.0);
    assert_eq!(pts[5].value_14, target);
}

#[test]
fn export_rejects_existing_pitch_bend_conflict_in_window() {
    // Build a minimal project with an existing PB event in the slide window.
    let mut proj = MidiProject::default();
    proj.timing = MidiTiming::Metrical(480);
    proj.ppq = 480;
    proj.format = 0;
    proj.notes.push(MidiNote {
        id: 1,
        pitch: 60,
        velocity: 100,
        start_tick: 0,
        end_tick: 480,
        channel: 0,
        track_index: 0,
    });
    proj.tracks_raw.push(RawTrack {
        events: vec![
            RawEvent {
                abs_tick: 0,
                kind: RawKind::TrackName("T".into()),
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
                abs_tick: 100,
                kind: RawKind::PitchBend {
                    channel: 0,
                    value_14: 9000,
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
    });

    let slide = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let err = export_smf(&proj, &[slide], &SlideConfig::default()).unwrap_err();
    assert!(err.contains("PitchBend conflict"), "err: {err}");
}

#[test]
fn export_rejects_existing_rpn_conflict_in_window() {
    let mut proj = MidiProject::default();
    proj.timing = MidiTiming::Metrical(480);
    proj.ppq = 480;
    proj.format = 0;
    proj.notes.push(MidiNote {
        id: 1,
        pitch: 60,
        velocity: 100,
        start_tick: 0,
        end_tick: 480,
        channel: 0,
        track_index: 0,
    });
    proj.tracks_raw.push(RawTrack {
        events: vec![
            RawEvent {
                abs_tick: 0,
                kind: RawKind::NoteOn {
                    channel: 0,
                    key: 60,
                    vel: 100,
                },
            },
            // RPN controller inside window
            RawEvent {
                abs_tick: 50,
                kind: RawKind::CC {
                    channel: 0,
                    controller: 101,
                    value: 0,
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
    });

    let slide = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let err = export_smf(&proj, &[slide], &SlideConfig::default()).unwrap_err();
    assert!(err.contains("RPN conflict"), "err: {err}");
}
