use slide_core::{CurveType, SlideConfig, SlideNote};
use slide_midi::{export_smf, import_smf, MidiTiming};

fn build_sample_smf() -> Vec<u8> {
    let mut track: Vec<midly::TrackEvent<'static>> = Vec::new();
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"Main")),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(midly::num::u24::from(
            500_000,
        ))),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(4, 2, 24, 8)),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::ProgramChange { program: 12.into() },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::Controller {
                controller: 74.into(),
                value: 33.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::Aftertouch {
                key: 60.into(),
                vel: 55.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::ChannelAftertouch { vel: 44.into() },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::PitchBend {
                bend: midly::PitchBend(midly::num::u14::from(9000u16)),
            },
        },
    });
    // two notes
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOn {
                key: 60.into(),
                vel: 90.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 120.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOff {
                key: 60.into(),
                vel: 0.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 30.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOn {
                key: 64.into(),
                vel: 80.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 240.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOff {
                key: 64.into(),
                vel: 0.into(),
            },
        },
    });
    // unknown meta should roundtrip
    track.push(midly::TrackEvent {
        delta: 10.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::Unknown(0x60, &[1, 2, 3])),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
    });

    let smf = midly::Smf {
        header: midly::Header {
            format: midly::Format::SingleTrack,
            timing: midly::Timing::Metrical(960.into()),
        },
        tracks: vec![track],
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes).unwrap();
    bytes
}

#[test]
fn roundtrip_preserves_notes_timing_ppq_and_key_events() {
    let bytes = build_sample_smf();
    let proj = import_smf(&bytes).expect("import");

    assert_eq!(proj.ppq, 960);
    assert_eq!(proj.timing, MidiTiming::Metrical(960));
    assert_eq!(proj.notes.len(), 2);
    assert_eq!(proj.notes[0].pitch, 60);
    assert_eq!(proj.notes[0].channel, 1);
    assert_eq!(proj.notes[0].start_tick, 0);
    assert_eq!(proj.notes[0].end_tick, 120);
    assert_eq!(proj.notes[0].velocity, 90);
    assert_eq!(proj.notes[1].pitch, 64);
    assert_eq!(proj.notes[1].start_tick, 150);
    assert_eq!(proj.notes[1].end_tick, 390);

    // No slides: export should preserve structure and events.
    let (out, report) = export_smf(&proj, &[], &SlideConfig::default()).expect("export");
    assert_eq!(report.slides_applied, 0);
    let out_smf = midly::Smf::parse(&out).expect("parse exported");
    assert_eq!(out_smf.header.timing, midly::Timing::Metrical(960.into()));

    let proj2 = import_smf(&out).expect("reimport");
    assert_eq!(proj2.ppq, 960);
    assert_eq!(proj2.notes.len(), 2);
    assert_eq!(proj2.notes[0].pitch, 60);
    assert_eq!(proj2.notes[0].start_tick, 0);
    assert_eq!(proj2.notes[0].end_tick, 120);
    assert_eq!(proj2.notes[1].pitch, 64);
    assert_eq!(proj2.notes[1].start_tick, 150);
    assert_eq!(proj2.notes[1].end_tick, 390);

    // Check key events preserved in exported bytes.
    let mut has_pc = false;
    let mut has_cc = false;
    let mut has_at = false;
    let mut has_cat = false;
    let mut has_pb = false;
    let mut has_tempo = false;
    let mut has_ts = false;
    let mut has_name = false;
    let mut has_unknown_meta = false;
    for tr in &out_smf.tracks {
        for ev in tr {
            match ev.kind {
                midly::TrackEventKind::Midi { message, .. } => match message {
                    midly::MidiMessage::ProgramChange { program } => {
                        has_pc |= program.as_int() == 12
                    }
                    midly::MidiMessage::Controller { controller, value } => {
                        has_cc |= controller.as_int() == 74 && value.as_int() == 33
                    }
                    midly::MidiMessage::Aftertouch { key, vel } => {
                        has_at |= key.as_int() == 60 && vel.as_int() == 55
                    }
                    midly::MidiMessage::ChannelAftertouch { vel } => has_cat |= vel.as_int() == 44,
                    midly::MidiMessage::PitchBend { bend } => has_pb |= bend.0.as_int() == 9000,
                    _ => {}
                },
                midly::TrackEventKind::Meta(m) => match m {
                    midly::MetaMessage::Tempo(t) => has_tempo |= t.as_int() == 500_000,
                    midly::MetaMessage::TimeSignature(4, 2, 24, 8) => has_ts = true,
                    midly::MetaMessage::TrackName(name) => has_name |= name == b"Main",
                    midly::MetaMessage::Unknown(0x60, data) => {
                        has_unknown_meta |= data == [1, 2, 3]
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
    assert!(has_pc, "program change preserved");
    assert!(has_cc, "cc preserved");
    assert!(has_at, "poly aftertouch preserved");
    assert!(has_cat, "channel aftertouch preserved");
    assert!(has_pb, "pitch bend preserved");
    assert!(has_tempo, "tempo preserved");
    assert!(has_ts, "time signature preserved");
    assert!(has_name, "track name preserved");
    assert!(has_unknown_meta, "unknown meta preserved");
}

fn build_clean_smf_no_pb() -> Vec<u8> {
    // Same as sample but without an existing PitchBend event, so slide export is allowed.
    let mut track: Vec<midly::TrackEvent<'static>> = Vec::new();
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"Main")),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(midly::num::u24::from(
            500_000,
        ))),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(4, 2, 24, 8)),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::ProgramChange { program: 12.into() },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::Controller {
                controller: 74.into(),
                value: 33.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOn {
                key: 60.into(),
                vel: 90.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 120.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOff {
                key: 60.into(),
                vel: 0.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 30.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOn {
                key: 64.into(),
                vel: 80.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 240.into(),
        kind: midly::TrackEventKind::Midi {
            channel: 1.into(),
            message: midly::MidiMessage::NoteOff {
                key: 64.into(),
                vel: 0.into(),
            },
        },
    });
    track.push(midly::TrackEvent {
        delta: 10.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::Unknown(0x60, &[1, 2, 3])),
    });
    track.push(midly::TrackEvent {
        delta: 0.into(),
        kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
    });
    let smf = midly::Smf {
        header: midly::Header {
            format: midly::Format::SingleTrack,
            timing: midly::Timing::Metrical(960.into()),
        },
        tracks: vec![track],
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes).unwrap();
    bytes
}

#[test]
fn export_with_slide_keeps_original_notes() {
    let bytes = build_clean_smf_no_pb();
    let proj = import_smf(&bytes).expect("import");
    // apply slide to first note only (no overlapping notes on same channel window except itself)
    let slide = SlideNote {
        source_note_id: proj.notes[0].id,
        target_pitch: 62,
        duration_ticks: 100,
        curve_type: CurveType::Linear,
    };
    let (out, report) = export_smf(&proj, &[slide], &SlideConfig::default()).expect("export");
    assert_eq!(report.slides_applied, 1);
    assert!(report.pitch_points_written > 0);
    let proj2 = import_smf(&out).expect("reimport");
    assert_eq!(proj2.notes.len(), 2);
    assert_eq!(proj2.notes[0].pitch, 60);
    assert_eq!(proj2.notes[0].start_tick, 0);
    assert_eq!(proj2.notes[0].end_tick, 120);

    // Original key events still present (no PB in source; slide adds its own PB track)
    let out_smf = midly::Smf::parse(&out).expect("parse");
    let mut has_pc = false;
    let mut has_cc = false;
    let mut has_tempo = false;
    let mut has_name = false;
    let mut has_unknown = false;
    for tr in &out_smf.tracks {
        for ev in tr {
            match ev.kind {
                midly::TrackEventKind::Midi { message, .. } => match message {
                    midly::MidiMessage::ProgramChange { program } => {
                        has_pc |= program.as_int() == 12
                    }
                    midly::MidiMessage::Controller { controller, value } => {
                        has_cc |= controller.as_int() == 74 && value.as_int() == 33
                    }
                    _ => {}
                },
                midly::TrackEventKind::Meta(m) => match m {
                    midly::MetaMessage::Tempo(t) => has_tempo |= t.as_int() == 500_000,
                    midly::MetaMessage::TrackName(name) => has_name |= name == b"Main",
                    midly::MetaMessage::Unknown(0x60, data) => has_unknown |= data == [1, 2, 3],
                    _ => {}
                },
                _ => {}
            }
        }
    }
    assert!(
        has_pc && has_cc && has_tempo && has_name && has_unknown,
        "original events preserved after slide export"
    );
}
