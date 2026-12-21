#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CurveType {
    Linear,
    EaseIn,
    EaseOut,
    #[default]
    EaseInOut,
    Smoothstep,
}

impl CurveType {
    pub const ALL: [CurveType; 5] = [
        CurveType::Linear,
        CurveType::EaseIn,
        CurveType::EaseOut,
        CurveType::EaseInOut,
        CurveType::Smoothstep,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CurveType::Linear => "Linear",
            CurveType::EaseIn => "Ease In",
            CurveType::EaseOut => "Ease Out",
            CurveType::EaseInOut => "Ease In Out",
            CurveType::Smoothstep => "Smoothstep",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MidiNote {
    pub id: u64,
    pub pitch: u8,
    pub velocity: u8,
    pub start_tick: u64,
    pub end_tick: u64,
    pub channel: u8,        // 0-based
    pub track_index: usize, // source SMF track
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlideNote {
    pub source_note_id: u64,
    pub target_pitch: u8,
    pub duration_ticks: u64,
    pub curve_type: CurveType,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PitchBendPoint {
    pub tick: u64,
    pub channel: u8,   // 0-based
    pub value_14: u16, // 0..16383, 8192 center
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlideConfig {
    pub bend_range_semitones: f32,
    pub step_ticks: u64,
    pub send_rpn: bool,
}

impl Default for SlideConfig {
    fn default() -> Self {
        Self {
            bend_range_semitones: 12.0,
            step_ticks: 24,
            send_rpn: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValidationIssue {
    pub message: String,
}

pub fn curve_value(curve: CurveType, u: f32) -> f32 {
    let u = clamp01(u);
    match curve {
        CurveType::Linear => u,
        CurveType::EaseIn => u * u,
        CurveType::EaseOut => 1.0 - (1.0 - u) * (1.0 - u),
        CurveType::EaseInOut => 3.0 * u * u - 2.0 * u * u * u,
        CurveType::Smoothstep => 6.0 * u.powi(5) - 15.0 * u.powi(4) + 10.0 * u.powi(3),
    }
}

pub fn bend_value_14(
    source_pitch: u8,
    target_pitch: u8,
    bend_range_semitones: f32,
    curve: CurveType,
    u: f32,
) -> u16 {
    let range = if bend_range_semitones.abs() < 0.0001 {
        1.0
    } else {
        bend_range_semitones.abs()
    };
    let delta = (target_pitch as f32 - source_pitch as f32) * curve_value(curve, u);
    let v = 8192.0 + (delta / range) * 8192.0;
    v.round().clamp(0.0, 16383.0) as u16
}

pub fn generate_pitch_bend_points(
    note: &MidiNote,
    slide: &SlideNote,
    cfg: &SlideConfig,
) -> Vec<PitchBendPoint> {
    let mut out = Vec::new();
    let duration = slide.duration_ticks.max(1);
    let step = cfg.step_ticks.max(1);
    let mut t: u64 = 0;
    let mut last: Option<u16> = None;
    while t < duration {
        let u = (t as f32) / (duration as f32);
        let value_14 = bend_value_14(
            note.pitch,
            slide.target_pitch,
            cfg.bend_range_semitones,
            slide.curve_type,
            u,
        );
        if last != Some(value_14) {
            out.push(PitchBendPoint {
                tick: note.start_tick.saturating_add(t),
                channel: note.channel,
                value_14,
            });
            last = Some(value_14);
        }
        t = t.saturating_add(step);
    }
    // ensure end point (target bend) at slide end
    let end_val = bend_value_14(
        note.pitch,
        slide.target_pitch,
        cfg.bend_range_semitones,
        slide.curve_type,
        1.0,
    );
    let end_tick = note.start_tick.saturating_add(duration);
    if out.last().map(|p| p.tick) != Some(end_tick)
        || out.last().map(|p| p.value_14) != Some(end_val)
    {
        out.push(PitchBendPoint {
            tick: end_tick,
            channel: note.channel,
            value_14: end_val,
        });
    }
    // Reset to center only after both slide end and note end to avoid early snap-back while sounding.
    // Keep +1 separation from end_tick to avoid same-tick target/reset collision.
    let recenter_tick = std::cmp::max(end_tick.saturating_add(1), note.end_tick);
    let last_is_center_at_recenter =
        out.last().map(|p| (p.tick, p.value_14)) == Some((recenter_tick, 8192));
    if !last_is_center_at_recenter {
        out.push(PitchBendPoint {
            tick: recenter_tick,
            channel: note.channel,
            value_14: 8192,
        });
    }
    out
}

pub fn validate_slide(
    notes: &[MidiNote],
    note: &MidiNote,
    slide: &SlideNote,
    cfg: &SlideConfig,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    if cfg.bend_range_semitones <= 0.0 {
        issues.push(ValidationIssue {
            message: "Bend range must be > 0".into(),
        });
    }
    if slide.duration_ticks == 0 {
        issues.push(ValidationIssue {
            message: "Slide duration must be > 0".into(),
        });
    }
    if slide.target_pitch > 127 {
        issues.push(ValidationIssue {
            message: "Target pitch out of range".into(),
        });
    }
    let delta = (slide.target_pitch as i16 - note.pitch as i16).abs() as f32;
    if delta > cfg.bend_range_semitones + 0.001 {
        issues.push(ValidationIssue {
            message: format!(
                "Target exceeds bend range (Δ={}st, range={}st)",
                delta, cfg.bend_range_semitones
            ),
        });
    }
    // channel conflict: overlap with slide/PB influence window including recenter point.
    let start = note.start_tick;
    let slide_end = note.start_tick.saturating_add(slide.duration_ticks);
    let recenter_tick = std::cmp::max(slide_end.saturating_add(1), note.end_tick);
    for other in notes {
        if other.id == note.id {
            continue;
        }
        if other.channel != note.channel {
            continue;
        }
        let overlaps = other.start_tick <= recenter_tick && other.end_tick > start;
        if overlaps {
            issues.push(ValidationIssue {
                message: format!(
                    "Channel conflict: note #{} (ch {}) overlaps slide/PB window (to tick {})",
                    other.id,
                    other.channel + 1,
                    recenter_tick
                ),
            });
            break;
        }
    }
    issues
}

pub fn apply_slides(
    notes: &[MidiNote],
    slides: &[SlideNote],
    cfg: &SlideConfig,
) -> (Vec<PitchBendPoint>, Vec<ValidationIssue>) {
    let mut points = Vec::new();
    let mut issues = Vec::new();
    for slide in slides {
        if let Some(note) = notes.iter().find(|n| n.id == slide.source_note_id) {
            let mut v = validate_slide(notes, note, slide, cfg);
            if v.is_empty() {
                points.extend(generate_pitch_bend_points(note, slide, cfg));
            } else {
                issues.append(&mut v);
            }
        } else {
            issues.push(ValidationIssue {
                message: format!("Slide references missing note id {}", slide.source_note_id),
            });
        }
    }
    // Deterministic merge: same (tick, channel) => keep last intended value.
    points.sort_by(|a, b| a.tick.cmp(&b.tick).then(a.channel.cmp(&b.channel)));
    let mut merged: Vec<PitchBendPoint> = Vec::with_capacity(points.len());
    for p in points {
        if let Some(last) = merged.last_mut() {
            if last.tick == p.tick && last.channel == p.channel {
                *last = p; // keep last
                continue;
            }
        }
        merged.push(p);
    }
    (merged, issues)
}

fn clamp01(x: f32) -> f32 {
    if x < 0.0 {
        0.0
    } else if x > 1.0 {
        1.0
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn curve_endpoints() {
        for c in CurveType::ALL {
            assert!((curve_value(c, 0.0) - 0.0).abs() < 1e-6);
            assert!((curve_value(c, 1.0) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn bend_center_and_target() {
        let cfg = SlideConfig {
            bend_range_semitones: 12.0,
            step_ticks: 24,
            send_rpn: false,
        };
        let n = note();
        let s = SlideNote {
            source_note_id: 1,
            target_pitch: 62,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        };
        let pts = generate_pitch_bend_points(&n, &s, &cfg);
        assert_eq!(pts.first().unwrap().value_14, 8192); // start at source (delta 0)
        assert_eq!(
            pts[pts.len() - 2].value_14,
            8192 + ((2.0f32 / 12.0f32) * 8192.0f32).round() as u16
        ); // end at target
        assert_eq!(pts.last().unwrap().value_14, 8192); // reset
                                                        // recenter should not happen before note end
        assert_eq!(
            pts.last().unwrap().tick,
            n.end_tick.max(n.start_tick + s.duration_ticks + 1)
        );
    }

    #[test]
    fn no_early_recenter_when_slide_shorter_than_note() {
        let cfg = SlideConfig {
            bend_range_semitones: 12.0,
            step_ticks: 24,
            send_rpn: false,
        };
        let n = MidiNote {
            id: 1,
            pitch: 60,
            velocity: 100,
            start_tick: 480,
            end_tick: 960,
            channel: 0,
            track_index: 0,
        };
        let s = SlideNote {
            source_note_id: 1,
            target_pitch: 62,
            duration_ticks: 120,
            curve_type: CurveType::Linear,
        }; // ends at 600
        let pts = generate_pitch_bend_points(&n, &s, &cfg);
        let reset = pts.last().unwrap();
        assert_eq!(reset.value_14, 8192);
        assert_eq!(reset.tick, 960, "must not recenter before note ends");
        // target should be reached at slide end
        let end_pt = pts.iter().find(|p| p.tick == 600).unwrap();
        let expected = 8192 + ((2.0f32 / 12.0f32) * 8192.0f32).round() as u16;
        assert_eq!(end_pt.value_14, expected);
    }

    #[test]
    fn merge_same_tick_channel_keeps_last() {
        let n = note();
        let slides = vec![
            SlideNote {
                source_note_id: 1,
                target_pitch: 61,
                duration_ticks: 240,
                curve_type: CurveType::Linear,
            },
            SlideNote {
                source_note_id: 1,
                target_pitch: 62,
                duration_ticks: 240,
                curve_type: CurveType::Linear,
            },
        ];
        let (pts, issues) = apply_slides(&[n], &slides, &SlideConfig::default());
        // both generate points; duplicates on same tick/channel should collapse to one value
        for w in pts.windows(2) {
            assert!(
                !(w[0].tick == w[1].tick && w[0].channel == w[1].channel),
                "duplicate tick/channel remained: {:?}",
                w
            );
        }
        // should still produce a valid reset at end
        assert_eq!(pts.last().unwrap().value_14, 8192);
        // no missing-note issues
        assert!(issues.is_empty(), "unexpected issues: {:?}", issues);
    }

    #[test]
    fn detects_channel_conflict() {
        let n1 = note();
        let n2 = MidiNote {
            id: 2,
            pitch: 67,
            velocity: 100,
            start_tick: 500,
            end_tick: 900,
            channel: 0,
            track_index: 0,
        };
        let s = SlideNote {
            source_note_id: 1,
            target_pitch: 62,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        };
        let issues = validate_slide(&[n1.clone(), n2], &n1, &s, &SlideConfig::default());
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Channel conflict")));
    }

    #[test]
    fn detects_conflict_at_recenter_boundary() {
        // note1 ends at 960, slide ends at 600 -> recenter at 960; note2 starts exactly at 960 on same ch
        let n1 = note();
        let n2 = MidiNote {
            id: 2,
            pitch: 67,
            velocity: 100,
            start_tick: 960,
            end_tick: 1200,
            channel: 0,
            track_index: 0,
        };
        let s = SlideNote {
            source_note_id: 1,
            target_pitch: 62,
            duration_ticks: 120,
            curve_type: CurveType::Linear,
        };
        let issues = validate_slide(&[n1.clone(), n2], &n1, &s, &SlideConfig::default());
        assert!(
            issues
                .iter()
                .any(|i| i.message.contains("Channel conflict")),
            "should flag recenter boundary conflict: {:?}",
            issues
        );
    }

    #[test]
    fn rejects_out_of_range_target() {
        let n = note();
        let s = SlideNote {
            source_note_id: 1,
            target_pitch: 90,
            duration_ticks: 240,
            curve_type: CurveType::Linear,
        };
        let issues = validate_slide(
            &[n.clone()],
            &n,
            &s,
            &SlideConfig {
                bend_range_semitones: 12.0,
                ..SlideConfig::default()
            },
        );
        assert!(issues
            .iter()
            .any(|i| i.message.contains("exceeds bend range")));
    }
}
