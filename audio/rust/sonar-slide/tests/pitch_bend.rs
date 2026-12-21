use slide_core::{
    apply_slides, bend_value_14, generate_pitch_bend_points, CurveType, MidiNote, SlideConfig,
    SlideNote,
};

fn note() -> MidiNote {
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
fn bend_values_for_plus_two_over_twelve() {
    let cfg_range = 12.0;
    // at start (u=0) center
    let v0 = bend_value_14(60, 62, cfg_range, CurveType::Linear, 0.0);
    // mid (u=0.5) => +1 semitone
    let vm = bend_value_14(60, 62, cfg_range, CurveType::Linear, 0.5);
    // end (u=1.0) => +2 semitone
    let v1 = bend_value_14(60, 62, cfg_range, CurveType::Linear, 1.0);

    assert_eq!(v0, 8192);
    let expected_mid = 8192u16 + ((1.0f32 / 12.0f32) * 8192.0f32).round() as u16;
    let expected_end = 8192u16 + ((2.0f32 / 12.0f32) * 8192.0f32).round() as u16;
    assert_eq!(vm, expected_mid);
    assert_eq!(v1, expected_end);
}

#[test]
fn generates_points_and_resets_center_at_note_end() {
    let n = note();
    let s = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig {
        bend_range_semitones: 12.0,
        step_ticks: 24,
        send_rpn: false,
    };
    let pts = generate_pitch_bend_points(&n, &s, &cfg);

    assert!(pts.len() >= 3);
    assert_eq!(pts.first().unwrap().tick, 480);
    assert_eq!(
        pts.first().unwrap().value_14,
        8192,
        "starts at source/center"
    );

    // end point at slide end should be target bend
    let end_target = bend_value_14(60, 62, 12.0, CurveType::Linear, 1.0);
    let end_tick = 480 + 240;
    let end_pt = pts.iter().find(|p| p.tick == end_tick).expect("end point");
    assert_eq!(end_pt.value_14, end_target);

    // reset should be at note end (note ends after slide) and be center
    let last = pts.last().unwrap();
    assert_eq!(last.tick, n.end_tick);
    assert_eq!(last.value_14, 8192);
    // ensure no center reset before slide end
    assert!(!pts
        .iter()
        .any(|p| p.tick < end_tick && p.value_14 == 8192 && p.tick != 480));
}

#[test]
fn recenter_separates_when_slide_shorter_than_note() {
    let n = note();
    let s = SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 120, // shorter than note
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig {
        bend_range_semitones: 12.0,
        step_ticks: 24,
        send_rpn: false,
    };
    let pts = generate_pitch_bend_points(&n, &s, &cfg);
    let end_tick = n.start_tick + s.duration_ticks;
    let last = pts.last().unwrap();
    // implementation keeps +1 separation from end_tick then max(note_end)
    assert_eq!(last.value_14, 8192);
    assert_eq!(last.tick, n.end_tick.max(end_tick + 1));
}

#[test]
fn same_tick_channel_merge_keeps_last_value() {
    // Two slides on the same note produce duplicate same-tick/channel points.
    // apply_slides merges by (tick,channel) keeping the last value.
    let n = note();
    let notes = vec![n.clone()];
    let s1 = SlideNote {
        source_note_id: 1,
        target_pitch: 62, // +2
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let s2 = SlideNote {
        source_note_id: 1,
        target_pitch: 64, // +4, applied second -> should win on same ticks
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    };
    let cfg = SlideConfig {
        bend_range_semitones: 12.0,
        step_ticks: 24,
        send_rpn: false,
    };
    let (pts, issues) = apply_slides(&notes, &[s1, s2], &cfg);
    assert!(issues.is_empty(), "issues: {:?}", issues);

    // No duplicate (tick,channel) keys after merge.
    for w in pts.windows(2) {
        assert!(
            !(w[0].tick == w[1].tick && w[0].channel == w[1].channel),
            "duplicate tick/channel after merge: {:?} {:?}",
            w[0],
            w[1]
        );
    }

    // At slide end tick the last slide (+4 semitones) should be the value.
    let end_tick = n.start_tick + 240;
    let end_pt = pts
        .iter()
        .find(|p| p.tick == end_tick)
        .expect("end point present");
    let expected_last = bend_value_14(60, 64, 12.0, CurveType::Linear, 1.0);
    assert_eq!(end_pt.value_14, expected_last);
    assert!(end_pt.value_14 > bend_value_14(60, 62, 12.0, CurveType::Linear, 1.0));
}
