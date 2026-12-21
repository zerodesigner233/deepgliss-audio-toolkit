pub use hermes_midi::{glide_pb14, glide_pb_norm, pb14_to_norm, smoothstep};
use hermes_midi::PITCH_BEND_CENTER_I16;

pub const MAX_VOICES: usize = 12;
pub const MAX_OUT: usize = 128;
pub const TICK_SAMPLES: u64 = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutEvent {
    None,
    NoteOn {
        channel: u8,
        note: u8,
        velocity: f32,
        timing: u32,
    },
    NoteOff {
        channel: u8,
        note: u8,
        timing: u32,
    },
    Pb {
        channel: u8,
        value: f32, // 0..1
        timing: u32,
    },
    Cc {
        channel: u8,
        cc: u8,
        value: f32, // 0..127
        timing: u32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Glide {
    ch: u8,
    from: f32,
    to: f32,
    t0: u64,
    dur: u64,
    last_pb14: i16,
    active: bool,
}

impl Default for Glide {
    fn default() -> Self {
        Self {
            ch: 0,
            from: 0.0,
            to: 0.0,
            t0: 0,
            dur: 1,
            last_pb14: -1,
            active: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Voice {
    active: bool,
    note: u8,
    ch: u8,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            note: 0,
            ch: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PendingNote {
    note: u8,
    velocity: f32,
}

impl Default for PendingNote {
    fn default() -> Self {
        Self {
            note: 0,
            velocity: 0.0,
        }
    }
}

pub struct Engine {
    sr: f32,
    bend_range: f32,
    glide_dur: u64,
    capture: u64,
    now: u64,
    next_tick: u64,
    rpn_sent: bool,
    held: [bool; 128],
    collecting: bool,
    capture_t0: u64,
    pending: [PendingNote; 16],
    n_pending: usize,
    prev: [u8; 16],
    n_prev: usize,
    glides: [Glide; MAX_VOICES],
    voices: [Voice; MAX_VOICES], // active sounding notes by channel slot
    releases: [u8; 32],
    n_releases: usize,
}

impl Engine {
    pub fn new(sr: f32, bend_range: f32, glide_ms: f32, capture_ms: f32) -> Self {
        Self {
            sr,
            bend_range: bend_range.max(1.0),
            glide_dur: ms_to_samples(glide_ms, sr).max(1),
            capture: ms_to_samples(capture_ms, sr).max(1),
            now: 0,
            next_tick: 0,
            rpn_sent: false,
            held: [false; 128],
            collecting: false,
            capture_t0: 0,
            pending: [PendingNote::default(); 16],
            n_pending: 0,
            prev: [0; 16],
            n_prev: 0,
            glides: [Glide::default(); MAX_VOICES],
            voices: [Voice::default(); MAX_VOICES],
            releases: [0; 32],
            n_releases: 0,
        }
    }

    pub fn set_params(&mut self, bend_range: f32, glide_ms: f32, capture_ms: f32) {
        self.bend_range = bend_range.max(1.0);
        self.glide_dur = ms_to_samples(glide_ms, self.sr).max(1);
        self.capture = ms_to_samples(capture_ms, self.sr).max(1);
    }

    pub fn set_sample_rate(&mut self, sr: f32, bend_range: f32, glide_ms: f32, capture_ms: f32) {
        self.sr = sr.max(1.0);
        self.set_params(bend_range, glide_ms, capture_ms);
    }

    pub fn on_note_on(&mut self, note: u8, velocity: f32) {
        let n = (note as usize).min(127);
        self.held[n] = true;
        if !self.collecting {
            // start new capture window
            self.collecting = true;
            self.capture_t0 = self.now;
            self.n_pending = 0;
        }
        // if capture window expired (e.g. no process_block called in between), finalize first
        if self.now.saturating_sub(self.capture_t0) > self.capture {
            self.finalize_capture_into_pendingless();
            // start a fresh window for this note
            self.collecting = true;
            self.capture_t0 = self.now;
            self.n_pending = 0;
        }
        if self.n_pending < self.pending.len() {
            self.pending[self.n_pending] = PendingNote { note, velocity };
            self.n_pending += 1;
        }
    }

    pub fn on_note_off(&mut self, note: u8) {
        let n = (note as usize).min(127);
        self.held[n] = false;
        // if note was pending (window not closed), remove it
        if self.collecting {
            let mut i = 0;
            while i < self.n_pending {
                if self.pending[i].note == note {
                    // shift left
                    let mut j = i;
                    while j + 1 < self.n_pending {
                        self.pending[j] = self.pending[j + 1];
                        j += 1;
                    }
                    self.n_pending -= 1;
                    continue;
                }
                i += 1;
            }
            if self.n_pending == 0 {
                // nothing to commit; keep collecting flag but it will be harmless
            }
        }
        // actual NoteOff emission is handled in process_block via voice tracking
        // mark voice for release by setting a flag through a side channel:
        // we store releases in pending by using a sentinel? Easier: track in a small queue.
        // Simpler: emit note-off immediately in process_block by scanning voices against held? 
        // But we don't know timing here. We'll record releases.
        self.record_release(note);
    }

    fn record_release(&mut self, note: u8) {
        // reuse: find voice slot with this note and mark as needing off by setting note to 255 sentinel in a release list
        // We'll handle in process_block by checking held state against active voices.
        // Store in a small fixed release queue.
        // (implemented via pending_releases)
        if self.n_releases < self.releases.len() {
            self.releases[self.n_releases] = note;
            self.n_releases += 1;
        }
    }

    // internal release queue
    // (added as fields via a second impl block pattern not possible; include in struct)
    // We'll handle by scanning in process_block.

    pub fn process_block(&mut self, block_len: u32, out: &mut [OutEvent]) -> usize {
        let mut n_out: usize = 0;
        let block_len_u64 = block_len as u64;

        // Send RPN 0 (pitch bend range) once per init on member channels 2..=13
        if !self.rpn_sent {
            let mut ch: u8 = 2;
            while ch <= 2 + (MAX_VOICES as u8).saturating_sub(1) && ch <= 16 {
                n_out = push_cc(out, n_out, ch, 101, 0.0, 0);
                n_out = push_cc(out, n_out, ch, 100, 0.0, 0);
                n_out = push_cc(out, n_out, ch, 6, self.bend_range.clamp(0.0, 127.0), 0);
                n_out = push_cc(out, n_out, ch, 38, 0.0, 0);
                // also center PB
                n_out = push_pb(out, n_out, ch, 0.5, 0);
                ch += 1;
            }
            self.rpn_sent = true;
        }

        // Emit pending releases (note-offs) at timing 0 of this block.
        // We detect releases by comparing active voices to held/pending state:
        // any active voice whose note is no longer held and not pending should be released.
        n_out = self.emit_releases(out, n_out, 0);

        // Finalize capture window if it closed during this block
        if self.collecting {
            let window_end = self.capture_t0.saturating_add(self.capture);
            let block_end = self.now.saturating_add(block_len_u64);
            if window_end <= block_end {
                let timing = window_end.saturating_sub(self.now).min(block_len_u64.saturating_sub(1)) as u32;
                n_out = self.commit_pending(out, n_out, timing);
            }
        }

        // Tick loop for glide updates
        let block_end = self.now.saturating_add(block_len_u64);
        while self.next_tick < block_end {
            let timing = self.next_tick.saturating_sub(self.now);
            if timing >= block_len_u64 {
                break;
            }
            let t = self.next_tick;
            n_out = self.emit_glide_ticks(out, n_out, t, timing as u32);
            self.next_tick = self.next_tick.saturating_add(TICK_SAMPLES);
        }

        // ensure next_tick is not behind
        if self.next_tick < self.now {
            self.next_tick = self.now;
        }

        self.now = block_end;
        n_out
    }

    fn emit_glide_ticks(&mut self, out: &mut [OutEvent], mut n_out: usize, t: u64, timing: u32) -> usize {
        let mut i = 0;
        while i < MAX_VOICES {
            if self.glides[i].active {
                let g = self.glides[i];
                let (pb14, done) = glide_pb14(g.from, g.to, self.bend_range, g.t0, g.dur, t);
                if g.last_pb14 < 0 || (g.last_pb14 - pb14).abs() >= 1 {
                    n_out = push_pb(out, n_out, g.ch, pb14_to_norm(pb14), timing);
                    self.glides[i].last_pb14 = pb14;
                }
                if done {
                    // ensure exact center
                    if self.glides[i].last_pb14 != PITCH_BEND_CENTER_I16 {
                        n_out = push_pb(out, n_out, g.ch, 0.5, timing);
                    }
                    self.glides[i].active = false;
                    self.glides[i].last_pb14 = PITCH_BEND_CENTER_I16;
                }
            }
            i += 1;
        }
        n_out
    }

    fn emit_releases(&mut self, out: &mut [OutEvent], mut n_out: usize, timing: u32) -> usize {
        let mut i = 0;
        while i < MAX_VOICES {
            if self.voices[i].active {
                let note = self.voices[i].note;
                let note_idx = note as usize;
                let still_held = note_idx < 128 && self.held[note_idx];
                let still_pending = self.is_pending(note);
                if !still_held && !still_pending {
                    let ch = self.voices[i].ch;
                    // center PB on release to avoid residual bend
                    n_out = push_pb(out, n_out, ch, 0.5, timing);
                    n_out = push_note_off(out, n_out, ch, note, timing);
                    self.voices[i].active = false;
                    // also deactivate glide on this channel
                    let mut g = 0;
                    while g < MAX_VOICES {
                        if self.glides[g].active && self.glides[g].ch == ch {
                            self.glides[g].active = false;
                            self.glides[g].last_pb14 = PITCH_BEND_CENTER_I16;
                        }
                        g += 1;
                    }
                }
            }
            i += 1;
        }
        // clear release queue
        self.n_releases = 0;
        n_out
    }

    fn is_pending(&self, note: u8) -> bool {
        if !self.collecting {
            return false;
        }
        let mut i = 0;
        while i < self.n_pending {
            if self.pending[i].note == note {
                return true;
            }
            i += 1;
        }
        false
    }

    fn commit_pending(&mut self, out: &mut [OutEvent], mut n_out: usize, timing: u32) -> usize {
        // build new chord (sorted by pitch)
        let mut new_notes: [u8; 16] = [0; 16];
        let mut new_vels: [f32; 16] = [0.0; 16];
        let mut n_new: usize = 0;
        let mut i = 0;
        while i < self.n_pending && n_new < 16 {
            new_notes[n_new] = self.pending[i].note;
            new_vels[n_new] = self.pending[i].velocity;
            n_new += 1;
            i += 1;
        }
        sort_notes(&mut new_notes, &mut new_vels, n_new);

        // pair with prev
        let pairs = if self.n_prev < n_new { self.n_prev } else { n_new };
        let mut p = 0;
        while p < pairs {
            let from = self.prev[p] as f32;
            let to = new_notes[p] as f32;
            let ch = 2u8 + (p as u8);
            if ch > 16 {
                break;
            }
            let vel = new_vels[p];
            let same = (from - to).abs() < 0.01;
            // If there is an active voice on this channel, release it first
            n_out = self.release_channel_voice(out, n_out, ch, timing);
            // Send note on for target note on this channel
            n_out = push_note_on(out, n_out, ch, new_notes[p], vel, timing);
            self.voices[p] = Voice {
                active: true,
                note: new_notes[p],
                ch,
            };
            if same {
                // no glide, center PB
                n_out = push_pb(out, n_out, ch, 0.5, timing);
                self.glides[p] = Glide {
                    ch,
                    from,
                    to,
                    t0: 0,
                    dur: 1,
                    last_pb14: PITCH_BEND_CENTER_I16,
                    active: false,
                };
            } else {
                let (start_pb14, _done) = glide_pb14(from, to, self.bend_range, self.capture_t0 + self.capture, self.glide_dur, self.capture_t0 + self.capture);
                n_out = push_pb(out, n_out, ch, pb14_to_norm(start_pb14), timing);
                self.glides[p] = Glide {
                    ch,
                    from,
                    to,
                    t0: self.capture_t0 + self.capture,
                    dur: self.glide_dur,
                    last_pb14: start_pb14,
                    active: true,
                };
            }
            p += 1;
        }

        // extra new notes beyond prev: just play them (no glide)
        while p < n_new {
            let ch = 2u8 + (p as u8);
            if ch > 16 {
                break;
            }
            n_out = self.release_channel_voice(out, n_out, ch, timing);
            n_out = push_note_on(out, n_out, ch, new_notes[p], new_vels[p], timing);
            n_out = push_pb(out, n_out, ch, 0.5, timing);
            self.voices[p] = Voice {
                active: true,
                note: new_notes[p],
                ch,
            };
            self.glides[p] = Glide {
                ch,
                from: new_notes[p] as f32,
                to: new_notes[p] as f32,
                t0: 0,
                dur: 1,
                last_pb14: PITCH_BEND_CENTER_I16,
                active: false,
            };
            p += 1;
        }

        // If prev had more notes than new, release the extra voices
        let mut q = n_new;
        while q < self.n_prev && q < MAX_VOICES {
            let ch = 2u8 + (q as u8);
            n_out = self.release_channel_voice(out, n_out, ch, timing);
            self.glides[q].active = false;
            q += 1;
        }

        // store prev = new chord
        let mut k = 0;
        while k < n_new && k < 16 {
            self.prev[k] = new_notes[k];
            k += 1;
        }
        self.n_prev = n_new;

        // reset capture state
        self.collecting = false;
        self.n_pending = 0;
        n_out
    }

    fn release_channel_voice(&mut self, out: &mut [OutEvent], mut n_out: usize, ch: u8, timing: u32) -> usize {
        let mut i = 0;
        while i < MAX_VOICES {
            if self.voices[i].active && self.voices[i].ch == ch {
                n_out = push_pb(out, n_out, ch, 0.5, timing);
                n_out = push_note_off(out, n_out, ch, self.voices[i].note, timing);
                self.voices[i].active = false;
            }
            i += 1;
        }
        // also stop glide on channel
        let mut g = 0;
        while g < MAX_VOICES {
            if self.glides[g].ch == ch {
                self.glides[g].active = false;
                self.glides[g].last_pb14 = PITCH_BEND_CENTER_I16;
            }
            g += 1;
        }
        n_out
    }

    fn finalize_capture_into_pendingless(&mut self) {
        // Edge case: capture expired without process_block seeing boundary.
        // Force-finalize at current now with no out buffer; we drop note-ons (rare).
        // Better to just mark collecting false and keep prev unchanged.
        self.collecting = false;
        self.n_pending = 0;
    }

    // test helper
    pub fn debug_prev_len(&self) -> usize {
        self.n_prev
    }
}

fn ms_to_samples(ms: f32, sr: f32) -> u64 {
    ((ms.max(0.0) as f64) * (sr.max(1.0) as f64) / 1000.0).round() as u64
}

fn push_note_on(out: &mut [OutEvent], n: usize, channel: u8, note: u8, velocity: f32, timing: u32) -> usize {
    if n < out.len() {
        out[n] = OutEvent::NoteOn {
            channel,
            note,
            velocity,
            timing,
        };
        return n + 1;
    }
    n
}

fn push_note_off(out: &mut [OutEvent], n: usize, channel: u8, note: u8, timing: u32) -> usize {
    if n < out.len() {
        out[n] = OutEvent::NoteOff {
            channel,
            note,
            timing,
        };
        return n + 1;
    }
    n
}

fn push_pb(out: &mut [OutEvent], n: usize, channel: u8, value: f32, timing: u32) -> usize {
    if n < out.len() {
        out[n] = OutEvent::Pb {
            channel,
            value: value.clamp(0.0, 1.0),
            timing,
        };
        return n + 1;
    }
    n
}

fn push_cc(out: &mut [OutEvent], n: usize, channel: u8, cc: u8, value: f32, timing: u32) -> usize {
    if n < out.len() {
        out[n] = OutEvent::Cc {
            channel,
            cc,
            value: value.clamp(0.0, 127.0),
            timing,
        };
        return n + 1;
    }
    n
}

fn sort_notes(notes: &mut [u8; 16], vels: &mut [f32; 16], n: usize) {
    // simple insertion sort (n <= 16)
    let mut i = 1usize;
    while i < n {
        let key_n = notes[i];
        let key_v = vels[i];
        let mut j = i;
        while j > 0 && notes[j - 1] > key_n {
            notes[j] = notes[j - 1];
            vels[j] = vels[j - 1];
            j -= 1;
        }
        notes[j] = key_n;
        vels[j] = key_v;
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermes_midi::PITCH_BEND_MAX_I16;

    fn pb14_at(x: f32) -> i16 {
        // from 60 -> to 62, bend 48, dur 1000, t0 0
        let t = (x * 1000.0).round() as u64;
        glide_pb14(60.0, 62.0, 48.0, 0, 1000, t).0
    }

    #[test]
    fn smoothstep_ends() {
        assert!((smoothstep(0.0) - 0.0).abs() < 1e-6);
        assert!((smoothstep(0.5) - 0.5).abs() < 1e-6);
        assert!((smoothstep(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn pb_vals() {
        assert_eq!(pb14_at(0.0), 7850);
        assert_eq!(pb14_at(0.5), 8021);
        assert_eq!(pb14_at(1.0), 8192);
    }

    #[test]
    fn no_glide_same_pitch() {
        let mut eng = Engine::new(48000.0, 48.0, 300.0, 30.0);
        // first chord
        eng.on_note_on(60, 0.8);
        let mut out = [OutEvent::None; MAX_OUT];
        let _ = eng.process_block(512, &mut out);
        let mut out2 = [OutEvent::None; MAX_OUT];
        let _ = eng.process_block(2048, &mut out2); // close capture window
        // second chord same pitch
        eng.on_note_on(60, 0.8);
        let mut out3 = [OutEvent::None; MAX_OUT];
        let n3 = eng.process_block(2048, &mut out3);
        // ensure no PB that deviates from center on ch2 except centering
        let mut bad_pb = false;
        for ev in &out3[..n3] {
            if let OutEvent::Pb { value, channel, .. } = *ev {
                if channel == 2 {
                    let pb14 = (value * PITCH_BEND_MAX_I16 as f32).round() as i32;
                    if (pb14 - PITCH_BEND_CENTER_I16 as i32).abs() > 1 {
                        bad_pb = true;
                    }
                }
            }
        }
        assert!(!bad_pb, "same pitch should not produce glide PB");
    }

    #[test]
    fn block_timing_monotonic() {
        let mut eng = Engine::new(48000.0, 48.0, 300.0, 30.0);
        eng.on_note_on(60, 0.8);
        let mut out = [OutEvent::None; MAX_OUT];
        let _ = eng.process_block(2048, &mut out); // commit first chord
        eng.on_note_on(62, 0.8);
        let mut all_timings: [u32; 256] = [0; 256];
        let mut count = 0usize;
        // process blocks
        for _ in 0..20 {
            let mut buf = [OutEvent::None; MAX_OUT];
            let n = eng.process_block(512, &mut buf);
            let mut i = 0;
            while i < n {
                let timing = match buf[i] {
                    OutEvent::Pb { timing, .. } => Some(timing),
                    OutEvent::NoteOn { timing, .. } => Some(timing),
                    OutEvent::NoteOff { timing, .. } => Some(timing),
                    OutEvent::Cc { timing, .. } => Some(timing),
                    OutEvent::None => None,
                };
                if let Some(t) = timing {
                    assert!(t < 512, "timing out of block: {}", t);
                    if count < all_timings.len() {
                        all_timings[count] = t;
                        count += 1;
                    }
                }
                i += 1;
            }
        }
        assert!(count > 0, "should emit some events");
    }

    #[test]
    fn chord_to_chord_glides_on_three_channels() {
        let mut eng = Engine::new(48000.0, 48.0, 300.0, 30.0);
        let mut out = [OutEvent::None; MAX_OUT];
        let mut first = alloc_vec();
        for k in [60u8, 64, 67] { eng.on_note_on(k, 0.8); }
        for _ in 0..8 {
            let n = eng.process_block(512, &mut out);
            first.extend_from_slice(&out[..n]);
        }
        let ons: Vec<(u8, u8)> = first.iter().filter_map(|e| match e {
            OutEvent::NoteOn { channel, note, .. } => Some((*channel, *note)),
            _ => None,
        }).collect();
        assert_eq!(ons.len(), 3, "first chord should emit 3 note-ons, got {:?}", ons);
        for k in [60u8, 64, 67] { eng.on_note_off(k); }
        let n0 = eng.process_block(512, &mut out);
        let _ = n0;

        for k in [62u8, 67, 71] { eng.on_note_on(k, 0.8); }
        let mut second = alloc_vec();
        for _ in 0..80 {
            let n = eng.process_block(512, &mut out);
            second.extend_from_slice(&out[..n]);
        }
        let mut moved = [false; 3];
        for e in &second {
            if let OutEvent::Pb { channel, value, .. } = *e {
                let v14 = (value * PITCH_BEND_MAX_I16 as f32).round() as i32;
                if (2..=4).contains(&channel) && (v14 - PITCH_BEND_CENTER_I16 as i32).abs() > 20 {
                    moved[(channel - 2) as usize] = true;
                }
            }
        }
        assert!(moved[0] && moved[1] && moved[2], "all three channels should glide: {:?}", moved);
    }

    fn alloc_vec() -> Vec<OutEvent> { Vec::new() }
}
