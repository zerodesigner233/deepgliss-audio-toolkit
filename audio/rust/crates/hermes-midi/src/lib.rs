//! Shared MIDI utilities for `sonar-slide` (`slide-midi`) and `chordglide` (`cg-core`).
//!
//! Provides:
//! - Pitch Bend range constants (`0..=16383`, center `8192`) and conversion helpers
//! - S-curve generation (`smoothstep`, `smootherstep`, `glide_pb14`, `glide_pb_norm`, `sample_s_curve`)
//! - NoteOn/NoteOff pairing (`NotePairer`, `PairedNote`)
//! - Raw SMF representation, VLQ delta validation, and `midly`-backed read/write helpers (`smf` feature)

use std::collections::BTreeMap;

/// Minimum 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_MIN: u16 = 0;
/// Center (zero-bend) 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_CENTER: u16 = 8192;
/// Maximum 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_MAX: u16 = 16383;

/// Signed minimum 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_MIN_I16: i16 = 0;
/// Signed center (zero-bend) 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_CENTER_I16: i16 = 8192;
/// Signed maximum 14-bit MIDI Pitch Bend value.
pub const PITCH_BEND_MAX_I16: i16 = 16383;

/// Maximum 0-based MIDI channel index.
pub const MIDI_MAX_CHANNEL: u8 = 15;
/// Maximum 7-bit MIDI data value (key, velocity, CC controller/value, program).
pub const MIDI_MAX_DATA: u8 = 127;
/// Maximum 28-bit SMF variable-length quantity (VLQ) delta tick value.
pub const MAX_VLQ_DELTA: u64 = 0x0FFF_FFFF;

// ---------------------------------------------------------------------------
// Pitch Bend conversions & S-curve generation
// ---------------------------------------------------------------------------

/// Clamp an integer Pitch Bend value to the 14-bit MIDI range `0..=16383`.
pub fn clamp_pb14(value: i32) -> u16 {
    value.clamp(PITCH_BEND_MIN as i32, PITCH_BEND_MAX as i32) as u16
}

/// Convert a 14-bit Pitch Bend value (`0..=16383`) to normalized `0.0..=1.0`.
pub fn pb14_to_norm(pb14: i16) -> f32 {
    (pb14 as f32 / PITCH_BEND_MAX_I16 as f32).clamp(0.0, 1.0)
}

/// Convert a normalized Pitch Bend value (`0.0..=1.0`) to 14-bit (`0..=16383`).
///
/// Non-finite `NaN` maps safely to center (`8192`); values outside `0.0..=1.0` clamp.
pub fn norm_to_pb14(norm: f32) -> i16 {
    if norm.is_nan() {
        return PITCH_BEND_CENTER_I16;
    }
    (norm.clamp(0.0, 1.0) * PITCH_BEND_MAX_I16 as f32).round() as i16
}

/// Cubic S-curve (`smoothstep`): `x^2 * (3 - 2x)` for `x` clamped to `[0, 1]`.
///
/// `NaN` maps to `0.0`. Endpoints satisfy `f(0)=0`, `f(0.5)=0.5`, `f(1)=1`.
pub fn smoothstep(x: f32) -> f32 {
    let x = if x.is_nan() || x < 0.0 {
        0.0
    } else if x > 1.0 {
        1.0
    } else {
        x
    };
    x * x * (3.0 - 2.0 * x)
}

/// Quintic S-curve (`smootherstep`): `6x^5 - 15x^4 + 10x^3` for `x` clamped to `[0, 1]`.
///
/// `NaN` maps to `0.0`. Endpoints satisfy `f(0)=0`, `f(0.5)=0.5`, `f(1)=1`.
pub fn smootherstep(x: f32) -> f32 {
    let x = if x.is_nan() || x < 0.0 {
        0.0
    } else if x > 1.0 {
        1.0
    } else {
        x
    };
    6.0 * x.powi(5) - 15.0 * x.powi(4) + 10.0 * x.powi(3)
}

/// Map a semitone offset onto 14-bit Pitch Bend using normalized range `0.5 + 0.5 * (offset / range)`.
///
/// Matches real-time MPE glide semantics (`cg-core`): `bend_range` is floored at `1.0` semitone
/// and output is rounded against `16383.0` and clamped to `0..=16383`.
pub fn pb14_from_norm_offset(offset_semitones: f32, bend_range: f32) -> i16 {
    if !offset_semitones.is_finite() || !bend_range.is_finite() {
        return PITCH_BEND_CENTER_I16;
    }
    let bend_range = bend_range.max(1.0);
    let pb_norm = 0.5 + 0.5 * (offset_semitones / bend_range);
    (pb_norm * PITCH_BEND_MAX_I16 as f32)
        .round()
        .clamp(PITCH_BEND_MIN_I16 as f32, PITCH_BEND_MAX_I16 as f32) as i16
}

/// Map a semitone offset onto unsigned 14-bit Pitch Bend centered at `8192`.
///
/// Uses `8192 + (offset / range) * 8192`, clamped to `0..=16383`.
/// Near-zero or non-finite `bend_range` falls back to `1.0` semitone; non-finite offset maps to center.
pub fn pb14_from_semitones(offset_semitones: f32, bend_range: f32) -> u16 {
    let range = if !bend_range.is_finite() || bend_range.abs() < 0.0001 {
        1.0
    } else {
        bend_range.abs()
    };
    let offset = if offset_semitones.is_finite() {
        offset_semitones
    } else {
        0.0
    };
    let v = PITCH_BEND_CENTER as f32 + (offset / range) * PITCH_BEND_CENTER as f32;
    v.round()
        .clamp(PITCH_BEND_MIN as f32, PITCH_BEND_MAX as f32) as u16
}

/// Evaluate a smoothstep glide Pitch Bend curve (14-bit signed value and completion flag).
///
/// At `t = t0`, the offset is `from - to` (bending the target note back to the source pitch);
/// at `t >= t0 + dur`, the offset reaches `0` (Pitch Bend center `8192`) and `done` is `true`.
pub fn glide_pb14(from: f32, to: f32, bend_range: f32, t0: u64, dur: u64, t: u64) -> (i16, bool) {
    let dur = dur.max(1);
    let x = if t <= t0 {
        0.0
    } else {
        let dt = (t - t0) as f32;
        (dt / dur as f32).min(1.0)
    };
    let s = smoothstep(x);
    let offset = (from - to) * (1.0 - s);
    let pb14 = pb14_from_norm_offset(offset, bend_range);
    let done = t >= t0.saturating_add(dur);
    (pb14, done)
}

/// Evaluate a smoothstep glide Pitch Bend curve as normalized `0.0..=1.0`.
pub fn glide_pb_norm(from: f32, to: f32, bend_range: f32, t0: u64, dur: u64, t: u64) -> f32 {
    pb14_to_norm(glide_pb14(from, to, bend_range, t0, dur, t).0)
}

/// Sample an S-curve glide across `steps` evenly spaced points (`steps >= 2`),
/// returning `(normalized_progress, pb14)` pairs including both endpoints.
pub fn sample_s_curve(
    from: f32,
    to: f32,
    bend_range: f32,
    steps: usize,
) -> Result<Vec<(f32, i16)>, String> {
    if steps < 2 {
        return Err(format!("S-curve sample count must be >= 2, got {steps}"));
    }
    if !from.is_finite() || !to.is_finite() {
        return Err("Glide pitch values must be finite".into());
    }
    if !bend_range.is_finite() || bend_range <= 0.0 {
        return Err(format!("Bend range must be finite and > 0, got {bend_range}"));
    }
    let denom = (steps - 1) as f32;
    let mut out = Vec::with_capacity(steps);
    for i in 0..steps {
        let u = i as f32 / denom;
        let s = smoothstep(u);
        let offset = (from - to) * (1.0 - s);
        out.push((u, pb14_from_norm_offset(offset, bend_range)));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Note pairing (NoteOn / NoteOff matching)
// ---------------------------------------------------------------------------

/// A matched NoteOn/NoteOff pair produced by [`NotePairer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedNote {
    pub pitch: u8,
    pub velocity: u8,
    pub start_tick: u64,
    pub end_tick: u64,
    pub channel: u8,
    pub track_index: usize,
}

/// Stateful per-track NoteOn/NoteOff matcher using LIFO stacks keyed by `(channel, key)`.
#[derive(Clone, Debug, Default)]
pub struct NotePairer {
    open: BTreeMap<(u8, u8), Vec<(u64, u8)>>,
}

impl NotePairer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a `NoteOn` event.
    ///
    /// Per MIDI convention, `velocity == 0` is treated as `NoteOff` and returns the closed note
    /// if a matching `NoteOn` is open; otherwise records the start and returns `None`.
    pub fn note_on(
        &mut self,
        channel: u8,
        key: u8,
        velocity: u8,
        tick: u64,
        track_index: usize,
    ) -> Option<PairedNote> {
        if velocity == 0 {
            self.note_off(channel, key, tick, track_index)
        } else {
            self.open
                .entry((channel, key))
                .or_default()
                .push((tick, velocity));
            None
        }
    }

    /// Close the most recent open `NoteOn` matching `(channel, key)`.
    ///
    /// Zero-length or backward end ticks are clamped to `start_tick.saturating_add(1)`.
    pub fn note_off(
        &mut self,
        channel: u8,
        key: u8,
        tick: u64,
        track_index: usize,
    ) -> Option<PairedNote> {
        let stack = self.open.get_mut(&(channel, key))?;
        let (start_tick, velocity) = stack.pop()?;
        if stack.is_empty() {
            self.open.remove(&(channel, key));
        }
        Some(PairedNote {
            pitch: key,
            velocity,
            start_tick,
            end_tick: tick.max(start_tick.saturating_add(1)),
            channel,
            track_index,
        })
    }

    /// Total number of currently unclosed `NoteOn` events.
    pub fn open_count(&self) -> usize {
        self.open.values().map(Vec::len).sum()
    }
}

/// Pair all `NoteOn`/`NoteOff` events within a single track's [`RawEvent`] slice.
pub fn pair_track_events(track_index: usize, events: &[RawEvent]) -> Vec<PairedNote> {
    let mut pairer = NotePairer::new();
    let mut notes = Vec::new();
    for ev in events {
        match ev.kind {
            RawKind::NoteOn { channel, key, vel } => {
                if let Some(n) = pairer.note_on(channel, key, vel, ev.abs_tick, track_index) {
                    notes.push(n);
                }
            }
            RawKind::NoteOff { channel, key, .. } => {
                if let Some(n) = pairer.note_off(channel, key, ev.abs_tick, track_index) {
                    notes.push(n);
                }
            }
            _ => {}
        }
    }
    notes
}

// ---------------------------------------------------------------------------
// Raw SMF model & timing validation
// ---------------------------------------------------------------------------

/// SMF header timing representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiTiming {
    Metrical(u16),
    Timecode { fps: u8, subframe: u8 },
}

impl MidiTiming {
    /// Return PPQ for metrical timing, or `default` for SMPTE timecode.
    pub fn ppq_or_default(self, default: u16) -> u16 {
        match self {
            MidiTiming::Metrical(t) => t,
            MidiTiming::Timecode { .. } => default,
        }
    }

    /// Validate that this timing can be encoded into an SMF header.
    pub fn validate(self) -> Result<(), String> {
        match self {
            MidiTiming::Metrical(_) => Ok(()),
            MidiTiming::Timecode { fps, .. } => {
                if matches!(fps, 24 | 25 | 29 | 30) {
                    Ok(())
                } else {
                    Err(format!("Unsupported SMPTE fps: {fps}"))
                }
            }
        }
    }

    #[cfg(feature = "smf")]
    pub fn from_midly(t: midly::Timing) -> Self {
        match t {
            midly::Timing::Metrical(t) => MidiTiming::Metrical(t.as_int()),
            midly::Timing::Timecode(fps, subframe) => MidiTiming::Timecode {
                fps: fps.as_int(),
                subframe,
            },
        }
    }

    #[cfg(feature = "smf")]
    pub fn to_midly(self) -> Result<midly::Timing, String> {
        match self {
            MidiTiming::Metrical(ppq) => {
                let ppq = ppq.max(1);
                Ok(midly::Timing::Metrical(midly::num::u15::from(ppq)))
            }
            MidiTiming::Timecode { fps, subframe } => {
                let fps = midly::Fps::from_int(fps)
                    .ok_or_else(|| format!("Unsupported SMPTE fps: {fps}"))?;
                Ok(midly::Timing::Timecode(fps, subframe))
            }
        }
    }
}

/// Raw preserved SMF track events with absolute tick positions.
#[derive(Clone, Debug)]
pub struct RawTrack {
    pub events: Vec<RawEvent>,
}

/// A single raw SMF event at an absolute tick position.
#[derive(Clone, Debug)]
pub struct RawEvent {
    pub abs_tick: u64,
    pub kind: RawKind,
}

/// Raw SMF event payload preserved for lossless round-trip export.
#[derive(Clone, Debug)]
pub enum RawKind {
    NoteOn {
        channel: u8,
        key: u8,
        vel: u8,
    },
    NoteOff {
        channel: u8,
        key: u8,
        vel: u8,
    },
    PitchBend {
        channel: u8,
        value_14: u16,
    },
    CC {
        channel: u8,
        controller: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    Aftertouch {
        channel: u8,
        key: u8,
        vel: u8,
    },
    ChannelAftertouch {
        channel: u8,
        vel: u8,
    },
    /// Meta event with raw kind byte + payload (for roundtrip of unknown/common metas).
    Meta {
        kind: u8,
        data: Vec<u8>,
    },
    SysEx(Vec<u8>),
    TrackName(String),
    Tempo(u32),
    TimeSignature {
        num: u8,
        den_pow: u8,
        clocks: u8,
        bb: u8,
    },
    EndOfTrack,
    /// Fallback for channel messages not explicitly modeled.
    Other {
        status: u8,
        data1: u8,
        data2: u8,
    },
}

/// Verify every inter-event delta in a raw track fits inside SMF VLQ (`u28`).
pub fn validate_track_deltas(track_index: usize, track: &RawTrack) -> Result<(), String> {
    let mut last = 0u64;
    for ev in &track.events {
        let delta = ev.abs_tick.saturating_sub(last);
        if delta > MAX_VLQ_DELTA {
            return Err(format!(
                "MIDI delta too large for VLQ/u28 in track {} at tick {}: {} (max {})",
                track_index, ev.abs_tick, delta, MAX_VLQ_DELTA
            ));
        }
        last = ev.abs_tick;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// midly-backed SMF read/write helpers
// ---------------------------------------------------------------------------

#[cfg(feature = "smf")]
mod smf_io {
    use super::*;

    /// Parsed SMF content returned by [`parse_smf`].
    #[derive(Clone, Debug)]
    pub struct ParsedSmf {
        pub format: u16,
        pub timing: MidiTiming,
        pub ppq: u16,
        pub tracks_raw: Vec<RawTrack>,
        pub track_names: Vec<String>,
        pub notes: Vec<PairedNote>,
    }

    /// Parse raw SMF bytes into preserved tracks, track names, and paired notes.
    pub fn parse_smf(bytes: &[u8]) -> Result<ParsedSmf, String> {
        let smf = midly::Smf::parse(bytes).map_err(|e| format!("MIDI parse error: {e}"))?;
        let timing = MidiTiming::from_midly(smf.header.timing);
        let ppq = timing.ppq_or_default(480);
        let format = match smf.header.format {
            midly::Format::SingleTrack => 0,
            midly::Format::Parallel => 1,
            midly::Format::Sequential => 2,
        };
        let mut tracks_raw = Vec::with_capacity(smf.tracks.len());
        let mut track_names = vec![String::new(); smf.tracks.len()];
        let mut notes = Vec::new();

        for (track_index, track) in smf.tracks.iter().enumerate() {
            let mut abs: u64 = 0;
            let mut raw = RawTrack { events: Vec::new() };
            let mut pairer = NotePairer::new();
            for ev in track {
                abs = abs.saturating_add(ev.delta.as_int() as u64);
                match ev.kind {
                    midly::TrackEventKind::Midi { channel, message } => {
                        let ch = channel.as_int();
                        match message {
                            midly::MidiMessage::NoteOn { key, vel } => {
                                let k = key.as_int();
                                let v = vel.as_int();
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::NoteOn {
                                        channel: ch,
                                        key: k,
                                        vel: v,
                                    },
                                });
                                if let Some(paired) = pairer.note_on(ch, k, v, abs, track_index) {
                                    notes.push(paired);
                                }
                            }
                            midly::MidiMessage::NoteOff { key, vel } => {
                                let k = key.as_int();
                                let v = vel.as_int();
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::NoteOff {
                                        channel: ch,
                                        key: k,
                                        vel: v,
                                    },
                                });
                                if let Some(paired) = pairer.note_off(ch, k, abs, track_index) {
                                    notes.push(paired);
                                }
                            }
                            midly::MidiMessage::Controller { controller, value } => {
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::CC {
                                        channel: ch,
                                        controller: controller.as_int(),
                                        value: value.as_int(),
                                    },
                                });
                            }
                            midly::MidiMessage::PitchBend { bend } => {
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::PitchBend {
                                        channel: ch,
                                        value_14: bend.0.as_int(),
                                    },
                                });
                            }
                            midly::MidiMessage::Aftertouch { key, vel } => {
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::Aftertouch {
                                        channel: ch,
                                        key: key.as_int(),
                                        vel: vel.as_int(),
                                    },
                                });
                            }
                            midly::MidiMessage::ChannelAftertouch { vel } => {
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::ChannelAftertouch {
                                        channel: ch,
                                        vel: vel.as_int(),
                                    },
                                });
                            }
                            midly::MidiMessage::ProgramChange { program } => {
                                raw.events.push(RawEvent {
                                    abs_tick: abs,
                                    kind: RawKind::ProgramChange {
                                        channel: ch,
                                        program: program.as_int(),
                                    },
                                });
                            }
                        }
                    }
                    midly::TrackEventKind::Meta(meta) => match meta {
                        midly::MetaMessage::TrackName(name) => {
                            let name_str = String::from_utf8_lossy(name).to_string();
                            if track_names
                                .get(track_index)
                                .map(|s| s.is_empty())
                                .unwrap_or(false)
                            {
                                track_names[track_index] = name_str.clone();
                            }
                            raw.events.push(RawEvent {
                                abs_tick: abs,
                                kind: RawKind::TrackName(name_str),
                            });
                        }
                        midly::MetaMessage::Tempo(t) => {
                            raw.events.push(RawEvent {
                                abs_tick: abs,
                                kind: RawKind::Tempo(t.as_int()),
                            });
                        }
                        midly::MetaMessage::TimeSignature(n, d, c, b) => {
                            raw.events.push(RawEvent {
                                abs_tick: abs,
                                kind: RawKind::TimeSignature {
                                    num: n,
                                    den_pow: d,
                                    clocks: c,
                                    bb: b,
                                },
                            });
                        }
                        midly::MetaMessage::EndOfTrack => {
                            raw.events.push(RawEvent {
                                abs_tick: abs,
                                kind: RawKind::EndOfTrack,
                            });
                        }
                        midly::MetaMessage::Unknown(kind, data) => {
                            raw.events.push(RawEvent {
                                abs_tick: abs,
                                kind: RawKind::Meta {
                                    kind,
                                    data: data.to_vec(),
                                },
                            });
                        }
                        _ => {}
                    },
                    midly::TrackEventKind::SysEx(data)
                    | midly::TrackEventKind::Escape(data) => {
                        raw.events.push(RawEvent {
                            abs_tick: abs,
                            kind: RawKind::SysEx(data.to_vec()),
                        });
                    }
                }
            }
            tracks_raw.push(raw);
        }

        notes.sort_by(|a, b| a.start_tick.cmp(&b.start_tick).then(a.pitch.cmp(&b.pitch)));
        Ok(ParsedSmf {
            format,
            timing,
            ppq,
            tracks_raw,
            track_names,
            notes,
        })
    }

    /// Build a MIDI Control Change `TrackEvent` with clamped channel/data bytes.
    pub fn midi_cc(channel: u8, controller: u8, value: u8) -> midly::TrackEvent<'static> {
        midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Midi {
                channel: midly::num::u4::from(channel.min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::Controller {
                    controller: midly::num::u7::from(controller.min(MIDI_MAX_DATA)),
                    value: midly::num::u7::from(value.min(MIDI_MAX_DATA)),
                },
            },
        }
    }

    /// Build a MIDI Pitch Bend `TrackEvent` with clamped channel and 14-bit bend value.
    pub fn midi_pitch_bend(channel: u8, value_14: u16) -> midly::TrackEvent<'static> {
        midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Midi {
                channel: midly::num::u4::from(channel.min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::from(value_14.min(PITCH_BEND_MAX))),
                },
            },
        }
    }

    /// Build the standard RPN 0 (Pitch Bend Sensitivity) write + RPN null close sequence at tick 0.
    pub fn rpn_bend_range_events(
        channel: u8,
        bend_range_semitones: f32,
    ) -> Vec<(u64, midly::TrackEvent<'static>)> {
        let range = if bend_range_semitones.is_finite() {
            bend_range_semitones.round().clamp(0.0, 127.0) as u8
        } else {
            2
        };
        vec![
            (0u64, midi_cc(channel, 101, 0)),
            (0u64, midi_cc(channel, 100, 0)),
            (0u64, midi_cc(channel, 6, range)),
            (0u64, midi_cc(channel, 38, 0)),
            (0u64, midi_cc(channel, 101, 127)),
            (0u64, midi_cc(channel, 100, 127)),
        ]
    }

    /// Convert a preserved [`RawEvent`] into a borrowed `midly::TrackEvent` without heap leaking.
    pub fn raw_to_midly<'a>(ev: &'a RawEvent) -> Option<midly::TrackEvent<'a>> {
        let kind = match &ev.kind {
            RawKind::NoteOn { channel, key, vel } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::NoteOn {
                    key: midly::num::u7::from((*key).min(MIDI_MAX_DATA)),
                    vel: midly::num::u7::from((*vel).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::NoteOff { channel, key, vel } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::NoteOff {
                    key: midly::num::u7::from((*key).min(MIDI_MAX_DATA)),
                    vel: midly::num::u7::from((*vel).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::PitchBend { channel, value_14 } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::from((*value_14).min(PITCH_BEND_MAX))),
                },
            },
            RawKind::CC {
                channel,
                controller,
                value,
            } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::Controller {
                    controller: midly::num::u7::from((*controller).min(MIDI_MAX_DATA)),
                    value: midly::num::u7::from((*value).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::ProgramChange { channel, program } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::ProgramChange {
                    program: midly::num::u7::from((*program).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::Aftertouch { channel, key, vel } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::Aftertouch {
                    key: midly::num::u7::from((*key).min(MIDI_MAX_DATA)),
                    vel: midly::num::u7::from((*vel).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::ChannelAftertouch { channel, vel } => midly::TrackEventKind::Midi {
                channel: midly::num::u4::from((*channel).min(MIDI_MAX_CHANNEL)),
                message: midly::MidiMessage::ChannelAftertouch {
                    vel: midly::num::u7::from((*vel).min(MIDI_MAX_DATA)),
                },
            },
            RawKind::TrackName(name) => {
                midly::TrackEventKind::Meta(midly::MetaMessage::TrackName(name.as_bytes()))
            }
            RawKind::Tempo(t) => midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(
                midly::num::u24::from((*t).min(0x00FF_FFFF)),
            )),
            RawKind::TimeSignature {
                num,
                den_pow,
                clocks,
                bb,
            } => midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(
                *num, *den_pow, *clocks, *bb,
            )),
            RawKind::EndOfTrack => midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
            RawKind::SysEx(data) => midly::TrackEventKind::SysEx(data.as_slice()),
            RawKind::Meta { kind, data } => {
                midly::TrackEventKind::Meta(midly::MetaMessage::Unknown(*kind, data.as_slice()))
            }
            RawKind::Other { .. } => return None,
        };
        Some(midly::TrackEvent {
            delta: 0.into(),
            kind,
        })
    }

    /// Sort absolute-tick events and convert them into SMF delta-time events.
    ///
    /// Fails if any delta exceeds [`MAX_VLQ_DELTA`]. Preserves `EndOfTrack` if `had_end` is true.
    pub fn to_delta<'a>(
        mut abs_events: Vec<(u64, midly::TrackEvent<'a>)>,
        had_end: bool,
    ) -> Result<Vec<midly::TrackEvent<'a>>, String> {
        abs_events.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = Vec::with_capacity(abs_events.len());
        let mut last: u64 = 0;
        for (tick, mut ev) in abs_events {
            let delta = tick.saturating_sub(last);
            if delta > MAX_VLQ_DELTA {
                return Err(format!(
                    "MIDI delta too large for VLQ/u28 at tick {tick}: {delta} (max {MAX_VLQ_DELTA})"
                ));
            }
            ev.delta = midly::num::u28::from(delta as u32);
            last = tick;
            out.push(ev);
        }
        let has_end = out.iter().any(|e| {
            matches!(
                e.kind,
                midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack)
            )
        });
        if !has_end && had_end {
            out.push(midly::TrackEvent {
                delta: 0.into(),
                kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
            });
        }
        Ok(out)
    }

    /// Serialize `midly` tracks into Standard MIDI File bytes.
    pub fn write_smf(
        format: u16,
        timing: MidiTiming,
        tracks: Vec<Vec<midly::TrackEvent<'_>>>,
    ) -> Result<Vec<u8>, String> {
        let timing = timing.to_midly()?;
        let header = midly::Header {
            format: match format {
                0 if tracks.len() <= 1 => midly::Format::SingleTrack,
                2 => midly::Format::Sequential,
                _ => midly::Format::Parallel,
            },
            timing,
        };
        let smf = midly::Smf { header, tracks };
        let mut out = Vec::new();
        smf.write_std(&mut out)
            .map_err(|e| format!("MIDI write error: {e}"))?;
        Ok(out)
    }
}

#[cfg(feature = "smf")]
pub use smf_io::{
    midi_cc, midi_pitch_bend, parse_smf, raw_to_midly, rpn_bend_range_events, to_delta, write_smf,
    ParsedSmf,
};
