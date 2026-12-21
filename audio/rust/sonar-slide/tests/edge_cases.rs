use slide_core::{
    apply_slides, bend_value_14, generate_pitch_bend_points, validate_slide, CurveType, MidiNote,
    SlideConfig, SlideNote,
};
use slide_midi::{
    export_smf, export_smf_with_options, import_smf, validate_export, validate_export_with_options,
    ExportMode, ExportOptions, MidiProject, MidiTiming, RawEvent, RawKind, RawTrack,
};

fn note(id: u64, pitch: u8, start_tick: u64, end_tick: u64, channel: u8) -> MidiNote {
    MidiNote {
        id,
        pitch,
        velocity: 100,
        start_tick,
        end_tick,
        channel,
        track_index: 0,
    }
}

fn slide(source_note_id: u64, target_pitch: u8, duration_ticks: u64) -> SlideNote {
    SlideNote {
        source_note_id,
        target_pitch,
        duration_ticks,
        curve_type: CurveType::Linear,
    }
}

fn project_from_note(n: &MidiNote) -> MidiProject {
    MidiProject {
        name: "edge-case".into(),
        ppq: 480,
        format: 0,
        timing: MidiTiming::Metrical(480),
        notes: vec![n.clone()],
        tracks_raw: vec![RawTrack {
            events: vec![
                RawEvent {
                    abs_tick: n.start_tick,
                    kind: RawKind::NoteOn {
                        channel: n.channel,
                        key: n.pitch,
                        vel: n.velocity,
                    },
                },
                RawEvent {
                    abs_tick: n.end_tick,
                    kind: RawKind::NoteOff {
                        channel: n.channel,
                        key: n.pitch,
                        vel: 0,
                    },
                },
                RawEvent {
                    abs_tick: n.end_tick,
                    kind: RawKind::EndOfTrack,
                },
            ],
        }],
        track_names: vec!["Lead".into()],
        imported_path: None,
    }
}

fn push_raw(project: &mut MidiProject, tick: u64, kind: RawKind) {
    project.tracks_raw[0].events.push(RawEvent {
        abs_tick: tick,
        kind,
    });
    project.tracks_raw[0]
        .events
        .sort_by_key(|ev| ev.abs_tick);
}

#[test]
fn zero_duration_slide_is_rejected() {
    let n = note(1, 60, 0, 480, 0);
    let s = slide(1, 62, 0);
    let cfg = SlideConfig::default();

    let issues = validate_slide(&[n.clone()], &n, &s, &cfg);
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("Slide duration must be > 0")),
        "issues: {:?}",
        issues
    );

    let (pts, issues) = apply_slides(&[n.clone()], &[s.clone()], &cfg);
    assert!(pts.is_empty(), "no points should be generated for zero duration");
    assert!(!issues.is_empty());

    let proj = project_from_note(&n);
    let err = export_smf(&proj, &[s], &cfg).unwrap_err();
    assert!(err.contains("Slide duration must be > 0"), "err: {err}");
}

#[test]
fn overlong_slide_recenters_after_slide_end_and_extends_channel_window() {
    let n = note(1, 60, 480, 960, 0);
    let s = slide(1, 62, 1000);
    let cfg = SlideConfig::default();

    let pts = generate_pitch_bend_points(&n, &s, &cfg);
    let target = bend_value_14(60, 62, 12.0, CurveType::Linear, 1.0);
    let end_pt = pts
        .iter()
        .find(|p| p.tick == 1480)
        .expect("slide end point at start + duration");
    assert_eq!(end_pt.value_14, target);
    let last = pts.last().expect("non-empty points");
    assert_eq!(last.tick, 1481, "recenter must be one tick after slide end");
    assert_eq!(last.value_14, 8192);

    // A note after the original note end (960) but inside the overlong slide window conflicts.
    let overlapping = note(2, 64, 1000, 1100, 0);
    let issues = validate_slide(&[n.clone(), overlapping], &n, &s, &cfg);
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("Channel conflict") && i.message.contains("1481")),
        "issues: {:?}",
        issues
    );

    // One tick after the recenter point is free for channel reuse.
    let after = note(3, 64, 1482, 1600, 0);
    let issues_after = validate_slide(&[n.clone(), after], &n, &s, &cfg);
    assert!(
        !issues_after
            .iter()
            .any(|i| i.message.contains("Channel conflict")),
        "issues: {:?}",
        issues_after
    );
}

#[test]
fn overlong_slide_extends_pitch_bend_conflict_window_beyond_note_end() {
    let n = note(1, 60, 0, 240, 0);
    let mut proj = project_from_note(&n);
    push_raw(
        &mut proj,
        500,
        RawKind::PitchBend {
            channel: 0,
            value_14: 9000,
        },
    );
    let s = slide(1, 62, 960);
    let cfg = SlideConfig::default();

    let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
    assert!(report.has_errors());
    assert!(
        report
            .errors()
            .any(|i| i.message.contains("PitchBend conflict") && i.message.contains("0-961")),
        "issues: {:?}",
        report.issues
    );

    let err = export_smf(&proj, &[s], &cfg).unwrap_err();
    assert!(err.contains("PitchBend conflict"), "err: {err}");
}

#[test]
fn slide_across_bar_line_is_continuous_and_exported() {
    // 480 PPQ, 4/4 => bar line at tick 1920; note starts at 1440 and slide runs to 2400.
    let n = note(1, 60, 1440, 2400, 0);
    let proj = project_from_note(&n);
    let s = slide(1, 62, 960);
    let cfg = SlideConfig::default();

    let pts = generate_pitch_bend_points(&n, &s, &cfg);
    assert_eq!(pts.len(), 42, "40 step points + end + recenter");
    for w in pts.windows(2) {
        assert!(w[0].tick < w[1].tick, "ticks must be strictly increasing");
    }
    let bar_line_pt = pts
        .iter()
        .find(|p| p.tick == 1920)
        .expect("slide must keep generating across bar line 1920");
    assert_eq!(
        bar_line_pt.value_14,
        bend_value_14(60, 62, 12.0, CurveType::Linear, 0.5)
    );
    let end_pt = pts
        .iter()
        .find(|p| p.tick == 2400)
        .expect("slide end point");
    assert_eq!(
        end_pt.value_14,
        bend_value_14(60, 62, 12.0, CurveType::Linear, 1.0)
    );
    let last = pts.last().expect("non-empty points");
    assert_eq!(last.tick, 2401);
    assert_eq!(last.value_14, 8192);

    let (out, report) = export_smf(&proj, &[s], &cfg).expect("export");
    assert_eq!(report.slides_applied, 1);
    let smf = midly::Smf::parse(&out).expect("parse exported");
    assert_eq!(smf.tracks.len(), 2, "source track + SlidePB track");
    let pb_count = smf.tracks[1]
        .iter()
        .filter(|ev| {
            matches!(
                &ev.kind,
                midly::TrackEventKind::Midi {
                    message: midly::MidiMessage::PitchBend { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(pb_count, pts.len());
}

#[test]
fn channel_reuse_after_recenter_is_allowed() {
    let n1 = note(1, 60, 0, 480, 0);
    let n2 = note(2, 60, 600, 900, 0);
    let s1 = slide(1, 62, 240);
    let s2 = slide(2, 64, 100);
    let cfg = SlideConfig::default();

    let (pts, issues) = apply_slides(&[n1, n2], &[s1, s2], &cfg);
    assert!(issues.is_empty(), "issues: {:?}", issues);
    assert!(!pts.is_empty());
    for w in pts.windows(2) {
        assert!(
            !(w[0].tick == w[1].tick && w[0].channel == w[1].channel),
            "duplicate tick/channel after merge: {:?} {:?}",
            w[0],
            w[1]
        );
    }
    let first_reset = pts
        .iter()
        .find(|p| p.tick == 480)
        .expect("first recenter at note end");
    assert_eq!(first_reset.value_14, 8192);
    let second_reset = pts
        .iter()
        .find(|p| p.tick == 900)
        .expect("second recenter at note end");
    assert_eq!(second_reset.value_14, 8192);
    let last = pts.last().expect("non-empty points");
    assert_eq!(last.tick, 900);
    assert_eq!(last.value_14, 8192);
}

#[test]
fn channel_reuse_inside_recenter_window_conflicts() {
    let n1 = note(1, 60, 0, 480, 0);
    let n2 = note(2, 64, 480, 900, 0); // starts exactly at n1 recenter tick
    let s1 = slide(1, 62, 240);
    let cfg = SlideConfig::default();

    let issues = validate_slide(&[n1.clone(), n2.clone()], &n1, &s1, &cfg);
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("Channel conflict") && i.message.contains("480")),
        "issues: {:?}",
        issues
    );

    let (pts, issues) = apply_slides(&[n1, n2], &[s1], &cfg);
    assert!(pts.is_empty(), "conflict must block slide point generation");
    assert!(issues
        .iter()
        .any(|i| i.message.contains("Channel conflict")));
}

#[test]
fn overlapping_note_on_different_channel_is_allowed() {
    let n1 = note(1, 60, 480, 960, 0);
    let n2 = note(2, 64, 700, 1000, 1);
    let s = slide(1, 62, 240);
    let cfg = SlideConfig::default();

    let (pts, issues) = apply_slides(&[n1, n2], &[s], &cfg);
    assert!(issues.is_empty(), "issues: {:?}", issues);
    assert!(!pts.is_empty());
    assert!(pts.iter().all(|p| p.channel == 0));
}

#[test]
fn warning_matrix_for_rpn_and_merge_modes() {
    let proj = project_from_note(&note(1, 60, 0, 480, 0));
    let s = slide(1, 62, 240);
    let separate = ExportOptions::default();
    let merge = ExportOptions {
        mode: ExportMode::MergeIntoSourceTracks,
    };
    let mut cfg = SlideConfig::default();

    let report = validate_export_with_options(&proj, &[s.clone()], &cfg, &separate)
        .expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    assert_eq!(report.warnings().count(), 0);

    cfg.send_rpn = true;
    let report = validate_export_with_options(&proj, &[s.clone()], &cfg, &separate)
        .expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    let warns: Vec<String> = report.warnings().map(|i| i.message.clone()).collect();
    assert_eq!(warns.len(), 1, "warnings: {warns:?}");
    assert!(warns[0].contains("RPN (Pitch Bend"));
    assert!(!warns[0].contains("Merge mode"));

    cfg.send_rpn = false;
    let report = validate_export_with_options(&proj, &[s.clone()], &cfg, &merge)
        .expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    let warns: Vec<String> = report.warnings().map(|i| i.message.clone()).collect();
    assert_eq!(warns.len(), 1, "warnings: {warns:?}");
    assert!(warns[0].contains("Merge mode"));

    cfg.send_rpn = true;
    let report = validate_export_with_options(&proj, &[s.clone()], &cfg, &merge)
        .expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    let warns: Vec<String> = report.warnings().map(|i| i.message.clone()).collect();
    assert_eq!(warns.len(), 3, "warnings: {warns:?}");
    assert!(warns.iter().any(|m| m.contains("RPN (Pitch Bend")));
    assert!(warns
        .iter()
        .any(|m| m.contains("RPN is merged into source track")));
    assert!(warns.iter().any(|m| m.contains("Merge mode inserts")));

    let (_out, export_report) =
        export_smf_with_options(&proj, &[s], &cfg, &merge).expect("export with warnings");
    assert_eq!(export_report.warnings.len(), 3);

    // Without slides neither RPN nor merge warnings are emitted.
    let report = validate_export_with_options(&proj, &[], &cfg, &merge).expect("validate");
    assert!(report.issues.is_empty(), "issues: {:?}", report.issues);
}

#[test]
fn rpn_conflict_is_hard_error_in_separate_mode() {
    let n = note(1, 60, 0, 480, 0);
    let mut proj = project_from_note(&n);
    push_raw(
        &mut proj,
        50,
        RawKind::CC {
            channel: 0,
            controller: 101,
            value: 0,
        },
    );
    let s = slide(1, 62, 240);
    let cfg = SlideConfig {
        send_rpn: true,
        ..SlideConfig::default()
    };

    let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
    assert!(report.has_errors());
    assert!(report
        .errors()
        .any(|i| i.message.contains("RPN conflict")));
    assert!(report
        .warnings()
        .any(|i| i.message.contains("RPN (Pitch Bend")));

    let err = export_smf(&proj, &[s], &cfg).unwrap_err();
    assert!(err.contains("RPN conflict"), "err: {err}");
}

#[test]
fn rpn_conflict_window_boundary_is_inclusive_at_end() {
    let n = note(1, 60, 0, 480, 0);
    let s = slide(1, 62, 240);
    let cfg = SlideConfig::default();

    // Slide window end = start + duration + 1 = 241 (includes reset point).
    let mut boundary = project_from_note(&n);
    push_raw(
        &mut boundary,
        241,
        RawKind::CC {
            channel: 0,
            controller: 101,
            value: 0,
        },
    );
    let report = validate_export(&boundary, &[s.clone()], &cfg).expect("validate");
    assert!(
        report
            .errors()
            .any(|i| i.message.contains("RPN conflict")),
        "issues: {:?}",
        report.issues
    );

    let mut clear = project_from_note(&n);
    push_raw(
        &mut clear,
        242,
        RawKind::CC {
            channel: 0,
            controller: 101,
            value: 0,
        },
    );
    let report = validate_export(&clear, &[s.clone()], &cfg).expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    assert!(export_smf(&clear, &[s], &cfg).is_ok());
}

#[test]
fn pitch_bend_and_rpn_on_other_channel_do_not_conflict() {
    let n = note(1, 60, 0, 480, 0);
    let mut proj = project_from_note(&n);
    push_raw(
        &mut proj,
        50,
        RawKind::CC {
            channel: 1,
            controller: 101,
            value: 0,
        },
    );
    push_raw(
        &mut proj,
        100,
        RawKind::PitchBend {
            channel: 1,
            value_14: 9000,
        },
    );
    let s = slide(1, 62, 240);
    let cfg = SlideConfig::default();

    let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    let (out, _) = export_smf(&proj, &[s], &cfg).expect("export");
    assert!(!out.is_empty());
}

#[test]
fn all_rpn_data_entry_controllers_conflict_in_window() {
    let n = note(1, 60, 0, 480, 0);
    let s = slide(1, 62, 240);
    let cfg = SlideConfig::default();
    for controller in [6u8, 38, 98, 99, 100, 101] {
        let mut proj = project_from_note(&n);
        push_raw(
            &mut proj,
            50,
            RawKind::CC {
                channel: 0,
                controller,
                value: 0,
            },
        );
        let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
        assert!(
            report.has_errors(),
            "CC {controller} inside window must be an error"
        );
        assert!(
            report
                .errors()
                .any(|i| i.message.contains("RPN conflict")),
            "CC {controller}: {:?}",
            report.issues
        );
    }
}

#[test]
fn slide_referencing_missing_note_is_error() {
    let n = note(1, 60, 0, 480, 0);
    let proj = project_from_note(&n);
    let s = slide(999, 62, 240);
    let cfg = SlideConfig::default();

    let (_pts, issues) = apply_slides(&[n], &[s.clone()], &cfg);
    assert!(issues
        .iter()
        .any(|i| i.message.contains("missing note id 999")));

    let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
    assert!(report
        .errors()
        .any(|i| i.message.contains("missing note id 999")));

    let err = export_smf(&proj, &[s], &cfg).unwrap_err();
    assert!(err.contains("missing note id 999"), "err: {err}");
}

#[test]
fn non_positive_bend_range_is_error() {
    let n = note(1, 60, 0, 480, 0);
    let proj = project_from_note(&n);
    let s = slide(1, 62, 240);

    for range in [0.0f32, -12.0f32] {
        let cfg = SlideConfig {
            bend_range_semitones: range,
            step_ticks: 24,
            send_rpn: false,
        };
        let report = validate_export(&proj, &[s.clone()], &cfg).expect("validate");
        assert!(
            report
                .errors()
                .any(|i| i.message.contains("Bend range must be > 0")),
            "range {range}: {:?}",
            report.issues
        );
        let err = export_smf(&proj, &[s.clone()], &cfg).unwrap_err();
        assert!(
            err.contains("Bend range must be > 0"),
            "range {range}: {err}"
        );
    }
}

#[test]
fn import_rejects_invalid_midi_bytes() {
    let err = import_smf(b"not a standard midi file").unwrap_err();
    assert!(err.contains("MIDI parse error"), "err: {err}");
}
