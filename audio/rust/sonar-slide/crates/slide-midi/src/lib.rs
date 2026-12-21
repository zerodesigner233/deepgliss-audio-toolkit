pub use hermes_midi::{MidiTiming, RawEvent, RawKind, RawTrack};
use slide_core::{MidiNote, SlideConfig, SlideNote};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct MidiProject {
    pub name: String,
    pub ppq: u16,
    pub format: u16,
    pub timing: MidiTiming,
    pub notes: Vec<MidiNote>,
    pub tracks_raw: Vec<RawTrack>, // preserve for roundtrip merge
    pub track_names: Vec<String>,
    pub imported_path: Option<String>,
}

impl Default for MidiProject {
    fn default() -> Self {
        Self {
            name: String::new(),
            ppq: 480,
            format: 0,
            timing: MidiTiming::Metrical(480),
            notes: Vec::new(),
            tracks_raw: Vec::new(),
            track_names: Vec::new(),
            imported_path: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExportMode {
    /// Safe default: keep source tracks intact and append one SlidePB track.
    #[default]
    SeparateSlideTrack,
    /// Insert generated PB/RPN into source tracks (no existing events removed).
    MergeIntoSourceTracks,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExportOptions {
    pub mode: ExportMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueSeverity {
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportIssue {
    pub severity: IssueSeverity,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationReport {
    pub issues: Vec<ExportIssue>,
}

impl ValidationReport {
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error)
    }
    pub fn errors(&self) -> impl Iterator<Item = &ExportIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Error)
    }
    pub fn warnings(&self) -> impl Iterator<Item = &ExportIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
    }
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    pub slides_applied: usize,
    pub pitch_points_written: usize,
    pub warnings: Vec<String>,
}

pub fn import_smf(bytes: &[u8]) -> Result<MidiProject, String> {
    let parsed = hermes_midi::parse_smf(bytes)?;
    let notes = parsed
        .notes
        .into_iter()
        .enumerate()
        .map(|(idx, n)| MidiNote {
            id: (idx + 1) as u64,
            pitch: n.pitch,
            velocity: n.velocity,
            start_tick: n.start_tick,
            end_tick: n.end_tick,
            channel: n.channel,
            track_index: n.track_index,
        })
        .collect();
    Ok(MidiProject {
        name: "Imported MIDI".into(),
        ppq: parsed.ppq,
        format: parsed.format,
        timing: parsed.timing,
        notes,
        tracks_raw: parsed.tracks_raw,
        track_names: parsed.track_names,
        imported_path: None,
    })
}

pub fn validate_export(
    project: &MidiProject,
    slides: &[SlideNote],
    cfg: &SlideConfig,
) -> Result<ValidationReport, String> {
    validate_export_with_options(project, slides, cfg, &ExportOptions::default())
}

pub fn validate_export_with_options(
    project: &MidiProject,
    slides: &[SlideNote],
    cfg: &SlideConfig,
    options: &ExportOptions,
) -> Result<ValidationReport, String> {
    let mut issues: Vec<ExportIssue> = Vec::new();
    if let Err(e) = project.timing.validate() {
        issues.push(ExportIssue {
            severity: IssueSeverity::Error,
            message: format!("Invalid timing: {e}"),
        });
    }
    for (ti, track) in project.tracks_raw.iter().enumerate() {
        if let Err(msg) = hermes_midi::validate_track_deltas(ti, track) {
            issues.push(ExportIssue {
                severity: IssueSeverity::Error,
                message: msg,
            });
        }
    }
    let (_points, core_issues) = slide_core::apply_slides(&project.notes, slides, cfg);
    for i in core_issues {
        issues.push(ExportIssue {
            severity: IssueSeverity::Error,
            message: i.message,
        });
    }
    for msg in detect_pitch_bend_conflicts(project, slides) {
        issues.push(ExportIssue {
            severity: IssueSeverity::Error,
            message: msg,
        });
    }
    if cfg.send_rpn && !slides.is_empty() {
        issues.push(ExportIssue { severity: IssueSeverity::Warning, message: "RPN (Pitch Bend Sensitivity) will be written; verify synth bend range matches (some instruments ignore RPN).".into() });
        if matches!(options.mode, ExportMode::MergeIntoSourceTracks) {
            issues.push(ExportIssue { severity: IssueSeverity::Warning, message: "RPN is merged into source track(s); verify it does not conflict with existing controller automation.".into() });
        }
    }
    if matches!(options.mode, ExportMode::MergeIntoSourceTracks) && !slides.is_empty() {
        issues.push(ExportIssue { severity: IssueSeverity::Warning, message: "Merge mode inserts PB/RPN into source tracks (no events removed). Keep a backup MIDI file.".into() });
    }
    issues.sort_by(|a, b| {
        (format!("{:?}", a.severity), a.message.clone())
            .cmp(&(format!("{:?}", b.severity), b.message.clone()))
    });
    issues.dedup();
    Ok(ValidationReport { issues })
}

pub fn export_smf(
    project: &MidiProject,
    slides: &[SlideNote],
    cfg: &SlideConfig,
) -> Result<(Vec<u8>, ExportReport), String> {
    export_smf_with_options(project, slides, cfg, &ExportOptions::default())
}

pub fn export_smf_with_options(
    project: &MidiProject,
    slides: &[SlideNote],
    cfg: &SlideConfig,
    options: &ExportOptions,
) -> Result<(Vec<u8>, ExportReport), String> {
    let report = validate_export_with_options(project, slides, cfg, options)?;
    if report.has_errors() {
        return Err(report
            .errors()
            .map(|i| i.message.clone())
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let warnings: Vec<String> = report.warnings().map(|i| i.message.clone()).collect();
    let (points, _issues) = slide_core::apply_slides(&project.notes, slides, cfg);

    let mut slides_applied = 0usize;
    for s in slides {
        if project.notes.iter().any(|n| n.id == s.source_note_id) {
            slides_applied += 1;
        }
    }

    let mut by_track: BTreeMap<usize, Vec<(u64, midly::TrackEvent<'static>)>> = BTreeMap::new();
    let mut global_pb: Vec<(u64, midly::TrackEvent<'static>)> = Vec::new();
    if !points.is_empty() {
        // Build placement points. For merge mode, attribute PB to the source note's track.
        let mut placement: Vec<(usize, slide_core::PitchBendPoint)> = Vec::new();
        if matches!(options.mode, ExportMode::MergeIntoSourceTracks) {
            for s in slides {
                if let Some(note) = project.notes.iter().find(|n| n.id == s.source_note_id) {
                    for p in slide_core::generate_pitch_bend_points(note, s, cfg) {
                        placement.push((note.track_index, p));
                    }
                }
            }
            // Preserve same-tick/channel merge semantics (keep last).
            placement.sort_by(|a, b| {
                a.1.tick
                    .cmp(&b.1.tick)
                    .then(a.1.channel.cmp(&b.1.channel))
                    .then(a.0.cmp(&b.0))
            });
            let mut merged: Vec<(usize, slide_core::PitchBendPoint)> = Vec::new();
            for (track_idx, p) in placement {
                if let Some(last) = merged.last_mut() {
                    if last.1.tick == p.tick && last.1.channel == p.channel {
                        *last = (track_idx, p);
                        continue;
                    }
                }
                merged.push((track_idx, p));
            }
            placement = merged;
        } else {
            for p in &points {
                // track index unused in separate mode
                placement.push((0, p.clone()));
            }
        }

        if cfg.send_rpn {
            let mut chans: Vec<u8> = points.iter().map(|p| p.channel).collect();
            chans.sort();
            chans.dedup();
            for ch in chans {
                let mut rpn_events =
                    hermes_midi::rpn_bend_range_events(ch, cfg.bend_range_semitones);
                match options.mode {
                    ExportMode::SeparateSlideTrack => global_pb.append(&mut rpn_events),
                    ExportMode::MergeIntoSourceTracks => {
                        // Prefer the source track of the slide that affects this channel.
                        let target_track = slides
                            .iter()
                            .filter_map(|s| project.notes.iter().find(|n| n.id == s.source_note_id))
                            .find(|n| n.channel == ch)
                            .map(|n| n.track_index)
                            .unwrap_or(0);
                        by_track
                            .entry(target_track)
                            .or_default()
                            .append(&mut rpn_events);
                    }
                }
            }
        }

        for (track_idx, p) in &placement {
            let ev = (p.tick, hermes_midi::midi_pitch_bend(p.channel, p.value_14));
            match options.mode {
                ExportMode::SeparateSlideTrack => global_pb.push(ev),
                ExportMode::MergeIntoSourceTracks => {
                    by_track.entry(*track_idx).or_default().push(ev);
                }
            }
        }
    }

    let mut tracks: Vec<Vec<midly::TrackEvent<'_>>> = Vec::new();
    for (ti, raw_track) in project.tracks_raw.iter().enumerate() {
        let mut abs_events: Vec<(u64, midly::TrackEvent<'_>)> = Vec::new();
        let mut has_end = false;
        for ev in &raw_track.events {
            if let Some(te) = hermes_midi::raw_to_midly(ev) {
                if matches!(
                    te.kind,
                    midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack)
                ) {
                    has_end = true;
                }
                abs_events.push((ev.abs_tick, te));
            }
        }
        if let Some(extra) = by_track.remove(&ti) {
            for (tick, ev2) in extra {
                abs_events.push((tick, ev2));
            }
        }
        tracks.push(hermes_midi::to_delta(abs_events, has_end)?);
    }
    if !by_track.is_empty() {
        let mut abs_events: Vec<(u64, midly::TrackEvent<'_>)> = Vec::new();
        for (_ti, extra) in by_track {
            for (tick, ev2) in extra {
                abs_events.push((tick, ev2));
            }
        }
        tracks.push(hermes_midi::to_delta(abs_events, false)?);
    }
    if matches!(options.mode, ExportMode::SeparateSlideTrack) && !global_pb.is_empty() {
        let mut abs_events: Vec<(u64, midly::TrackEvent<'_>)> = Vec::new();
        abs_events.push((
            0,
            midly::TrackEvent {
                delta: 0.into(),
                kind: midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"SlidePB")),
            },
        ));
        for (tick, ev2) in global_pb {
            abs_events.push((tick, ev2));
        }
        let end_tick = abs_events
            .iter()
            .map(|(t, _)| *t)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        abs_events.push((
            end_tick,
            midly::TrackEvent {
                delta: 0.into(),
                kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
            },
        ));
        tracks.push(hermes_midi::to_delta(abs_events, true)?);
    }

    let out = hermes_midi::write_smf(project.format, project.timing, tracks)?;
    Ok((
        out,
        ExportReport {
            slides_applied,
            pitch_points_written: points.len(),
            warnings,
        },
    ))
}

fn detect_pitch_bend_conflicts(project: &MidiProject, slides: &[SlideNote]) -> Vec<String> {
    let mut conflicts = Vec::new();
    for s in slides {
        let Some(note) = project.notes.iter().find(|n| n.id == s.source_note_id) else {
            continue;
        };
        let start = note.start_tick;
        let end = note
            .start_tick
            .saturating_add(s.duration_ticks.max(1))
            .saturating_add(1); // include reset point
        let mut pb_conflict = false;
        let mut rpn_conflict = false;
        for track in &project.tracks_raw {
            for ev in &track.events {
                if ev.abs_tick < start || ev.abs_tick > end {
                    continue;
                }
                match ev.kind {
                    RawKind::PitchBend { channel, .. } if channel == note.channel => {
                        pb_conflict = true;
                    }
                    RawKind::CC {
                        channel,
                        controller,
                        ..
                    } if channel == note.channel => {
                        // RPN selection/data-entry sequence used for pitch bend sensitivity etc.
                        if matches!(controller, 6 | 38 | 98 | 99 | 100 | 101) {
                            rpn_conflict = true;
                        }
                    }
                    _ => {}
                }
                if pb_conflict && rpn_conflict {
                    break;
                }
            }
            if pb_conflict && rpn_conflict {
                break;
            }
        }
        if pb_conflict {
            conflicts.push(format!(
                "PitchBend conflict: existing PitchBend on ch {} overlaps slide window for note #{} (ticks {}-{})",
                note.channel + 1,
                note.id,
                start,
                end
            ));
        }
        if rpn_conflict {
            conflicts.push(format!(
                "RPN conflict: existing RPN/data-entry CC on ch {} overlaps slide window for note #{} (ticks {}-{}); refusing to avoid ambiguous bend range",
                note.channel + 1,
                note.id,
                start,
                end
            ));
        }
    }
    conflicts.sort();
    conflicts.dedup();
    conflicts
}

#[cfg(test)]
mod tests {
    use super::*;
    use slide_core::{CurveType, SlideNote};

    #[test]
    fn roundtrip_basic_notes() {
        // build simple smf
        let mut track: Vec<midly::TrackEvent<'static>> = Vec::new();
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(b"T")),
        });
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOn {
                    key: 60.into(),
                    vel: 100.into(),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 480.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 0.into(),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        });
        let smf = midly::Smf {
            header: midly::Header {
                format: midly::Format::SingleTrack,
                timing: midly::Timing::Metrical(480.into()),
            },
            tracks: vec![track],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        let proj = import_smf(&bytes).unwrap();
        assert_eq!(proj.notes.len(), 1);
        assert_eq!(proj.notes[0].pitch, 60);
        assert_eq!(proj.notes[0].start_tick, 0);
        assert_eq!(proj.notes[0].end_tick, 480);
    }

    #[test]
    fn export_adds_pitch_bend_track() {
        let mut track: Vec<midly::TrackEvent<'static>> = Vec::new();
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOn {
                    key: 60.into(),
                    vel: 100.into(),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 480.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 0.into(),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        });
        let smf = midly::Smf {
            header: midly::Header {
                format: midly::Format::SingleTrack,
                timing: midly::Timing::Metrical(480.into()),
            },
            tracks: vec![track],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        let proj = import_smf(&bytes).unwrap();
        let slides = vec![SlideNote {
            source_note_id: proj.notes[0].id,
            target_pitch: 62,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        }];
        let (out, report) = export_smf(&proj, &slides, &SlideConfig::default()).unwrap();
        assert!(report.pitch_points_written > 0);
        let out_smf = midly::Smf::parse(&out).unwrap();
        // original track + generated PB track
        assert!(out_smf.tracks.len() >= 2);
    }

    #[test]
    fn roundtrip_preserves_common_events_and_timing() {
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
        // Unknown meta should be preserved (roundtrip-safe)
        track.push(midly::TrackEvent {
            delta: 0.into(),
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

        let proj = import_smf(&bytes).unwrap();
        assert_eq!(proj.ppq, 960);
        assert_eq!(proj.timing, MidiTiming::Metrical(960));

        let (out, _report) = export_smf(&proj, &[], &SlideConfig::default()).unwrap();
        let out_smf = midly::Smf::parse(&out).unwrap();
        assert_eq!(out_smf.header.timing, midly::Timing::Metrical(960.into()));

        // Collect kinds present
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
                            has_pc = has_pc || program.as_int() == 12
                        }
                        midly::MidiMessage::Controller { controller, value } => {
                            has_cc = has_cc || (controller.as_int() == 74 && value.as_int() == 33)
                        }
                        midly::MidiMessage::Aftertouch { key, vel } => {
                            has_at = has_at || (key.as_int() == 60 && vel.as_int() == 55)
                        }
                        midly::MidiMessage::ChannelAftertouch { vel } => {
                            has_cat = has_cat || vel.as_int() == 44
                        }
                        midly::MidiMessage::PitchBend { bend } => {
                            has_pb = has_pb || bend.0.as_int() == 9000
                        }
                        _ => {}
                    },
                    midly::TrackEventKind::Meta(m) => match m {
                        midly::MetaMessage::Tempo(t) => {
                            has_tempo = has_tempo || t.as_int() == 500_000
                        }
                        midly::MetaMessage::TimeSignature(4, 2, 24, 8) => has_ts = true,
                        midly::MetaMessage::TrackName(name) => {
                            has_name = has_name || name == b"Main"
                        }
                        midly::MetaMessage::Unknown(0x60, data) => {
                            has_unknown_meta = has_unknown_meta || data == [1, 2, 3]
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

    #[test]
    fn export_errors_on_existing_pitch_bend_conflict() {
        let mut track: Vec<midly::TrackEvent<'static>> = Vec::new();
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOn {
                    key: 60.into(),
                    vel: 100.into(),
                },
            },
        });
        // Existing PB inside the slide window
        track.push(midly::TrackEvent {
            delta: 100.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::from(9000u16)),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 380.into(),
            kind: midly::TrackEventKind::Midi {
                channel: 0.into(),
                message: midly::MidiMessage::NoteOff {
                    key: 60.into(),
                    vel: 0.into(),
                },
            },
        });
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        });
        let smf = midly::Smf {
            header: midly::Header {
                format: midly::Format::SingleTrack,
                timing: midly::Timing::Metrical(480.into()),
            },
            tracks: vec![track],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        let proj = import_smf(&bytes).unwrap();
        let slides = vec![SlideNote {
            source_note_id: proj.notes[0].id,
            target_pitch: 62,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        }];
        let err = export_smf(&proj, &slides, &SlideConfig::default()).unwrap_err();
        assert!(err.contains("PitchBend conflict"), "unexpected err: {err}");
    }

    #[test]
    fn export_errors_on_oversized_delta() {
        // Construct a project with a gap larger than u28 max.
        let mut proj = MidiProject::default();
        proj.timing = MidiTiming::Metrical(480);
        proj.ppq = 480;
        proj.format = 0;
        proj.tracks_raw.push(RawTrack {
            events: vec![
                RawEvent {
                    abs_tick: 0,
                    kind: RawKind::TrackName("T".into()),
                },
                RawEvent {
                    abs_tick: 0x1000_0000,
                    kind: RawKind::EndOfTrack,
                }, // > u28 max
            ],
        });
        let err = export_smf(&proj, &[], &SlideConfig::default()).unwrap_err();
        assert!(err.contains("delta too large"), "unexpected err: {err}");
    }
}
