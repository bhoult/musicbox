//! Fit a motif to the harmony as a line. Rounding each note separately can
//! turn a scale run into three strikes of the same key, or make a modest
//! skip into a leap. Look ahead to the end of the cell, without drawing
//! any more random numbers or keeping state across bars.

use super::*;

struct Target {
    pitch: i32,
    choices: Vec<i32>,
    /// The first change under a held note and how many steps away it is.
    over: Option<(Harm, u16)>,
}

/// Cost of an interval in semitones. Keep the direction of the figure,
/// especially a step into a cadence. A repeated degree is deliberate in a
/// sung hook, less so in a dance tune where the range often pins a run
/// to its high or low note.
fn motion(written: i32, played: i32, repeat_cost: i32) -> i32 {
    let shape = if played == 0 {
        if written == 0 { repeat_cost } else { 12 }
    } else if written * played < 0 {
        10
    } else {
        0
    };
    let leap = match played.abs() {
        6 => 5,
        n if n > 7 => 5 * (n - 7),
        _ => 0,
    };
    shape + leap + (played - written).abs()
}

/// Cheapest path through the available pitches. Keep just the best way to
/// arrive at each pitch, then trace back from the last note.
fn fit(line: &[Target], repeat_cost: i32) -> Vec<i32> {
    let mut costs = Vec::new();
    let mut back = Vec::with_capacity(line.len());
    for (i, n) in line.iter().enumerate() {
        let held = n.over.map(|(h, _)| h.mask(0));
        let (next, links): (Vec<i32>, Vec<usize>) = n
            .choices
            .iter()
            .map(|&p| {
                let miss = held.is_some_and(|mask| mask & (1 << p.rem_euclid(12)) == 0);
                let local = 3 * (n.pitch - p).abs() + if miss { 12 } else { 0 };
                if i == 0 {
                    return (local, 0);
                }
                let prev = &line[i - 1];
                let step = n.pitch - prev.pitch;
                prev.choices
                    .iter()
                    .enumerate()
                    .map(|(j, &q)| (local + costs[j] + motion(step, p - q, repeat_cost), j))
                    .min()
                    .expect("a pitch for each note")
            })
            .unzip();
        costs = next;
        back.push(links);
    }
    let mut out = vec![0; line.len()];
    let Some(mut k) = costs.iter().enumerate().min_by_key(|&(_, c)| c).map(|(k, _)| k) else { return out };
    for i in (0..line.len()).rev() {
        out[i] = line[i].choices[k];
        k = back[i][k];
    }
    out
}

/// A returning motif in polka, tavern, ska or mariachi. Each genre knows which
/// chord a note belongs to (ska can anticipate the next bar). Keep chord
/// tones on the new chord and passing notes on its scale. Leave unchanged
/// harmony alone, including the deliberate repeats of a brass call.
pub(super) fn refit(
    notes: &[PNote],
    harmony: impl Fn(&PNote) -> (Harm, Harm),
    mode: usize,
    lo: i32,
    hi: i32,
    varied: bool,
) -> Vec<PNote> {
    let mut out = notes.to_vec();
    let mut line = Vec::new();
    for n in &mut out {
        let (from, to) = harmony(n);
        let pitch = n.pitch;
        let choices = if from == to {
            vec![pitch]
        } else {
            let set = if from.pcs().contains(&pitch.rem_euclid(12)) { to.pcs() } else { chord_scale(mode, to) };
            in_range(&set, lo, hi)
        };
        if varied {
            line.push(Target { pitch, choices, over: None });
        } else {
            n.pitch = choices[nearest(&choices, pitch)];
        }
    }
    if varied {
        for (n, p) in out.iter_mut().zip(fit(&line, 0)) {
            n.pitch = p;
        }
    }
    out
}

/// Turn back at the end of a scale or arpeggio instead of getting stuck
/// on the outermost pitch. The old figures stopped at the edge.
pub(super) fn run_note(tones: &[i32], index: isize, varied: bool) -> i32 {
    let top = tones.len() as isize - 1;
    let i = if varied && top > 0 { top - (index.rem_euclid(2 * top) - top).abs() } else { index.clamp(0, top) };
    tones[i as usize]
}

/// A Celtic or tavern part already has pitches in the player's range. Let the short
/// notes move around the beat notes. Keep the landings and the two-bar
/// boundaries so a repeated figure gets the same treatment.
pub(super) fn dance_line(mel: &mut [PNote], chords: &[Harm], mode: usize, bs: u16, beat: u16, lo: i32, hi: i32) {
    for cell in mel.chunk_by_mut(|a, b| a.step / (2 * bs) == b.step / (2 * bs)) {
        let line: Vec<_> = cell
            .iter()
            .map(|n| {
                // In triple meter the third beat takes the second chord.
                let beat_start = n.step / beat * beat;
                let h = chords[(beat_start * 2 / bs) as usize];
                let p = n.pitch;
                let choices = if n.len >= beat {
                    vec![p]
                } else {
                    let set = if n.step.is_multiple_of(beat) { h.pcs() } else { chord_scale(mode, h) };
                    in_range(&set, lo.max(p - 5), hi.min(p + 5))
                };
                Target { pitch: p, choices, over: None }
            })
            .collect();
        for (n, p) in cell.iter_mut().zip(fit(&line, 10)) {
            n.pitch = p;
        }
    }
}

/// One note ready to play, its pitch in semitones above the tonic.
pub(super) struct Played {
    pub index: usize,
    pub note: MNote,
    pub pitch: i32,
    pub chord: Harm,
    pub strong: bool,
}

impl Song {
    /// The tune's bar `pb` against the current bar's chords. Both bars of a
    /// two-bar cell see the same harmony even if the tune began mid-section.
    pub(super) fn melody_bar(&self, tune: &[MNote], pb: u32, by: i32) -> Vec<Played> {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let half = bs / 2;
        let first = pb - pb % 2;
        let mut notes = Vec::new();
        let mut line = Vec::new();
        for (index, &n) in tune.iter().enumerate() {
            let bar = n.step as u32 / bs;
            if !(first..first + 2).contains(&bar) || (!self.opts.varied && bar != pb) {
                continue;
            }
            let Some(i) = (self.sec_bar + bar).checked_sub(pb) else { continue };
            let w = n.step as u32 % bs;
            let k = i * 2 + (w >= half) as u32;
            let chord = self.chord(k);
            let degree = if self.genre == AMBIENT { self.penta(n.deg + by) } else { n.deg + by };
            let strong = (w.is_multiple_of(beat) && w.is_multiple_of(half))
                || (self.opts.varied && w == half && self.chord(k - 1) != chord)
                || (!matches!(self.genre, TECHNO | AMBIENT) && n.len as u32 >= beat);
            let pitch = if self.opts.varied {
                let p = self.semi(degree);
                let set = if strong { chord.pcs() } else { chord_scale(self.mode, chord) };
                let choices = in_range(&set, p - 5, p + 5);
                let len = match self.genre {
                    AMBIENT => 4,
                    TECHNO => (n.len as u32).min(3),
                    _ => n.len as u32,
                };
                let over = (half - w % half..len).step_by(half as usize).find_map(|d| {
                    let next = self.chord(i * 2 + (w + d) / half);
                    (next != chord).then_some((next, d as u16))
                });
                line.push(Target { pitch: p, choices, over });
                p
            } else {
                self.mel_pitch(degree, chord, strong)
            };
            notes.push(Played { index, note: n, pitch, chord, strong });
        }
        if self.opts.varied {
            for ((played, target), p) in notes.iter_mut().zip(&line).zip(fit(&line, 0)) {
                played.pitch = p;
                let n = &mut played.note;
                // When there is no nearby common tone, let a long note
                // breathe at the change instead of holding a clash.
                if let Some((next, distance)) = target.over
                    && n.len as u32 >= beat
                    && !next.pcs().contains(&p.rem_euclid(12))
                {
                    n.len = distance;
                }
                // Lean into the middle of the figure and relax at its end.
                let pos = (n.step as u32 % (2 * bs)) as f32 / (2 * bs) as f32;
                n.vel *= 1.07 - 0.29 * (pos - 0.45).abs();
            }
            notes.retain(|n| n.note.step as u32 / bs == pb);
        }
        notes
    }

    /// A harmony below the actual lead. On a triad, take a fourth below
    /// the root when a third would land outside the chord. Never collapse
    /// two independently rounded voices into a unison.
    pub(super) fn below(&self, lead: i32, c: Harm, strong: bool) -> i32 {
        let set = if strong { c.pcs() } else { chord_scale(self.mode, c) };
        [3, 4, 5, 7, 8, 9, 6, 12]
            .into_iter()
            .map(|d| lead - d)
            .find(|p| set.contains(&p.rem_euclid(12)))
            .unwrap_or(lead - 12)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polka_walks_resolve_by_step_in_the_next_bass_register() {
        for notes in &MODES {
            let scale = in_range(notes, 28, 52);
            for root in 34..46 {
                for target in 34..46 {
                    if root == target {
                        continue;
                    }
                    let walk = polka_walk(&scale, root, target);
                    assert_eq!(walk[0], root);
                    assert!(walk.windows(2).all(|pair| pair[0] != pair[1]));
                    assert!(walk[1..].iter().all(|p| scale.contains(p)));
                    assert!((1..=3).contains(&(walk[3] - target).abs()));
                }
            }
        }
    }

    #[test]
    fn mariachi_rasgueo_releases_each_sweep_by_the_next_attack() {
        let mut song = Song::new(MARIACHI, 4, &mut Synth::new(MARIACHI));
        song.opts.varied = true;
        let mut ev = Vec::new();
        let mut b = Bar { t0: 0.0, step: 4800.0, swing: 0.0, lilt: 0.0, lift: 0, ev: &mut ev };
        let chord = [60, 64, 67, 72, 76];
        song.mariachi_stroke(&mut b, CH_KEYS, 7.0, &chord, 1.0, 0.8, MARIACHI_RASGUEO);
        assert_eq!(ev.len(), 3 * chord.len());
        for (i, sweep) in ev.chunks(chord.len()).enumerate() {
            let end = ev.get((i + 1) * chord.len()).map_or(8 * 4800, |e| e.0);
            for &(start, e) in sweep {
                let Ev::Note { len, .. } = e else { panic!("expected a string") };
                assert!(len > 0.0 && start + (len * SR).round() as u64 <= end + 1);
            }
        }
    }

    #[test]
    fn runs_turn_at_both_edges_and_calls_keep_their_repeats() {
        let tones = [0, 2, 4];
        let line: Vec<_> = (-2..=5).map(|i| run_note(&tones, i, true)).collect();
        assert_eq!(line, [4, 2, 0, 2, 4, 2, 0, 2]);
        let chords = harms("I IV");
        let call = [0, 0, 4, 7].map(|pitch| PNote { step: 0, len: 2, pitch, vel: 0.8, grace: 0 });
        let fit = refit(&call, |_| (chords[0], chords[1]), IONIAN, -3, 14, true);
        assert_eq!(fit[0].pitch, fit[1].pitch);
        assert!(fit[1].pitch < fit[2].pitch && fit[2].pitch < fit[3].pitch);
        assert!(fit.iter().all(|n| chords[1].pcs().contains(&n.pitch.rem_euclid(12))));
    }

    #[test]
    fn tavern_answers_fit_the_cadence_in_both_jigs() {
        let mut r = Rng::new(73);
        for (kind, bar_steps) in [(T_JIG, 12), (T_SLIP, 18)] {
            let t = Tavern { kind, bar_steps, beat_steps: 6, ..Tavern::default() };
            let chords = halves("I IV I V I IV V I");
            let bs = bar_steps as u16;
            let mut heard = false;
            for _ in 0..20 {
                let (_, answers) = tavern_tune(&mut r, &t, &chords, IONIAN, -3, 12, true);
                for n in answers {
                    heard = true;
                    assert!(matches!(n.step / bs, 3 | 7));
                    assert!(n.step % bs >= 6 && n.step % bs + n.len <= bs);
                }
            }
            assert!(heard);
        }
    }

    #[test]
    fn first_wave_chops_follow_the_shuffle_and_release_before_a_double() {
        let mut s = Synth::new(SKA);
        let mut song = Song::new(SKA, 2, &mut s);
        song.opts.varied = true;
        song.sk.two_tone = false;
        song.sk.third = false;
        song.sk.shuffle = 0.25;
        song.human = 0.0;
        s.ch[CH_KEYS].patch.a = 0.001;
        let mut ev = Vec::new();
        let mut b = Bar { t0: 0.0, step: 6000.0, swing: 0.0, lilt: 0.0, lift: 0, ev: &mut ev };
        let c = [harms("I")[0]; 3];
        song.ska_offbeats(&s, &mut b, CH_KEYS, c, (55, 70), &[], 0.8, 1.2, 1, 0.0, false);
        let first = b.at(2.0, song.ska_late(&b, 2.0));
        let answer = b.at(3.0, song.ska_late(&b, 3.0));
        assert_eq!(ev[0].0, first);
        assert!(ev.iter().any(|&(t, _)| t == answer));
        let Ev::Note { len, .. } = ev[0].1 else { panic!("expected a chop") };
        assert!(first + ((len * SR) as u64) < answer);
    }

    #[test]
    fn moving_lines_keep_their_shape_and_chord_tones() {
        let mut song = Song::new(SYNTHWAVE, 42, &mut Synth::new(SYNTHWAVE));
        let mut r = Rng::new(405);
        let (mut moving, mut flattened, mut fitted) = (0, 0, 0);
        let (mut old_leaps, mut new_leaps) = (0, 0);
        for mode in 0..MODES.len() {
            song.mode = mode;
            for &row in pool(SYNTHWAVE, mode) {
                song.prog = halves(row);
                let tune = make_melody(&mut r, 0.55, -2, 9);
                for bar in 0..16 {
                    song.sec_bar = bar;
                    song.opts.varied = false;
                    let old = song.melody_bar(&tune, bar, 0);
                    song.opts.varied = true;
                    let new = song.melody_bar(&tune, bar, 0);
                    assert_eq!(old.len(), new.len());
                    for n in &new {
                        let set = if n.strong { n.chord.pcs() } else { chord_scale(mode, n.chord) };
                        assert!(set.contains(&n.pitch.rem_euclid(12)));
                        let lower = song.below(n.pitch, n.chord, n.strong);
                        assert!(set.contains(&lower.rem_euclid(12)) && n.pitch - lower >= 3);
                    }
                    for (a, b) in old.windows(2).zip(new.windows(2)) {
                        if a[0].note.deg != a[1].note.deg {
                            moving += 1;
                            flattened += (a[0].pitch == a[1].pitch) as usize;
                            fitted += (b[0].pitch == b[1].pitch) as usize;
                        }
                        old_leaps += ((a[0].pitch - a[1].pitch).abs() > 7) as usize;
                        new_leaps += ((b[0].pitch - b[1].pitch).abs() > 7) as usize;
                    }
                }
            }
        }
        println!(
            "{moving} moving intervals: {flattened} -> {fitted} collapsed, leaps above a fifth: {old_leaps} -> {new_leaps}"
        );
        assert!(fitted * 2 < flattened);
        assert!(new_leaps < old_leaps);
    }

    #[test]
    fn a_held_note_can_anticipate_the_next_chord() {
        let mut song = Song::new(SYNTHWAVE, 1, &mut Synth::new(SYNTHWAVE));
        song.mode = IONIAN;
        song.prog = halves("I+V");
        song.opts.varied = true;
        // E would become a non-chord tone. G belongs to both.
        let tune = [MNote { step: 4, len: 10, deg: 2, vel: 0.9 }];
        let held = song.melody_bar(&tune, 0, 0);
        assert_eq!((held[0].pitch, held[0].note.len), (7, 10));
        song.prog = halves("I+ii");
        assert_eq!(song.melody_bar(&tune, 0, 0)[0].note.len, 4);
    }

    #[test]
    fn pads_fit_the_meter_and_only_common_tones_overlap() {
        let mut song = Song::new(CLASSICAL, 1, &mut Synth::new(CLASSICAL));
        song.opts.varied = true;
        song.root = 0;
        song.sy.bar_steps = 12;
        song.plan[0].bars = 2;
        song.prog = halves("I+V V");
        let mut ev = Vec::new();
        let mut b = Bar { t0: 0.0, step: 1000.0, swing: 0.0, lilt: 0.0, lift: 0, ev: &mut ev };
        song.pads(&mut b, CH_PAD, 53, 77, 0.7, false, 1.0);
        assert_eq!(ev.len(), 6);
        for (at, event) in ev {
            let Ev::Note { note, len, .. } = event else { panic!("expected a pad") };
            let steps = (len * SR / 1000.0).round() as u32;
            match at {
                0 => assert_eq!(steps, if note as i32 % 12 == 7 { 7 } else { 6 }),
                6000 => assert_eq!(steps, 18),
                _ => panic!("chord off the half bar"),
            }
        }
    }
}
