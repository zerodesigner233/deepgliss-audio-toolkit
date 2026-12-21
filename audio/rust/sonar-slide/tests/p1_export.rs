use slide_core::{CurveType, MidiNote, SlideConfig, SlideNote};
use slide_midi::{
    export_smf, export_smf_with_options, import_smf, validate_export, validate_export_with_options,
    ExportMode, ExportOptions, MidiProject, MidiTiming, RawEvent, RawKind, RawTrack,
};

fn track_event<'a>(delta: u32, kind: midly::TrackEventKind<'a>) -> midly::TrackEvent<'a> {
    midly::TrackEvent {
        delta: delta.into(),
        kind,
    }
}

fn note_on(channel: u8, key: u8, vel: u8) -> midly::TrackEventKind<'static> {
    midly::TrackEventKind::Midi {
        channel: channel.into(),
        message: midly::MidiMessage::NoteOn {
            key: key.into(),
            vel: vel.into(),
        },
    }
}

fn note_off(channel: u8, key: u8, vel: u8) -> midly::TrackEventKind<'static> {
    midly::TrackEventKind::Midi {
        channel: channel.into(),
        message: midly::MidiMessage::NoteOff {
            key: key.into(),
            vel: vel.into(),
        },
    }
}

fn controller(channel: u8, cc: u8, value: u8) -> midly::TrackEventKind<'static> {
    midly::TrackEventKind::Midi {
        channel: channel.into(),
        message: midly::MidiMessage::Controller {
            controller: cc.into(),
            value: value.into(),
        },
    }
}

fn end_of_track() -> midly::TrackEventKind<'static> {
    midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack)
}

fn build_two_track_smf() -> Vec<u8> {
    let lead = vec![
        track_event(
            0,
            midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"Lead")),
        ),
        track_event(0, note_on(0, 60, 100)),
        track_event(480, note_off(0, 60, 0)),
        track_event(0, end_of_track()),
    ];
    let pad = vec![
        track_event(
            0,
            midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"Pad")),
        ),
        track_event(0, note_on(1, 64, 90)),
        track_event(480, note_off(1, 64, 0)),
        track_event(0, end_of_track()),
    ];
    let smf = midly::Smf {
        header: midly::Header {
            format: midly::Format::Parallel,
            timing: midly::Timing::Metrical(480.into()),
        },
        tracks: vec![lead, pad],
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes).unwrap();
    bytes
}

fn build_clean_smf() -> Vec<u8> {
    let track = vec![
        track_event(
            0,
            midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"Lead")),
        ),
        track_event(0, controller(0, 74, 33)),
        track_event(0, note_on(0, 60, 100)),
        track_event(480, note_off(0, 60, 0)),
        track_event(0, end_of_track()),
    ];
    let smf = midly::Smf {
        header: midly::Header {
            format: midly::Format::SingleTrack,
            timing: midly::Timing::Metrical(480.into()),
        },
        tracks: vec![track],
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes).unwrap();
    bytes
}

fn clean_project() -> MidiProject {
    MidiProject {
        name: "test".into(),
        ppq: 480,
        format: 0,
        timing: MidiTiming::Metrical(480),
        notes: vec![MidiNote {
            id: 1,
            pitch: 60,
            velocity: 100,
            start_tick: 0,
            end_tick: 480,
            channel: 0,
            track_index: 0,
        }],
        tracks_raw: vec![RawTrack {
            events: vec![
                RawEvent {
                    abs_tick: 0,
                    kind: RawKind::TrackName("Lead".into()),
                },
                RawEvent {
                    abs_tick: 0,
                    kind: RawKind::CC {
                        channel: 0,
                        controller: 74,
                        value: 33,
                    },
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
        }],
        track_names: vec!["Lead".into()],
        imported_path: None,
    }
}

fn project_with_pb_conflict() -> MidiProject {
    let mut project = clean_project();
    project.tracks_raw[0].events.insert(
        2,
        RawEvent {
            abs_tick: 100,
            kind: RawKind::PitchBend {
                channel: 0,
                value_14: 9000,
            },
        },
    );
    project
}

fn slide() -> SlideNote {
    SlideNote {
        source_note_id: 1,
        target_pitch: 62,
        duration_ticks: 240,
        curve_type: CurveType::Linear,
    }
}

fn count_pitch_bends(track: &[midly::TrackEvent<'_>]) -> usize {
    track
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
        .count()
}

fn cc_events(track: &[midly::TrackEvent<'_>]) -> Vec<(u64, u8, u8, u8)> {
    let mut out = Vec::new();
    let mut abs = 0u64;
    for ev in track {
        abs += ev.delta.as_int() as u64;
        if let midly::TrackEventKind::Midi {
            channel,
            message: midly::MidiMessage::Controller { controller, value },
        } = &ev.kind
        {
            out.push((abs, channel.as_int(), controller.as_int(), value.as_int()));
        }
    }
    out
}

#[test]
fn import_sets_track_index_and_track_names() {
    let proj = import_smf(&build_two_track_smf()).expect("import");
    assert_eq!(proj.tracks_raw.len(), 2);
    assert_eq!(proj.track_names, vec!["Lead", "Pad"]);
    assert_eq!(proj.notes.len(), 2);
    assert!(proj
        .notes
        .iter()
        .any(|n| n.pitch == 60 && n.channel == 0 && n.track_index == 0));
    assert!(proj
        .notes
        .iter()
        .any(|n| n.pitch == 64 && n.channel == 1 && n.track_index == 1));
}

#[test]
fn export_reimport_preserves_track_index() {
    let proj = import_smf(&build_two_track_smf()).expect("import");
    let (out, _) = export_smf(&proj, &[], &SlideConfig::default()).expect("export");
    let again = import_smf(&out).expect("reimport");
    assert_eq!(again.track_names, vec!["Lead", "Pad"]);
    assert_eq!(again.notes.len(), 2);
    assert!(again
        .notes
        .iter()
        .any(|n| n.pitch == 60 && n.track_index == 0));
    assert!(again
        .notes
        .iter()
        .any(|n| n.pitch == 64 && n.track_index == 1));
}

#[test]
fn separate_mode_adds_slidepb_track_and_merged_mode_reuses_source_track() {
    let proj = import_smf(&build_clean_smf()).expect("import");
    let note_id = proj.notes[0].id;

    let (separate_out, _) = export_smf(&proj, &[slide_with_id(note_id)], &SlideConfig::default())
        .expect("export separate");
    let separate = midly::Smf::parse(&separate_out).expect("parse separate");
    assert_eq!(
        separate.tracks.len(),
        2,
        "default mode must add exactly one track"
    );
    assert_eq!(count_pitch_bends(&separate.tracks[0]), 0);
    assert!(count_pitch_bends(&separate.tracks[1]) > 0);
    assert!(separate.tracks[1].iter().any(|ev| matches!(
        &ev.kind,
        midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(name)) if name == b"SlidePB"
    )));

    let options = ExportOptions {
        mode: ExportMode::MergeIntoSourceTracks,
    };
    let (merged_out, _) = export_smf_with_options(
        &proj,
        &[slide_with_id(note_id)],
        &SlideConfig::default(),
        &options,
    )
    .expect("export merged");
    let merged = midly::Smf::parse(&merged_out).expect("parse merged");
    assert_eq!(merged.tracks.len(), 1, "merged mode must not add a track");
    assert!(count_pitch_bends(&merged.tracks[0]) > 0);
    assert!(merged.tracks[0].iter().any(|ev| matches!(
        &ev.kind,
        midly::TrackEventKind::Midi {
            message: midly::MidiMessage::Controller { controller, value },
            ..
        } if controller.as_int() == 74 && value.as_int() == 33
    )));
}

#[test]
fn send_rpn_writes_rpn_close_sequence() {
    let proj = import_smf(&build_clean_smf()).expect("import");
    let cfg = SlideConfig {
        send_rpn: true,
        ..SlideConfig::default()
    };
    let (out, _) = export_smf(&proj, &[slide_with_id(proj.notes[0].id)], &cfg).expect("export");
    let smf = midly::Smf::parse(&out).expect("parse");
    let events = cc_events(&smf.tracks[1]);
    let expected = [(101, 0), (100, 0), (6, 12), (38, 0), (101, 127), (100, 127)];
    assert!(
        events.windows(6).any(|window| {
            let tick = window[0].0;
            window.iter().all(|ev| ev.0 == tick && ev.1 == 0)
                && window
                    .iter()
                    .zip(expected.iter())
                    .all(|(ev, (cc, value))| ev.2 == *cc && ev.3 == *value)
        }),
        "RPN close sequence missing: {events:?}"
    );
}

#[test]
fn validate_export_reports_hard_errors_and_warnings() {
    let proj = project_with_pb_conflict();
    let cfg = SlideConfig {
        send_rpn: true,
        ..SlideConfig::default()
    };
    let options = ExportOptions {
        mode: ExportMode::MergeIntoSourceTracks,
    };
    let report = validate_export_with_options(&proj, &[slide()], &cfg, &options).expect("validate");
    assert!(report.has_errors());
    assert!(report
        .errors()
        .any(|issue| issue.message.contains("PitchBend conflict")));
    assert!(report.warnings().any(|issue| issue.message.contains("RPN")));
}

#[test]
fn validate_export_allows_warning_only_case() {
    let proj = clean_project();
    let cfg = SlideConfig {
        send_rpn: true,
        ..SlideConfig::default()
    };
    let options = ExportOptions {
        mode: ExportMode::MergeIntoSourceTracks,
    };
    let report = validate_export_with_options(&proj, &[slide()], &cfg, &options).expect("validate");
    assert!(!report.has_errors(), "issues: {:?}", report.issues);
    assert!(report.warnings().any(|issue| issue.message.contains("RPN")));

    let (out, export_report) =
        export_smf_with_options(&proj, &[slide()], &cfg, &options).expect("export");
    assert!(!out.is_empty());
    assert!(!export_report.warnings.is_empty());
}

#[test]
fn validate_export_reports_delta_overflow_as_error() {
    let mut proj = MidiProject::default();
    proj.tracks_raw.push(RawTrack {
        events: vec![
            RawEvent {
                abs_tick: 0,
                kind: RawKind::TrackName("T".into()),
            },
            RawEvent {
                abs_tick: 0x1000_0000,
                kind: RawKind::EndOfTrack,
            },
        ],
    });
    let report = validate_export(&proj, &[], &SlideConfig::default()).expect("validate");
    assert!(report
        .errors()
        .any(|issue| issue.message.contains("delta too large")));
}

#[test]
fn validate_export_reports_invalid_timing_as_error() {
    let proj = MidiProject {
        timing: MidiTiming::Timecode {
            fps: 255,
            subframe: 0,
        },
        ..MidiProject::default()
    };
    let report = validate_export(&proj, &[], &SlideConfig::default()).expect("validate");
    assert!(report
        .errors()
        .any(|issue| issue.message.to_lowercase().contains("timing")));
}

fn slide_with_id(id: u64) -> SlideNote {
    SlideNote {
        source_note_id: id,
        ..slide()
    }
}
