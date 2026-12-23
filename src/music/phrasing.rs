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

/// Idiomatic one-bar rhythmic cells (16th-step attack positions) by meter
/// (`bs`, `beat`), melodic kind, and density. Choosing from musical figures
/// instead of rolling every 16th independently gives phrases rhythmic unity
/// and avoids stray 16th-note jitter.
fn bar_rhythm(r: &mut Rng, bs: u32, beat: u32, density: f32, kind: u8) -> Vec<u32> {
    let pool: &[&[u32]] = match (bs, beat, kind) {
        (16, 4, TU_LONG) => &[&[0, 8], &[0, 6, 10], &[0, 6, 12], &[2, 8], &[0, 4, 10], &[0, 10]],
        (16, 4, TU_CLASSIC) if density >= 0.5 => &[
            &[0, 4, 6, 8, 10, 12],
            &[0, 2, 4, 6, 8, 12],
            &[0, 6, 8, 10, 12, 14],
            &[0, 4, 8, 10, 12, 14],
            &[0, 2, 4, 8, 10, 12],
            &[0, 3, 4, 6, 8, 12],
        ],
        (16, 4, TU_CLASSIC) => {
            &[&[0, 4, 8, 12], &[0, 6, 8, 12], &[0, 4, 6, 8, 12], &[0, 4, 8, 10, 12], &[0, 2, 4, 8, 12]]
        }
        (16, 4, TU_HOOK) => &[
            &[0, 3, 6, 10],
            &[0, 2, 6, 8, 12],
            &[0, 3, 6, 8, 12],
            &[0, 4, 6, 10, 12],
            &[2, 6, 8, 10],
            &[0, 3, 6, 10, 14],
        ],
        (16, 4, _) if density < 0.36 => {
            &[&[0, 6, 10], &[0, 4, 10], &[2, 6, 10], &[0, 6, 8, 12], &[0, 3, 6, 10], &[4, 8, 12]]
        }
        (16, 4, _) if density >= 0.55 => &[
            &[0, 3, 6, 8, 10, 14],
            &[0, 2, 4, 7, 10, 12],
            &[0, 2, 6, 8, 10, 12],
            &[0, 4, 6, 8, 11, 14],
            &[2, 4, 6, 8, 10, 14],
            &[0, 3, 6, 8, 12, 14],
        ],
        (16, 4, _) => &[
            &[0, 3, 6, 8, 10],
            &[0, 2, 4, 7, 10],
            &[2, 4, 6, 8, 12],
            &[0, 4, 6, 8, 12],
            &[0, 3, 6, 10],
            &[0, 4, 7, 10, 12],
            &[0, 2, 6, 8, 12],
        ],
        (12, 4, TU_LONG) => &[&[0, 6], &[0, 8], &[0, 4, 8], &[2, 8]],
        (12, 4, _) => &[&[0, 4, 6, 8], &[0, 6, 8, 10], &[0, 4, 8], &[0, 2, 4, 8], &[0, 2, 4, 6, 8], &[0, 6, 8]],
        (12, 6, TU_LONG) => &[&[0, 6], &[0, 4, 6], &[0, 6, 10]],
        (12, 6, _) => &[&[0, 4, 6, 10], &[0, 2, 4, 6, 10], &[0, 6, 8, 10], &[0, 4, 6], &[0, 2, 4, 6]],
        (24, 6, TU_LONG) => &[&[0, 12], &[0, 6, 12], &[0, 10, 12, 18]],
        (24, 6, _) => &[
            &[0, 4, 6, 10, 12, 18],
            &[0, 6, 10, 12, 16, 18],
            &[0, 4, 6, 12, 16, 18],
            &[2, 6, 10, 12, 18],
            &[0, 6, 12, 16, 20],
        ],
        (8, 4, _) => &[&[0, 2, 4, 6], &[0, 3, 4, 6], &[0, 2, 4], &[0, 4, 6]],
        _ => {
            let mut v = Vec::new();
            for st in (0..bs).step_by(2) {
                if st == 0 || r.chance((density * 1.1).clamp(0.25, 0.8)) {
                    v.push(st);
                }
            }
            return v;
        }
    };
    let mut on = r.pick(pool).to_vec();
    // Subtle rhythmic variation: occasionally drop one weak note or add a pickup.
    if on.len() > 3 && r.chance(0.25) {
        let k = 1 + r.below(on.len() - 1);
        on.remove(k);
    } else if bs >= 12 && kind != TU_LONG && r.chance(0.2) {
        let pickup = bs - 2;
        if !on.contains(&pickup) && on.last().is_none_or(|&s| s + 2 <= pickup) {
            on.push(pickup);
        }
    }
    on
}

/// Nearest multiple of 7 (tonic) to `deg` within `[lo, hi]`.
fn tonic_in(deg: i32, lo: i32, hi: i32) -> i32 {
    let mut t = (deg as f32 / 7.0).round() as i32 * 7;
    if t > hi {
        t -= 7;
    }
    if t < lo {
        t += 7;
    }
    t.clamp(lo, hi)
}

/// A motif cell of `bars` bars (1 or 2) with a musical rhythm and an explicit
/// melodic contour arch between `start_deg`, `peak_deg` (at `peak_at` of the
/// cell), and `end_deg`. When `cadence` is true, the last note lands long on
/// `end_deg` approached by step from the penultimate note.
#[allow(clippy::too_many_arguments)]
pub(super) fn arch_cell(
    r: &mut Rng,
    bars: u32,
    bs: u32,
    beat: u32,
    density: f32,
    lo: i32,
    hi: i32,
    cadence: bool,
    kind: u8,
    start_deg: i32,
    peak_deg: i32,
    end_deg: i32,
) -> Vec<MNote> {
    let steps = bars * bs;
    let mut on = bar_rhythm(r, bs, beat, density, kind);
    if bars == 2 {
        let bar2 = if cadence {
            // Cadence bar: brief lead-in, then the long resolution on the half bar.
            let half = bs / 2;
            let mut b2: Vec<u32> = on.iter().copied().filter(|&s| s < half).collect();
            if b2.is_empty() {
                b2.push(0);
            }
            // Keep at most 3 lead-in notes so the cadence feels poised.
            if b2.len() > 3 {
                b2.truncate(3);
            }
            b2.push(half);
            b2
        } else if r.chance(0.55) {
            // Rhythmic echo of bar 1 with a calmer ending.
            let mut b2 = on.clone();
            if b2.len() > 3 {
                b2.pop();
            }
            b2
        } else {
            bar_rhythm(r, bs, beat, density * 0.9, kind)
        };
        on.extend(bar2.into_iter().map(|s| bs + s));
    }
    if kind == TU_SONG && !cadence && on.len() > 2 {
        on.retain(|&s| s + beat < steps);
    }
    if cadence {
        let end = steps.saturating_sub(bs / 2);
        on.retain(|&s| s < end);
        on.push(end.max(on.last().map_or(0, |&s| s + 1)));
    }
    if on.is_empty() {
        on.push(0);
    }
    let n = on.len();
    let peak_pos = r.range(0.45, 0.72);
    let mut deg = start_deg.clamp(lo, hi);
    let mut last_iv = 0i32;
    let mut notes = Vec::with_capacity(n);
    for (k, &st) in on.iter().enumerate() {
        if k > 0 {
            let pos = st as f32 / steps.max(1) as f32;
            let goal = if pos <= peak_pos {
                let t = (pos / peak_pos.max(0.05)).clamp(0.0, 1.0);
                start_deg as f32 + (peak_deg - start_deg) as f32 * t
            } else {
                let t = ((pos - peak_pos) / (1.0 - peak_pos).max(0.05)).clamp(0.0, 1.0);
                peak_deg as f32 + (end_deg - peak_deg) as f32 * t
            };
            let diff = goal.round() as i32 - deg;
            let mut iv = if k + 1 == n && cadence {
                end_deg.clamp(lo, hi) - deg
            } else if k + 2 == n && cadence {
                // Stepwise approach into the final cadence note (from 1 or 2 above/below).
                let target = end_deg.clamp(lo, hi);
                let approach = if deg >= target { target + 1 } else { target - 1 };
                let approach = if approach == target || approach < lo || approach > hi {
                    if target + 1 <= hi { target + 1 } else { target - 1 }
                } else {
                    approach
                };
                (approach - deg).clamp(-3, 3)
            } else if last_iv.abs() >= 3 {
                // Recover from a leap by a gentle step in the opposite direction.
                -last_iv.signum() * r.pick(&[1, 1, 2])
            } else if diff == 0 {
                r.pick(&[0, 1, -1, 1, -1])
            } else {
                let step = match diff.abs() {
                    1 => 1,
                    2 => r.pick(&[1, 2, 2]),
                    _ => r.pick(&[1, 2, 2, 3]),
                };
                diff.signum() * step
            };
            if deg + iv > hi || deg + iv < lo {
                iv = -iv.signum();
            }
            deg = (deg + iv).clamp(lo, hi);
            last_iv = iv;
        }
        let next = on.get(k + 1).copied().unwrap_or(steps);
        let mut len = (next - st).max(1);
        if len > 2 && kind != TU_LONG && !(cadence && k + 1 == n) && r.chance(0.22) {
            len = (len * 3 / 4).max(1);
        }
        let w = st % bs;
        let met = if w == 0 {
            1.0
        } else if w.is_multiple_of(beat) {
            0.85
        } else if w.is_multiple_of(2) {
            0.55
        } else {
            0.35
        };
        let vel = (0.70 + 0.25 * met + r.range(-0.05, 0.05)).clamp(0.45, 1.0);
        notes.push(MNote { step: st as u16, len: len as u16, deg, vel });
    }
    if cadence && let Some(last) = notes.last_mut() {
        let target = end_deg.clamp(lo, hi);
        last.deg = target;
        last.len = (steps - last.step as u32).max(1) as u16;
        // Guarantee the penultimate note approaches the cadence smoothly by step.
        if notes.len() >= 2 {
            let pen = notes.len() - 2;
            let d = notes[pen].deg - target;
            if d == 0 || d.abs() > 2 {
                let step_dir = if d >= 0 { 1 } else { -1 };
                let p = if (lo..=hi).contains(&(target + step_dir)) {
                    target + step_dir
                } else {
                    (target - step_dir).clamp(lo, hi)
                };
                notes[pen].deg = p;
            }
        }
    }
    notes
}

/// An eight-bar period with motivic coherence and a clear phrase arch:
/// `A` (statement), `A'` (sequenced answer to half cadence), `B` (climax
/// development), `C` (consequent resolving by step to the tonic).
pub(super) fn arch_melody(r: &mut Rng, bs: u32, beat: u32, density: f32, lo: i32, hi: i32, kind: u8) -> Vec<MNote> {
    let mid = (lo + hi) / 2;
    let home = tonic_in(mid, lo, hi);
    let half_cad = if home + 4 <= hi { home + 4 } else { (home - 3).clamp(lo, hi) };
    let start = r.pick(&[home, home + 2, home + 4]).clamp(lo, hi);
    let peak_a = (start + r.pick(&[2, 3, 4])).min(hi - 1).max(lo + 1);
    let peak_b = (hi - r.pick(&[0, 1])).max(peak_a);
    let cell = |r: &mut Rng, d: f32, cad: bool, s: i32, p: i32, e: i32| {
        arch_cell(r, 2, bs, beat, d, lo, hi, cad, kind, s, p, e)
    };
    let cells: Vec<Vec<MNote>> = match kind {
        TU_CLASSIC => {
            let a = cell(r, density, false, start, peak_a, (start + 2).clamp(lo, hi));
            let half = cell(r, density * 0.85, true, a.last().map_or(start, |n| n.deg), peak_a + 1, half_cad);
            let close = cell(r, density * 0.85, true, a.last().map_or(start, |n| n.deg), peak_b, home);
            vec![a.clone(), half, a, close]
        }
        TU_HOOK => return arch_hook(r, bs, beat, density, lo, hi),
        _ => {
            let end_a = r.pick(&[home + 2, home + 4, home + 1]).clamp(lo, hi);
            let a = cell(r, density, false, start, peak_a, end_a);
            let shift = r.pick(&[1, 2, -1, -2]);
            let mut a2 = moved(&a, shift, lo, hi);
            // Shape A's ending toward an open half-cadence landing.
            if let Some(last) = a2.last_mut() {
                last.deg = half_cad;
            }
            if a2.len() >= 2 {
                let pen = a2.len() - 2;
                let dir = if a2[pen].deg >= half_cad { 1 } else { -1 };
                a2[pen].deg = (half_cad + dir).clamp(lo, hi);
            }
            let b_start = (half_cad + r.pick(&[0, 1, -1])).clamp(lo, hi);
            let b_end = (home + r.pick(&[2, 3, 4])).clamp(lo, hi);
            let db = (density * r.range(0.85, 1.2)).min(0.95);
            let b = cell(r, db, false, b_start, peak_b, b_end);
            let c_start = b.last().map_or(b_end, |n| n.deg);
            let c = cell(r, density * 0.82, true, c_start, (c_start + 1).min(hi), home);
            vec![a, a2, b, c]
        }
    };
    let mut v = Vec::new();
    for (k, c) in cells.iter().enumerate() {
        v.extend(c.iter().map(|n| MNote { step: n.step + (2 * bs * k as u32) as u16, ..*n }));
    }
    v
}

/// An eight-bar melodic hook built from a tight 1-bar rhythmic motif with
/// call-and-response contour variation and a clean final resolution.
pub(super) fn arch_hook(r: &mut Rng, bs: u32, beat: u32, density: f32, lo: i32, hi: i32) -> Vec<MNote> {
    let home = tonic_in((lo + hi) / 2, lo, hi);
    let start = r.pick(&[home, home + 2, home + 4]).clamp(lo, hi);
    let peak = (start + r.pick(&[2, 3])).min(hi);
    let h = arch_cell(r, 1, bs, beat, density, lo, hi, false, TU_HOOK, start, peak, (start + 1).clamp(lo, hi));
    let by = r.pick(&[1, -1, 2, -2]);
    let mut ans = moved(&h, by, lo, hi);
    if let Some(last) = ans.last_mut() {
        last.deg = (home + 4).clamp(lo, hi);
    }
    let mut end = h.clone();
    for n in end.iter_mut().rev().take(2) {
        n.deg = (n.deg + r.pick(&[-1, 1, 2])).clamp(lo, hi);
    }
    let mut close = h.clone();
    if let Some(last) = close.last_mut() {
        last.deg = home;
        last.len = (bs - last.step as u32).max(1) as u16;
    }
    if close.len() >= 2 {
        let pen = close.len() - 2;
        close[pen].deg = if close[pen].deg >= home { (home + 1).min(hi) } else { (home - 1).max(lo) };
    }
    let bars = [&h, &ans, &h, &end, &h, &ans, &h, &close];
    let mut v = Vec::new();
    for (k, bar) in bars.iter().enumerate() {
        v.extend(bar.iter().map(|n| MNote { step: n.step + (bs * k as u32) as u16, ..*n }));
    }
    v
}

/// A sixteen-bar song melody (two balanced eight-bar periods) for synthwave,
/// lo-fi and ambient: `A A' B half | A2 A_climax D full`.
pub(super) fn arch_melody_16(r: &mut Rng, density: f32, lo: i32, hi: i32, kind: u8) -> Vec<MNote> {
    let mid = (lo + hi) / 2;
    let home = tonic_in(mid, lo, hi);
    let half_cad = if home + 4 <= hi { home + 4 } else { (home - 3).clamp(lo, hi) };
    let start = r.pick(&[home, home + 2, home + 4]).clamp(lo, hi);
    let peak1 = (start + r.pick(&[2, 3, 4])).min(hi - 1).max(lo + 1);
    let peak2 = hi.max(peak1);
    let cell =
        |r: &mut Rng, d: f32, cad: bool, s: i32, p: i32, e: i32| arch_cell(r, 2, 16, 4, d, lo, hi, cad, kind, s, p, e);
    let a = cell(r, density, false, start, peak1, (home + 2).clamp(lo, hi));
    let mut a2 = moved(&a, r.pick(&[1, 2, -1]), lo, hi);
    if let Some(n) = a2.last_mut() {
        n.deg = (n.deg + r.pick(&[-1, 1, 2])).clamp(lo, hi);
    }
    let db = (density * r.range(0.85, 1.2)).min(0.95);
    let b = cell(r, db, false, a2.last().map_or(start, |n| n.deg), peak1 + 1, (half_cad + 1).min(hi));
    let c = cell(r, density * 0.8, true, b.last().map_or(half_cad, |n| n.deg), (half_cad + 2).min(hi), half_cad);
    // Second period: motif returns, pushes to the song's highest climax, then resolves home.
    let a3 = moved(&a, r.pick(&[0, 1, 2]), lo, hi);
    let climax =
        cell(r, (density * 1.1).min(0.95), false, a3.last().map_or(peak1, |n| n.deg), peak2, (peak2 - 2).max(lo));
    let d = cell(
        r,
        density * 0.9,
        false,
        climax.last().map_or(peak1, |n| n.deg),
        (peak1 + 1).min(hi),
        (home + 2).clamp(lo, hi),
    );
    let e = cell(r, density * 0.78, true, d.last().map_or(home + 2, |n| n.deg), (home + 3).min(hi), home);
    let mut v = Vec::new();
    for (k, c) in [&a, &a2, &b, &c, &a3, &climax, &d, &e].iter().enumerate() {
        v.extend(c.iter().map(|n| MNote { step: n.step + 32 * k as u16, ..*n }));
    }
    v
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

    #[test]
    fn arch_melodies_stay_in_range_and_approach_cadences_by_step() {
        let mut r = Rng::new(2026);
        for &(bs, beat) in &[(16u32, 4u32), (12, 4), (12, 6), (24, 6), (8, 4)] {
            for kind in [TU_SONG, TU_CLASSIC, TU_LONG, TU_HOOK] {
                let (lo, hi) = (-2, 9);
                for _ in 0..8 {
                    let mel = arch_melody(&mut r, bs, beat, 0.5, lo, hi, kind);
                    assert!(!mel.is_empty());
                    for w in mel.windows(2) {
                        assert!(w[0].step < w[1].step, "strictly ordered");
                        assert!(w[0].step + w[0].len <= w[1].step, "no self-overlap");
                    }
                    for n in &mel {
                        assert!((lo..=hi).contains(&n.deg), "in range: {}", n.deg);
                        assert!((n.step + n.len) as u32 <= 8 * bs, "within 8 bars");
                        assert!((0.1..=1.0).contains(&n.vel));
                    }
                    if mel.len() >= 2 {
                        let last = mel[mel.len() - 1];
                        let pen = mel[mel.len() - 2];
                        let d = (last.deg - pen.deg).abs();
                        assert!((1..=2).contains(&d), "stepwise cadence approach: {} -> {}", pen.deg, last.deg);
                    }
                }
            }
        }
        let m16 = arch_melody_16(&mut r, 0.5, -2, 9, TU_SONG);
        assert!(m16.len() >= 16 && m16.last().is_some_and(|n| n.step + n.len <= 256));
    }

    #[test]
    fn smooth_voicing_leads_across_mixed_chord_sizes() {
        // Moving from a C major triad to an Fmaj7 and G9: smooth mode keeps
        // voice motion compact instead of jumping to a distant inversion.
        let c_maj = [0, 4, 7];
        let f_maj7 = [5, 9, 0, 4];
        let g9 = [7, 11, 2, 5, 9];
        let start = voicing_pcs(&c_maj, 52, 76, &[], false, true);
        let next = voicing_pcs(&f_maj7, 52, 76, &start, false, true);
        let third = voicing_pcs(&g9, 52, 76, &next, false, true);
        let top_jump_1 = (next.last().unwrap() - start.last().unwrap()).abs();
        let top_jump_2 = (third.last().unwrap() - next.last().unwrap()).abs();
        assert!(top_jump_1 <= 4, "smooth triad->maj7 top voice jump: {start:?} -> {next:?}");
        assert!(top_jump_2 <= 5, "smooth maj7->9th top voice jump: {next:?} -> {third:?}");
    }

    #[test]
    fn varied_strums_damp_before_the_next_attack() {
        let mut s = Synth::new(CORPORATE);
        let mut song = Song::with(CORPORATE, 7, &mut s, Opts { varied: true, ..Opts::default() });
        song.human = 0.0;
        let st = Style { comp: CP_STRUM, bs: 16, beat: 4, ..*song.style() };
        song.sy.bar_steps = 16;
        song.sy.beat_steps = 4;
        let mut ev = Vec::new();
        let mut b = Bar { t0: 0.0, step: 4800.0, swing: 0.0, lilt: 0.0, lift: 0, ev: &mut ev };
        let sec = Sec { kind: MAIN, bars: 8, mask: L_KEYS, energy: 0.8 };
        song.sy_comp(&mut b, &st, sec, true, PA_CHORUS);
        // Group events by strum step (notes within 100 ms roll belong to one strum).
        let mut attacks: Vec<(u64, u64)> = Vec::new();
        for &(t, e) in &ev {
            let Ev::Note { len, .. } = e else { continue };
            let end = t + (len * SR).round() as u64;
            if let Some(last) = attacks.last_mut()
                && t.saturating_sub(last.0) < 4000
            {
                last.1 = last.1.max(end);
            } else {
                attacks.push((t, end));
            }
        }
        assert!(attacks.len() >= 4, "expected multiple strums");
        for w in attacks.windows(2) {
            assert!(w[0].1 <= w[1].0 + 480, "strum should damp before next strum: {:?} vs {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn varied_solos_target_chord_tones_and_breathe() {
        let mut s = Synth::new(ROCK);
        let mut song = Song::with(ROCK, 19, &mut s, Opts { varied: true, ..Opts::default() });
        let st = *song.style();
        let sec = Sec { kind: MAIN, bars: 8, mask: L_LEAD, energy: 0.85 };
        let (mut strong_total, mut strong_ct, mut busy_steps) = (0usize, 0usize, 0usize);
        for bar in 0..8 {
            song.sec_bar = bar;
            let mut ev = Vec::new();
            let mut b = Bar { t0: 0.0, step: 4800.0, swing: 0.0, lilt: 0.0, lift: 0, ev: &mut ev };
            song.sy_solo(&mut b, &st, sec);
            for &(t, e) in &ev {
                let Ev::Note { note, len, .. } = e else { continue };
                let step = (t as f64 / 4800.0).round() as u32;
                let dur = (len * SR / 4800.0).round() as usize;
                busy_steps += dur.max(1);
                if step.is_multiple_of(song.beat_steps()) {
                    let c = song.chord(bar * 2 + (step >= song.bar_steps() / 2) as u32);
                    strong_total += 1;
                    if song.pcs(c).contains(&((note as i32).rem_euclid(12))) {
                        strong_ct += 1;
                    }
                }
            }
        }
        assert!(
            strong_total >= 8 && strong_ct == strong_total,
            "strong solo notes on chord tones: {strong_ct}/{strong_total}"
        );
        assert!(busy_steps < (8 * song.bar_steps()) as usize, "solo leaves breathing room");
    }

    #[test]
    fn enhanced_reverb_cuts_sub_bass_mud() {
        let measure = |hz: f32| {
            let mut rev = Reverb::new(1.0);
            rev.set_enhanced(true);
            let mut energy = 0.0f64;
            for n in 0..24000 {
                let x = if n < 4800 { (std::f32::consts::TAU * hz * n as f32 / SR).sin() } else { 0.0 };
                let (l, r) = rev.tick(x);
                assert!(l.is_finite() && r.is_finite());
                energy += (l * l + r * r) as f64;
            }
            energy
        };
        let sub = measure(55.0);
        let mid = measure(1000.0);
        assert!(mid > sub * 4.0, "reverb HPF attenuates 55 Hz mud relative to 1 kHz: sub={sub:.3} mid={mid:.3}");
    }
}
