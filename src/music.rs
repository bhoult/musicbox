//! Music made up as it plays: a composer that never repeats itself and a
//! small synthesiser to play it, for the show to dance to (and with).
//!
//! The composer is seeded: a genre and a seed always give the same music. It
//! writes pieces of a few minutes, each with a key, a mode, a tempo, a chord
//! progression, drum patterns, a bassline, an arpeggio, a melody and sounds of
//! its own, laid out in sections (intro, build, main, breakdown, outro) with
//! layers entering and leaving. Within a piece patterns mutate at phrase ends,
//! the melody comes back varied (call and response, sequences, new endings),
//! one optional layer drops out now and then, and filters drift. Then the next
//! piece, usually in a neighbouring key. A mix (polka+techno, say) is one
//! genre's music drummed by another, with instruments from both.
//!
//! The synthesiser: polyBLEP oscillators, trapezoidal state-variable filters,
//! two-operator FM (bells, electric piano), drums made of sines and noise, a
//! Freeverb, a ping-pong delay, a gated reverb (synthwave's snare) or a rumble
//! (techno's kick), sidechain ducking, and a master with a DC blocker, a slow
//! leveller, a soft knee and a lookahead limiter. 48 kHz stereo, played through
//! the sound device or pacat (`Player`, which hands what it plays to a `Tap`
//! for the displays) or written to a WAV (`render_wav`).

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::clock;
use crate::mp3;
use crate::net::{self, NET_VOICE, NetVoice};
use crate::samples::{self, Bank, SAMPLER, Sampler};
use crate::tap::{Now, Tap};

/// Genre names, shown on screen in capitals (the app's font has only A-Z, 0-9 and " -.:/!+()[],%").
pub const GENRES: &[&str] = &[
    "AMBIENT",
    "TECHNO",
    "SYNTHWAVE",
    "LO-FI",
    "POLKA",
    "TAVERN",
    "SKA",
    "MARIACHI",
    "GAMELAN",
    "STARCONFLICT",
    "CELTIC",
    "WESTERN",
    // the styled genres (styled.rs, styles.rs)
    "CLASSICAL",
    "ORCHESTRA",
    "ROCK",
    "60S",
    "70S",
    "80S",
    "90S",
    "2000S",
    "2010S",
    "2020S",
    "KENYAN",
    "YOGA",
    "ELEVATOR",
    "CORPORATE",
    "WORSHIP",
    "PRAISE",
];
const AMBIENT: usize = 0;
const TECHNO: usize = 1;
const SYNTHWAVE: usize = 2;
const LOFI: usize = 3;
const POLKA: usize = 4;
const TAVERN: usize = 5;
const SKA: usize = 6;
const MARIACHI: usize = 7;
const INDONESIAN: usize = 8;
const STARCONFLICT: usize = 9;
pub const CELTIC: usize = 10;
const WESTERN: usize = 11;
const CLASSICAL: usize = 12;
const ORCHESTRA: usize = 13;
const ROCK: usize = 14;
const SIXTIES: usize = 15;
const SEVENTIES: usize = 16;
const EIGHTIES: usize = 17;
const NINETIES: usize = 18;
const NOUGHTIES: usize = 19;
const TENS: usize = 20;
const TWENTIES: usize = 21;
const KENYAN: usize = 22;
const YOGA: usize = 23;
const ELEVATOR: usize = 24;
const CORPORATE: usize = 25;
const WORSHIP: usize = 26;
const PRAISE: usize = 27;
/// Other names `find` takes for a genre (squashed, as it compares them;
/// gamelan's songs were INDONESIAN's once, so their ids still say so).
const ALIASES: &[(&str, &str)] = &[
    ("KELTIC", "CELTIC"),
    ("SPAGHETTIWESTERN", "WESTERN"),
    ("SPAGHETTI", "WESTERN"),
    ("INDONESIAN", "GAMELAN"),
    ("SPACEOPERA", "STARCONFLICT"),
    ("ORCHESTRAL", "ORCHESTRA"),
    ("SYMPHONY", "ORCHESTRA"),
    ("SIXTIES", "60S"),
    ("1960S", "60S"),
    ("SEVENTIES", "70S"),
    ("1970S", "70S"),
    ("EIGHTIES", "80S"),
    ("1980S", "80S"),
    ("NINETIES", "90S"),
    ("1990S", "90S"),
    ("NOUGHTIES", "2000S"),
    ("TWENTYTENS", "2010S"),
    ("TWENTYTWENTIES", "2020S"),
    ("BENGA", "KENYAN"),
    ("MEDITATION", "YOGA"),
    ("MUZAK", "ELEVATOR"),
    ("EASYLISTENING", "ELEVATOR"),
    ("LOUNGE", "ELEVATOR"),
    ("GOSPEL", "PRAISE"),
];
/// How many genres.
const NG: usize = GENRES.len();

// the later genres, each in a file of its own (src/music/), and the styled
// ones, their composer and their tables
#[path = "music/celtic.rs"]
mod celtic;
#[path = "music/indonesian.rs"]
mod indonesian;
#[path = "music/phrasing.rs"]
mod phrasing;
#[path = "music/starconflict.rs"]
mod starconflict;
#[path = "music/styled.rs"]
mod styled;
#[path = "music/styles.rs"]
mod styles;
#[path = "music/tuned.rs"]
mod tuned;
/// More variety for a genre's songs (`Opts::varied`).
#[path = "music/varied.rs"]
mod varied;
#[path = "music/western.rs"]
mod western;
use celtic::*;
use indonesian::*;
use starconflict::*;
use styled::*;
use styles::*;
use varied::*;
use western::*;

/// Whether `genre`'s pieces end on a final hit (its last bar its own in a mix,
/// the drummer's beat left out).
fn ends_on_a_hit(genre: usize) -> bool {
    matches!(genre, POLKA | TAVERN | SKA | MARIACHI | INDONESIAN | STARCONFLICT | CELTIC | WESTERN) || is_styled(genre)
}
/// The music's ids: a genre alone (below `NG`), or a mix of a primary genre and a
/// secondary one (`mix_id`): the primary writes the music (its form, meter,
/// harmony and tunes), the secondary drums it (its beat, its effects, its
/// tempo, near enough), and each part has an instrument of each.
pub const IDS: usize = NG * (NG + 1);
/// Each genre's tempo, about (a mix's lies 60 % of the way to its drummer's).
const MID_BPM: [f64; CLASSICAL] = [94.0, 132.0, 112.0, 90.0, 120.0, 115.0, 135.0, 118.0, 90.0, 108.0, 112.0, 100.0];

fn mid_bpm(g: usize) -> f64 {
    if g < CLASSICAL { MID_BPM[g] } else { MID_BPM_STYLED[(g - CLASSICAL).min(NG - CLASSICAL - 1)] }
}

/// The id of `primary` alone, or mixed with `secondary` (another genre).
pub fn mix_id(primary: usize, secondary: Option<usize>) -> usize {
    match secondary.filter(|&g| g != primary && g < NG) {
        Some(g) => primary % NG + NG * (g + 1),
        None => primary % NG,
    }
}

/// An id's primary genre and secondary one, if a mix.
pub fn parts(id: usize) -> (usize, Option<usize>) {
    let (p, s) = (id % NG, (id % IDS) / NG);
    (p, s.checked_sub(1).filter(|&g| g != p))
}

/// An id's name: the genre's, or the mix's two ("POLKA+TECHNO").
pub fn name(id: usize) -> String {
    match parts(id) {
        (p, Some(g)) => format!("{}+{}", GENRES[p], GENRES[g]),
        (p, None) => GENRES[p].to_string(),
    }
}

/// The genres as `--music` takes them: lower case, no spaces.
pub fn cli_names() -> String {
    GENRES.iter().map(|g| g.replace(' ', "").to_lowercase()).collect::<Vec<_>>().join(", ")
}

/// The composer's dice for `id`: the mixes of the first eight genres as they
/// were numbered with eight (primary + 8 * (secondary + 1)), so a seed plays
/// the music it did; those of the first twelve as they were with twelve;
/// any id with a styled genre in it above those.
fn dice_key(id: usize) -> u64 {
    const OLD: usize = 8;
    const TWELVE: usize = CLASSICAL;
    match parts(id) {
        (p, s) if p < OLD && s.is_none_or(|g| g < OLD) => (p + OLD * s.map_or(0, |g| g + 1)) as u64,
        (p, s) if p < TWELVE && s.is_none_or(|g| g < TWELVE) => {
            (OLD * (OLD + 1) + p + TWELVE * s.map_or(0, |g| g + 1)) as u64
        }
        (p, s) => (OLD * (OLD + 1) + TWELVE * (TWELVE + 1) + p + NG * s.map_or(0, |g| g + 1)) as u64,
    }
}

/// `id` in its one spelling (a mix of a genre with itself is the genre alone).
pub fn canon(id: usize) -> usize {
    let (p, s) = parts(id);
    mix_id(p, s)
}

/// The music called `name` (any case, spaces and dashes ignored, `ALIASES`
/// too; a mix's primary genre first), or its id.
pub fn find(name_: &str) -> Option<usize> {
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    let alias = |q: String| ALIASES.iter().find(|a| a.0 == q).map_or(q, |a| a.1.to_string());
    let want: String = name_.split('+').map(|p| alias(squash(p))).collect();
    (0..IDS)
        .filter(|&id| canon(id) == id)
        .find(|&id| squash(&name(id)) == want)
        .or_else(|| name_.trim().parse().ok().filter(|&n| n < IDS))
}

const RATE: u32 = 48000;
const SR: f32 = RATE as f32;
/// Samples per control block: filters, envelopes' coefficients and the
/// mixer's smoothing update once a block (and events split blocks).
const BLOCK: usize = 32;
/// The player's writes to pacat, in frames (21 ms).
const CHUNK: usize = 1024;
/// A genre switch's crossfade, in samples.
const FADE: u32 = 58000;

// ---------------------------------------------------------------- randomness

/// splitmix64: the composer's dice.
#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x6A09_E667_F3BC_C909)
    }
    fn u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// [0, 1)
    fn f(&mut self) -> f32 {
        (self.u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }
    fn signed(&mut self) -> f32 {
        self.f() * 2.0 - 1.0
    }
    /// [0, n)
    fn below(&mut self, n: usize) -> usize {
        (((self.u64() >> 32) * n as u64) >> 32) as usize
    }
    fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
    fn bit_chance(&mut self) -> bool {
        self.u64() >> 63 == 1
    }
    fn pick<T: Copy>(&mut self, t: &[T]) -> T {
        t[self.below(t.len())]
    }
    /// An index, by weight.
    fn weighted(&mut self, w: &[f32]) -> usize {
        let mut x = self.f() * w.iter().sum::<f32>();
        for (i, &wi) in w.iter().enumerate() {
            if x < wi {
                return i;
            }
            x -= wi;
        }
        w.len() - 1
    }
}

/// A slow random walk in [-1, 1], pulled gently back to 0.
fn walk(v: f32, r: &mut Rng, step: f32) -> f32 {
    (v + r.signed() * step - v * 0.04).clamp(-1.0, 1.0)
}

// ---------------------------------------------------------------- DSP

/// White noise in [-1, 1) (xorshift32: cheap enough per sample).
#[derive(Clone, Copy)]
struct Noise(u32);

impl Default for Noise {
    fn default() -> Noise {
        Noise(0x2545_F491)
    }
}

impl Noise {
    #[inline]
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x as i32 as f32 * (1.0 / 2_147_483_648.0)
    }
    fn seed(&mut self) -> u32 {
        self.next();
        self.0 | 1
    }
}

/// sin(2π t), to about 1e-3 (a parabola, refined).
#[inline]
fn sin01(t: f32) -> f32 {
    let x = t - (t + 0.5).floor();
    let y = 8.0 * x - 16.0 * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// tanh, near enough (a Padé approximant, clamped where it meets ±1).
#[inline]
fn soft(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

fn mtof(n: f32) -> f32 {
    440.0 * ((n - 69.0) / 12.0).exp2()
}

/// The per-sample factor that decays to -60 dB in `t` seconds.
fn t60(t: f32) -> f32 {
    (-6.9 / (t.max(1e-4) * SR)).exp()
}

/// The polyBLEP residual at phase `t` for phase step `dt`.
#[inline]
fn blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Wave {
    Saw,
    Square,
    Tri,
    Sine,
}

/// One sample of a band-limited waveform at phase `t` in [0, 1).
#[inline]
fn osc(w: Wave, t: f32, dt: f32, pw: f32) -> f32 {
    match w {
        Wave::Saw => 2.0 * t - 1.0 - blep(t, dt),
        Wave::Square => {
            let mut t2 = t - pw;
            if t2 < 0.0 {
                t2 += 1.0;
            }
            (if t < pw { 1.0 } else { -1.0 }) + blep(t, dt) - blep(t2, dt)
        }
        // a triangle's harmonics fall 12 dB an octave: little left to alias
        Wave::Tri => 1.0 - 4.0 * (t - 0.5).abs(),
        Wave::Sine => sin01(t),
    }
}

#[inline]
fn wrap(t: f32) -> f32 {
    if t >= 1.0 { t - 1.0 } else { t }
}

/// The trapezoidal (zero-delay feedback) state-variable filter of Zavalishin
/// and Simper: stable under fast modulation, resonance up to self-oscillation.
#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
}

impl Svf {
    /// Cutoff in Hz; resonance 0 (none) .. 1 (ringing).
    fn set(&mut self, fc: f32, res: f32) {
        let g = (std::f32::consts::PI * fc.clamp(20.0, 0.42 * SR) / SR).tan();
        let k = (2.0 - 2.0 * res.clamp(0.0, 1.0)).max(0.05);
        self.k = k;
        self.a1 = 1.0 / (1.0 + g * (g + k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }
    /// (low, band) outputs.
    #[inline]
    fn run(&mut self, v0: f32) -> (f32, f32) {
        let v3 = v0 - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v2, v1)
    }
    #[inline]
    fn lp(&mut self, x: f32) -> f32 {
        self.run(x).0
    }
    /// Band-pass with unity gain at the centre.
    #[inline]
    fn bp(&mut self, x: f32) -> f32 {
        self.k * self.run(x).1
    }
    #[inline]
    fn hp(&mut self, x: f32) -> f32 {
        let (l, b) = self.run(x);
        x - self.k * b - l
    }
}

const IDLE: u8 = 0;
const ATTACK: u8 = 1;
const DECAY: u8 = 2;
const RELEASE: u8 = 3;

/// ADSR: a linear attack (2 ms at least) from wherever the level is, an
/// exponential decay to the sustain level and an exponential release (3 ms at
/// least); times are to about -60 dB.
#[derive(Clone, Copy, Default)]
struct Adsr {
    stage: u8,
    level: f32,
    att: f32,
    dec: f32,
    sus: f32,
    rel: f32,
    curve: bool,
}

impl Adsr {
    fn set(&mut self, a: f32, d: f32, s: f32, r: f32) {
        self.att = 1.0 / (a.max(0.002) * SR);
        self.dec = t60(d.max(0.003));
        self.sus = s;
        self.rel = t60(r.max(0.003));
    }
    fn on(&mut self) {
        self.stage = ATTACK;
    }
    fn off(&mut self) {
        if self.stage != IDLE {
            self.stage = RELEASE;
        }
    }
    #[inline]
    fn next(&mut self) -> f32 {
        match self.stage {
            ATTACK => {
                if self.curve {
                    self.level += (1.05 - self.level) * (self.att * 3.0).min(0.6);
                } else {
                    self.level += self.att;
                }
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = DECAY;
                }
            }
            DECAY => self.level = self.sus + (self.level - self.sus) * self.dec,
            RELEASE => {
                self.level *= self.rel;
                // -60 dB: inaudible under the music, and a voice the less
                if self.level < 1e-3 {
                    self.level = 0.0;
                    self.stage = IDLE;
                }
            }
            _ => {}
        }
        self.level
    }
}

// ---------------------------------------------------------------- instruments

/// A tonal sound: subtractive (up to three detuned oscillators, a second
/// waveform, a sub, noise, a filter with its own envelope) or two-operator FM.
#[derive(Clone, Copy)]
struct Patch {
    wave: Wave,
    pw: f32,
    /// oscillators, spread over `detune` cents and `width` of the stereo field
    unison: u8,
    detune: f32,
    width: f32,
    wave2: Wave,
    mix2: f32,
    /// the second waveform's pitch, semitones from the note
    semi2: f32,
    sub: f32,
    noise: f32,
    /// FM (when > 0): a sine carrier, phase modulated by sines at `ratio` and
    /// `ratio2` times its frequency, with indices (radians) that decay over
    /// `fm_dec` and `fm2_dec` seconds
    fm: f32,
    ratio: f32,
    fm_dec: f32,
    fm2: f32,
    ratio2: f32,
    fm2_dec: f32,
    filter: bool,
    cutoff: f32,
    res: f32,
    /// the filter envelope's reach, in octaves, and its decay
    env_amt: f32,
    fdec: f32,
    /// how far the cutoff follows the pitch (1: all the way)
    keytrack: f32,
    /// two filters in series (24 dB an octave), the acid bass's
    poles4: bool,
    a: f32,
    d: f32,
    s: f32,
    r: f32,
    /// vibrato (semitones, fading in) and tremolo depth, at `vib_rate` Hz
    vib: f32,
    vib_rate: f32,
    trem: f32,
    /// portamento time for slid notes
    glide: f32,
    drive: f32,
    gain: f32,
    /// Karplus-Strong (when > 0): a plucked string ringing for `ks` seconds,
    /// `ks_tone` 0 (dull) .. 1 (bright)
    ks: f32,
    ks_tone: f32,
    /// a vowel's formants (1 a, 2 e, 3 i, 4 o, 5 u; 0 none) on the oscillators
    vowel: u8,
    /// semitones the note starts away from itself, gliding in (`glide`)
    bend: f32,
    /// a recorded instrument (an id from `samples::multi`, `gm` or `drum`;
    /// 0: the synthesiser). It plays in place of the oscillators (the
    /// waves, unison, FM, the string, the noise unused); the vowel, the
    /// filter and the drive after it only as the patch turns them on
    /// (`SAMPLED` has them off). Its envelope: `a` the attack, then level 1
    /// while the gate is open (`d` and `s` unused: the recording decays as it
    /// does), `r` the release (0: the instrument's own). Pitch, glide, bend,
    /// vibrato, tremolo, velocity and gain as any voice's.
    samp: u16,
    /// a recording shaped by `d` and `s` too (its decay to a sustain level),
    /// as the oscillators are: a synthesiser's held tone, recorded, played
    /// as its pluck or stab (the SoundFont's synthesisers never die away)
    shaped: bool,
}

/// The vowels' first three formants, Hz.
const VOWELS: [[f32; 3]; 5] = [
    [730.0, 1090.0, 2440.0],
    [530.0, 1840.0, 2480.0],
    [300.0, 2200.0, 2950.0],
    [570.0, 840.0, 2410.0],
    [320.0, 800.0, 2240.0],
];

/// A string's delay line, a power of two (the lowest note: 48000 / 2048 Hz, 23 Hz).
const KS_LEN: usize = 2048;

const PATCH: Patch = Patch {
    wave: Wave::Saw,
    pw: 0.5,
    unison: 1,
    detune: 0.0,
    width: 0.0,
    wave2: Wave::Sine,
    mix2: 0.0,
    semi2: 0.0,
    sub: 0.0,
    noise: 0.0,
    fm: 0.0,
    ratio: 1.0,
    fm_dec: 1.0,
    fm2: 0.0,
    ratio2: 1.0,
    fm2_dec: 0.1,
    filter: true,
    cutoff: 2000.0,
    res: 0.1,
    env_amt: 0.0,
    fdec: 0.3,
    keytrack: 0.5,
    poles4: false,
    a: 0.005,
    d: 0.3,
    s: 0.7,
    r: 0.2,
    vib: 0.0,
    vib_rate: 5.0,
    trem: 0.0,
    glide: 0.0,
    drive: 0.0,
    gain: 1.0,
    ks: 0.0,
    ks_tone: 0.5,
    vowel: 0,
    bend: 0.0,
    samp: 0,
    shaped: false,
};

/// Where a sampled patch starts (`samp` set): no filter, the instrument's
/// own release.
#[allow(dead_code)]
const SAMPLED: Patch = Patch { filter: false, a: 0.002, r: 0.0, ..PATCH };

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    p: Patch,
    note: f32,
    target: f32,
    vel: f32,
    accent: f32,
    /// samples left before the gate closes
    hold: i64,
    age: u32,
    /// phases: unison oscillators, the second waveform, the sub
    ph: [f32; 5],
    mph: f32,
    mph2: f32,
    fme: f32,
    fme2: f32,
    fmc: f32,
    fmc2: f32,
    amp: Adsr,
    fenv: f32,
    f: [Svf; 2],
    lfo: f32,
    noise: Noise,
    /// the gain (velocity, tremolo, accent) as applied: it glides (4 ms), so
    /// a sounding voice retriggered softer or louder does not step
    g: f32,
    /// the string: its delay line, where it writes, its length, its loop's
    /// low-pass (coefficient, state) and its loss each time round
    kb: [f32; KS_LEN],
    ki: usize,
    klen: f32,
    kc: f32,
    klp: f32,
    kfb: f32,
    /// a sounding voice restarted on another source (a string re-plucked, a
    /// stolen voice of another kind): its output carried over the jump, the
    /// last sample, an offset decaying from it, whether one is due
    last: [f32; 2],
    off: [f32; 2],
    fix: bool,
    /// the formants: three band-passes a side
    ff: [Svf; 6],
    /// a sampled patch's zones playing (none: the oscillators), or a
    /// network playing in their place
    sm: Sampler,
    nv: NetVoice,
    /// enhanced DSP mode (MORE variety): velocity-to-timbre softening,
    /// curved attack, per-note analog micro-warmth, and KS body shaping
    enhanced: bool,
    tone_z: [f32; 2],
    vel_tone: f32,
    detune_c: f32,
    vib_mul: f32,
    ks_hp: f32,
    ks_body: f32,
}

/// The per-sample step of a voice's gain glide.
const GLIDE_G: f32 = 0.0052;

const VOICE: Voice = Voice {
    on: false,
    p: PATCH,
    note: 60.0,
    target: 60.0,
    vel: 0.0,
    accent: 0.0,
    hold: 0,
    age: 0,
    ph: [0.0; 5],
    mph: 0.0,
    mph2: 0.0,
    fme: 0.0,
    fme2: 0.0,
    fmc: 1.0,
    fmc2: 1.0,
    amp: Adsr { stage: IDLE, level: 0.0, att: 0.0, dec: 0.0, sus: 0.0, rel: 0.0, curve: false },
    fenv: 0.0,
    f: [Svf { ic1: 0.0, ic2: 0.0, a1: 0.0, a2: 0.0, a3: 0.0, k: 2.0 }; 2],
    lfo: 0.0,
    noise: Noise(0x2545_F491),
    g: 0.0,
    kb: [0.0; KS_LEN],
    ki: 0,
    klen: 100.0,
    kc: 0.5,
    klp: 0.0,
    kfb: 0.0,
    last: [0.0; 2],
    off: [0.0; 2],
    fix: false,
    ff: [Svf { ic1: 0.0, ic2: 0.0, a1: 0.0, a2: 0.0, a3: 0.0, k: 2.0 }; 6],
    sm: SAMPLER,
    nv: NET_VOICE,
    enhanced: false,
    tone_z: [0.0; 2],
    vel_tone: 1.0,
    detune_c: 0.0,
    vib_mul: 1.0,
    ks_hp: 0.0,
    ks_body: 0.0,
};

impl Voice {
    /// A note: `len` samples of gate. A slide into a voice whose gate is still
    /// open glides there without a new attack (the 303's slide). A sampled
    /// patch's zones come from `bank` (round robin `rr`); none there, the
    /// synthesiser plays it.
    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        p: &Patch,
        note: f32,
        vel: f32,
        len: i64,
        slide: bool,
        seed: u32,
        bank: Option<&Bank>,
        rr: u32,
    ) {
        let held = self.on && self.amp.stage != RELEASE;
        let accent = ((vel - 0.85) / 0.15).clamp(0.0, 1.0);
        if slide && held {
            self.target = note;
            self.hold = len;
            self.vel = vel;
            self.accent = accent;
            return;
        }
        let fresh = !self.on;
        let mut sampled = p.samp != 0 && bank.is_some_and(|b| self.sm.start(b, p.samp, note, vel, len, rr));
        if !sampled {
            self.sm.n = 0;
        }
        // the network's instrument in the recording's place, where it has one
        self.nv.on = false;
        if p.samp != 0
            && samples::nets_on()
            && let Some(k) = bank.and_then(|b| net::find(b.resolve(p.samp, len)))
        {
            self.sm.n = 0;
            self.nv.start(k, vel, seed);
            sampled = true;
        }
        if fresh {
            // a fresh voice: oscillators at scattered phases (the attack
            // hides the start), filters empty
            self.noise = Noise(seed);
            for ph in self.ph.iter_mut() {
                *ph = self.noise.next() * 0.5 + 0.5;
            }
            self.ph[4] = 0.0;
            self.mph = 0.0;
            self.mph2 = 0.0;
            self.f = [Svf::default(); 2];
            self.ff = [Svf::default(); 6];
            self.lfo = self.noise.next() * 0.5 + 0.5;
            self.amp.level = 0.0;
            if p.ks > 0.0 {
                self.kb.fill(0.0);
                self.klp = 0.0;
            }
            self.last = [0.0; 2];
            self.off = [0.0; 2];
            self.tone_z = [0.0; 2];
            self.ks_hp = 0.0;
            self.ks_body = 0.0;
        } else {
            let kind = |q: &Patch| {
                if q.samp != 0 {
                    3
                } else if q.ks > 0.0 {
                    2
                } else if q.fm > 0.0 {
                    1
                } else {
                    0
                }
            };
            if p.ks > 0.0 {
                // a string still ringing, plucked again: damped and restarted
                self.kb.fill(0.0);
                self.klp = 0.0;
            }
            // the output carried over the jump to the new source (no click;
            // a sample restarts from its beginning)
            self.fix = p.ks > 0.0 || sampled || kind(p) != kind(&self.p);
            // (its tone from the new note alone, not from one long gone)
            self.tone_z = [0.0; 2];
        }
        self.p = *p;
        self.on = true;
        self.note = note + p.bend;
        self.target = note;
        if p.ks > 0.0 {
            // the string: a delay a period long (less its loop filter's lag),
            // losing -60 dB over `ks` seconds, plucked with a burst of noise
            // as bright as its tone (added to what still rings: no click)
            let f = mtof(note);
            self.kc = 0.25 + 0.7 * p.ks_tone;
            self.klen = (SR / f - (1.0 - self.kc) / self.kc).clamp(2.0, (KS_LEN - 2) as f32);
            self.kfb = (-6.9 / (f * p.ks.max(0.01))).exp();
            let n = self.klen.ceil() as usize;
            let ce = if self.enhanced {
                ((0.15 + 0.8 * p.ks_tone) * (0.55 + 0.55 * vel)).clamp(0.12, 0.96)
            } else {
                0.15 + 0.8 * p.ks_tone
            };
            let amp = 1.4 / ce.sqrt();
            let mut lp = 0.0;
            for k in 0..n {
                lp += (self.noise.next() - lp) * ce;
                self.kb[(self.ki + KS_LEN - n + k) & (KS_LEN - 1)] += lp * amp;
            }
        }
        if p.vowel > 0 {
            let fs = VOWELS[(p.vowel as usize - 1) % VOWELS.len()];
            for (k, f) in self.ff.iter_mut().enumerate() {
                f.set(fs[k % 3], [0.9, 0.93, 0.93][k % 3]);
            }
        }
        self.vel = vel;
        self.accent = accent;
        self.hold = len;
        self.age = 0;
        self.amp.curve = self.enhanced;
        if self.enhanced {
            // deterministic per-note micro-detune (smaller in the bass) and
            // subtle vibrato-rate variation for organic ensemble warmth
            let mut h = seed.wrapping_mul(0x9E37_79B9) ^ (note.to_bits().rotate_left(7));
            h ^= h >> 16;
            let u1 = ((h & 0xFFFF) as f32 / 32768.0) - 1.0;
            let u2 = (((h >> 16) & 0xFFFF) as f32 / 32768.0) - 1.0;
            let span = if note < 50.0 { 0.008 } else { 0.025 };
            self.detune_c = if sampled { 0.0 } else { u1 * span };
            self.vib_mul = 1.0 + 0.06 * u2;
            // soft notes play warmer (1-pole low-pass opening cleanly by vel 0.85)
            if vel < 0.85 {
                let t = ((vel - 0.15) / 0.70).clamp(0.0, 1.0);
                let fc = 2200.0 * (t * 2.85).exp2();
                self.vel_tone = (1.0 - (-std::f32::consts::TAU * fc / SR).exp()).clamp(0.05, 1.0);
            } else {
                self.vel_tone = 1.0;
            }
        } else {
            self.detune_c = 0.0;
            self.vib_mul = 1.0;
            self.vel_tone = 1.0;
        }
        let att_soft = if self.enhanced && vel < 0.85 { (0.85 - vel) * 0.01 } else { 0.0 };
        if sampled {
            // the attack, level 1 while held (or the patch's decay to its
            // sustain), the release (or the instrument's own)
            let own = if self.nv.on { net::rel(self.nv.net) } else { self.sm.rel };
            self.amp.set(p.a + att_soft, p.d, if p.shaped { p.s } else { 1.0 }, if p.r > 0.0 { p.r } else { own });
        } else {
            self.amp.set(p.a + att_soft, p.d, p.s, p.r);
        }
        self.amp.on();
        self.fenv = 1.0;
        // harder notes, brighter FM
        self.fme = 0.45 + 0.75 * vel;
        self.fme2 = self.fme;
        self.fmc = t60(p.fm_dec);
        self.fmc2 = t60(p.fm2_dec);
    }

    /// One sample out, carried over a restart's jump when one is due.
    #[inline]
    fn out(&mut self, o: &mut [f32; 2], l: f32, r: f32) {
        if self.fix {
            self.off = [self.last[0] - l, self.last[1] - r];
            self.fix = false;
        }
        let (l, r) = (l + self.off[0], r + self.off[1]);
        self.off[0] *= 0.995;
        self.off[1] *= 0.995;
        self.last = [l, r];
        o[0] += l;
        o[1] += r;
    }

    /// Adds the voice into `buf`; `cut` scales the cutoff (the channel's
    /// drift); a sampled voice's zones are in `bank`.
    fn render(&mut self, cut: f32, buf: &mut [[f32; 2]], bank: Option<&Bank>) {
        let n = buf.len();
        let nf = n as f32;
        let p = self.p;
        if self.hold > 0 {
            self.hold -= n as i64;
            if self.hold <= 0 {
                self.amp.off();
            }
        }
        if self.note != self.target {
            let k = if p.glide > 0.0 { 1.0 - (-nf / (p.glide * SR)).exp() } else { 1.0 };
            self.note += (self.target - self.note) * k;
            if (self.target - self.note).abs() < 1e-3 {
                self.note = self.target;
            }
        }
        self.lfo = wrap(self.lfo + p.vib_rate * self.vib_mul * nf / SR);
        let lfo = sin01(self.lfo);
        let vib_env = if self.enhanced {
            let t = (self.age as f32 / (0.45 * SR)).min(1.0);
            t * t
        } else {
            (self.age as f32 / (0.4 * SR)).min(1.0)
        };
        let pitch = self.note + self.detune_c + p.vib * lfo * vib_env;
        let f = mtof(pitch);
        let dt0 = (f / SR).min(0.45);
        let mut gain = self.vel * p.gain * (1.0 - p.trem * (0.5 + 0.5 * lfo)) * (1.0 + 0.3 * self.accent);
        let sampled = self.sm.n > 0 || self.nv.on;
        if sampled {
            gain *= samples::CAL;
        }
        if self.amp.level == 0.0 {
            self.g = gain;
        }
        let stereo = sampled || (p.unison > 1 && p.width > 0.0);
        if p.filter {
            let oct =
                (p.env_amt * (0.55 + 0.45 * self.vel) + self.accent) * self.fenv + (pitch - 60.0) * p.keytrack / 12.0;
            let vel_cut = if self.enhanced && !sampled { 0.72 + 0.35 * self.vel } else { 1.0 };
            // envelopes peak at 9 kHz: brighter only zaps
            let fc = (p.cutoff * cut * vel_cut * oct.exp2()).min(9000.0);
            let res = (p.res + 0.08 * self.accent).min(0.97);
            if p.poles4 {
                self.f[0].set(fc, 0.3);
                self.f[1].set(fc, res);
            } else {
                self.f[0].set(fc, res);
                if stereo {
                    self.f[1].set(fc, res);
                }
            }
            self.fenv *= (-6.9 * nf / (p.fdec * SR)).exp();
        }
        if sampled {
            let gate = self.amp.stage != RELEASE;
            let mut live = true;
            let mut tmp = [[0.0f32; 2]; BLOCK];
            for chunk in buf.chunks_mut(BLOCK) {
                let t = &mut tmp[..chunk.len()];
                if self.nv.on {
                    self.nv.fill(pitch, t);
                } else {
                    live &= bank.is_some_and(|b| self.sm.fill(b, pitch, gate, t));
                }
                for (o, s) in chunk.iter_mut().zip(t.iter()) {
                    let (mut l, mut r) = (s[0], s[1]);
                    if p.vowel > 0 {
                        let ff = &mut self.ff;
                        let form = |f: &mut [Svf], x: f32| 1.6 * (f[0].bp(x) + 0.6 * f[1].bp(x) + 0.35 * f[2].bp(x));
                        l = form(&mut ff[..3], l);
                        r = form(&mut ff[3..], r);
                    }
                    if p.filter {
                        if p.poles4 {
                            let m = self.f[0].lp((l + r) * 0.5);
                            let m = self.f[1].lp(m);
                            l = m;
                            r = m;
                        } else {
                            l = self.f[0].lp(l);
                            r = self.f[1].lp(r);
                        }
                    }
                    if p.drive > 0.0 {
                        l = soft(l * (1.0 + p.drive));
                        r = soft(r * (1.0 + p.drive));
                    }
                    if self.vel_tone < 0.999 {
                        self.tone_z[0] += (l - self.tone_z[0]) * self.vel_tone;
                        self.tone_z[1] += (r - self.tone_z[1]) * self.vel_tone;
                        l = self.tone_z[0];
                        r = self.tone_z[1];
                    }
                    self.g += (gain - self.g) * GLIDE_G;
                    let a = self.amp.next() * self.g;
                    self.out(o, l * a, r * a);
                }
            }
            // the recording over (or died away): the voice with it
            if !live {
                self.amp.stage = IDLE;
                self.amp.level = 0.0;
            }
        } else if p.ks > 0.0 {
            for o in buf.iter_mut() {
                let rp = self.ki as f32 + KS_LEN as f32 - self.klen;
                let i0 = rp as usize;
                let fr = rp - i0 as f32;
                let a0 = self.kb[i0 & (KS_LEN - 1)];
                let y = a0 + (self.kb[(i0 + 1) & (KS_LEN - 1)] - a0) * fr;
                self.klp += (y - self.klp) * self.kc;
                self.kb[self.ki] = self.klp * self.kfb;
                self.ki = (self.ki + 1) & (KS_LEN - 1);
                let mut x = y;
                if self.enhanced {
                    // gentle wooden body warmth and sub-DC clean-up on plucked strings
                    self.ks_hp += (x - self.ks_hp) * 0.012;
                    let clean = x - self.ks_hp;
                    self.ks_body += (clean - self.ks_body) * 0.04;
                    x = clean + 0.25 * self.ks_body;
                }
                if p.filter {
                    x = self.f[0].lp(x);
                }
                if p.drive > 0.0 {
                    x = soft(x * (1.0 + p.drive));
                }
                if self.vel_tone < 0.999 {
                    self.tone_z[0] += (x - self.tone_z[0]) * self.vel_tone;
                    x = self.tone_z[0];
                }
                self.g += (gain - self.g) * GLIDE_G;
                let a = self.amp.next() * self.g;
                self.out(o, x * a, x * a);
            }
        } else if p.fm > 0.0 {
            let (r1, r2) = (dt0 * p.ratio, dt0 * p.ratio2);
            // the second modulator (a tine's ping, high above) eases off up the keyboard
            let fm2 = p.fm2 * (400.0 / f).min(1.0);
            for o in buf.iter_mut() {
                self.mph += r1;
                while self.mph >= 1.0 {
                    self.mph -= 1.0;
                }
                self.mph2 += r2;
                while self.mph2 >= 1.0 {
                    self.mph2 -= 1.0;
                }
                self.fme *= self.fmc;
                self.fme2 *= self.fmc2;
                let pm = (p.fm * self.fme * sin01(self.mph) + fm2 * self.fme2 * sin01(self.mph2))
                    * (1.0 / std::f32::consts::TAU);
                self.ph[0] = wrap(self.ph[0] + dt0);
                let mut x = sin01(self.ph[0] + pm);
                if p.filter {
                    x = self.f[0].lp(x);
                }
                self.g += (gain - self.g) * GLIDE_G;
                let a = self.amp.next() * self.g;
                self.out(o, x * a, x * a);
            }
        } else {
            let u = (p.unison as usize).clamp(1, 3);
            let norm = 1.0 / (u as f32).sqrt();
            let (mut dts, mut gl, mut gr) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
            for k in 0..u {
                let x = if u == 1 { 0.0 } else { -1.0 + 2.0 * k as f32 / (u - 1) as f32 };
                dts[k] = (dt0 * (x * p.detune / 1200.0).exp2()).min(0.45);
                let pan = x * p.width;
                gl[k] = (1.0 - pan).min(1.0) * norm;
                gr[k] = (1.0 + pan).min(1.0) * norm;
            }
            let dt2 = (dt0 * (p.semi2 / 12.0).exp2()).min(0.45);
            let dsub = dt0 * 0.5;
            for o in buf.iter_mut() {
                let (mut l, mut r) = (0.0, 0.0);
                for k in 0..u {
                    let s = osc(p.wave, self.ph[k], dts[k], p.pw);
                    self.ph[k] = wrap(self.ph[k] + dts[k]);
                    l += s * gl[k];
                    r += s * gr[k];
                }
                let mut c = 0.0;
                if p.mix2 > 0.0 {
                    c += p.mix2 * osc(p.wave2, self.ph[3], dt2, 0.5);
                    self.ph[3] = wrap(self.ph[3] + dt2);
                }
                if p.sub > 0.0 {
                    c += p.sub * sin01(self.ph[4]);
                    self.ph[4] = wrap(self.ph[4] + dsub);
                }
                if p.noise > 0.0 {
                    c += p.noise * self.noise.next();
                }
                l += c;
                r += c;
                if p.vowel > 0 {
                    let ff = &mut self.ff;
                    let form = |f: &mut [Svf], x: f32| 1.6 * (f[0].bp(x) + 0.6 * f[1].bp(x) + 0.35 * f[2].bp(x));
                    if stereo {
                        l = form(&mut ff[..3], l);
                        r = form(&mut ff[3..], r);
                    } else {
                        let m = form(&mut ff[..3], (l + r) * 0.5);
                        l = m;
                        r = m;
                    }
                }
                if p.filter {
                    if stereo {
                        l = self.f[0].lp(l);
                        r = self.f[1].lp(r);
                    } else {
                        let mut m = self.f[0].lp((l + r) * 0.5);
                        if p.poles4 {
                            m = self.f[1].lp(m);
                        }
                        l = m;
                        r = m;
                    }
                }
                if p.drive > 0.0 {
                    l = soft(l * (1.0 + p.drive));
                    r = soft(r * (1.0 + p.drive));
                }
                self.g += (gain - self.g) * GLIDE_G;
                let a = self.amp.next() * self.g;
                self.out(o, l * a, r * a);
            }
        }
        self.age = self.age.saturating_add(n as u32);
        if self.amp.stage == IDLE {
            self.on = false;
        }
    }
}

/// A drum: a sine with pitch and amplitude envelopes, plus noise (or the
/// 808's six square waves, for metal) through a filter with its own envelope,
/// in a few bursts for a clap.
#[derive(Clone, Copy)]
struct DrumPatch {
    tone: f32,
    f0: f32,
    f1: f32,
    /// the pitch envelope's time constant, the tone's -60 dB time
    pdec: f32,
    tdec: f32,
    tone2: f32,
    ratio2: f32,
    noise: f32,
    /// 0 low-pass, 1 band-pass, 2 high-pass (two, steeper)
    nmode: u8,
    ncut: f32,
    nres: f32,
    ndec: f32,
    natt: f32,
    metal: f32,
    mf: f32,
    claps: u8,
    click: f32,
    drive: f32,
    gain: f32,
    /// a recorded hit (an id from `samples::drum` or `multi`; 0: the
    /// synthesiser's): played once through in place of the tone and the
    /// noise (the gate and the loops ignored), then `drive` and `gain`
    samp: u16,
}

const DRUM: DrumPatch = DrumPatch {
    tone: 0.0,
    f0: 100.0,
    f1: 100.0,
    pdec: 0.05,
    tdec: 0.2,
    tone2: 0.0,
    ratio2: 1.5,
    noise: 0.0,
    nmode: 2,
    ncut: 5000.0,
    nres: 0.2,
    ndec: 0.1,
    natt: 0.0005,
    metal: 0.0,
    mf: 1.0,
    claps: 0,
    click: 0.0,
    drive: 0.0,
    gain: 1.0,
    samp: 0,
};

/// The 808's cymbal oscillators, Hz.
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
/// A clap's bursts, samples apart (9 ms).
const CLAP_GAP: u32 = 432;

#[derive(Clone, Copy)]
struct Drum {
    on: bool,
    kind: u8,
    p: DrumPatch,
    vel: f32,
    t: u32,
    ph: f32,
    ph2: f32,
    pe: f32,
    pc: f32,
    ta: f32,
    tc: f32,
    na: f32,
    nc: f32,
    burst: f32,
    bc: f32,
    natt: u32,
    mph: [f32; 6],
    f: Svf,
    f2: Svf,
    noise: Noise,
    /// a recorded hit's zones, and its level (a choke fades it) and the
    /// level's step a sample
    sm: Sampler,
    sg: f32,
    sgc: f32,
    /// what it last gave, and what is left of the hit it cut off (dying
    /// away over the new one: no click)
    last: [f32; 2],
    off: [f32; 2],
}

const DRUMV: Drum = Drum {
    on: false,
    kind: 0,
    p: DRUM,
    vel: 0.0,
    t: 0,
    ph: 0.0,
    ph2: 0.0,
    pe: 0.0,
    pc: 0.0,
    ta: 0.0,
    tc: 0.0,
    na: 0.0,
    nc: 0.0,
    burst: 0.0,
    bc: 0.0,
    natt: 1,
    mph: [0.0; 6],
    f: Svf { ic1: 0.0, ic2: 0.0, a1: 0.0, a2: 0.0, a3: 0.0, k: 2.0 },
    f2: Svf { ic1: 0.0, ic2: 0.0, a1: 0.0, a2: 0.0, a3: 0.0, k: 2.0 },
    noise: Noise(0x2545_F491),
    sm: SAMPLER,
    sg: 1.0,
    sgc: 1.0,
    last: [0.0; 2],
    off: [0.0; 2],
};

impl Drum {
    /// A hit; a recorded one's zones from `bank` (round robin `rr`), and
    /// none there, the synthesiser's.
    fn start(&mut self, p: &DrumPatch, kind: u8, vel: f32, seed: u32, bank: Option<&Bank>, rr: u32) {
        let mut sm = SAMPLER;
        let sampled = p.samp != 0 && bank.is_some_and(|b| sm.start(b, p.samp, 60.0, vel, 0, rr));
        sm.loops = false;
        let mut n = Noise(seed);
        let mut mph = [0.0; 6];
        for m in mph.iter_mut() {
            *m = n.next() * 0.5 + 0.5;
        }
        let off = if self.on { self.last } else { [0.0; 2] };
        *self = Drum {
            off,
            last: off,
            on: true,
            kind,
            p: *p,
            vel,
            pe: 1.0,
            pc: (-1.0 / (p.pdec.max(1e-4) * SR)).exp(),
            ta: if p.tone > 0.0 && !sampled { 1.0 } else { 0.0 },
            tc: t60(p.tdec),
            na: if p.noise > 0.0 && !sampled { 1.0 } else { 0.0 },
            nc: t60(p.ndec),
            burst: 1.0,
            bc: t60(0.02),
            natt: ((p.natt * SR) as u32).max(1),
            mph,
            noise: n,
            sm,
            ..DRUMV
        };
        self.f.set(p.ncut, p.nres);
        self.f2.set(p.ncut, p.nres);
    }

    /// Fast fade (an open hat closed by a closed one).
    fn choke(&mut self) {
        self.tc = t60(0.012);
        self.nc = t60(0.012);
        self.sgc = t60(0.012);
    }

    /// A sample of it into `o`, after what is left of the hit before it.
    #[inline(always)]
    fn give(&mut self, o: &mut [f32; 2], x: [f32; 2]) {
        for c in 0..2 {
            self.last[c] = x[c] + self.off[c];
            self.off[c] *= 0.99;
            o[c] += self.last[c];
        }
    }

    fn render(&mut self, buf: &mut [[f32; 2]], bank: Option<&Bank>) {
        let p = self.p;
        if self.sm.n > 0 {
            let g = self.vel * p.gain * samples::CAL_DRUM;
            let mut live = true;
            let mut tmp = [[0.0f32; 2]; BLOCK];
            for chunk in buf.chunks_mut(BLOCK) {
                let t = &mut tmp[..chunk.len()];
                live &= bank.is_some_and(|b| self.sm.fill(b, self.sm.key, false, t));
                for (o, s) in chunk.iter_mut().zip(t.iter()) {
                    let (mut l, mut r) = (s[0], s[1]);
                    if p.drive > 0.0 {
                        l = soft(l * (1.0 + p.drive));
                        r = soft(r * (1.0 + p.drive));
                    }
                    self.sg *= self.sgc;
                    self.give(o, [l * g * self.sg, r * g * self.sg]);
                }
                self.t += chunk.len() as u32;
            }
            if !live || self.sg < 1e-4 {
                self.on = false;
            }
            return;
        }
        let g = self.vel * p.gain;
        let clap_end = p.claps as u32 * CLAP_GAP;
        let minc: [f32; 6] = std::array::from_fn(|k| METAL[k] * p.mf / SR);
        for o in buf.iter_mut() {
            let mut x = 0.0;
            if self.ta > 1e-5 {
                self.pe *= self.pc;
                let f = p.f1 + (p.f0 - p.f1) * self.pe;
                self.ph = wrap(self.ph + f / SR);
                let mut s = sin01(self.ph);
                if p.tone2 > 0.0 {
                    self.ph2 = wrap(self.ph2 + (f * p.ratio2 / SR).min(0.45));
                    s += p.tone2 * sin01(self.ph2);
                }
                x += s * self.ta * p.tone;
                self.ta *= self.tc;
            }
            if self.na > 1e-5 {
                let mut w = self.noise.next();
                if p.metal > 0.0 {
                    let mut m = 0.0;
                    for k in 0..6 {
                        self.mph[k] = wrap(self.mph[k] + minc[k]);
                        m += if self.mph[k] < 0.5 { 1.0 } else { -1.0 };
                    }
                    w = w * (1.0 - p.metal) + m * p.metal * 0.3;
                }
                w = match p.nmode {
                    0 => self.f.lp(w),
                    1 => self.f.bp(w),
                    _ => self.f2.hp(self.f.hp(w)),
                };
                let env = if self.t < clap_end {
                    let b = self.burst;
                    self.burst = if (self.t + 1) % CLAP_GAP == 0 { 1.0 } else { b * self.bc };
                    b
                } else {
                    self.na *= self.nc;
                    self.na
                };
                let att = if self.t < self.natt { self.t as f32 / self.natt as f32 } else { 1.0 };
                x += w * env * att * p.noise;
            }
            if p.click > 0.0 && self.t < 96 {
                x += p.click * self.noise.next() * (1.0 - self.t as f32 / 96.0);
            }
            if p.drive > 0.0 {
                x = soft(x * (1.0 + p.drive));
            }
            self.give(o, [x * g; 2]);
            self.t += 1;
        }
        if self.ta <= 1e-5 && self.na <= 1e-5 && self.t >= clap_end {
            self.on = false;
        }
    }
}

// ---------------------------------------------------------------- effects

#[derive(Clone)]
struct Comb {
    b: Vec<f32>,
    i: usize,
    z: f32,
}

#[derive(Clone)]
struct Allpass {
    b: Vec<f32>,
    i: usize,
}

/// Freeverb (Jezar's): eight damped combs and four allpasses a side, its
/// lengths scaled from 44.1 to 48 kHz and by `size`. In enhanced mode (MORE
/// variety), adds a 180 Hz input high-pass, an 18 ms pre-delay, stereo early
/// reflections, and subtle comb modulation to remove metallic ringing.
#[derive(Clone)]
struct Reverb {
    cl: Vec<Comb>,
    cr: Vec<Comb>,
    al: Vec<Allpass>,
    ar: Vec<Allpass>,
    /// comb feedback (0.7 .. 0.98: the length of the tail) and damping (0 .. 1: its darkness)
    fb: f32,
    damp: f32,
    /// the listener's longer tail (0: as the genre has it; 1: the feedback
    /// at `LONG_FB`; 4: at `LONGEST_FB`)
    longer: f32,
    enhanced: bool,
    pre: Vec<f32>,
    pre_i: usize,
    hp_z: [f32; 2],
    mod_ph: f32,
}

/// The comb feedback the listener's reverb past 100 % goes toward, and past 200 %.
const LONG_FB: f32 = 0.93;
const LONGEST_FB: f32 = 0.97;
const REV_PRE: usize = 2048;
const REV_HP: f32 = 0.0233;

impl Reverb {
    fn new(size: f32) -> Reverb {
        const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const APS: [usize; 4] = [556, 441, 341, 225];
        let s = size * SR / 44100.0;
        let len = |n: usize| ((n as f32 * s) as usize).max(16);
        let comb = |n: usize| Comb { b: vec![0.0; len(n)], i: 0, z: 0.0 };
        let ap = |n: usize| Allpass { b: vec![0.0; len(n)], i: 0 };
        Reverb {
            cl: COMBS.iter().map(|&n| comb(n)).collect(),
            cr: COMBS.iter().map(|&n| comb(n + 23)).collect(),
            al: APS.iter().map(|&n| ap(n)).collect(),
            ar: APS.iter().map(|&n| ap(n + 23)).collect(),
            fb: 0.84,
            damp: 0.4,
            longer: 0.0,
            enhanced: false,
            pre: Vec::new(),
            pre_i: 0,
            hp_z: [0.0; 2],
            mod_ph: 0.0,
        }
    }

    fn set_enhanced(&mut self, on: bool) {
        self.enhanced = on;
        if on && self.pre.is_empty() {
            self.pre = vec![0.0; REV_PRE];
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> (f32, f32) {
        let fb = if self.longer <= 1.0 {
            self.fb + (LONG_FB - self.fb).max(0.0) * self.longer
        } else {
            let at = self.fb.max(LONG_FB);
            at + (LONGEST_FB - at).max(0.0) * (self.longer - 1.0) / 3.0
        };
        let damp = self.damp;
        let ap = |a: &mut Allpass, x: f32| {
            let b = a.b[a.i];
            a.b[a.i] = x + b * 0.5;
            a.i += 1;
            if a.i == a.b.len() {
                a.i = 0;
            }
            b - x
        };
        if self.enhanced && !self.pre.is_empty() {
            // 2-pole (12 dB/oct) ~180 Hz high-pass on reverb input so low-end
            // bass/kick energy doesn't muddy the room tail.
            self.hp_z[0] += (x - self.hp_z[0]) * REV_HP;
            let x1 = x - self.hp_z[0];
            self.hp_z[1] += (x1 - self.hp_z[1]) * REV_HP;
            let xh = x1 - self.hp_z[1];
            let w = self.pre_i;
            self.pre[w] = xh;
            let tap = |d: usize| self.pre[(w + REV_PRE - d) & (REV_PRE - 1)];
            let er_l = 0.35 * tap(331) - 0.28 * tap(617) + 0.22 * tap(911);
            let er_r = 0.35 * tap(419) - 0.28 * tap(733) + 0.22 * tap(1031);
            let xin = tap(864) * 0.015 + 1e-18;
            self.pre_i = (w + 1) & (REV_PRE - 1);
            self.mod_ph = wrap(self.mod_ph + 0.28 / SR);
            let ph = self.mod_ph;
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for (k, c) in self.cl.iter_mut().enumerate() {
                let len = c.b.len();
                let y = if k < 4 {
                    let sh = 1.2 * (1.0 + sin01(ph + 0.25 * k as f32));
                    let d = sh as usize;
                    let fr = sh - d as f32;
                    let i0 = (c.i + len - d) % len;
                    let i1 = (c.i + len - d - 1) % len;
                    c.b[i0] + (c.b[i1] - c.b[i0]) * fr
                } else {
                    c.b[c.i]
                };
                c.z = y * (1.0 - damp) + c.z * damp;
                c.b[c.i] = xin + c.z * fb;
                c.i += 1;
                if c.i == len {
                    c.i = 0;
                }
                l += y;
            }
            for (k, c) in self.cr.iter_mut().enumerate() {
                let len = c.b.len();
                let y = if k < 4 {
                    let sh = 1.2 * (1.0 + sin01(ph + 0.125 + 0.25 * k as f32));
                    let d = sh as usize;
                    let fr = sh - d as f32;
                    let i0 = (c.i + len - d) % len;
                    let i1 = (c.i + len - d - 1) % len;
                    c.b[i0] + (c.b[i1] - c.b[i0]) * fr
                } else {
                    c.b[c.i]
                };
                c.z = y * (1.0 - damp) + c.z * damp;
                c.b[c.i] = xin + c.z * fb;
                c.i += 1;
                if c.i == len {
                    c.i = 0;
                }
                r += y;
            }
            for a in self.al.iter_mut() {
                l = ap(a, l);
            }
            for a in self.ar.iter_mut() {
                r = ap(a, r);
            }
            return (l * 2.85 + er_l * 0.14, r * 2.85 + er_r * 0.14);
        }
        // a whisper of DC keeps the loops out of denormals
        let x = x * 0.015 + 1e-18;
        let comb = |c: &mut Comb| {
            let y = c.b[c.i];
            c.z = y * (1.0 - damp) + c.z * damp;
            c.b[c.i] = x + c.z * fb;
            c.i += 1;
            if c.i == c.b.len() {
                c.i = 0;
            }
            y
        };
        let mut l: f32 = self.cl.iter_mut().map(comb).sum();
        let mut r: f32 = self.cr.iter_mut().map(comb).sum();
        for a in self.al.iter_mut() {
            l = ap(a, l);
        }
        for a in self.ar.iter_mut() {
            r = ap(a, r);
        }
        (l * 3.0, r * 3.0)
    }
}

const DLEN: usize = 1 << 17;

/// A ping-pong delay (in on the left, crossing sides each repeat) with a
/// band-pass in the loop so repeats darken and thin; its time glides to a new
/// tempo rather than jumping.
#[derive(Clone)]
struct Delay {
    l: Vec<f32>,
    r: Vec<f32>,
    w: usize,
    time: f32,
    target: f32,
    fb: f32,
    lpk: f32,
    lz: [f32; 2],
    hz: [f32; 2],
}

impl Delay {
    fn new() -> Delay {
        Delay {
            l: vec![0.0; DLEN],
            r: vec![0.0; DLEN],
            w: 0,
            time: 12000.0,
            target: 12000.0,
            fb: 0.4,
            lpk: 0.4,
            lz: [0.0; 2],
            hz: [0.0; 2],
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> (f32, f32) {
        // kept inside the line (a time past it read garbage and went NaN)
        self.time = (self.time + (self.target - self.time) * 0.0001).clamp(1.0, DLEN as f32 - 2.0);
        let rp = self.w as f32 + DLEN as f32 - self.time;
        let i0 = rp as usize;
        let fr = rp - i0 as f32;
        let (a, b) = (i0 & (DLEN - 1), (i0 + 1) & (DLEN - 1));
        let dl = self.l[a] + (self.l[b] - self.l[a]) * fr;
        let dr = self.r[a] + (self.r[b] - self.r[a]) * fr;
        let mut tone = |i: usize, v: f32| {
            self.lz[i] += (v - self.lz[i]) * self.lpk;
            self.hz[i] += (self.lz[i] - self.hz[i]) * 0.02;
            self.lz[i] - self.hz[i]
        };
        let (fl, fr2) = (tone(0, dl), tone(1, dr));
        self.l[self.w] = x + fr2 * self.fb + 1e-18;
        self.r[self.w] = fl * self.fb + 1e-18;
        self.w = (self.w + 1) & (DLEN - 1);
        (dl, dr)
    }
}

const LOOK: usize = 48;

/// A lookahead peak limiter: the gain each sample needs, its minimum over the
/// next millisecond, a release, then a millisecond's moving average, applied
/// to the signal delayed a millisecond (so it is down before any peak arrives).
#[derive(Clone)]
struct Limiter {
    ceil: f32,
    dl: [[f32; 2]; LOOK],
    req: VecDeque<(u64, f32)>,
    avg: [f32; LOOK],
    sum: f64,
    g: f32,
    rel: f32,
    n: u64,
    i: usize,
}

impl Limiter {
    fn new(ceil: f32) -> Limiter {
        Limiter {
            ceil,
            dl: [[0.0; 2]; LOOK],
            req: VecDeque::with_capacity(LOOK + 2),
            avg: [1.0; LOOK],
            sum: LOOK as f64,
            g: 1.0,
            rel: 1.0 - (-1.0 / (0.08 * SR)).exp(),
            n: 0,
            i: 0,
        }
    }

    #[inline]
    fn tick(&mut self, l: f32, r: f32) -> (f32, f32) {
        let pk = l.abs().max(r.abs());
        let need = if pk > self.ceil { self.ceil / pk } else { 1.0 };
        while self.req.back().is_some_and(|&(_, v)| v >= need) {
            self.req.pop_back();
        }
        self.req.push_back((self.n, need));
        while self.req.front().is_some_and(|&(t, _)| t + (LOOK as u64) < self.n) {
            self.req.pop_front();
        }
        let m = self.req.front().map_or(1.0, |&(_, v)| v);
        self.g = if m < self.g { m } else { self.g + (m - self.g) * self.rel };
        self.sum += (self.g - self.avg[self.i]) as f64;
        self.avg[self.i] = self.g;
        let gs = (self.sum / LOOK as f64) as f32;
        let [ol, or] = self.dl[self.i];
        self.dl[self.i] = [l, r];
        self.i = (self.i + 1) % LOOK;
        self.n += 1;
        (ol * gs, or * gs)
    }
}

/// The master: an optional low-pass and tape wow (lo-fi), gain, a slow
/// leveller (half the way to the target loudness, within ±6 dB), a DC
/// blocker, a soft knee and the limiter.
#[derive(Clone)]
struct Master {
    gain: f32,
    target: f32,
    lp: f32,
    f: [Svf; 2],
    /// wow depth in samples, gliding to `wow_to` (a new piece's depth must
    /// not jump the read position: a splice)
    wow: f32,
    wow_to: f32,
    wrate: f32,
    wbuf: Vec<[f32; 2]>,
    wi: usize,
    wph: f32,
    fph: f32,
    dc: [f32; 4],
    ms: f32,
    agc: f32,
    /// how much of the level's error the leveller takes out (as a power),
    /// and the most it adds
    lk: f32,
    lmax: f32,
    /// the leveller held at unity (`MUSICBOX_NOLEVEL`, for tools/validate to
    /// hear a channel alone at its level in the mix)
    still: bool,
    lim: Limiter,
    /// a tilt: shelves below 250 Hz and above 2.5 kHz (linear gains; 1: flat),
    /// one-pole each, and their filters' state (left, right)
    lo_g: f32,
    hi_g: f32,
    lo_z: [f32; 2],
    hi_z: [f32; 2],
    /// the optimiser's on the tilt (dB, added to the genre's)
    tilt_add: (f32, f32),
    /// the listener's stereo width, bass and treble (1: as they are; the
    /// last two linear gains on shelves below 150 Hz and above 3.5 kHz),
    /// each as asked and as it glides there, and the shelves' state
    lis: [f32; 3],
    lis_s: [f32; 3],
    lis_z: [[f32; 2]; 2],
    /// the loudness going into those and coming out (mean squares, over a
    /// couple of seconds), and the gain that makes them the same (gliding to
    /// what the last block asked): they change the balance, not the loudness
    lis_ms: [f32; 2],
    lis_g: f32,
    lis_want: f32,
    enhanced: bool,
}

/// The tilt's shelves' corners' one-pole coefficients (250 Hz, 2.5 kHz).
const TILT_LO: f32 = 1.0 - 0.96780;
const TILT_HI: f32 = 1.0 - 0.72093;
/// The listener's bass and treble shelves' (150 Hz, 3.5 kHz).
const LIS_LO: f32 = 1.0 - 0.98056;
const LIS_HI: f32 = 1.0 - 0.63245;

impl Master {
    fn new() -> Master {
        Master {
            gain: 1.0,
            target: 0.2,
            lp: 20000.0,
            f: [Svf::default(); 2],
            wow: 0.0,
            wow_to: 0.0,
            wrate: 0.5,
            wbuf: vec![[0.0; 2]; 2048],
            wi: 0,
            wph: 0.0,
            fph: 0.0,
            dc: [0.0; 4],
            ms: 0.04,
            agc: 1.0,
            lk: 0.5,
            lmax: 2.0,
            still: std::env::var_os("MUSICBOX_NOLEVEL").is_some(),
            lim: Limiter::new(0.89),
            lo_g: 1.0,
            hi_g: 1.0,
            lo_z: [0.0; 2],
            hi_z: [0.0; 2],
            tilt_add: (0.0, 0.0),
            lis: [1.0; 3],
            lis_s: [1.0; 3],
            lis_z: [[0.0; 2]; 2],
            lis_ms: [0.0; 2],
            lis_g: 1.0,
            lis_want: 1.0,
            enhanced: false,
        }
    }

    /// The listener's stereo width, bass and treble (1: as they are).
    fn listen(&mut self, width: f32, bass: f32, treble: f32) {
        self.lis = [width, bass, treble];
    }

    /// The tilt: the lows (below 250 Hz) and highs (above 2.5 kHz) up or
    /// down (dB), the leveller keeping the loudness. A genre's balance of
    /// low, middle and high against its records' (tools/validate).
    fn set_tilt(&mut self, lo_db: f32, hi_db: f32) {
        self.lo_g = 10f32.powf((lo_db + self.tilt_add.0) / 20.0);
        self.hi_g = 10f32.powf((hi_db + self.tilt_add.1) / 20.0);
    }

    fn set_lp(&mut self, hz: f32) {
        self.lp = hz;
        for f in self.f.iter_mut() {
            f.set(hz, 0.05);
        }
    }

    #[inline]
    fn tick(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if self.lp < 19000.0 {
            l = self.f[0].lp(l);
            r = self.f[1].lp(r);
        }
        if self.lo_g != 1.0 || self.hi_g != 1.0 {
            let mut shelf = |x: f32, k: usize| {
                self.lo_z[k] += (x - self.lo_z[k]) * TILT_LO;
                self.hi_z[k] += (x - self.hi_z[k]) * TILT_HI;
                x + (self.lo_g - 1.0) * self.lo_z[k] + (self.hi_g - 1.0) * (x - self.hi_z[k])
            };
            l = shelf(l, 0);
            r = shelf(r, 1);
        }
        if self.lis_s != self.lis {
            // gliding (a turn would click), then there
            for (s, &to) in self.lis_s.iter_mut().zip(&self.lis) {
                *s += (to - *s) * 0.002;
                if (to - *s).abs() < 1e-4 {
                    *s = to;
                }
            }
        }
        let [width, bass, treble] = self.lis_s;
        let turned = self.lis_s != [1.0; 3];
        if turned || self.lis_g != 1.0 {
            let before = 0.5 * (l * l + r * r);
            if bass != 1.0 || treble != 1.0 {
                let z = &mut self.lis_z;
                let mut shelf = |x: f32, k: usize| {
                    z[0][k] += (x - z[0][k]) * LIS_LO;
                    z[1][k] += (x - z[1][k]) * LIS_HI;
                    x + (bass - 1.0) * z[0][k] + (treble - 1.0) * (x - z[1][k])
                };
                l = shelf(l, 0);
                r = shelf(r, 1);
            }
            if width != 1.0 {
                let (m, s) = (0.5 * (l + r), 0.5 * (l - r) * width);
                (l, r) = (m + s, m - s);
            }
            let k = 1.0 / (2.0 * SR);
            self.lis_ms[0] += (before - self.lis_ms[0]) * k;
            self.lis_ms[1] += (0.5 * (l * l + r * r) - self.lis_ms[1]) * k;
            self.lis_g += (if turned { self.lis_want } else { 1.0 } - self.lis_g) * 1e-4;
            if !turned && (self.lis_g - 1.0).abs() < 1e-4 {
                self.lis_g = 1.0;
            }
            l *= self.lis_g;
            r *= self.lis_g;
        }
        if self.wow_to > 0.0 || self.wow > 0.0 {
            self.wow += (self.wow_to - self.wow) * 2e-5;
            let len = self.wbuf.len();
            self.wbuf[self.wi] = [l, r];
            self.wph = wrap(self.wph + self.wrate / SR);
            self.fph = wrap(self.fph + 6.3 / SR);
            let d = 4.0 + self.wow * (1.0 + sin01(self.wph)) + 0.06 * self.wow * (1.0 + sin01(self.fph));
            let rp = self.wi as f32 + len as f32 - d;
            let i0 = rp as usize;
            let fr = rp - i0 as f32;
            let (a, b) = (self.wbuf[i0 % len], self.wbuf[(i0 + 1) % len]);
            l = a[0] + (b[0] - a[0]) * fr;
            r = a[1] + (b[1] - a[1]) * fr;
            self.wi = (self.wi + 1) % len;
        }
        l *= self.gain;
        r *= self.gain;
        self.ms += ((l * l + r * r) * 0.5 - self.ms) * (1.0 / (3.0 * SR));
        l *= self.agc;
        r *= self.agc;
        if self.enhanced {
            // subtle even-harmonic bus warmth; the DC blocker below strips its offset
            let warm = |x: f32| {
                let c = x.clamp(-1.5, 1.5);
                x + 0.022 * c * c
            };
            l = warm(l);
            r = warm(r);
        }
        // DC blocker (-3 dB at 4 Hz)
        let yl = l - self.dc[0] + 0.9995 * self.dc[1];
        let yr = r - self.dc[2] + 0.9995 * self.dc[3];
        self.dc = [l, yl, r, yr];
        let thr = if self.enhanced { 0.64 } else { 0.7 };
        let span = 1.0 - thr;
        let knee = |x: f32| {
            let a = x.abs();
            if a <= thr { x } else { (thr + span * soft((a - thr) / span)).copysign(x) }
        };
        let (l, r) = self.lim.tick(knee(yl), knee(yr));
        (l.clamp(-0.944, 0.944), r.clamp(-0.944, 0.944))
    }

    /// The leveller, and the gain the listener's width, bass and treble ask, once a block.
    fn block(&mut self, n: usize) {
        let [into, out] = self.lis_ms;
        self.lis_want = if out > 1e-12 && into > 1e-12 { (into / out).sqrt().clamp(0.25, 4.0) } else { 1.0 };
        if self.still {
            return;
        }
        let want = (self.target / (self.ms.sqrt() + 1e-6)).powf(self.lk).clamp(0.5, self.lmax);
        self.agc += (want - self.agc) * (n as f32 / (2.5 * SR));
    }
}

/// Noise textures: a riser (noise swept up a band-pass), wind (pinkish noise
/// through a wandering band-pass), vinyl crackle and hiss.
#[derive(Clone)]
struct Fx {
    riser_left: u32,
    riser_len: u32,
    riser_vel: f32,
    rf: [Svf; 2],
    wind: f32,
    wind_to: f32,
    wf: [Svf; 2],
    wz: [f32; 2],
    wwalk: f32,
    crackle: f32,
    crackle_rate: f32,
    /// rain: a soft noise bed and drops (a ping through a resonant band-pass)
    rain: f32,
    rain_to: f32,
    rz: [f32; 2],
    drop: Svf,
    dpan: f32,
    pop: f32,
    pan: f32,
    hiss: f32,
    hz: [f32; 2],
    n: Noise,
    n2: Noise,
}

impl Fx {
    fn new() -> Fx {
        Fx {
            riser_left: 0,
            riser_len: 1,
            riser_vel: 0.0,
            rf: [Svf::default(); 2],
            wind: 0.0,
            wind_to: 0.0,
            wf: [Svf::default(); 2],
            wz: [0.0; 2],
            wwalk: 0.0,
            crackle: 0.0,
            crackle_rate: 0.0,
            rain: 0.0,
            rain_to: 0.0,
            rz: [0.0; 2],
            drop: Svf::default(),
            dpan: 0.0,
            pop: 0.0,
            pan: 0.0,
            hiss: 0.0,
            hz: [0.0; 2],
            n: Noise(0x1234_5679),
            n2: Noise(0x0BAD_F00D),
        }
    }

    fn riser(&mut self, secs: f32, vel: f32) {
        self.riser_len = ((secs * SR) as u32).max(1);
        self.riser_left = self.riser_len;
        self.riser_vel = vel;
    }

    /// Adds into `buf`; whether anything sounded.
    fn render(&mut self, buf: &mut [[f32; 2]]) -> bool {
        let n = buf.len();
        let mut any = false;
        if self.riser_left > 0 {
            any = true;
            let x = 1.0 - self.riser_left as f32 / self.riser_len as f32;
            for f in self.rf.iter_mut() {
                f.set(220.0 * (x * 5.4).exp2(), 0.55);
            }
            let a = self.riser_vel * x * x;
            for o in buf.iter_mut() {
                if self.riser_left == 0 {
                    break;
                }
                let fade = (self.riser_left as f32 / 480.0).min(1.0);
                o[0] += self.rf[0].bp(self.n.next()) * a * fade;
                o[1] += self.rf[1].bp(self.n2.next()) * a * fade;
                self.riser_left -= 1;
            }
        }
        self.wind += (self.wind_to - self.wind) * (n as f32 / (3.0 * SR));
        if self.wind > 1e-4 {
            any = true;
            self.wwalk = (self.wwalk + self.n.next() * 0.01).clamp(-1.0, 1.0);
            let fc = 500.0 * (self.wwalk * 1.6).exp2();
            self.wf[0].set(fc, 0.6);
            self.wf[1].set(fc * 1.12, 0.6);
            for o in buf.iter_mut() {
                self.wz[0] += (self.n.next() - self.wz[0]) * 0.15;
                self.wz[1] += (self.n2.next() - self.wz[1]) * 0.15;
                o[0] += self.wf[0].bp(self.wz[0]) * self.wind * 2.0;
                o[1] += self.wf[1].bp(self.wz[1]) * self.wind * 2.0;
            }
        }
        self.rain += (self.rain_to - self.rain) * (n as f32 / (3.0 * SR));
        if self.rain > 1e-4 {
            any = true;
            for o in buf.iter_mut() {
                self.rz[0] += (self.n.next() - self.rz[0]) * 0.3;
                self.rz[1] += (self.n2.next() - self.rz[1]) * 0.3;
                let mut imp = 0.0;
                if self.n.next() * 0.5 + 0.5 < 30.0 / SR {
                    self.drop.set(1500.0 * (self.n2.next() * 1.5 + 1.6).exp2(), 0.96);
                    self.dpan = self.n2.next() * 0.8;
                    imp = self.n.next().abs() * 6.0;
                }
                let d = self.drop.bp(imp);
                o[0] += (self.rz[0] * 0.5 + d * (1.0 - self.dpan)) * self.rain;
                o[1] += (self.rz[1] * 0.5 + d * (1.0 + self.dpan)) * self.rain;
            }
        }
        if self.crackle > 0.0 {
            any = true;
            let p = self.crackle_rate / SR;
            for o in buf.iter_mut() {
                if self.n.next() * 0.5 + 0.5 < p {
                    let a = self.n2.next().abs();
                    self.pop = self.crackle * a * a * a * 4.0;
                    self.pan = self.n2.next() * 0.6;
                }
                let c = self.pop;
                self.pop *= -0.55;
                self.hz[0] += (self.n.next() - self.hz[0]) * 0.3;
                self.hz[1] += (self.n2.next() - self.hz[1]) * 0.3;
                o[0] += c * (1.0 - self.pan) + self.hz[0] * self.hiss;
                o[1] += c * (1.0 + self.pan) + self.hz[1] * self.hiss;
            }
        }
        any
    }
}

// ---------------------------------------------------------------- the synthesiser

const CH_KICK: usize = 0;
const CH_SNARE: usize = 1;
const CH_HAT: usize = 2;
const CH_PERC: usize = 3;
const CH_CYM: usize = 4;
const CH_BASS: usize = 5;
const CH_PAD: usize = 6;
const CH_ARP: usize = 7;
const CH_LEAD: usize = 8;
const CH_BELL: usize = 9;
const CH_KEYS: usize = 10;
const CH_DRONE: usize = 11;
const CH_FX: usize = 12;
const NCH: usize = 13;

/// Drum kinds: on the hat channel, closed and open; on the snare channel the
/// main hit (which opens the gated reverb) and a second; on the percussion
/// channel a rim, three toms and a shaker.
const HAT_C: u8 = 0;
const HAT_O: u8 = 1;
const RIM: u8 = 0;
const TOM_LO: u8 = 1;
const TOM_MID: u8 = 2;
const TOM_HI: u8 = 3;
const SHAKER: u8 = 4;

/// What the composer asks of the synthesiser.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ev {
    Hit {
        ch: u8,
        kind: u8,
        vel: f32,
    },
    /// `len`: seconds of gate
    Note {
        ch: u8,
        note: f32,
        vel: f32,
        len: f32,
        slide: bool,
    },
    Riser {
        secs: f32,
        vel: f32,
    },
}

#[derive(Clone)]
struct Channel {
    patch: Patch,
    voices: Vec<Voice>,
    mono: bool,
    drums: Vec<DrumPatch>,
    dv: Vec<Drum>,
    gain: f32,
    gain_s: f32,
    pan: f32,
    /// sends: reverb, delay, the second reverb (gate or rumble)
    rev: f32,
    dly: f32,
    rev2: f32,
    /// how deep the kick ducks it
    duck: f32,
    /// the cutoff's drift (a factor), smoothed
    cut: f32,
    cut_s: f32,
    /// a low-pass over the whole channel (Hz; off from 19 kHz), its ceiling, smoothed
    lp: f32,
    lp_base: f32,
    lp_s: f32,
    filt: [Svf; 2],
    filtering: bool,
    /// a slow swell of the level (an accordion's bellows): depth, rate (Hz), phase
    swell: f32,
    swell_s: f32,
    swell_rate: f32,
    swell_ph: f32,
    /// the stereo width of what it plays (1 as it is, 0 mono): a wide
    /// recording narrowed before the pan
    width: f32,
    buf: [[f32; 2]; BLOCK],
    /// the round robin the next sampled note (0) or hit (by its kind)
    /// takes: each cycles in order (a shaker's strokes down and up)
    rr: [u32; 8],
    /// a chorus's level (0: none): two delayed copies, their delays swung
    /// half a cycle apart, one to each side (an 80s polysynth's, a Juno's);
    /// its line (made when first wanted), where it writes, the swing's phase
    chorus: f32,
    cline: Vec<f32>,
    cw: usize,
    cph: f32,
    /// a second take's share on the right (0: none): what it plays on the
    /// left, and on the right a copy a little late, its lateness wandering
    /// as a player's does (a part double-tracked, panned hard); its line,
    /// where it writes, the wander's phases
    double: f32,
    dline: Vec<f32>,
    dw: usize,
    dph: [f32; 2],
    /// the optimiser's level on it, and its spread on the pan (1: as written)
    trim: f32,
    spread: f32,
    /// gentle 1-pole low-cut (high-pass) on non-bass channels in enhanced mode
    hp_k: f32,
    hp_z: [f32; 2],
}

/// The chorus's line (21 ms), its delay and swing (s), and the swing's rate (Hz).
const CHORUS_LEN: usize = 1024;
const CHORUS_DELAY: f32 = 0.007;
const CHORUS_DEPTH: f32 = 0.0025;
const CHORUS_RATE: f32 = 0.6;
/// The second take's lateness (s), how far it wanders, and the wander's two rates (Hz).
const DOUBLE_DELAY: f32 = 0.014;
const DOUBLE_DEPTH: f32 = 0.0008;
const DOUBLE_RATES: [f32; 2] = [0.23, 0.071];

/// A chorus's or a double's line, `secs` back from where it writes (`w`).
fn tap(line: &[f32], w: usize, secs: f32) -> f32 {
    let back = secs * SR;
    let i = back as usize;
    let fr = back - i as f32;
    let a = line[(w + CHORUS_LEN - i) % CHORUS_LEN];
    let b = line[(w + CHORUS_LEN - i - 1) % CHORUS_LEN];
    a + (b - a) * fr
}

impl Channel {
    fn new(voices: usize, drums: usize) -> Channel {
        Channel {
            patch: PATCH,
            voices: vec![VOICE; voices],
            mono: false,
            drums: Vec::new(),
            dv: vec![DRUMV; drums],
            gain: 0.0,
            gain_s: 0.0,
            pan: 0.0,
            rev: 0.0,
            dly: 0.0,
            rev2: 0.0,
            duck: 0.0,
            cut: 1.0,
            cut_s: 1.0,
            lp: 20000.0,
            lp_base: 20000.0,
            lp_s: 20000.0,
            filt: [Svf::default(); 2],
            filtering: false,
            swell: 0.0,
            swell_s: 0.0,
            swell_rate: 0.5,
            swell_ph: 0.0,
            width: 1.0,
            buf: [[0.0; 2]; BLOCK],
            rr: [0; 8],
            chorus: 0.0,
            cline: Vec::new(),
            cw: 0,
            cph: 0.0,
            double: 0.0,
            dline: Vec::new(),
            dw: 0,
            dph: [0.0, 0.37],
            trim: 1.0,
            spread: 1.0,
            hp_k: 0.0,
            hp_z: [0.0; 2],
        }
    }

    /// Renders the block into `buf`; whether anything sounded. (The swell
    /// keeps time whether or not the channel sounds.)
    fn render(&mut self, n: usize, bank: Option<&Bank>) -> bool {
        self.swell_s += (self.swell - self.swell_s) * 0.02;
        self.swell_ph = wrap(self.swell_ph + self.swell_rate * n as f32 / SR);
        let Channel { voices, dv, buf, .. } = self;
        let buf = &mut buf[..n];
        buf.fill([0.0; 2]);
        self.cut_s += (self.cut - self.cut_s) * 0.02;
        let mut any = false;
        for v in voices.iter_mut().filter(|v| v.on) {
            v.render(self.cut_s, buf, bank);
            any = true;
        }
        for d in dv.iter_mut().filter(|d| d.on) {
            d.render(buf, bank);
            any = true;
        }
        any
    }

    /// A hit of drum `kind`; on the hat channel (`hats`) a closed hat
    /// chokes the open one.
    fn hit(&mut self, hats: bool, kind: u8, vel: f32, seed: u32, bank: Option<&Bank>) {
        if self.drums.is_empty() || self.dv.is_empty() {
            return;
        }
        if hats && kind == HAT_C {
            for d in self.dv.iter_mut().filter(|d| d.on && d.kind == HAT_O) {
                d.choke();
            }
        }
        let p = self.drums[(kind as usize).min(self.drums.len() - 1)];
        let i = self
            .dv
            .iter()
            .position(|d| !d.on)
            .unwrap_or_else(|| (0..self.dv.len()).max_by_key(|&i| self.dv[i].t).unwrap_or(0));
        let k = (kind as usize).min(7);
        self.dv[i].start(&p, kind, vel, seed, bank, self.rr[k]);
        self.rr[k] = self.rr[k].wrapping_add(1);
        // the SoundFont's exclusive classes (an open hat, its pedal and closed hats)
        let ex = self.dv[i].sm.excl;
        if ex != 0 && self.dv[i].sm.n > 0 {
            for (j, d) in self.dv.iter_mut().enumerate() {
                if j != i && d.on && d.sm.n > 0 && d.sm.excl == ex {
                    d.choke();
                }
            }
        }
    }

    /// The channel filter, then into the buses.
    /// (`dly`, `more`: its sends to the delay and to the listener's echo,
    /// `es`; `chorus`: its chorus's level and swing, as the listener has them.)
    #[allow(clippy::too_many_arguments)]
    fn mix(
        &mut self,
        n: usize,
        sc: &[f32],
        dry: &mut [[f32; 2]],
        rs: &mut [f32],
        ds: &mut [f32],
        r2s: &mut [f32],
        (dly, more): (f32, f32),
        (chorus, swing): (f32, f32),
        es: &mut [f32],
    ) {
        self.lp_s += (self.lp - self.lp_s) * 0.03;
        let on = self.lp_s < 19000.0;
        if on && !self.filtering {
            // coming in near the top of the range, the filter all but follows
            // its input: start it from there, not from stale state
            for (k, f) in self.filt.iter_mut().enumerate() {
                f.ic1 = 0.0;
                f.ic2 = self.buf[0][k];
            }
        }
        self.filtering = on;
        if on {
            for f in self.filt.iter_mut() {
                f.set(self.lp_s, 0.1);
            }
            for o in self.buf[..n].iter_mut() {
                o[0] = self.filt[0].lp(o[0]);
                o[1] = self.filt[1].lp(o[1]);
            }
        }
        if self.hp_k > 0.0 {
            let k = self.hp_k;
            for o in self.buf[..n].iter_mut() {
                self.hp_z[0] += (o[0] - self.hp_z[0]) * k;
                self.hp_z[1] += (o[1] - self.hp_z[1]) * k;
                o[0] -= self.hp_z[0];
                o[1] -= self.hp_z[1];
            }
        }
        if self.width != 1.0 {
            for o in self.buf[..n].iter_mut() {
                let (m, d) = (0.5 * (o[0] + o[1]), 0.5 * (o[0] - o[1]) * self.width);
                *o = [m + d, m - d];
            }
        }
        if chorus > 0.0 {
            if self.cline.is_empty() {
                self.cline = vec![0.0; CHORUS_LEN];
            }
            // the dry a little down, so it is no louder for the copies
            let dry = 1.0 / (1.0 + 0.5 * chorus);
            let depth = CHORUS_DEPTH * swing;
            for o in self.buf[..n].iter_mut() {
                self.cline[self.cw] = 0.5 * (o[0] + o[1]);
                self.cph = wrap(self.cph + CHORUS_RATE / SR);
                let l = tap(&self.cline, self.cw, CHORUS_DELAY + depth * sin01(self.cph));
                let r = tap(&self.cline, self.cw, CHORUS_DELAY + depth * sin01(self.cph + 0.5));
                *o = [(o[0] + chorus * l) * dry, (o[1] + chorus * r) * dry];
                self.cw = (self.cw + 1) % CHORUS_LEN;
            }
        }
        if self.double > 0.0 {
            if self.dline.is_empty() {
                self.dline = vec![0.0; CHORUS_LEN];
            }
            for o in self.buf[..n].iter_mut() {
                let m = 0.5 * (o[0] + o[1]);
                self.dline[self.dw] = m;
                self.dph = [wrap(self.dph[0] + DOUBLE_RATES[0] / SR), wrap(self.dph[1] + DOUBLE_RATES[1] / SR)];
                let late = DOUBLE_DELAY + DOUBLE_DEPTH * 0.5 * (sin01(self.dph[0]) + sin01(self.dph[1]));
                let take = tap(&self.dline, self.dw, late);
                *o = [m, m + (take - m) * self.double];
                self.dw = (self.dw + 1) % CHORUS_LEN;
            }
        }
        self.gain_s += (self.gain - self.gain_s) * 0.05;
        let mut g = self.gain_s * self.trim;
        if self.swell_s > 1e-4 {
            g *= 1.0 - self.swell_s * (0.5 - 0.5 * sin01(self.swell_ph));
        }
        let pan = self.pan * self.spread;
        let gl = g * (1.0 - pan).min(1.0);
        let gr = g * (1.0 + pan).min(1.0);
        for i in 0..n {
            let d = 1.0 - self.duck * sc[i];
            let l = self.buf[i][0] * gl * d;
            let r = self.buf[i][1] * gr * d;
            dry[i][0] += l;
            dry[i][1] += r;
            let m = (l + r) * 0.5;
            rs[i] += m * self.rev;
            ds[i] += m * dly;
            r2s[i] += m * self.rev2;
        }
        if more > 0.0 {
            for i in 0..n {
                es[i] += (self.buf[i][0] * gl + self.buf[i][1] * gr) * 0.5 * (1.0 - self.duck * sc[i]) * more;
            }
        }
    }
}

/// The listener's effects, per cent (100: as the genre has it, the music
/// byte for byte as it was; 0: none; up to `EFFECT_MAX`), by `FX_NAMES`: the
/// reverb (past 100 wetter, its tail longer), the echo (past 100 one of its
/// own, three steps late, repeats the tunes), the chorus (past 100 the
/// synthesisers', keys', guitars' and pads' copies, swung wider), the stereo
/// width (0 mono), the bass (below about 150 Hz) and the treble (above about
/// 3.5 kHz), the last two as gains (200: twice as loud).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects(pub [u32; NFX]);

pub const NFX: usize = 6;
pub const FX_REVERB: usize = 0;
pub const FX_ECHO: usize = 1;
pub const FX_CHORUS: usize = 2;
pub const FX_WIDTH: usize = 3;
pub const FX_BASS: usize = 4;
pub const FX_TREBLE: usize = 5;
/// Each effect's name, as its flag has it (--reverb).
pub const FX_NAMES: [&str; NFX] = ["reverb", "echo", "chorus", "width", "bass", "treble"];

impl Default for Effects {
    fn default() -> Effects {
        Effects([100; NFX])
    }
}

/// The most each effect goes to, and the step a key moves it.
pub const EFFECT_MAX: u32 = 500;
pub const EFFECT_STEP: u32 = 10;

impl Effects {
    /// As two numbers of three effects each, ten bits an effect (for the
    /// browser, whose numbers are 32 bits), and back.
    pub fn halves(self) -> (u32, u32) {
        let half = |v: &[u32]| v.iter().enumerate().fold(0, |c, (k, &x)| c | x.min(EFFECT_MAX) << (10 * k));
        (half(&self.0[..3]), half(&self.0[3..]))
    }

    pub fn from_halves(lo: u32, hi: u32) -> Effects {
        Effects(std::array::from_fn(|k| ((if k < 3 { lo } else { hi }) >> (10 * (k % 3)) & 0x3FF).min(EFFECT_MAX)))
    }

    /// As one number (for an atomic), and back.
    pub fn code(self) -> u64 {
        let (lo, hi) = self.halves();
        lo as u64 | (hi as u64) << 32
    }

    pub fn from_code(c: u64) -> Effects {
        Effects::from_halves(c as u32, (c >> 32) as u32)
    }

    /// The flags that ask for these (none at 100 %).
    pub fn flags(self) -> String {
        (0..NFX).filter(|&k| self.0[k] != 100).map(|k| format!(" --{} {}", FX_NAMES[k], self.0[k])).collect()
    }
}

/// The listener's echo's sends past 100 %, per channel (the tunes', a little
/// of the pad's), at 200 %; its feedback there; how much of it goes on to the
/// reverb.
const ECHO_SEND: [f32; NCH] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.35, 0.45, 0.35, 0.3, 0.0, 0.0];
const ECHO_FB: (f32, f32) = (0.3, 0.5);
const ECHO_REV: f32 = 0.2;
/// Past 200 % of the reverb: how far its wet may stand over the music (2:
/// 6 dB), and its wet at 200 % (`room` there).
const WET_MOST: f32 = 2.0;
const ROOM_200: f32 = 4.0;

/// Past 200 % of the echo: the sends' growth (half as fast as up to 200) and the feedback at 500 %.
const ECHO_MORE: f32 = 0.5;
const ECHO_FB_MOST: f32 = 0.75;

/// The listener's chorus past 100 %, per channel: the level it adds at
/// 500 % (the tunes, keys, pads and drones; a little on the bass; none on
/// the drums), and how much wider the copies swing there.
const CHORUS_ADD: [f32; NCH] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.25, 0.8, 0.6, 0.6, 0.5, 0.6, 0.5, 0.0];
const CHORUS_SWING: f32 = 1.0;

/// What the second reverb does: nothing, gate (synthwave's snare), rumble (techno's kick).
const R2_OFF: u8 = 0;
const R2_GATE: u8 = 1;
const R2_RUMBLE: u8 = 2;

#[derive(Clone)]
struct Synth {
    ch: Vec<Channel>,
    rev: Reverb,
    rev_wet: f32,
    rev_s: f32,
    /// the optimiser's on the reverb's send (1: as written)
    rev_k: f32,
    dly: Delay,
    dly_out: f32,
    dly_rev: f32,
    /// the listener's effects as asked; the reverb's wet, the echo and the
    /// chorus as they come of them (1: as the genre has them); the echo's
    /// own line (made when first wanted), and a step's length (samples, as
    /// the bar playing has it) for its time
    heard: Effects,
    room: f32,
    echo: f32,
    chorus: f32,
    more: Option<Box<Delay>>,
    step: f32,
    /// past 200 % of the reverb: the music's and the reverb's levels
    /// (mean squares, over a couple of seconds), and what they ask (gliding):
    /// the reverb held to `WET_MOST` over the music, and all of it as loud as
    /// at 200 % (1, 1: as they come)
    ms_dry: f32,
    ms_wet: f32,
    wet_cap: f32,
    room_gain: f32,
    rev2: Reverb,
    r2mode: u8,
    r2gain: f32,
    gate: f32,
    gate_left: u32,
    gate_hold: u32,
    gate_rel: f32,
    r2lp: [Svf; 2],
    sc: f32,
    sc_att: u32,
    sc_rel: f32,
    fx: Fx,
    m: Master,
    noise: Noise,
    /// the channels heard (bit k: channel k; 0: all): `MUSICBOX_SOLO`, for
    /// tools/validate to hear an instrument alone
    solo: u32,
    dry: [[f32; 2]; BLOCK],
    rs: [f32; BLOCK],
    ds: [f32; BLOCK],
    r2s: [f32; BLOCK],
    es: [f32; BLOCK],
    scb: [f32; BLOCK],
    enhanced: bool,
}

/// `MUSICBOX_SOLO`'s channels (names, comma-separated: kick, snare, hat,
/// perc, cym, bass, pad, arp, lead, bell, keys, drone, fx) as a mask; 0
/// (all heard) when it is unset.
fn solo_mask() -> u32 {
    const NAMES: [&str; NCH] =
        ["kick", "snare", "hat", "perc", "cym", "bass", "pad", "arp", "lead", "bell", "keys", "drone", "fx"];
    let Ok(v) = std::env::var("MUSICBOX_SOLO") else { return 0 };
    v.split(',').filter_map(|n| NAMES.iter().position(|&x| x == n.trim())).fold(0, |m, k| m | 1 << k)
}

impl Synth {
    fn set_enhanced(&mut self, on: bool) {
        self.enhanced = on;
        self.rev.set_enhanced(on);
        self.m.enhanced = on;
        // gentle low-cuts clear low-end mud from non-bass channels while keeping
        // kick, bass, drone and piano/pad warmth intact
        const HP_HZ: [f32; NCH] = [
            0.0,   // kick
            85.0,  // snare
            280.0, // hat
            65.0,  // perc (toms stay full)
            280.0, // cym
            0.0,   // bass
            70.0,  // pad
            115.0, // arp
            115.0, // lead
            115.0, // bell
            70.0,  // keys (piano left hand stays warm)
            0.0,   // drone
            90.0,  // fx
        ];
        for (ci, c) in self.ch.iter_mut().enumerate() {
            let hz = if on { HP_HZ[ci] } else { 0.0 };
            c.hp_k = if hz > 0.0 { 1.0 - (-std::f32::consts::TAU * hz / SR).exp() } else { 0.0 };
            for v in &mut c.voices {
                v.enhanced = on;
            }
        }
    }

    /// Silences whatever rings (the voices, the drums, the reverbs' and the
    /// delay's tails), the settings kept: a piece to start on its own.
    fn hush(&mut self) {
        for c in &mut self.ch {
            c.hp_z = [0.0; 2];
            for v in &mut c.voices {
                v.on = false;
                v.amp.stage = IDLE;
                v.amp.level = 0.0;
                v.tone_z = [0.0; 2];
            }
            for d in &mut c.dv {
                d.on = false;
            }
        }
        for r in [&mut self.rev, &mut self.rev2] {
            for c in r.cl.iter_mut().chain(r.cr.iter_mut()) {
                c.b.fill(0.0);
                c.z = 0.0;
            }
            for a in r.al.iter_mut().chain(r.ar.iter_mut()) {
                a.b.fill(0.0);
            }
            r.pre.fill(0.0);
            r.pre_i = 0;
            r.hp_z = [0.0; 2];
        }
        for d in std::iter::once(&mut self.dly).chain(self.more.as_deref_mut()) {
            d.l.fill(0.0);
            d.r.fill(0.0);
            d.lz = [0.0; 2];
            d.hz = [0.0; 2];
        }
    }

    /// The listener's effects, and back. Past 100 % the reverb's wet goes
    /// as the square (four times at 200 %, 25 at 500: the genre's own is
    /// often 30 dB under the music).
    fn effects(&self) -> Effects {
        self.heard
    }

    fn set_effects(&mut self, e: Effects) {
        if e == self.heard {
            return;
        }
        self.heard = e;
        let pc = |k: usize| e.0[k] as f32 / 100.0;
        let r = pc(FX_REVERB);
        self.room = if r > 1.0 { r * r } else { r };
        self.echo = pc(FX_ECHO);
        self.rev.longer = (r - 1.0).clamp(0.0, 4.0);
        if self.echo > 1.0 && self.more.is_none() {
            self.more = Some(Box::new(Delay::new()));
        }
        self.chorus = pc(FX_CHORUS);
        self.m.listen(pc(FX_WIDTH), pc(FX_BASS), pc(FX_TREBLE));
    }

    fn new(genre: usize) -> Synth {
        // voices per channel (tonal, drums)
        const POOL: [(usize, usize); NCH] =
            [(0, 2), (0, 4), (0, 4), (0, 4), (0, 4), (2, 0), (16, 0), (8, 0), (4, 0), (8, 0), (16, 0), (6, 0), (0, 0)];
        // the room: a mix's between its two genres'
        let room = |g: usize| match g {
            AMBIENT => 1.35,
            TECHNO => 1.0,
            SYNTHWAVE => 1.1,
            LOFI => 0.8,
            TAVERN => 0.65,
            SKA => 0.85,
            MARIACHI => 0.85,
            INDONESIAN => 1.0,
            STARCONFLICT => 1.3,
            CELTIC => 0.75,
            WESTERN => 1.1,
            g if is_styled(g) => room_styled(g),
            _ => 0.9,
        };
        let (writer, drummer) = parts(genre);
        let size = drummer.map_or(room(writer), |d| 0.5 * (room(writer) + room(d)));
        let techno = writer == TECHNO || drummer == Some(TECHNO);
        let mut r2lp = [Svf::default(); 2];
        for f in r2lp.iter_mut() {
            f.set(110.0, 0.1);
        }
        Synth {
            ch: POOL.iter().map(|&(v, d)| Channel::new(v, d)).collect(),
            rev: Reverb::new(size),
            rev_wet: 0.3,
            rev_s: 0.3,
            rev_k: 1.0,
            dly: Delay::new(),
            dly_out: 1.0,
            dly_rev: 0.2,
            heard: Effects::default(),
            room: 1.0,
            echo: 1.0,
            chorus: 1.0,
            more: None,
            ms_dry: 0.0,
            ms_wet: 0.0,
            wet_cap: 1.0,
            room_gain: 1.0,
            step: 6000.0,
            rev2: Reverb::new(if techno { 1.3 } else { 0.7 }),
            r2mode: R2_OFF,
            r2gain: 1.0,
            gate: 0.0,
            gate_left: 0,
            gate_hold: 12000,
            gate_rel: t60(0.04),
            r2lp,
            sc: 0.0,
            sc_att: 0,
            sc_rel: (-1.0 / (0.12 * SR)).exp(),
            fx: Fx::new(),
            m: Master::new(),
            noise: Noise(0x9E37_79B9),
            solo: solo_mask(),
            dry: [[0.0; 2]; BLOCK],
            rs: [0.0; BLOCK],
            ds: [0.0; BLOCK],
            r2s: [0.0; BLOCK],
            es: [0.0; BLOCK],
            scb: [0.0; BLOCK],
            enhanced: false,
        }
    }

    /// The optimiser's settings `t` (`tuned::KNOBS`) on the mix: each
    /// channel's level and spread, the reverb, the tilt.
    fn tune(&mut self, t: &[f32; tuned::NKNOBS]) {
        for (k, c) in self.ch.iter_mut().enumerate() {
            c.trim = 10f32.powf(t[k] / 20.0);
            c.spread = t[tuned::K_SPREAD];
        }
        self.rev_k = t[tuned::K_REVERB];
        self.m.tilt_add = (t[tuned::K_TILT_LO], t[tuned::K_TILT_HI]);
        self.m.set_tilt(0.0, 0.0);
    }

    fn fire(&mut self, e: Ev) {
        let seed = self.noise.seed();
        let bank = samples::bank();
        match e {
            Ev::Hit { ch, kind, vel } => {
                let ch = ch as usize;
                // the sidechain: the kick proper (not a frame drum's light
                // strokes, not a ghost)
                if ch == CH_KICK && kind == 0 && vel >= 0.5 {
                    self.sc_att = (0.003 * SR) as u32;
                }
                if ch == CH_SNARE && kind == 0 {
                    self.gate_left = self.gate_hold;
                }
                self.ch[ch].hit(ch == CH_HAT, kind, vel, seed, bank);
            }
            Ev::Note { ch, note, vel, len, slide } => {
                let c = &mut self.ch[ch as usize];
                if c.voices.is_empty() {
                    return;
                }
                let i = if c.mono {
                    0
                } else {
                    // a free voice, else the quietest releasing one, else the oldest
                    c.voices.iter().position(|v| !v.on).unwrap_or_else(|| {
                        let rel = (0..c.voices.len())
                            .filter(|&i| c.voices[i].amp.stage == RELEASE)
                            .min_by(|&a, &b| c.voices[a].amp.level.total_cmp(&c.voices[b].amp.level));
                        rel.unwrap_or_else(|| (0..c.voices.len()).max_by_key(|&i| c.voices[i].age).unwrap_or(0))
                    })
                };
                let p = c.patch;
                c.voices[i].start(&p, note, vel, (len * SR) as i64, slide, seed, bank, c.rr[0]);
                c.rr[0] = c.rr[0].wrapping_add(1);
            }
            Ev::Riser { secs, vel } => self.fx.riser(secs, vel),
        }
    }

    /// Renders up to BLOCK frames, interleaved stereo.
    fn render(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        let sc_k = 1.0 - (-1.0 / (0.0015 * SR)).exp();
        for i in 0..n {
            if self.sc_att > 0 {
                self.sc += (1.0 - self.sc) * sc_k;
                self.sc_att -= 1;
            } else {
                self.sc *= self.sc_rel;
            }
            self.scb[i] = self.sc;
        }
        self.dry[..n].fill([0.0; 2]);
        self.rs[..n].fill(0.0);
        self.ds[..n].fill(0.0);
        self.r2s[..n].fill(0.0);
        let more = (self.echo - 1.0).max(0.0);
        if more > 0.0 {
            self.es[..n].fill(0.0);
        }
        let as_written = self.echo.min(1.0);
        // (the sends past 200 % grow half as fast)
        let send = if more > 1.0 { 1.0 + (more - 1.0) * ECHO_MORE } else { more };
        let ck = self.chorus;
        let Synth { ch, fx, dry, rs, ds, r2s, es, scb, solo, .. } = self;
        let bank = samples::bank();
        for (ci, c) in ch.iter_mut().enumerate() {
            let mut any = c.render(n, bank);
            if ci == CH_FX {
                any |= fx.render(&mut c.buf[..n]);
            }
            if any && (*solo == 0 || *solo >> ci & 1 == 1) {
                let sends = (c.dly * as_written, ECHO_SEND[ci] * send);
                // the listener's chorus: the genre's own down to none, or
                // past 100 % more of it, and on more of the parts
                let chorus = if ck > 1.0 {
                    let x = (ck - 1.0) / 4.0;
                    (c.chorus + CHORUS_ADD[ci] * x, 1.0 + CHORUS_SWING * x)
                } else {
                    (c.chorus * ck, 1.0)
                };
                c.mix(
                    n,
                    &scb[..n],
                    &mut dry[..n],
                    &mut rs[..n],
                    &mut ds[..n],
                    &mut r2s[..n],
                    sends,
                    chorus,
                    &mut es[..n],
                );
            }
        }
        self.rev_s += (self.rev_wet * self.rev_k * self.room - self.rev_s) * 0.01;
        // the listener's echo: three steps late (at most a second), its
        // repeats longer the more of it
        let mut echoed = None;
        if more > 0.0
            && let Some(d) = self.more.as_deref_mut()
        {
            d.target = (3.0 * self.step).min(SR);
            d.fb = if more > 1.0 {
                ECHO_FB.1 + (ECHO_FB_MOST - ECHO_FB.1) * (more - 1.0) / 3.0
            } else {
                ECHO_FB.0 + (ECHO_FB.1 - ECHO_FB.0) * more
            };
            d.lpk = 0.3;
            echoed = Some(d);
        }
        // past 200 % of the reverb, its levels measured; what they ask, from
        // the last block's (and back to as they come, once under 200 again)
        let big = self.room > ROOM_200;
        if big || self.wet_cap != 1.0 || self.room_gain != 1.0 {
            let (mut cap, mut gain) = (1.0, 1.0);
            if big && self.ms_dry > 1e-9 && self.ms_wet > 1e-12 {
                cap = (WET_MOST * (self.ms_dry / self.ms_wet).sqrt()).min(1.0);
                let at_200 = self.ms_dry + self.ms_wet * (ROOM_200 / self.room).powi(2);
                gain = (at_200 / (self.ms_dry + self.ms_wet * cap * cap)).sqrt().min(1.0);
            }
            self.wet_cap += (cap - self.wet_cap) * 0.05;
            self.room_gain += (gain - self.room_gain) * 0.05;
            if !big && (self.wet_cap - 1.0).abs() < 1e-4 && (self.room_gain - 1.0).abs() < 1e-4 {
                (self.wet_cap, self.room_gain) = (1.0, 1.0);
            }
        }
        let held = self.wet_cap != 1.0 || self.room_gain != 1.0;
        let ms_k = 1.0 / (2.0 * SR);
        for i in 0..n {
            let (mut dl, mut dr) = self.dly.tick(self.ds[i]);
            let mut send = self.rs[i] + (dl + dr) * self.dly_rev;
            (dl, dr) = (dl * self.dly_out, dr * self.dly_out);
            if let Some(d) = echoed.as_deref_mut() {
                let (a, b) = d.tick(self.es[i]);
                (dl, dr) = (dl + a, dr + b);
                send += (a + b) * ECHO_REV;
            }
            let (rl, rr) = self.rev.tick(send);
            let mut l = self.dry[i][0] + dl + rl * self.rev_s;
            let mut r = self.dry[i][1] + dr + rr * self.rev_s;
            if big {
                let (ml, mr) = (self.dry[i][0] + dl, self.dry[i][1] + dr);
                let (wl, wr) = (rl * self.rev_s, rr * self.rev_s);
                self.ms_dry += (0.5 * (ml * ml + mr * mr) - self.ms_dry) * ms_k;
                self.ms_wet += (0.5 * (wl * wl + wr * wr) - self.ms_wet) * ms_k;
            }
            if held {
                l = (self.dry[i][0] + dl + rl * self.rev_s * self.wet_cap) * self.room_gain;
                r = (self.dry[i][1] + dr + rr * self.rev_s * self.wet_cap) * self.room_gain;
            }
            if self.r2mode != R2_OFF {
                let (a, b) = self.rev2.tick(self.r2s[i]);
                if self.r2mode == R2_GATE {
                    if self.gate_left > 0 {
                        self.gate_left -= 1;
                        self.gate += (1.0 - self.gate) * 0.02;
                    } else {
                        self.gate *= self.gate_rel;
                    }
                    l += a * self.gate * self.r2gain;
                    r += b * self.gate * self.r2gain;
                } else {
                    let m = self.r2lp[0].lp((a + b) * 0.5);
                    let m = self.r2lp[1].lp(m);
                    let m = soft(m * 2.0) * self.r2gain * (1.0 - 0.9 * self.scb[i]);
                    l += m;
                    r += m;
                }
            }
            let (l, r) = self.m.tick(l, r);
            out[2 * i] = l;
            out[2 * i + 1] = r;
        }
        self.m.block(n);
    }
}

// ---------------------------------------------------------------- music theory

const MODES: [[i32; 7]; 7] = [
    [0, 2, 4, 5, 7, 9, 11], // ionian
    [0, 2, 3, 5, 7, 9, 10], // dorian
    [0, 1, 3, 5, 7, 8, 10], // phrygian
    [0, 2, 4, 6, 7, 9, 11], // lydian
    [0, 2, 4, 5, 7, 9, 10], // mixolydian
    [0, 2, 3, 5, 7, 8, 10], // aeolian
    [0, 2, 3, 5, 7, 8, 11], // harmonic minor
];
const IONIAN: usize = 0;
const LYDIAN: usize = 3;
const MIXOLYDIAN: usize = 4;
const AEOLIAN: usize = 5;

/// Semitones above the tonic of scale degree `deg` (0: the tonic; 7: an octave up).
fn deg_semi(mode: usize, deg: i32) -> i32 {
    deg.div_euclid(7) * 12 + MODES[mode][deg.rem_euclid(7) as usize]
}

/// Chord progressions, eight bars each (a numeral a bar; A+B: two chords in
/// the bar), by genre and by the mode's colour (major: ionian, lydian,
/// mixolydian; minor: the rest). Borrowed chords, secondary dominants,
/// suspensions, sevenths and ninths; inversions (^1, ^2) for bass lines that move.
const AMB_MAJ: &[&str] = &[
    "Imaj7 Imaj7^1 IVmaj7 IVmaj7 vi9 V^1 IVmaj9 Vsus4",
    "Iadd9 V^1 vi7 iii7 IVmaj7 Iadd9^1 ii9 Vsus4",
    "I69 II vi9 IVmaj7 I69 II IVmaj9 Vsus4",
    "IVmaj7 V^1 vi9 Iadd9^1 IVmaj9 iii7 ii9 Vsus4",
    "Isus2 bVIImaj7 IVadd9 Isus2 vi9 IVmaj7 bVIImaj7 Vsus4",
    "Imaj7 vi9 IVmaj9 iv6 Iadd9 iii7 vi7 V7sus4",
    "vi9 IVmaj7 Imaj7 V^1 vi9 IVmaj7 bVIImaj7 Vsus4",
    "Imaj9 iii7 IVmaj7 V7/vi vi9 V^1 IVmaj7 iv6",
];
const AMB_MIN: &[&str] = &[
    "i9 IV9 i9 IV9 bVImaj7 bVIImaj7 i9 V7sus4",
    "i7 bVImaj7 bIIImaj7 bVII i7 iv9 bVImaj7 V7sus4",
    "i9 bVIImaj7 bVImaj7 bVIImaj7 i9 iv9 bIIImaj7 bVII",
    "iv9 bVII bIIImaj7 bVImaj7 iim7b5 V7sus4 i9 i9",
    "i9 i9^2 bVImaj7 bVImaj7 iv9 bVII bIIImaj7 V7sus4",
    "bVImaj7 bVII i9 v7 bVImaj7 bVII bIIImaj7 bVIIsus4",
];
const TECH_MIN: &[&str] = &[
    "i7 i7 i7 i7 bVI bVI bVII bVII",
    "i9 i9 iv9 iv9 i9 i9 bVIImaj7 bVIImaj7",
    "i7 i7 bIIImaj7 bIIImaj7 i7 i7 v7 v7",
    "i7 i7 i7 i7 i7 i7 i7 i7",
    "i7 bII i7 bII i7 bII bVII bVII",
    "i9 i9 i9 i9 bVImaj7 bVImaj7 iv7 iv7",
    "i11 i11 bVII bVII i11 i11 bVI bVII",
    "i7 i7 iv7 iv7 bVImaj7 bVImaj7 V7sus4 V7sus4",
];
const SW_MAJ: &[&str] = &[
    "I V vi IV I V^1 vi IV",
    "vi IV I V vi IV bVII V",
    "I iii IV V I iii bVII IV",
    "IV V iii vi ii V I I",
    "I V^1 vi I^2 IV I^1 ii V7",
    "vi V IV V vi V bVI bVII",
];
const SW_MIN: &[&str] = &[
    "i bVI bIII bVII i bVI iv V7",
    "bVI bVII i i bVI bVII bIII V7sus4+V7",
    "i v bVI bIII iv i^2 bVI+bVII i",
    "i bVII bVI bVII i bVII bVI+bVII V7",
    "iv bVII bIIImaj7 bVImaj7 iim7b5 V7 i i",
    "i bIII bVII iv bVI bIII iv+V7 i",
    "i bVII^1 bVI bVII i bVII bVI V7sus4",
    "bVI bIII bVII i bVI bIII V7/V V7",
];
const LOFI_MAJ: &[&str] = &[
    "ii9 V9 Imaj9 Imaj9 ii9 V9 Imaj9 V7/ii",
    "IVmaj7 iii7 vi9 V7/V ii9 V7 Imaj9 vi9",
    "Imaj7 V7/vi vi9 ii9+V7 IVmaj7 iv6 iii7 ii7+bII7",
    "Imaj9 I7 IVmaj7 iv6 iii7 VI7 ii9 V9",
    "IVmaj9 V9 iii7 vi9 ii7 V7 Imaj7 Imaj7",
    "ii9+V9 Imaj9+vi9 ii9+V9 Imaj9 IVmaj7+iv6 iii7+VI7 ii9+V9 Imaj9",
    "Imaj7 IVmaj7 iii7 vi7 ii7 V7 Imaj7 bVIImaj7",
];
const LOFI_MIN: &[&str] = &[
    "i9 iv9 bVIImaj7 bIIImaj7 bVImaj7 iim7b5 V7 i9",
    "i9 IV9 i9 IV9 bVImaj7 bVII9 i9 i9",
    "i9 bVImaj7 iim7b5+V7 i9 iv9 bVII9 bIIImaj7 V7",
    "i7 iv7 bVIImaj7 bIIImaj7 iv7 V7 i7 bVI7",
    "iv9 v7 i9 i9 bVImaj7 bVII7 i9 V7sus4+V7",
];

/// The genre's pool for the mode.
fn pool(genre: usize, mode: usize) -> &'static [&'static str] {
    let major = matches!(mode, IONIAN | LYDIAN | MIXOLYDIAN);
    match (genre, major) {
        (AMBIENT, true) => AMB_MAJ,
        (AMBIENT, false) => AMB_MIN,
        (TECHNO, _) => TECH_MIN,
        (SYNTHWAVE, true) => SW_MAJ,
        (SYNTHWAVE, false) => SW_MIN,
        (_, true) => LOFI_MAJ,
        (_, false) => LOFI_MIN,
    }
}

/// A progression from the pools, a chord per half bar.
fn halves(plan: &str) -> Vec<Harm> {
    plan.split_whitespace()
        .flat_map(|t| {
            let v = harms(&t.replace('+', " "));
            match v.len() {
                1 => [v[0], v[0]],
                _ => [v[0], v[1]],
            }
        })
        .collect()
}

/// A voicing of the pitch classes `pcs` (absolute) within [lo, hi], moving as
/// little as it can from `prev` (close position, or drop-2 when `open`).
/// When `smooth` is true (MORE mode), also minimizes voice-leading distance
/// across chords of different sizes (triads <-> sevenths <-> ninths) and
/// prefers smooth top-voice motion.
fn voicing_pcs(pcs: &[i32], lo: i32, hi: i32, prev: &[i32], open: bool, smooth: bool) -> Vec<i32> {
    let k = pcs.len();
    let mean = |v: &[i32]| v.iter().sum::<i32>() as f32 / v.len().max(1) as f32;
    let centre = if prev.is_empty() { (lo + hi) as f32 / 2.0 } else { mean(prev) };
    let mut best: Option<(f32, Vec<i32>)> = None;
    for inv in 0..k {
        let mut v = Vec::with_capacity(k);
        let mut last = lo - 1;
        for j in 0..k {
            let pc = pcs[(inv + j) % k];
            let n = last + 1 + (pc - (last + 1)).rem_euclid(12);
            v.push(n);
            last = n;
        }
        if open && k >= 4 {
            v[k - 2] -= 12;
            v.sort();
            if v[0] < lo - 5 {
                v.iter_mut().for_each(|x| *x += 12);
            }
        }
        for shift in [0, 12, -12] {
            let w: Vec<i32> = v.iter().map(|x| x + shift).collect();
            if w[0] < lo - 5 || w[k - 1] > hi {
                continue;
            }
            let cost = if prev.len() == k {
                let d: f32 = w.iter().zip(prev).map(|(a, b)| (a - b).abs() as f32).sum();
                if smooth && k > 0 { d + 0.35 * (w[k - 1] - prev[k - 1]).abs() as f32 } else { d }
            } else if smooth && !prev.is_empty() && k > 0 {
                // Symmetric nearest-neighbor distance so triad <-> 7th <-> 9th transitions glide smoothly.
                let a: f32 = w.iter().map(|&x| prev.iter().map(|&y| (x - y).abs()).min().unwrap_or(0) as f32).sum();
                let b: f32 = prev.iter().map(|&y| w.iter().map(|&x| (x - y).abs()).min().unwrap_or(0) as f32).sum();
                0.5 * (a + b) + 0.5 * (w[k - 1] - prev[prev.len() - 1]).abs() as f32
            } else {
                (mean(&w) - centre).abs() * k as f32
            };
            if best.as_ref().is_none_or(|(c0, _)| cost < *c0) {
                best = Some((cost, w));
            }
        }
    }
    best.map(|b| b.1).unwrap_or_else(|| pcs.iter().map(|&pc| lo + (pc - lo).rem_euclid(12)).collect())
}

// -- chords anywhere in the chromatic scale

/// A chord: its root (semitones above the tonic), its quality, and the chord
/// tone its bass plays (0 the root, 1 the third, 2 the fifth, 3 the seventh).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Harm {
    root: i32,
    q: u8,
    inv: u8,
}

const Q_MAJ: u8 = 0;
const Q_MIN: u8 = 1;
const Q_DIM: u8 = 2;
const Q_AUG: u8 = 3;
const Q_MAJ7: u8 = 4;
const Q_MIN7: u8 = 5;
const Q_DOM7: u8 = 6;
const Q_HDIM7: u8 = 7;
const Q_DIM7: u8 = 8;
const Q_SUS2: u8 = 9;
const Q_SUS4: u8 = 10;
const Q_ADD9: u8 = 11;
const Q_MADD9: u8 = 12;
const Q_MAJ9: u8 = 13;
const Q_MIN9: u8 = 14;
const Q_DOM9: u8 = 15;
const Q_7SUS4: u8 = 16;
const Q_SIX: u8 = 17;
const Q_MIN6: u8 = 18;
const Q_SIX9: u8 = 19;
const Q_MIN11: u8 = 20;

/// A quality's intervals above the root.
fn q_iv(q: u8) -> &'static [i32] {
    match q {
        Q_MIN => &[0, 3, 7],
        Q_DIM => &[0, 3, 6],
        Q_AUG => &[0, 4, 8],
        Q_MAJ7 => &[0, 4, 7, 11],
        Q_MIN7 => &[0, 3, 7, 10],
        Q_DOM7 => &[0, 4, 7, 10],
        Q_HDIM7 => &[0, 3, 6, 10],
        Q_DIM7 => &[0, 3, 6, 9],
        Q_SUS2 => &[0, 2, 7],
        Q_SUS4 => &[0, 5, 7],
        Q_ADD9 => &[0, 4, 7, 14],
        Q_MADD9 => &[0, 3, 7, 14],
        Q_MAJ9 => &[0, 4, 7, 11, 14],
        Q_MIN9 => &[0, 3, 7, 10, 14],
        Q_DOM9 => &[0, 4, 7, 10, 14],
        Q_7SUS4 => &[0, 5, 7, 10],
        Q_SIX => &[0, 4, 7, 9],
        Q_MIN6 => &[0, 3, 7, 9],
        Q_SIX9 => &[0, 4, 7, 9, 14],
        Q_MIN11 => &[0, 3, 7, 10, 14, 17],
        _ => &[0, 4, 7],
    }
}

/// A Roman numeral, relative to the tonic's major scale: semitones, whether
/// it is lower case (minor), and what follows it.
fn numeral(s: &str) -> Option<(i32, bool, &str)> {
    let (acc, s) = match s.as_bytes().first() {
        Some(b'b') => (-1, &s[1..]),
        Some(b'#') => (1, &s[1..]),
        _ => (0, s),
    };
    let n = s.chars().take_while(|c| matches!(c, 'I' | 'V' | 'i' | 'v')).count();
    let (num, rest) = s.split_at(n);
    let semi = match num.to_ascii_uppercase().as_str() {
        "I" => 0,
        "II" => 2,
        "III" => 4,
        "IV" => 5,
        "V" => 7,
        "VI" => 9,
        "VII" => 11,
        _ => return None,
    };
    Some((semi + acc, num.starts_with(['i', 'v']), rest))
}

/// A chord from its Roman numeral: upper case major, lower case minor; b or #
/// before; after it o, +, 7, maj7, m7b5, o7, 9, maj9, add9, sus2, sus4, 7sus4,
/// 6, 69, 11; /X for a secondary chord (V7/V); ^1 ^2 ^3 for the bass on the
/// third, fifth or seventh. None if it does not parse.
fn parse_harm(tok: &str) -> Option<Harm> {
    let (tok, inv) = match tok.split_once('^') {
        Some((a, b)) => (a, b.parse().ok()?),
        None => (tok, 0),
    };
    let (main, of) = match tok.split_once('/') {
        Some((a, b)) => (a, Some(numeral(b)?.0)),
        None => (tok, None),
    };
    let (root, minor, rest) = numeral(main)?;
    let q = match (minor, rest) {
        (false, "") => Q_MAJ,
        (true, "") => Q_MIN,
        (_, "o") => Q_DIM,
        (_, "+") => Q_AUG,
        (false, "7") => Q_DOM7,
        (true, "7") => Q_MIN7,
        (_, "maj7") => Q_MAJ7,
        (_, "m7b5") => Q_HDIM7,
        (_, "o7") => Q_DIM7,
        (false, "9") => Q_DOM9,
        (true, "9") => Q_MIN9,
        (_, "maj9") => Q_MAJ9,
        (false, "add9") => Q_ADD9,
        (true, "add9") => Q_MADD9,
        (_, "sus2") => Q_SUS2,
        (_, "sus4") => Q_SUS4,
        (_, "7sus4") => Q_7SUS4,
        (false, "6") => Q_SIX,
        (true, "6") => Q_MIN6,
        (_, "69") => Q_SIX9,
        (_, "11") => Q_MIN11,
        _ => return None,
    };
    if inv as usize >= q_iv(q).len().min(4) {
        return None;
    }
    Some(Harm { root: (root + of.unwrap_or(0)).rem_euclid(12), q, inv })
}

/// A progression from its numerals (the pools are tested to parse).
fn harms(s: &str) -> Vec<Harm> {
    s.split_whitespace().map(|t| parse_harm(t).unwrap_or(Harm { root: 0, q: Q_MAJ, inv: 0 })).collect()
}

impl Harm {
    /// Its pitch classes, above the tonic.
    fn pcs(&self) -> Vec<i32> {
        q_iv(self.q).iter().map(|i| (self.root + i).rem_euclid(12)).collect()
    }
    /// The pitch class its bass plays.
    fn bass(&self) -> i32 {
        let iv = q_iv(self.q);
        (self.root + iv[(self.inv as usize).min(iv.len() - 1)]).rem_euclid(12)
    }
    fn mask(&self, tonic: i32) -> u16 {
        self.pcs().iter().fold(0, |m, &p| m | 1 << (p + tonic).rem_euclid(12))
    }
}

/// The scale a line runs through over chord `h`: the mode's, each chord tone
/// it lacks put in place of the nearest scale tone that is not a chord tone.
fn chord_scale(mode: usize, h: Harm) -> Vec<i32> {
    let ct = h.pcs();
    let mut sc = MODES[mode].to_vec();
    let dist = |a: i32, b: i32| (a - b).rem_euclid(12).min((b - a).rem_euclid(12));
    for &t in &ct {
        if !sc.contains(&t)
            && let Some(i) = (0..sc.len()).filter(|&i| !ct.contains(&sc[i])).min_by_key(|&i| dist(sc[i], t))
        {
            sc[i] = t;
        }
    }
    sc.sort();
    sc.dedup();
    sc
}

/// The pitches in [lo, hi] (semitones above a tonic) of the pitch classes `pcs`.
fn in_range(pcs: &[i32], lo: i32, hi: i32) -> Vec<i32> {
    (lo..=hi).filter(|p| pcs.contains(&p.rem_euclid(12))).collect()
}

/// The index of the entry of `v` nearest `p`.
fn nearest(v: &[i32], p: i32) -> usize {
    (0..v.len()).min_by_key(|&i| (v[i] - p).abs()).unwrap_or(0)
}

/// Euclidean rhythm: `k` hits spread over `n` steps, rotated.
fn euclid(k: usize, n: usize, rot: usize) -> Vec<bool> {
    (0..n).map(|i| ((i + rot) * k) % n < k).collect()
}

/// A note of a melody: a 16th-step, a length in steps, a scale degree.
#[derive(Clone, Copy)]
struct MNote {
    step: u16,
    len: u16,
    deg: i32,
    vel: f32,
}

/// Where a 16th sits in the bar, as a weight (downbeat 1).
const METRIC: [f32; 16] = [1.0, 0.12, 0.4, 0.15, 0.7, 0.12, 0.45, 0.2, 0.85, 0.12, 0.4, 0.15, 0.7, 0.15, 0.45, 0.2];

/// A motif cell of `steps` 16ths: a rhythm drawn by metric weight and a
/// contour that mostly steps, sometimes skips, and turns back after a leap.
/// A cadence ends long, on the tonic.
fn make_cell(r: &mut Rng, steps: u16, density: f32, lo: i32, hi: i32, cadence: bool) -> Vec<MNote> {
    let mut on: Vec<u16> =
        (0..steps).filter(|&i| r.chance((METRIC[i as usize % 16] * density * 1.5).min(0.95))).collect();
    if on.first().is_none_or(|&s| s > 4) {
        on.insert(0, r.pick(&[0, 0, 2]));
    }
    if cadence {
        let end = steps.saturating_sub(8);
        on.retain(|&s| s < end);
        on.push(end.max(on.last().map_or(0, |&s| s + 1)));
    }
    let mut deg = r.pick(&[0, 2, 4, 7]).clamp(lo, hi);
    let mut last = 0;
    let mut notes = Vec::with_capacity(on.len());
    for (k, &st) in on.iter().enumerate() {
        if k > 0 {
            let mut iv = match r.weighted(&[0.12, 0.5, 0.26, 0.12]) {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => r.pick(&[3, 4, 5, 7]),
            };
            let centre = (lo + hi) as f32 / 2.0;
            let up = if last >= 3 {
                false
            } else if last <= -3 {
                true
            } else {
                r.chance((0.5 + 0.07 * (centre - deg as f32)).clamp(0.1, 0.9))
            };
            if i32::abs(last) >= 3 {
                iv = iv.min(2);
            }
            if !up {
                iv = -iv;
            }
            deg = (deg + iv).clamp(lo, hi);
            last = iv;
        }
        let next = on.get(k + 1).copied().unwrap_or(steps);
        let mut len = (next - st).max(1);
        if len > 2 && r.chance(0.3) {
            len /= 2;
        }
        let vel = (0.72 + 0.25 * METRIC[st as usize % 16] + r.range(-0.06, 0.06)).min(1.0);
        notes.push(MNote { step: st, len, deg, vel });
    }
    if cadence && let Some(n) = notes.last_mut() {
        let mut t = (n.deg as f32 / 7.0).round() as i32 * 7;
        if t > hi {
            t -= 7;
        }
        if t < lo {
            t += 7;
        }
        n.deg = t;
        n.len = steps - n.step;
    }
    notes
}

/// A cell moved by `by` scale degrees.
fn moved(v: &[MNote], by: i32, lo: i32, hi: i32) -> Vec<MNote> {
    v.iter().map(|n| MNote { deg: (n.deg + by).clamp(lo, hi), ..*n }).collect()
}

/// A sixteen-bar melody, developed from a two-bar motif: the motif (a), its
/// sequence a step or a third away with a new ending (a'), a contrasting
/// cell (b), a half cadence (c); then the motif inverted (a''), the
/// contrast moved (b'), a new cell (d) and the cadence home (e).
fn make_melody(r: &mut Rng, density: f32, lo: i32, hi: i32) -> Vec<MNote> {
    let a = make_cell(r, 32, density, lo, hi, false);
    let mut a2 = moved(&a, r.pick(&[1, -1, 2, -2, 3]), lo, hi);
    let k = a2.len();
    for n in a2[k.saturating_sub(2)..].iter_mut() {
        n.deg = (n.deg + r.pick(&[-2, -1, 1, 2])).clamp(lo, hi);
    }
    let db = (density * r.range(0.7, 1.4)).min(0.95);
    let b = make_cell(r, 32, db, lo, hi, false);
    let mut c = make_cell(r, 32, density * 0.8, lo, hi, true);
    if let Some(n) = c.last_mut() {
        // half way: rest on the fifth or the second, not home
        n.deg = (n.deg + r.pick(&[4, 1, -3])).clamp(lo, hi);
    }
    let first = a.first().map_or(0, |n| n.deg);
    let a3: Vec<MNote> = a.iter().map(|n| MNote { deg: (2 * first - n.deg).clamp(lo, hi), ..*n }).collect();
    let b2 = moved(&b, r.pick(&[2, -2, 1]), lo, hi);
    let d = make_cell(r, 32, density, lo, hi, false);
    let e = make_cell(r, 32, density * 0.7, lo, hi, true);
    let mut v = Vec::new();
    for (k, cell) in [&a, &a2, &b, &c, &a3, &b2, &d, &e].iter().enumerate() {
        v.extend(cell.iter().map(|n| MNote { step: n.step + 32 * k as u16, ..*n }));
    }
    v
}

/// An arpeggio's order: indices into the chord's tones over two octaves.
fn make_arp(r: &mut Rng) -> Vec<u8> {
    match r.below(6) {
        0 => vec![0, 1, 2, 3, 4, 5, 6, 7],
        1 => vec![7, 6, 5, 4, 3, 2, 1, 0],
        2 => vec![0, 1, 2, 3, 4, 3, 2, 1],
        3 => vec![0, 2, 1, 3, 2, 4, 3, 5],
        4 => vec![0, 3, 1, 4, 2, 5, 3, 6],
        _ => (0..8).map(|_| r.below(7) as u8).collect(),
    }
}

// ---------------------------------------------------------------- the composer

const L_KICK: u32 = 1;
const L_SNARE: u32 = 1 << 1;
const L_HAT: u32 = 1 << 2;
const L_OHAT: u32 = 1 << 3;
const L_PERC: u32 = 1 << 4;
const L_BASS: u32 = 1 << 5;
const L_PAD: u32 = 1 << 6;
const L_ARP: u32 = 1 << 7;
const L_LEAD: u32 = 1 << 8;
const L_BELL: u32 = 1 << 9;
const L_KEYS: u32 = 1 << 10;
const L_DRONE: u32 = 1 << 11;
const L_TEX: u32 = 1 << 12;
const L_RUMBLE: u32 = 1 << 13;
/// a second voice: answering the melody, or walking the chords' guide tones
const L_CTR: u32 = 1 << 14;

const INTRO: u8 = 0;
const BUILD: u8 = 1;
const MAIN: u8 = 2;
const BREAK: u8 = 3;
const OUTRO: u8 = 4;

#[derive(Clone, Copy)]
struct Sec {
    kind: u8,
    bars: u32,
    mask: u32,
    energy: f32,
}

#[derive(Clone, Copy, Default)]
struct Step {
    on: bool,
    /// semitones above the root
    note: i32,
    accent: bool,
    slide: bool,
}

/// One bar being written: event times from 16th steps (swing delays the odd ones).
struct Bar<'a> {
    t0: f64,
    step: f64,
    swing: f32,
    /// in 6/8 and 9/8, how late a beat's second and third eighths come (16ths)
    lilt: f32,
    /// semitones added to every note
    lift: i32,
    ev: &'a mut Vec<(u64, Ev)>,
}

impl Bar<'_> {
    fn at(&self, step: f32, late: f32) -> u64 {
        let whole = step.fract() == 0.0;
        let odd = whole && (step as i32) % 2 == 1;
        // a compound beat's second eighth comes late, its third half as
        // late, and the 16ths between them in proportion (a beat's grid
        // bends; it does not stumble)
        let lilt = if self.lilt == 0.0 {
            0.0
        } else {
            let x = step.rem_euclid(6.0);
            self.lilt * if x < 2.0 { 0.5 * x } else { 1.0 - 0.25 * (x - 2.0) }
        };
        let st = step + if odd { self.swing } else { 0.0 } + lilt;
        (self.t0 + st as f64 * self.step + late as f64 * SR as f64).round().max(0.0) as u64
    }
    fn hit(&mut self, step: f32, late: f32, ch: usize, kind: u8, vel: f32) {
        let t = self.at(step, late);
        self.ev.push((t, Ev::Hit { ch: ch as u8, kind, vel: vel.clamp(0.0, 1.0) }));
    }
    fn note(&mut self, step: f32, late: f32, ch: usize, note: i32, vel: f32, steps: f32, slide: bool) {
        let t = self.at(step, late);
        let len = self.secs(steps);
        let note = (note + self.lift) as f32;
        self.ev.push((t, Ev::Note { ch: ch as u8, note, vel: vel.clamp(0.0, 1.0), len, slide }));
    }
    fn secs(&self, steps: f32) -> f32 {
        (steps as f64 * self.step) as f32 / SR
    }
}

/// An ending asked of the music: its last bar to end at `at` (samples). On
/// the way, at a phrase's or section's start, the piece jumps to its outro
/// when waiting for the next would end too late; an outro reached too early
/// for another piece goes back to the last main section instead. In the last
/// outro the music slows down over its last bars (by at most `RIT_MAX`; not
/// techno or synthwave, which keep time) to land on `at`; then silence, the
/// sounds ringing out.
#[derive(Clone, Copy)]
struct End {
    at: f64,
    /// how late the last bar may end (samples), into the ring-out
    slack: f64,
    /// in the last outro: the piece's own tempo, and each bar's slowing
    /// (the last four bars', a quadratic rise)
    last: bool,
    bpm: f64,
    rit: f64,
    /// the last bar played: where it ended
    done: Option<f64>,
}

/// The longest another piece may take when it starts within this of the end
/// (seconds): any closer, the piece playing is the last.
const END_MIN_PIECE: f64 = 45.0;
/// The last bar's tempo at most this much slower (an ending's ritardando).
const RIT_MAX: f64 = 0.35;

#[derive(Clone)]
struct Song {
    genre: usize,
    rng: Rng,
    piece: u32,
    bpm: f64,
    /// how late the odd 16ths come, in 16ths
    swing: f32,
    /// the most a hit comes late, seconds
    human: f32,
    /// the tonic's pitch class, and the mode
    root: i32,
    mode: usize,
    /// a chord per half bar, looping: the section's, drawn from the piece's two
    prog: Vec<Harm>,
    progs: Vec<Vec<Harm>>,
    /// each section's key (semitones from the piece's tonic), and a pivot
    /// chord (a half bar's index, the new key's dominant) leading into a change
    lifts: Vec<i32>,
    pivot: Option<(u32, Harm)>,
    /// the melody's bar (of sixteen) this bar, and the counter-melody's last note
    mel_bar: u32,
    mel_pb: u32,
    guide: i32,
    /// semitones the whole piece is lifted (synthwave's last chorus)
    lift: i32,
    /// the melody's range, scale degrees about the tonic
    prange: (i32, i32),
    plan: Vec<Sec>,
    sec: usize,
    sec_bar: u32,
    kick: [f32; 16],
    snare: [f32; 16],
    hat: [f32; 16],
    ohat: [f32; 16],
    perc: [f32; 16],
    perc_kind: u8,
    stab: [f32; 16],
    bass: [Step; 16],
    bass_style: u8,
    arp: Vec<u8>,
    arp_rate: usize,
    phrase: Vec<MNote>,
    /// the phrase's transposition (scale degrees) this time round
    ptrans: i32,
    lead_center: i32,
    pad_v: Vec<i32>,
    keys_v: Vec<i32>,
    walk: [f32; 4],
    phase: f32,
    period: f32,
    /// the patterns' B variants, which 4-bar groups of the section play
    /// them (bit k: group k), and the ambient pad's pulse (a beat's divisions)
    kick2: [f32; 16],
    snare2: [f32; 16],
    hat2: [f32; 16],
    perc2: [f32; 16],
    bass2: [Step; 16],
    arp2: Vec<u8>,
    scheme: u8,
    pulse: f32,
    bass_style2: u8,
    stab_shift: usize,
    /// techno's hook: a bar of melody
    hook: Vec<MNote>,
    /// the piece's instruments, and whether ambient's texture is rain (or wind)
    band: Band,
    rain: bool,
    /// an optional layer sitting out this phrase
    mute: u32,
    anticipated: bool,
    bell_motif: bool,
    snare_kind: u8,
    /// each piece's tempo, tonic and mode, for --musicwav's summary
    log: Vec<(f64, i32, usize, &'static str)>,
    pk: Polka,
    tv: Tavern,
    sk: Ska,
    mc: Mariachi,
    idn: Indonesian,
    sw: StarConflict,
    ce: Celtic,
    wn: Western,
    sy: Styled,
    /// where the music is to end (`--ending natural`), else None: it goes on
    end: Option<End>,
    /// how long each piece is to be (seconds; 0: as long as it was written),
    /// where this one began (samples), and a piece just begun
    length: f64,
    piece_t0: f64,
    fresh: bool,
    /// a mix's drummer (the genre `genre` writes for), a synthesiser its
    /// drums are made on, and its patterns
    guest: Option<usize>,
    scratch: Option<Box<Synth>>,
    dr: Drummer,
    /// how it is made (the settings tuned or not, the tunes' writer)
    opts: Opts,
}

impl Song {
    #[cfg(test)]
    fn new(genre: usize, seed: u64, s: &mut Synth) -> Song {
        Song::with(genre, seed, s, Opts::default())
    }

    fn with(genre: usize, seed: u64, s: &mut Synth, opts: Opts) -> Song {
        let (writer, guest) = parts(genre);
        let mut song = Song {
            genre: writer,
            rng: Rng::new(seed ^ (dice_key(genre) + 1).wrapping_mul(0xD1B5_4A32_D192_ED03)),
            piece: 0,
            bpm: 120.0,
            swing: 0.0,
            human: 0.0,
            root: 0,
            mode: AEOLIAN,
            prog: vec![Harm { root: 0, q: Q_MAJ, inv: 0 }],
            progs: vec![vec![Harm { root: 0, q: Q_MAJ, inv: 0 }]],
            lifts: Vec::new(),
            pivot: None,
            mel_bar: 0,
            mel_pb: 0,
            guide: 0,
            lift: 0,
            prange: (-2, 9),
            plan: Vec::new(),
            sec: 0,
            sec_bar: 0,
            kick: [0.0; 16],
            snare: [0.0; 16],
            hat: [0.0; 16],
            ohat: [0.0; 16],
            perc: [0.0; 16],
            perc_kind: RIM,
            stab: [0.0; 16],
            bass: [Step::default(); 16],
            bass_style: 0,
            arp: vec![0],
            arp_rate: 2,
            phrase: Vec::new(),
            ptrans: 0,
            lead_center: 72,
            pad_v: Vec::new(),
            keys_v: Vec::new(),
            walk: [0.0; 4],
            phase: 0.0,
            period: 32.0,
            kick2: [0.0; 16],
            snare2: [0.0; 16],
            hat2: [0.0; 16],
            perc2: [0.0; 16],
            bass2: [Step::default(); 16],
            arp2: vec![0],
            scheme: 0,
            pulse: 1.0,
            bass_style2: 0,
            stab_shift: 0,
            hook: Vec::new(),
            band: Band::default(),
            rain: false,
            mute: 0,
            anticipated: false,
            bell_motif: false,
            snare_kind: 0,
            log: Vec::new(),
            pk: Polka::default(),
            tv: Tavern::default(),
            sk: Ska::default(),
            mc: Mariachi::default(),
            idn: Indonesian::default(),
            sw: StarConflict::default(),
            ce: Celtic::default(),
            wn: Western::default(),
            sy: Styled::default(),
            end: None,
            length: 0.0,
            piece_t0: 0.0,
            fresh: false,
            guest,
            scratch: guest.map(|g| Box::new(Synth::new(g))),
            dr: Drummer::default(),
            opts,
        };
        s.set_enhanced(opts.varied);
        song.new_piece(s);
        song.section_start(s);
        song
    }

    fn bar_steps(&self) -> u32 {
        self.bar_steps_at(self.sec_bar)
    }

    /// Sixteenths in this section's bar `k`, including changes of meter.
    fn bar_steps_at(&self, k: u32) -> u32 {
        match self.genre {
            POLKA => 8,
            TAVERN => self.tv.bar_steps.max(1),
            SKA => self.sk.bar_steps.max(1),
            MARIACHI => self.mc.bar_steps.max(1),
            INDONESIAN => self.idn.bar_steps.max(1),
            STARCONFLICT => self.sw.bs_at(k),
            CELTIC => self.ce.bar_steps.max(1),
            WESTERN => self.wn.bs_at(k),
            g if is_styled(g) => self.sy.bar_steps.max(1),
            _ => 16,
        }
    }

    /// 16ths a beat: 6 in 6/8 and 9/8 (the beat a dotted quarter), else 4.
    fn beat_steps(&self) -> u32 {
        match self.genre {
            TAVERN => self.tv.beat_steps.max(1),
            SKA => self.sk.beat_steps.max(1),
            MARIACHI => self.mc.beat_steps.max(1),
            INDONESIAN => self.idn.beat_steps.max(1),
            STARCONFLICT => self.sw.beat_steps.max(1),
            CELTIC => self.ce.beat_steps.max(1),
            WESTERN => self.wn.beat_steps.max(1),
            g if is_styled(g) => self.sy.beat_steps.max(1),
            _ => 4,
        }
    }

    /// Bar `k` of the section playing, in samples (starconflict's and western's
    /// meters change from bar to bar).
    fn bar_len_at(&self, k: u32) -> f64 {
        self.bar_steps_at(k) as f64 * self.step_len()
    }

    /// A 16th, in samples.
    fn step_len(&self) -> f64 {
        60.0 / self.bpm * SR as f64 / self.beat_steps() as f64
    }

    /// The tonic nearest `center` (MIDI), in [center - 6, center + 6).
    fn tonic_near(&self, center: i32) -> i32 {
        center - 6 + (self.root - (center - 6)).rem_euclid(12)
    }

    fn semi(&self, deg: i32) -> i32 {
        deg_semi(self.mode, deg)
    }

    fn chord(&self, half: u32) -> Harm {
        match self.pivot {
            Some((h, c)) if h == half => c,
            _ => self.prog[half as usize % self.prog.len()],
        }
    }

    /// The chords of the bar just written, as pitch-class sets (bit k: pitch class k).
    fn bar_chords(&self) -> Vec<u16> {
        if self.genre == POLKA {
            return vec![self.pk.mask];
        }
        if self.genre == TAVERN {
            return vec![self.tv.mask];
        }
        if self.genre == MARIACHI {
            return self.mc.mask.to_vec();
        }
        let bar = self.sec_bar.saturating_sub(1);
        (0..2).map(|h| self.chord(bar * 2 + h).mask(self.root + self.lift)).collect()
    }

    /// The chord's bass (its root, or the chord tone an inversion puts there) in [lo, lo + 12).
    fn bass_note(&self, c: Harm, lo: i32) -> i32 {
        lo + (self.root + c.bass() - lo).rem_euclid(12)
    }

    /// The chord's pitch classes (absolute).
    fn pcs(&self, c: Harm) -> Vec<i32> {
        let mut v: Vec<i32> = c.pcs().iter().map(|p| (self.root + p).rem_euclid(12)).collect();
        v.dedup();
        v
    }

    /// A melody note: scale degree `deg` (of the mode), on a strong beat or
    /// long moved to the nearest tone of chord `c`, otherwise to the nearest
    /// tone of its chord-scale. Semitones above the tonic.
    fn mel_pitch(&self, deg: i32, c: Harm, strong: bool) -> i32 {
        let p = self.semi(deg);
        let set = if strong { c.pcs() } else { chord_scale(self.mode, c) };
        (0..7).flat_map(|k| [p - k, p + k]).find(|q| set.contains(&q.rem_euclid(12))).unwrap_or(p)
    }

    /// A voicing of `c` within [lo, hi], moving as little as it can from
    /// `prev` (close position, or drop-2 when `open`); an eleventh chord
    /// leaves its fifth out.
    fn voicing(&self, c: Harm, lo: i32, hi: i32, prev: &[i32], open: bool) -> Vec<i32> {
        let mut pcs = self.pcs(c);
        if pcs.len() > 5 {
            pcs.remove(2);
        }
        voicing_pcs(&pcs, lo, hi, prev, open, self.opts.varied)
    }

    /// Chord tones from `lo` upward over two octaves.
    fn arp_tones(&self, c: Harm, lo: i32) -> Vec<i32> {
        let mut v: Vec<i32> = self
            .pcs(c)
            .iter()
            .flat_map(|&pc| {
                let n = lo + (pc - lo).rem_euclid(12);
                [n, n + 12]
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// A progression from the genre's pool: eight bars, or sixteen with each
    /// chord held two (ambient, sometimes).
    fn draw_prog(&mut self) -> Vec<Harm> {
        let pl = if is_styled(self.genre) { self.sy_pool() } else { self.pool_now() };
        let r = &mut self.rng;
        let mut row = r.pick(&pl);
        // (written with more variety: the rows a dozen styles share, half as often)
        if self.opts.varied && pl.len() > 2 && COMMON_ROWS.contains(&row) && r.chance(0.5) {
            row = r.pick(&pl);
        }
        let v = halves(row);
        if self.genre == AMBIENT && r.chance(0.35) {
            v.chunks(2).flat_map(|c| [c[0], c[1], c[0], c[1]]).collect()
        } else {
            v
        }
    }

    /// The piece's progressions: A (verses), B (choruses), C (bridges and
    /// breaks), each another than the last when the pool allows.
    fn draw_progs(&mut self) {
        let mut v: Vec<Vec<Harm>> = Vec::new();
        for _ in 0..3 {
            let mut p = self.draw_prog();
            for _ in 0..6 {
                if !v.contains(&p) {
                    break;
                }
                p = self.draw_prog();
            }
            v.push(p);
        }
        self.prog = v[0].clone();
        self.progs = v;
        self.plan_keys();
    }

    /// Each section's key: home, but two pieces in five move a step, a third
    /// or a fourth away from a main section on (home again after two sections
    /// half the time); synthwave's last chorus may lift too.
    fn plan_keys(&mut self) {
        let n = self.plan.len();
        self.lifts = vec![0; n];
        let r = &mut self.rng;
        let mains: Vec<usize> = (2..n.saturating_sub(1)).filter(|&k| self.plan[k].kind == MAIN).collect();
        if !mains.is_empty() && r.chance(0.4) {
            let k = mains[r.below(mains.len())];
            let m = r.pick(&[2, -2, 5, -5, 3, -3]);
            let end = if r.chance(0.5) { (k + 2).min(n - 1) } else { n };
            for l in self.lifts[k..end].iter_mut() {
                *l = m;
            }
        }
        if self.genre == SYNTHWAVE && r.chance(0.5) {
            if let Some(k) = self.plan.iter().rposition(|x| x.kind == MAIN) {
                let up = r.pick(&[1, 2, 2]);
                for l in self.lifts[k..].iter_mut() {
                    *l += up;
                }
            }
        }
    }

    /// The next bar: its events into `ev`, starting at sample `t0`; its length in samples.
    fn bar(&mut self, s: &mut Synth, t0: f64, ev: &mut Vec<(u64, Ev)>) -> f64 {
        if let Some(e) = &mut self.end {
            if e.done.is_some() {
                return self.bar_steps() as f64 * self.step_len();
            }
            if e.last && self.sec_bar >= self.plan[self.sec].bars && self.sec + 1 >= self.plan.len() {
                e.done = Some(t0);
                return self.bar_steps() as f64 * self.step_len();
            }
        }
        if self.sec_bar >= self.plan[self.sec].bars {
            self.sec_bar = 0;
            self.sec += 1;
            if self.sec >= self.plan.len() {
                self.new_piece(s);
            }
            self.section_start(s);
        }
        if self.fresh {
            self.fresh = false;
            self.piece_t0 = t0;
        }
        if self.length > 0.0 && self.end.is_none_or(|e| !e.last) {
            self.steer_length(s, t0);
        }
        if self.end.is_some() {
            self.steer_end(s, t0);
        }
        let sec = self.plan[self.sec];
        // Let held chords and two-bar motifs see the approaching dominant
        // before the last bar of the section is played.
        let pivot_bar = if self.opts.varied { 0 } else { sec.bars - 1 };
        if self.genre != POLKA && self.sec_bar == pivot_bar {
            let next = self.lifts.get(self.sec + 1).copied();
            if let Some(l) = next.filter(|&l| l != self.lift) {
                let root = (l - self.lift + 7).rem_euclid(12);
                self.pivot = Some((sec.bars * 2 - 1, Harm { root, q: Q_DOM7, inv: 0 }));
            }
        }
        let len = self.bar_steps() as f64 * self.step_len();
        // (a jig's; mariachi's, the battle's and the gallop's 6/8 are even)
        let lilt = if self.beat_steps() == 6
            && !matches!(self.genre, MARIACHI | STARCONFLICT | WESTERN)
            && !is_styled(self.genre)
        {
            0.18
        } else {
            0.0
        };
        let mut b = Bar { t0, step: self.step_len(), swing: self.swing, lilt, lift: self.lift, ev };
        if self.sec_bar.is_multiple_of(8) && self.sec_bar > 0 && sec.kind == MAIN {
            // now and then an optional layer sits out a phrase
            let opt: &[u32] = match self.genre {
                AMBIENT => &[L_BELL, L_DRONE, L_TEX, L_HAT, L_KICK],
                TECHNO => &[L_OHAT, L_PERC, L_KEYS, L_SNARE],
                SYNTHWAVE => &[L_ARP, L_OHAT, L_PAD, L_PERC],
                LOFI => &[L_LEAD, L_PERC, L_HAT],
                SKA => &[L_DRONE, L_PAD, L_PERC, L_OHAT],
                MARIACHI => &[L_BELL, L_DRONE, L_PAD, L_HAT],
                INDONESIAN => &[L_LEAD, L_PERC, L_HAT],
                STARCONFLICT => &[L_BELL, L_HAT, L_CTR],
                CELTIC => &[L_LEAD, L_PERC, L_HAT],
                WESTERN => &[L_BELL, L_HAT, L_CTR],
                g if is_styled(g) => &[L_CTR, L_ARP, L_PAD, L_PERC],
                _ => &[L_HAT],
            };
            self.mute = if self.rng.chance(0.5) { self.rng.pick(opt) } else { 0 };
        }
        if self.opts.varied && is_styled(self.genre) && sec.kind == MAIN && matches!(self.sec_bar, 0 | 4) {
            // (written with more variety: a part's halves each with what the
            // section drew to sit out; an eight-bar part has no phrase's
            // start past its first for the rule above)
            self.mute = self.sy.vary.out[(self.sec_bar / 4) as usize];
        }
        let m = sec.mask & !self.mute;
        for w in self.walk.iter_mut() {
            *w = walk(*w, &mut self.rng, 0.12);
        }
        let n0 = b.ev.len();
        match self.genre {
            AMBIENT => self.ambient(s, &mut b, sec, m),
            TECHNO => self.techno(s, &mut b, sec, m),
            SYNTHWAVE => self.synthwave(s, &mut b, sec, m),
            LOFI => self.lofi(s, &mut b, sec, m),
            TAVERN => self.tavern(s, &mut b, sec, m),
            SKA => self.ska(s, &mut b, sec, m),
            MARIACHI => self.mariachi(s, &mut b, sec, m),
            INDONESIAN => self.indonesian(s, &mut b, sec, m),
            STARCONFLICT => self.starconflict(s, &mut b, sec, m),
            CELTIC => self.celtic(s, &mut b, sec, m),
            WESTERN => self.western(s, &mut b, sec, m),
            g if is_styled(g) => self.styled(s, &mut b, sec, m),
            _ => self.polka(&mut b, sec),
        }
        // a mix: the drummer's beat for the writer's (but for polka's,
        // tavern's, ska's and mariachi's last bar, their ending)
        let ending = ends_on_a_hit(self.genre) && sec.kind == OUTRO && self.sec_bar + 1 == sec.bars;
        if self.guest.is_some() && !ending {
            let mut k = n0;
            for j in n0..b.ev.len() {
                if !matches!(b.ev[j].1, Ev::Hit { .. }) {
                    b.ev.swap(k, j);
                    k += 1;
                }
            }
            b.ev.truncate(k);
            self.drum(s, &mut b, sec, m);
        }
        // the arc: an intro opens the melodic parts' filters, an outro closes them
        let x = (self.sec_bar as f32 + 1.0) / sec.bars as f32;
        let sweeps = self.genre < POLKA || (is_styled(self.genre) && self.style().sweep);
        let sweep = match sec.kind {
            _ if !sweeps => 20000.0,
            INTRO | BUILD if is_styled(self.genre) => 600.0 * (x * 5.05).exp2(),
            INTRO => 600.0 * (x * 5.05).exp2(),
            OUTRO => 600.0 * ((1.0 - x) * 3.5 + 1.5).exp2(),
            _ => 20000.0,
        };
        for c in [CH_PAD, CH_ARP, CH_KEYS, CH_LEAD, CH_BELL, CH_BASS] {
            s.ch[c].lp = s.ch[c].lp_base.min(sweep);
        }
        self.sec_bar += 1;
        len
    }

    /// Asks the music to end its last bar at sample `at`, or as late as
    /// `slack` samples after it (see `End`).
    fn end_at(&mut self, at: f64, slack: f64) {
        self.end = Some(End { at, slack, last: false, bpm: self.bpm, rit: 0.0, done: None });
    }

    /// At a bar's start, on the way to an ending (see `End`): whether to jump
    /// to the outro (or back to a main section), and in the last outro the
    /// bar's tempo.
    fn steer_end(&mut self, s: &mut Synth, t0: f64) {
        let Some(mut e) = self.end else { return };
        let last = self.plan.len() - 1;
        if e.last {
            // the ritardando: the outro's last four bars slower and slower
            let n = self.plan[last].bars as f64;
            let k = self.sec_bar as f64;
            let w = ((k + 1.0 - (n - 4.0).max(0.0)) / 4.0f64.min(n)).max(0.0);
            self.bpm = e.bpm / (1.0 + e.rit * w * w);
            return;
        }
        let sec = self.plan[self.sec];
        // where it can turn: a section's start, or every second bar of a main
        // section or a break
        let inner = matches!(sec.kind, MAIN | BREAK);
        if self.sec_bar != 0 && !(self.sec_bar.is_multiple_of(2) && inner) {
            return;
        }
        let bar = self.bar_steps() as f64 * self.step_len();
        // the outro's length, as near as can be told before it starts (star
        // wars's and western's meters are made with each section, their last
        // bar long: a bar more for them)
        let extra = if matches!(self.genre, STARCONFLICT | WESTERN) { 1.0 } else { 0.0 };
        let outro = (self.plan[last].bars as f64 + extra) * bar;
        if self.sec == last {
            // the outro in its course: another piece after it, or the last
            // one (but too early: back to the last main section first)
            let left = e.at - (t0 + outro);
            if left >= END_MIN_PIECE * SR as f64 {
                return;
            }
            let main = (0..last).rev().find(|&k| self.plan[k].kind == MAIN);
            if let Some(m) = main.filter(|_| left > 2.0 * bar) {
                self.sec = m;
                self.section_start(s);
                return;
            }
        } else {
            // waiting for the next turn: fine while the outro still ends in
            // time, or a little late (`slack`, eaten into the ring-out) but
            // nearer the mark than turning now
            let rest = (sec.bars - self.sec_bar) as f64 * bar;
            let next = if inner { rest.min(2.0 * bar) } else { rest };
            let (late, early) = (t0 + next + outro - e.at, e.at - (t0 + outro));
            if late <= 0.0 || (late <= e.slack && late < early) {
                return;
            }
            self.sec = last;
            self.sec_bar = 0;
            self.section_start(s);
        }
        // the last outro: what it leaves to the end, taken up by slowing its
        // last bars (but techno's and synthwave's, which keep time)
        e.last = true;
        e.bpm = self.bpm;
        // (its bars now made: their lengths)
        let outro: f64 = (0..self.plan[last].bars).map(|k| self.bar_len_at(k)).sum();
        let left = (e.at - (t0 + outro)).max(0.0);
        let n = self.plan[last].bars as f64;
        let m = n.min(4.0);
        // the four bars' lengths grow by rit * (k/4)^2: their sum's growth
        let sum: f64 = (1..=m as usize).map(|k| (k as f64 / m) * (k as f64 / m)).sum();
        e.rit = if matches!(parts(self.genre).0, TECHNO | SYNTHWAVE) { 0.0 } else { (left / bar / sum).min(RIT_MAX) };
        self.end = Some(e);
        self.steer_end(s, t0);
    }

    /// Whether the next bar begins a new piece.
    fn piece_over(&self) -> bool {
        self.sec_bar >= self.plan[self.sec].bars && self.sec + 1 >= self.plan.len()
    }

    /// At a bar's start, with a length asked of each piece: as `steer_end`
    /// turns the music to its end, whether to turn to the outro (the piece
    /// would run long) or back to a main section (it would end short). The
    /// piece plays its intro and four bars of its first main section first,
    /// and ends as it always does, the next following.
    fn steer_length(&mut self, s: &mut Synth, t0: f64) {
        let last = self.plan.len() - 1;
        let Some(first) = self.plan.iter().position(|x| x.kind == MAIN) else { return };
        let sec = self.plan[self.sec];
        let inner = matches!(sec.kind, MAIN | BREAK);
        if self.sec < first || (self.sec == first && self.sec_bar < 4) {
            return;
        }
        if self.sec_bar != 0 && !(self.sec_bar.is_multiple_of(2) && inner) {
            return;
        }
        let at = self.piece_t0 + self.length * SR as f64;
        let bar = self.bar_steps() as f64 * self.step_len();
        // (as in `steer_end`: star wars's and western's last bar long)
        let extra = if matches!(self.genre, STARCONFLICT | WESTERN) { 1.0 } else { 0.0 };
        let outro = (self.plan[last].bars as f64 + extra) * bar;
        if self.sec == last {
            // the outro come too early: back to the earliest main section
            // whose sections up to the outro fit what is left, else the last
            let left = at - (t0 + outro);
            if left <= 2.0 * bar {
                return;
            }
            let span = |k: usize| self.plan[k..last].iter().map(|x| x.bars as f64).sum::<f64>() * bar;
            let mains: Vec<usize> = (first..last).filter(|&k| self.plan[k].kind == MAIN).collect();
            if let Some(&m) = mains.iter().find(|&&k| span(k) <= left).or(mains.last()) {
                self.sec = m;
                self.sec_bar = 0;
                self.section_start(s);
            }
            return;
        }
        // on to the next turn while the outro after it still ends in time,
        // or ends nearer the mark than turning now would
        let rest = (sec.bars - self.sec_bar) as f64 * bar;
        let next = if inner { rest.min(2.0 * bar) } else { rest };
        let (late, early) = (t0 + next + outro - at, at - (t0 + outro));
        if late <= 0.0 || late < early {
            return;
        }
        self.sec = last;
        self.sec_bar = 0;
        self.section_start(s);
    }

    fn new_piece(&mut self, s: &mut Synth) {
        self.piece += 1;
        self.fresh = true;
        let r = &mut self.rng;
        // the key: at first anywhere, then usually a neighbour on the circle of fifths
        self.root = if self.piece == 1 {
            r.below(12) as i32
        } else {
            (self.root + r.pick(&[0, 5, 7, 7, 5, 2, 10, 3, 9])).rem_euclid(12)
        };
        let w: [f32; 7] = match self.genre {
            AMBIENT => [2.0, 2.0, 0.0, 3.0, 1.0, 2.0, 0.0],
            TECHNO => [0.0, 2.0, 2.0, 0.0, 0.0, 3.0, 0.5],
            // (major about as often as minor, as synthwave's records are)
            SYNTHWAVE => [3.5, 1.5, 0.0, 0.5, 0.5, 3.5, 0.5],
            LOFI => [3.0, 3.0, 0.0, 0.5, 1.0, 1.0, 0.0],
            TAVERN => [2.0, 3.0, 0.0, 0.0, 3.0, 2.0, 0.0],
            SKA => [5.0, 1.0, 0.0, 0.0, 1.5, 1.5, 0.5],
            // mariachi: major mostly, minor ones in harmonic minor
            MARIACHI => [4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.4],
            // starconflict: major (the march) or minor (the battle, the dark
            // march); the western: minor mostly, Phrygian now and then
            STARCONFLICT => [4.0, 0.0, 0.6, 1.2, 0.8, 3.0, 1.2],
            WESTERN => [1.0, 1.0, 1.0, 0.0, 0.6, 3.0, 2.0],
            INDONESIAN | CELTIC => [3.0, 3.0, 0.0, 0.5, 1.0, 1.0, 0.0],
            // (the styled genres' styles draw their own)
            g if is_styled(g) => [1.0; 7],
            // polka: major mostly, now and then a minor one
            _ => [4.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        };
        self.mode = r.weighted(&w);
        self.sec = 0;
        self.sec_bar = 0;
        self.ptrans = 0;
        self.lift = 0;
        self.pad_v.clear();
        self.keys_v.clear();
        if let (Some(g), Some(x)) = (self.guest, self.scratch.as_deref_mut()) {
            // a mix's drums: tuned and levelled as the drummer's own pieces
            // have them (a styled drummer's in one of its styles)
            if is_styled(g) {
                self.sy.dstyle = pick_style(g, &mut self.rng);
                sounds_style(&styles_of(g)[self.sy.dstyle].1, &mut self.rng, x);
            } else {
                sounds(g, &mut self.rng, x);
            }
        }
        match self.genre {
            AMBIENT => self.piece_ambient(s),
            TECHNO => self.piece_techno(s),
            SYNTHWAVE => self.piece_synthwave(s),
            LOFI => self.piece_lofi(s),
            TAVERN => self.piece_tavern(s),
            SKA => self.piece_ska(s),
            MARIACHI => self.piece_mariachi(s),
            INDONESIAN => self.piece_indonesian(s),
            STARCONFLICT => self.piece_starconflict(s),
            CELTIC => self.piece_celtic(s),
            WESTERN => self.piece_western(s),
            g if is_styled(g) => self.piece_styled(s),
            _ => self.piece_polka(s),
        }
        self.fuse(s);
        if self.opts.varied {
            self.vary_guest();
        }
        if self.opts.tuned
            && let Some(t) = tuning(self.genre)
        {
            self.bpm *= t[tuned::K_TEMPO] as f64;
            self.swing = (self.swing + t[tuned::K_SWING]).clamp(0.0, 0.45);
            self.human *= t[tuned::K_HUMAN];
        }
        let meter = match (self.genre, self.tv.kind) {
            (POLKA, _) => "2/4",
            (TAVERN, T_JIG) => "6/8 jig",
            (TAVERN, T_SLIP) => "9/8 slip jig",
            (TAVERN, T_REEL) => "4/4 reel",
            (TAVERN, T_WALTZ) => "3/4",
            (TAVERN, _) if self.tv.bar_steps == 12 => "3/4 ballad",
            (TAVERN, _) => "4/4 ballad",
            (SKA, _) => self.sk.meter,
            (MARIACHI, _) => self.mc.meter,
            (INDONESIAN, _) => self.idn.meter,
            (STARCONFLICT, _) => self.sw.meter,
            (CELTIC, _) => self.ce.meter,
            (WESTERN, _) => self.wn.meter,
            (g, _) if is_styled(g) => self.sy.meter,
            _ => "4/4",
        };
        self.log.push((self.bpm, self.root, self.mode, meter));
    }

    fn section_start(&mut self, s: &mut Synth) {
        let sec = self.plan[self.sec];
        self.mute = 0;
        // which 4-bar groups play the B patterns: they alternate, never all A
        self.scheme = if sec.kind == MAIN {
            self.rng.pick(&[0b0110, 0b1010, 0b0100, 0b1110, 0b0101, 0b1001, 0b0010])
        } else {
            self.rng.pick(&[0, 0b10])
        };
        // which progression: A for verses, B for choruses and later mains,
        // C for bridges and breaks
        let mains_before = self.plan[..self.sec].iter().filter(|x| x.kind == MAIN).count();
        let styled_which = if is_styled(self.genre) { self.sy_which() } else { 0 };
        let r = &mut self.rng;
        let which = match (self.genre, sec.kind) {
            (POLKA | TAVERN, _) => 0,
            (g, _) if is_styled(g) => styled_which,
            (_, BREAK) => 2,
            (AMBIENT, MAIN) => self.sec % 2,
            (TECHNO, MAIN) => (mains_before >= 1) as usize,
            (SYNTHWAVE, MAIN) => (sec.mask & L_LEAD != 0) as usize,
            (LOFI, MAIN) => (sec.mask & L_LEAD != 0 || r.chance(0.3)) as usize,
            (SKA, _) => self.sk.map.get(self.sec).map_or(0, |x| x.dress as usize),
            (STARCONFLICT, _) => self.sw.dress_at(self.sec),
            (WESTERN, _) => self.wn.dress_at(self.sec),
            _ => 0,
        };
        self.prog = self.progs[which.min(self.progs.len() - 1)].clone();
        self.pivot = None;
        let dress = if self.genre == TAVERN {
            self.tv.map.get(self.sec).map_or(0, |m| (m.1 / 2 % 2) as usize)
        } else if self.genre == POLKA {
            match self.pk.map.get(self.sec).map_or(0, |m| m.0) {
                0 => 0,
                1 => 1,
                _ => r.below(3),
            }
        } else if self.genre == MARIACHI {
            self.mc.map.get(self.sec).map_or(0, |m| m.dress)
        } else {
            which
        };
        let lift = self.lifts.get(self.sec).copied().unwrap_or(0);
        if lift != self.lift {
            self.lift = lift;
            self.pad_v.clear();
            self.keys_v.clear();
        }
        match self.genre {
            AMBIENT => {
                let tex = sec.mask & L_TEX != 0;
                s.fx.wind_to = if tex && !self.rain { r.range(0.06, 0.12) } else { 0.0 };
                s.fx.rain_to = if tex && self.rain { r.range(0.05, 0.1) } else { 0.0 };
                if sec.kind == MAIN && r.chance(0.4) {
                    self.phrase = if self.opts.varied {
                        phrasing::arch_melody_16(r, 0.3, 0, 11, TU_LONG)
                    } else {
                        make_melody(r, 0.3, 0, 11)
                    };
                }
                if r.chance(0.5) {
                    self.arp = make_arp(r);
                } else {
                    self.arp2 = make_arp(r);
                }
            }
            TECHNO => {
                s.ch[CH_KICK].rev2 = if sec.mask & L_RUMBLE != 0 { 0.7 } else { 0.0 };
                s.fx.wind_to = if sec.kind == BREAK && r.chance(0.5) { 0.05 } else { 0.0 };
                if sec.kind == MAIN && r.chance(0.5) {
                    self.bass = new_bass(r, self.mode, self.bass_style);
                }
                self.bass2 = mutate_bass(r, &self.bass, self.mode, 3);
                if r.chance(0.4) {
                    let k = r.pick(&[3, 5, 7]);
                    let e = euclid(k, 16, r.below(16));
                    for i in 0..16 {
                        self.perc[i] = if e[i] { r.range(0.45, 0.7) } else { 0.0 };
                    }
                    self.perc_kind = r.pick(&[RIM, RIM, TOM_MID, SHAKER]);
                }
            }
            SYNTHWAVE => {
                self.arp = make_arp(r);
                self.arp2 = make_arp(r);
                if sec.kind == MAIN && r.chance(0.3) {
                    self.phrase = if self.opts.varied {
                        phrasing::arch_melody_16(r, 0.55, -2, 9, TU_SONG)
                    } else {
                        make_melody(r, 0.55, -2, 9)
                    };
                }
            }
            LOFI => {
                if sec.kind == MAIN && r.chance(0.35) {
                    self.phrase = if self.opts.varied {
                        phrasing::arch_melody_16(r, 0.35, -2, 8, TU_SONG)
                    } else {
                        make_melody(r, 0.35, -2, 8)
                    };
                }
            }
            TAVERN => self.tavern_section(),
            SKA => self.ska_section(),
            MARIACHI => self.mariachi_section(),
            INDONESIAN => self.indonesian_section(),
            STARCONFLICT => self.starconflict_section(),
            CELTIC => self.celtic_section(),
            WESTERN => self.western_section(),
            g if is_styled(g) => self.styled_section(s),
            _ => self.polka_section(),
        }
        if self.opts.varied {
            self.vary_guest_section();
        }
        self.dress(s, dress);
    }

    // -- the parts all genres share

    /// The section's instruments: the B ones for choruses and bridges (`which`
    /// 1 and 2), the A ones for verses, a fifth of the time the other way
    /// round; the bass and drone keep theirs more often; the drum kits swap
    /// together a third of the time.
    fn dress(&mut self, s: &mut Synth, which: usize) {
        let kit_b = self.rng.chance(0.35);
        for k in 0..self.band.tones.len() {
            let (ch, pair, _) = self.band.tones[k];
            let melodic = matches!(ch, CH_PAD | CH_ARP | CH_LEAD | CH_BELL | CH_KEYS);
            let b = if melodic { (which >= 1) != self.rng.chance(0.2) } else { which == 2 || self.rng.chance(0.25) };
            s.ch[ch].patch = pair[b as usize];
        }
        for (ch, kits) in &self.band.kits {
            s.ch[*ch].drums = kits[kit_b as usize].clone();
        }
    }

    /// Whether this 4-bar group plays the B patterns.
    fn var_b(&self) -> bool {
        (self.scheme >> (self.sec_bar / 4 % 8)) & 1 == 1
    }

    /// The fill this bar ends with: 0 none, 1 a small one (closing a 4-bar
    /// group), 2 a big one (closing an 8-bar group or the section).
    fn fill(&self, sec: Sec) -> u8 {
        let i = self.sec_bar;
        if i + 1 == sec.bars || i % 8 == 7 {
            2
        } else if i % 4 == 3 {
            1
        } else {
            0
        }
    }

    /// The pad: hold to the next change, renewing the chord at a phrase
    /// boundary where a layer can drop out or come back. Only common tones
    /// get the extra overlap. Other notes have their own release already.
    fn pads(&mut self, b: &mut Bar, ch: usize, lo: i32, hi: i32, vel: f32, open: bool, tail: f32) {
        let styled = is_styled(self.genre);
        let varied = self.opts.varied;
        let sec = self.plan[self.sec];
        let halves = if styled { 8 } else { 16 };
        let limit = if varied {
            let last = sec.bars - (styled && sec.kind == OUTRO) as u32;
            (2 * last).min((self.sec_bar * 2 / halves + 1) * halves)
        } else if styled {
            sec.bars * 2
        } else {
            u32::MAX
        };
        // The original shared pad used eight steps even in 6/8.
        for h in 0..2 {
            let span = |k: u32| if varied || styled { self.bar_steps_at(k / 2) as f32 * 0.5 } else { 8.0 };
            let half = self.sec_bar * 2 + h;
            let c = self.chord(half);
            if half > 0 && !(varied && half.is_multiple_of(halves)) && self.chord(half - 1) == c {
                continue;
            }
            let mut end = half + 1;
            while end < limit && end - half < 16 && self.chord(end) == c {
                end += 1;
            }
            let len = (half..end).map(span).sum::<f32>();
            let at = h as f32 * span(half);
            let next = if varied && end < limit { self.chord(end).mask(self.root) } else { 0 };
            let v = self.voicing(c, lo, hi, &self.pad_v, open);
            let nv = v.len();
            for (i, &note) in v.iter().enumerate() {
                let balance = if varied && nv >= 3 {
                    // Gently emphasize the bass and top voicing tones, softening muddy inner voices.
                    if i == 0 {
                        0.98
                    } else if i + 1 == nv {
                        0.96
                    } else {
                        0.85
                    }
                } else {
                    1.0 - 0.05 * i as f32
                };
                let vv = vel * balance;
                let extra = if !varied || next & (1 << note.rem_euclid(12)) != 0 { tail } else { 0.0 };
                b.note(at, 0.0, ch, note, vv, len + extra, false);
            }
            self.pad_v = v;
        }
    }

    /// Macro-phrase dynamic breathing across an 8-bar section in MORE mode:
    /// gently builds into bar 3-4 and peaks at bar 7-8 so sections breathe.
    pub(super) fn phrase_dyn(&self) -> f32 {
        if !self.opts.varied {
            return 1.0;
        }
        const ARC: [f32; 8] = [0.95, 0.99, 1.04, 1.06, 0.97, 1.01, 1.06, 1.08];
        ARC[self.sec_bar as usize % 8]
    }

    /// The melody's bar: the sixteen-bar melody (varied each time round)
    /// against the chords.
    fn melody(&mut self, b: &mut Bar, ch: usize, vel: f32, late: f32, legato: f32) {
        let pb = self.mel_bar % 16;
        if pb == 0 && self.mel_bar > 0 {
            self.vary_phrase();
        }
        self.mel_pb = pb;
        self.mel_bar += 1;
        let tonic = self.tonic_near(self.lead_center);
        let dyn_s = self.phrase_dyn();
        for played in self.melody_bar(&self.phrase, pb, self.ptrans) {
            let n = played.note;
            let j = self.rng.range(0.0, late);
            b.note(
                (n.step % 16) as f32,
                j,
                ch,
                tonic + played.pitch,
                n.vel * vel * dyn_s,
                n.len as f32 * legato,
                false,
            );
        }
    }

    /// A second voice answering the melody: in its rests of a quarter note
    /// or more, a short figure of chord tones in its own register leading to
    /// the melody's next note; where no melody plays, a slow line through
    /// the chords' thirds and sevenths, each a step or so from the last.
    fn counter(&mut self, b: &mut Bar, ch: usize, center: i32, vel: f32, answering: bool) {
        let i = self.sec_bar;
        let base = self.tonic_near(center);
        if answering {
            let pb = self.mel_pb;
            let mut busy = [false; 16];
            if self.opts.varied {
                let phrase = self.phrase.clone();
                for played in self.melody_bar(&phrase, pb, self.ptrans) {
                    let st = (played.note.step % 16) as usize;
                    for x in busy[st..(st + played.note.len as usize).min(16)].iter_mut() {
                        *x = true;
                    }
                }
            } else {
                for n in self.phrase.iter().filter(|n| n.step as u32 / 16 == pb) {
                    let st = (n.step % 16) as usize;
                    for x in busy[st..(st + n.len as usize).min(16)].iter_mut() {
                        *x = true;
                    }
                }
            }
            let mut st = 0;
            let mut figures = 0;
            while st < 16 && figures < 2 {
                let run = (st..16).take_while(|&k| !busy[k]).count();
                if run >= 4 && st % 2 == 0 {
                    let c = self.chord(i * 2 + (st >= 8) as u32);
                    let tones: Vec<i32> = self.arp_tones(c, base - 7).into_iter().filter(|&p| p <= base + 7).collect();
                    if tones.is_empty() {
                        st += run.max(1);
                        continue;
                    }
                    let k0 = nearest(&tones, self.guide.clamp(base - 7, base + 7)) as isize;
                    let up = self.rng.bit_chance();
                    if self.opts.varied {
                        let offsets: &[usize] = if run >= 6 && self.rng.chance(0.45) {
                            &[0, 3, 4]
                        } else if run >= 4 && self.rng.chance(0.35) {
                            &[0, 2]
                        } else {
                            &[0, 2, 4]
                        };
                        let active: Vec<usize> = offsets.iter().copied().filter(|&o| o < run).collect();
                        for (j, &o) in active.iter().enumerate() {
                            let k =
                                (k0 + if up { j as isize } else { -(j as isize) }).clamp(0, tones.len() as isize - 1);
                            let p = tones[k as usize];
                            let next_o = active.get(j + 1).copied().unwrap_or(run);
                            let len = (next_o - o).max(1) as f32 * 0.88;
                            let v = vel * if j == 0 { 0.95 } else { 0.8 };
                            b.note((st + o) as f32, self.rng.range(0.0, self.human), ch, p, v, len, false);
                            self.guide = p;
                        }
                    } else {
                        let sixteenths = run >= 6 && self.rng.chance(0.3);
                        let (count, gap) = if sixteenths { (4, 1) } else { ((run / 2).min(3), 2) };
                        for j in 0..count {
                            let k =
                                (k0 + if up { j as isize } else { -(j as isize) }).clamp(0, tones.len() as isize - 1);
                            let p = tones[k as usize];
                            let at = st + j * gap;
                            let v = vel * if j == 0 { 1.0 } else { 0.85 };
                            b.note(at as f32, self.rng.range(0.0, self.human), ch, p, v, gap as f32 * 0.9, false);
                            self.guide = p;
                        }
                    }
                    figures += 1;
                    st += run;
                } else {
                    st += run.max(1);
                }
            }
        } else {
            for h in 0..2u32 {
                let half = i * 2 + h;
                let c = self.chord(half);
                if !(half == 0 || self.chord(half - 1) != c || (h == 0 && i % 2 == 0)) {
                    continue;
                }
                let iv = q_iv(c.q);
                let guides: Vec<i32> = [iv[1], *iv.get(3).unwrap_or(&iv[2])]
                    .iter()
                    .map(|x| (self.root + c.root + x).rem_euclid(12))
                    .collect();
                let cands = in_range(&guides, base - 5, base + 9);
                if cands.is_empty() {
                    continue;
                }
                let prev = if self.guide == 0 { base } else { self.guide };
                let p = if self.opts.varied && half > 0 && self.chord(half - 1) != c {
                    cands
                        .iter()
                        .copied()
                        .min_by_key(|&q| {
                            let d = (q - prev).abs();
                            if d == 0 { 3 } else { d }
                        })
                        .unwrap_or(cands[0])
                } else {
                    cands[nearest(&cands, prev)]
                };
                let mut n = 1;
                while n < 4 && self.chord(half + n) == c {
                    n += 1;
                }
                b.note(h as f32 * 8.0, 0.0, ch, p, vel * 0.8, n as f32 * 8.0, false);
                self.guide = p;
            }
        }
    }

    /// A new turn of the melody: as it was, moved, rephrased or re-ended.
    fn vary_phrase(&mut self) {
        let r = &mut self.rng;
        match r.weighted(&[0.25, 0.25, 0.2, 0.15, 0.15]) {
            0 => self.ptrans = 0,
            1 => self.ptrans = r.pick(&[-2, 2, 1, -1, 3]),
            2 => {
                // a few notes nudged a 16th
                for _ in 0..3 {
                    let k = r.below(self.phrase.len().max(1));
                    if let Some(n) = self.phrase.get_mut(k)
                        && n.step % 16 != 0
                        && n.step % 16 < 15
                    {
                        n.step += 1;
                        n.len = n.len.saturating_sub(1).max(1);
                    }
                }
            }
            3 => {
                // a few notes moved
                for _ in 0..4 {
                    let k = r.below(self.phrase.len().max(1));
                    if let Some(n) = self.phrase.get_mut(k) {
                        n.deg += r.pick(&[-2, -1, 1, 2]);
                    }
                }
            }
            _ => {
                // new last two bars, home again
                let cad = if self.opts.varied {
                    let (lo, hi) = self.prange;
                    let home = (((lo + hi) as f32 / 14.0).round() as i32 * 7).clamp(lo, hi);
                    let start = (home + r.pick(&[2, 3, 4])).clamp(lo, hi);
                    phrasing::arch_cell(r, 2, 16, 4, 0.45, lo, hi, true, TU_SONG, start, (start + 2).min(hi), home)
                } else {
                    make_cell(r, 32, 0.45, self.prange.0, self.prange.1, true)
                };
                self.phrase.retain(|n| n.step < 224);
                self.phrase.extend(cad.iter().map(|n| MNote { step: n.step + 224, ..*n }));
            }
        }
    }

    /// Keeps a phrase's notes and their pitches near the mode's pentatonic (bells).
    fn penta(&self, d: i32) -> i32 {
        let major = MODES[self.mode][2] == 4;
        let x = d.rem_euclid(7);
        let avoid = if major { x == 3 || x == 6 } else { x == 1 || x == 5 };
        if avoid { d - 1 } else { d }
    }

    // -- ambient

    fn piece_ambient(&mut self, s: &mut Synth) {
        let r = &mut self.rng;
        self.bpm = r.range(88.0, 100.0) as f64;
        self.swing = 0.0;
        self.human = 0.006;
        // a pulse throughout: the arpeggiated sequence from the first bar,
        // soft percussion, and in fuller sections a bass pulse and a pad
        // that swells with the beat
        let core = L_PAD | L_ARP;
        self.plan = vec![
            Sec { kind: INTRO, bars: 4, mask: core | L_DRONE, energy: 0.35 },
            Sec { kind: MAIN, bars: 8, mask: core | L_DRONE | L_BELL | L_PERC, energy: 0.5 },
            Sec { kind: MAIN, bars: 8, mask: core | L_BELL | L_PERC | L_BASS | L_HAT | L_CTR, energy: 0.65 },
        ];
        if r.chance(0.5) {
            self.plan.push(Sec { kind: BREAK, bars: 4, mask: L_PAD | L_BELL | L_TEX | L_DRONE, energy: 0.4 });
        } else {
            self.plan.push(Sec { kind: MAIN, bars: 8, mask: core | L_DRONE | L_BELL | L_TEX, energy: 0.55 });
        }
        self.plan.push(Sec {
            kind: MAIN,
            bars: 8,
            mask: core | L_BELL | L_PERC | L_BASS | L_HAT | L_KICK | L_TEX,
            energy: 0.75,
        });
        self.plan.push(Sec {
            kind: MAIN,
            bars: 8,
            mask: core | L_DRONE | L_BELL | L_PERC | L_TEX | L_CTR,
            energy: 0.6,
        });
        if r.chance(0.5) {
            self.plan.push(Sec {
                kind: MAIN,
                bars: 8,
                mask: core | L_BELL | L_PERC | L_BASS | L_HAT | L_KICK,
                energy: 0.7,
            });
        }
        self.plan.push(Sec { kind: OUTRO, bars: 4, mask: core | L_DRONE | L_TEX, energy: 0.35 });
        self.phrase = if self.opts.varied {
            phrasing::arch_melody_16(r, 0.3, 0, 11, TU_LONG)
        } else {
            make_melody(r, 0.3, 0, 11)
        };
        self.arp = make_arp(r);
        self.arp2 = make_arp(r);
        self.arp_rate = r.pick(&[2, 2, 1]);
        self.pulse = r.pick(&[1.0, 2.0]);
        self.lead_center = 78;
        // a shaker in 8ths (A) or 16ths (B); a soft kick on the one (and three);
        // a rim on two and four (A) or the off-beats (B)
        self.perc = std::array::from_fn(|i| match i % 4 {
            0 => 0.4,
            2 => 0.28,
            _ => 0.0,
        });
        self.perc2 = std::array::from_fn(|i| [0.42, 0.18, 0.3, 0.2][i % 4]);
        self.kick = [0.0; 16];
        self.kick[0] = 0.55;
        self.kick2 = self.kick;
        self.kick2[8] = 0.4;
        if r.chance(0.5) {
            self.kick2[10] = 0.3;
        }
        self.hat = [0.0; 16];
        self.hat[4] = 0.35;
        self.hat[12] = 0.35;
        self.hat2 = std::array::from_fn(|i| if i % 4 == 2 { 0.25 } else { 0.0 });
        self.hat2[12] = 0.35;
        self.prange = (0, 11);
        sounds_ambient(r, s);
        self.band = band_ambient(r, s);
        self.rain = r.chance(0.4);
        self.draw_progs();
    }

    fn ambient(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let e = sec.energy;
        let i = self.sec_bar;
        let vb = self.var_b();
        let fill = self.fill(sec);
        s.ch[CH_PAD].cut = (0.9 * self.walk[0] + 1.2 * (e - 0.5)).exp2();
        s.ch[CH_BELL].cut = 1.0;
        s.rev_wet = 0.45 + 0.1 * self.walk[1];
        // the pad pulses with the beat where the bass does, its peaks on the beats
        let pad = &mut s.ch[CH_PAD];
        pad.swell = if m & L_BASS != 0 { 0.35 } else { 0.0 };
        pad.swell_rate = (self.bpm / 60.0) as f32 * self.pulse;
        pad.swell_ph = 0.25;
        if m & L_PAD != 0 {
            self.pads(b, CH_PAD, 48, 76, 0.55 + 0.25 * e, true, 6.0);
        }
        if m & L_DRONE != 0 && i.is_multiple_of(4) {
            let t = self.tonic_near(38);
            let len = 4.0 * 16.0 + 4.0;
            b.note(0.0, 0.0, CH_DRONE, t, 0.7, len, false);
            if self.rng.chance(0.5) {
                b.note(0.0, 0.0, CH_DRONE, t + 7, 0.4, len, false);
            }
        }
        if m & L_BASS != 0 {
            // a soft pulse on the chord's root: quarters (A) or 8ths (B)
            let every = if vb { 2 } else { 4 };
            for st in (0..16).step_by(every) {
                let c = self.chord(i * 2 + (st >= 8) as u32);
                let n = self.bass_note(c, 36);
                let v = if st % 8 == 0 { 0.8 } else { 0.55 };
                b.note(st as f32, 0.0, CH_BASS, n, v, every as f32 * 0.8, false);
            }
        }
        if m & L_BELL != 0 {
            // the motif in the B groups, loose notes in the A ones
            self.bell_motif = vb;
            if self.bell_motif {
                let pb = self.mel_bar % 16;
                if pb == 0 && self.mel_bar > 0 {
                    self.vary_phrase();
                }
                self.mel_pb = pb;
                self.mel_bar += 1;
                let tonic = self.tonic_near(self.lead_center);
                for played in self.melody_bar(&self.phrase, pb, self.ptrans) {
                    if self.rng.chance(0.1) {
                        continue;
                    }
                    let n = played.note;
                    let j = self.rng.range(0.0, self.human);
                    b.note((n.step % 16) as f32, j, CH_BELL, tonic + played.pitch, 0.35 + 0.35 * n.vel, 4.0, false);
                }
            } else {
                for beat in 0..4 {
                    if !self.rng.chance(0.25 + 0.25 * e) || (fill > 0 && beat == 3) {
                        continue;
                    }
                    let st = beat * 4 + self.rng.pick(&[0, 0, 2]);
                    let c = self.chord(i * 2 + (st >= 8) as u32);
                    let pc = self.rng.pick(&self.pcs(c));
                    let base = self.tonic_near(72);
                    let note = base + (pc - base).rem_euclid(12) + 12 * self.rng.below(2) as i32;
                    let j = self.rng.range(0.0, self.human);
                    b.note(st as f32, j, CH_BELL, note, self.rng.range(0.3, 0.65), 4.0, false);
                }
            }
            if m & L_CTR != 0 {
                // the ocarina answers the bells' motif, or walks the chords' guide tones
                let answering = self.bell_motif;
                self.counter(b, CH_LEAD, 66, 0.55, answering);
            }
        }
        if m & L_ARP != 0 {
            // the sequence: thin at first in the intro, an order per variant,
            // and a rising flourish to close an 8-bar group
            let rate = self.arp_rate;
            let thin = sec.kind == INTRO && i < 2;
            for st in (0..16).step_by(rate) {
                if fill == 2 && st >= 12 {
                    continue;
                }
                if !self.rng.chance(if thin { 0.5 } else { 0.9 }) {
                    continue;
                }
                let c = self.chord(i * 2 + (st >= 8) as u32);
                let tones = self.arp_tones(c, self.tonic_near(72) - 5);
                let order = if vb { &self.arp2 } else { &self.arp };
                let k = order[(st / rate) % order.len()] as usize;
                let vel = if st % 4 == 0 { 0.6 } else { 0.42 };
                b.note(st as f32, 0.0, CH_ARP, tones[k % tones.len()], vel, rate as f32 * 2.0, false);
            }
            if fill == 2 {
                let c = self.chord(i * 2 + 1);
                let tones = self.arp_tones(c, self.tonic_near(72) - 5);
                for (k, st) in (12..16).enumerate() {
                    let n = tones[(k + 2).min(tones.len() - 1)];
                    b.note(st as f32, 0.0, CH_ARP, n, 0.4 + 0.08 * k as f32, 2.0, false);
                }
            }
        }
        if m & L_PERC != 0 {
            let p = if vb { self.perc2 } else { self.perc };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 {
                    let j = self.rng.range(0.0, self.human);
                    b.hit(st as f32, j, CH_HAT, HAT_C, v * self.rng.range(0.7, 1.0));
                }
            }
        }
        if m & L_HAT != 0 {
            let p = if vb { self.hat2 } else { self.hat };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 {
                    b.hit(st as f32, self.rng.range(0.0, self.human), CH_PERC, RIM, v);
                }
            }
        }
        if m & L_KICK != 0 {
            let p = if vb { self.kick2 } else { self.kick };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(fill == 2 && st >= 8) {
                    b.hit(st as f32, 0.0, CH_KICK, 0, v);
                }
            }
        }
    }

    // -- techno

    fn piece_techno(&mut self, s: &mut Synth) {
        let r = &mut self.rng;
        self.bpm = if self.piece == 1 {
            r.range(128.0, 136.0) as f64
        } else {
            (self.bpm + r.range(-3.0, 3.0) as f64).clamp(128.0, 138.0)
        };
        self.swing = r.pick(&[0.0, 0.0, 0.0, 0.08, 0.15]);
        self.human = 0.0;
        let rumble = if r.chance(0.6) { L_RUMBLE } else { 0 };
        let stabs = if r.chance(0.6) { L_KEYS } else { 0 };
        let drums = L_KICK | L_HAT | L_OHAT | L_SNARE | L_PERC;
        let brk =
            L_PAD | L_TEX | L_KEYS | if r.chance(0.6) { L_BASS } else { 0 } | if r.chance(0.5) { L_HAT } else { 0 };
        self.plan = vec![
            Sec { kind: INTRO, bars: 8, mask: L_KICK | L_HAT | L_PERC, energy: 0.4 },
            Sec { kind: BUILD, bars: 8, mask: L_KICK | L_HAT | L_OHAT | L_SNARE | L_BASS, energy: 0.6 },
            Sec { kind: MAIN, bars: 16, mask: drums | L_BASS | rumble | stabs, energy: 0.8 },
            Sec { kind: BREAK, bars: 8, mask: brk, energy: 0.35 },
            Sec { kind: MAIN, bars: 16, mask: drums | L_BASS | L_RUMBLE | L_KEYS | L_LEAD, energy: 0.95 },
        ];
        if r.chance(0.5) {
            self.plan.push(Sec { kind: BREAK, bars: 4, mask: L_PAD | L_KEYS | L_HAT | L_BASS, energy: 0.45 });
            self.plan.push(Sec { kind: MAIN, bars: 8, mask: drums | L_BASS | rumble | L_KEYS | L_LEAD, energy: 0.9 });
        }
        self.plan.push(Sec { kind: OUTRO, bars: 8, mask: L_KICK | L_HAT | L_PERC | L_BASS, energy: 0.5 });
        // A: four on the floor, claps on two and four, 8ths of hats with 16ths
        // among them; B: a ghost kick before the bar, an extra clap and a
        // ghost, 16ths of hats throughout
        self.kick = std::array::from_fn(|i| if i % 4 == 0 { 1.0 } else { 0.0 });
        self.kick2 = self.kick;
        self.kick2[r.pick(&[15, 14, 11])] = 0.5;
        self.snare = [0.0; 16];
        self.snare[4] = 0.9;
        self.snare[12] = 0.9;
        self.snare2 = self.snare;
        self.snare2[r.pick(&[7, 15, 14])] = 0.45;
        self.snare2[r.pick(&[10, 3, 9])] = 0.22;
        let acc = r.range(0.7, 0.9);
        self.hat = std::array::from_fn(|i| [0.3, 0.2, acc, 0.22][i % 4]);
        self.hat2 = std::array::from_fn(|i| [0.32, 0.26, acc, 0.28][i % 4]);
        self.ohat = std::array::from_fn(|i| if i % 4 == 2 { 0.55 } else { 0.0 });
        let e = euclid(r.pick(&[3, 5, 7]), 16, r.below(16));
        self.perc = std::array::from_fn(|i| if e[i] { 0.6 } else { 0.0 });
        let e2 = euclid(r.pick(&[4, 5, 6, 9]), 16, r.below(16));
        self.perc2 = std::array::from_fn(|i| if e2[i] { 0.55 } else { 0.0 });
        self.perc_kind = r.pick(&[RIM, RIM, TOM_MID, SHAKER]);
        let st = euclid(r.pick(&[3, 3, 5]), r.pick(&[8, 16]), r.below(8));
        self.stab = std::array::from_fn(|i| if st[i % st.len()] { 0.8 } else { 0.0 });
        self.bass_style = if r.chance(0.65) { 0 } else { 1 };
        self.bass = new_bass(r, self.mode, self.bass_style);
        self.bass2 = mutate_bass(r, &self.bass, self.mode, 3);
        self.period = r.pick(&[8.0, 16.0, 24.0, 32.0]);
        self.hook = if self.opts.varied {
            phrasing::arch_cell(r, 1, 16, 4, 0.45, 0, 9, false, TU_HOOK, 0, 5, 2)
        } else {
            make_cell(r, 16, 0.45, 0, 9, false)
        };
        self.lead_center = r.pick(&[67, 69, 72]);
        sounds_techno(r, s, self.bass_style);
        self.band = band_techno(r, s, self.bass_style == 0);
        let acid = self.bass_style == 0;
        rec_trim(&mut self.band, s, |ch, samp| techno_rec_trim(ch, acid, samp));
        s.dly.target = (self.step_len() * 3.0) as f32;
        self.draw_progs();
    }

    fn techno(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let e = sec.energy;
        let i = self.sec_bar;
        let left = sec.bars - i;
        let vb = self.var_b();
        let fill = self.fill(sec);
        let next_main = self.plan.get(self.sec + 1).is_some_and(|x| x.kind == MAIN);
        // the acid filter: a slow sweep over `period` bars, a walk, the energy
        self.phase = (self.phase + 1.0 / self.period).fract();
        let sweep = sin01(self.phase);
        let open = if self.bass_style == 0 { 1.5 * sweep + 0.6 * self.walk[0] } else { 0.4 * self.walk[0] };
        s.ch[CH_BASS].cut = (open + 2.0 * (e - 0.7)).exp2();
        s.ch[CH_PAD].cut = (0.7 * self.walk[1] + (left as f32 / sec.bars as f32 - 0.5) * -1.5).exp2();
        s.ch[CH_KEYS].cut = (0.8 * self.walk[2] + 0.5 * sweep).exp2();
        let pre_drop = next_main && left == 1 && sec.kind != OUTRO;
        let rolling = next_main && ((sec.kind == BREAK && left <= 4) || (sec.kind == BUILD && left <= 2));
        // in a main section, an 8-bar group ends with the kick out for a beat
        // now and then, and a snare run; a 4-bar group with a short flourish
        let big = fill == 2 && sec.kind == MAIN && !pre_drop;
        let drop = big && self.rng.chance(0.4);
        if m & L_KICK != 0 {
            let p = if vb { self.kick2 } else { self.kick };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(pre_drop && st >= 8) && !(drop && st >= 12) {
                    b.hit(st as f32, 0.0, CH_KICK, 0, v);
                }
            }
        }
        if m & L_SNARE != 0 && !rolling {
            let p = if vb { self.snare2 } else { self.snare };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(big && st >= 12) {
                    b.hit(st as f32, 0.0, CH_SNARE, 0, v);
                }
            }
        }
        if big {
            for st in 12..16 {
                b.hit(st as f32, 0.0, CH_SNARE, 1, 0.3 + 0.12 * (st - 12) as f32);
            }
        } else if fill == 1 && sec.kind == MAIN {
            if self.rng.chance(0.5) {
                for (k, st) in [13.0, 14.0, 15.0].iter().enumerate() {
                    b.hit(*st, 0.0, CH_SNARE, 1, 0.25 + 0.1 * k as f32);
                }
            } else {
                b.hit(15.0, 0.0, CH_HAT, HAT_O, 0.5);
            }
        }
        if rolling {
            let div = match left {
                4 => 4,
                3 => 2,
                _ => 1,
            };
            for st in (0..16).step_by(div) {
                let x = ((4 - left.min(4)) as f32 * 16.0 + st as f32) / 64.0;
                b.hit(st as f32, 0.0, CH_SNARE, 1, 0.25 + 0.65 * x);
            }
        }
        if next_main && left == sec.bars.min(8) && (sec.kind == BREAK || sec.kind == BUILD) {
            b.ev.push((b.at(0.0, 0.0), Ev::Riser { secs: b.secs(16.0 * left as f32), vel: 0.5 }));
        }
        if m & L_HAT != 0 {
            let p = if vb { self.hat2 } else { self.hat };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && (st % 4 == 2 || vb || self.rng.chance(0.2 + 0.75 * e)) {
                    b.hit(st as f32, 0.0, CH_HAT, HAT_C, v * self.rng.range(0.8, 1.0));
                }
            }
        }
        if m & L_OHAT != 0 {
            for st in 0..16 {
                if self.ohat[st] > 0.0 && !(fill == 1 && st == 14) {
                    b.hit(st as f32, 0.0, CH_HAT, HAT_O, self.ohat[st]);
                }
            }
        }
        if m & L_PERC != 0 {
            let p = if vb { self.perc2 } else { self.perc };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 {
                    b.hit(st as f32, 0.0, CH_PERC, self.perc_kind, v * self.rng.range(0.8, 1.0));
                }
            }
        }
        if sec.kind == MAIN && i.is_multiple_of(8) {
            b.hit(0.0, 0.0, CH_CYM, 0, if i == 0 { 0.8 } else { 0.55 });
        }
        if m & L_BASS != 0 {
            let c = self.chord(i * 2);
            let root = self.bass_note(c, self.tonic_near(36) - 3);
            let line = if vb { self.bass2 } else { self.bass };
            let prev_slide = line[15].on && line[15].slide;
            for st in 0..16 {
                let x = line[st];
                if !x.on || (drop && st >= 12) {
                    continue;
                }
                let slide_in = if st == 0 { prev_slide } else { line[st - 1].on && line[st - 1].slide };
                let next_on = line[(st + 1) % 16].on;
                let len = if x.slide && next_on { 1.15 } else { 0.55 };
                let vel = if x.accent { 1.0 } else { 0.72 };
                b.note(st as f32, 0.0, CH_BASS, root + x.note, vel, len, slide_in && self.bass_style == 0);
            }
        }
        if m & L_KEYS != 0 {
            let c = self.chord(i * 2);
            let v = self.voicing(c, 55, 74, &self.keys_v, false);
            // the stab pattern, shifted a 16th in the B groups
            let shift = if vb { self.stab_shift } else { 0 };
            for st in 0..16 {
                if self.stab[(st + 16 - shift) % 16] > 0.0 {
                    for &n in &v {
                        b.note(
                            st as f32,
                            0.0,
                            CH_KEYS,
                            n,
                            self.stab[(st + 16 - shift) % 16] * self.rng.range(0.85, 1.0),
                            1.0,
                            false,
                        );
                    }
                }
            }
            self.keys_v = v;
        }
        if m & L_PAD != 0 {
            self.pads(b, CH_PAD, 50, 72, 0.6, false, 4.0);
        }
        if m & L_LEAD != 0 {
            // the hook: a bar of plucks, moved up in the B groups, the stabs answering
            let tonic = self.tonic_near(self.lead_center);
            let by = if vb { 2 } else { 0 };
            for played in self.melody_bar(&self.hook, 0, by) {
                let n = played.note;
                let len = (n.len as f32).min(3.0) * 0.8;
                b.note(n.step as f32, 0.0, CH_LEAD, tonic + played.pitch, n.vel * 0.85, len, false);
            }
        }
        if i % 8 == 7 {
            // the 8-bar group's end: the line mutates, and its variant with it
            let r = &mut self.rng;
            let n = r.pick(&[1, 2, 2, 3]);
            self.bass = mutate_bass(r, &self.bass, self.mode, n);
            self.bass2 = mutate_bass(r, &self.bass, self.mode, 3);
            if r.chance(0.4) {
                let k = r.pick(&[1, 3, 5, 7, 9, 11, 13, 15]);
                self.hat[k] = if self.hat[k] > 0.0 { 0.0 } else { 0.22 };
            }
            self.stab_shift = r.pick(&[1, 2, 3, 6]);
            if r.chance(0.4) {
                // the hook changes a note or two
                for _ in 0..2 {
                    let k = r.below(self.hook.len().max(1));
                    if let Some(n) = self.hook.get_mut(k) {
                        n.deg += r.pick(&[-2, -1, 1, 2]);
                    }
                }
            }
        }
    }

    // -- synthwave

    fn piece_synthwave(&mut self, s: &mut Synth) {
        let r = &mut self.rng;
        self.bpm = r.range(105.0, 120.0) as f64;
        self.swing = 0.0;
        self.human = 0.002;
        let verse = L_KICK | L_SNARE | L_HAT | L_BASS | L_PAD | L_ARP;
        let chorus = verse | L_LEAD | L_OHAT | L_CTR;
        let bridge = L_PAD | L_ARP | L_BASS | L_CTR | if r.chance(0.5) { L_LEAD } else { L_PERC } | L_HAT;
        self.plan = vec![
            Sec { kind: INTRO, bars: 4, mask: L_PAD | L_ARP | if r.chance(0.5) { L_BASS } else { 0 }, energy: 0.35 },
            Sec { kind: MAIN, bars: 8, mask: verse, energy: 0.6 },
            Sec { kind: MAIN, bars: 8, mask: chorus, energy: 0.9 },
            Sec { kind: MAIN, bars: 8, mask: verse | L_PERC, energy: 0.65 },
            Sec { kind: MAIN, bars: 8, mask: chorus, energy: 0.95 },
            Sec { kind: BREAK, bars: 8, mask: bridge, energy: 0.5 },
            Sec { kind: MAIN, bars: 8, mask: chorus | L_PERC, energy: 1.0 },
        ];
        if r.chance(0.4) {
            self.plan.push(Sec { kind: MAIN, bars: 8, mask: chorus, energy: 1.0 });
        }
        self.plan.push(Sec { kind: OUTRO, bars: 4, mask: L_PAD | L_ARP | L_KICK, energy: 0.35 });
        // A: the kick on one and three (or four on the floor), B: an extra
        // kick, ghost snares; hats in 8ths (A) or 16ths (B)
        self.kick = [0.0; 16];
        let four = r.chance(0.4);
        for i in (0..16).step_by(if four { 4 } else { 8 }) {
            self.kick[i] = 1.0;
        }
        self.kick2 = self.kick;
        self.kick2[r.pick(&[10, 7, 11, 14])] = 0.75;
        self.snare = [0.0; 16];
        self.snare[4] = 0.95;
        self.snare[12] = 0.95;
        self.snare2 = self.snare;
        self.snare2[r.pick(&[15, 7])] = 0.25;
        self.snare2[r.pick(&[10, 14, 3])] = 0.2;
        self.hat = std::array::from_fn(|i| match i % 4 {
            0 => 0.5,
            2 => 0.42,
            _ => 0.0,
        });
        self.hat2 = std::array::from_fn(|i| [0.45, 0.25, 0.4, 0.25][i % 4]);
        self.ohat = [0.0; 16];
        self.ohat[14] = 0.45;
        if r.chance(0.5) {
            self.ohat[6] = 0.4;
        }
        self.perc = [0.0; 16];
        self.bass_style = r.pick(&[0, 0, 1, 2]) as u8;
        self.bass_style2 = r.pick(&[0, 1, 2, 2]) as u8;
        self.arp = make_arp(r);
        self.arp2 = make_arp(r);
        self.arp_rate = r.pick(&[1, 1, 2]);
        self.lead_center = r.pick(&[72, 74, 76]);
        self.phrase = if self.opts.varied {
            phrasing::arch_melody_16(r, 0.55, -2, 9, TU_SONG)
        } else {
            make_melody(r, 0.55, -2, 9)
        };
        self.prange = (-2, 9);
        sounds_synthwave(r, s);
        self.band = band_synthwave(r, s);
        rec_trim(&mut self.band, s, synthwave_rec_trim);
        s.dly.target = (self.step_len() * 3.0) as f32;
        self.draw_progs();
    }

    fn synthwave(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let e = sec.energy;
        let i = self.sec_bar;
        let vb = self.var_b();
        let fill = self.fill(sec);
        let big = fill == 2 && m & L_SNARE != 0;
        let small = fill == 1 && m & L_SNARE != 0;
        s.ch[CH_PAD].cut = (0.6 * self.walk[0] + (e - 0.7)).exp2();
        s.ch[CH_ARP].cut = (0.8 * self.walk[1] + 1.2 * (e - 0.6)).exp2();
        if m & L_KICK != 0 {
            let p = if vb { self.kick2 } else { self.kick };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(big && st >= 12) {
                    b.hit(st as f32, 0.0, CH_KICK, 0, v);
                }
            }
        }
        if m & L_SNARE != 0 {
            let p = if vb { self.snare2 } else { self.snare };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(big && st >= 12) {
                    b.hit(st as f32, 0.0, CH_SNARE, if v < 0.5 { 1 } else { 0 }, v);
                }
            }
        }
        if big {
            if self.rng.chance(0.6) {
                let toms: &[(f32, u8)] = if self.rng.chance(0.5) {
                    &[(12.0, TOM_HI), (13.0, TOM_HI), (14.0, TOM_MID), (15.0, TOM_LO)]
                } else {
                    &[(12.0, TOM_HI), (14.0, TOM_MID), (15.0, TOM_LO)]
                };
                for &(st, k) in toms {
                    b.hit(st, 0.0, CH_PERC, k, 0.85);
                }
            } else {
                for st in 12..16 {
                    b.hit(st as f32, 0.0, CH_SNARE, 1, 0.5 + 0.12 * (st - 12) as f32);
                }
            }
        } else if small {
            // a flam into the next group: a ghost and the hat opened
            b.hit(15.0, 0.0, CH_SNARE, 1, 0.35);
            b.hit(14.0, 0.0, CH_HAT, HAT_O, 0.4);
        }
        if i.is_multiple_of(8) && sec.kind == MAIN && m & L_KICK != 0 {
            b.hit(0.0, 0.0, CH_CYM, 0, if i == 0 { 0.75 } else { 0.5 });
        }
        if m & L_HAT != 0 {
            let p = if vb { self.hat2 } else { self.hat };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 {
                    b.hit(st as f32, 0.0, CH_HAT, HAT_C, v * self.rng.range(0.85, 1.0));
                }
            }
        }
        if m & L_OHAT != 0 {
            for st in 0..16 {
                if self.ohat[st] > 0.0 && !(small && st == 14) {
                    b.hit(st as f32, 0.0, CH_HAT, HAT_O, self.ohat[st]);
                }
            }
        }
        if m & L_PERC != 0 {
            // a rim on the off-beat of four, a clap layering two and four in B
            b.hit(14.0, 0.0, CH_PERC, RIM, 0.5);
            if vb {
                b.hit(7.0, 0.0, CH_PERC, RIM, 0.35);
            }
        }
        if m & L_BASS != 0 {
            let lo = self.tonic_near(36) - 4;
            // the verse's bass, or in a chorus the B groups' other one
            let style = if e >= 0.9 && vb { self.bass_style2 } else { self.bass_style };
            for st in (0..16).step_by(if style == 2 { 1 } else { 2 }) {
                let c = self.chord(i * 2 + (st >= 8) as u32);
                let root = self.bass_note(c, lo);
                let next = self.chord(i * 2 + (st >= 8) as u32 + 1);
                let (note, len, vel) = match style {
                    0 => (root + if st % 4 == 2 { 12 } else { 0 }, 1.6, 0.85),
                    1 => {
                        let n = if st % 8 == 6 && next != c {
                            let fifth = (self.root + c.root + q_iv(c.q)[2]).rem_euclid(12);
                            root + (fifth - root).rem_euclid(12)
                        } else {
                            root
                        };
                        (n, 1.6, if st % 4 == 0 { 0.9 } else { 0.75 })
                    }
                    _ => {
                        if st % 4 == 1 {
                            continue;
                        }
                        (root, 0.9, if st % 4 == 0 { 0.9 } else { 0.7 })
                    }
                };
                b.note(st as f32, 0.0, CH_BASS, note, vel, len, false);
            }
        }
        if m & L_PAD != 0 {
            self.pads(b, CH_PAD, 52, 76, 0.6, false, 2.0);
        }
        if m & L_ARP != 0 {
            // the arpeggio's order per variant; the B groups an octave up in a chorus
            let rate = self.arp_rate;
            let up = if vb && e >= 0.9 { 12 } else { 0 };
            for st in (0..16).step_by(rate) {
                let c = self.chord(i * 2 + (st >= 8) as u32);
                let tones = self.arp_tones(c, self.tonic_near(64) - 4);
                let order = if vb { &self.arp2 } else { &self.arp };
                let k = order[(st / rate) % order.len()] as usize;
                let vel = if st % 4 == 0 { 0.85 } else { 0.65 };
                b.note(st as f32, 0.0, CH_ARP, tones[k % tones.len()] + up, vel, rate as f32 * 0.8, false);
            }
        }
        if m & L_LEAD != 0 {
            self.melody(b, CH_LEAD, 0.9, 0.0, 0.95);
        }
        if m & L_CTR != 0 {
            self.counter(b, CH_BELL, self.lead_center - 9, 0.7, m & L_LEAD != 0);
        }
    }

    // -- lo-fi

    fn piece_lofi(&mut self, s: &mut Synth) {
        let r = &mut self.rng;
        self.bpm = r.range(85.0, 95.0) as f64;
        self.swing = r.range(0.12, 0.28);
        self.human = 0.01;
        let drums = L_KICK | L_SNARE | L_HAT | L_BASS | L_KEYS | L_TEX;
        self.plan = vec![
            Sec { kind: INTRO, bars: 4, mask: L_KEYS | L_TEX | if r.chance(0.6) { L_BASS } else { 0 }, energy: 0.35 },
            Sec { kind: MAIN, bars: 8, mask: drums, energy: 0.6 },
            Sec { kind: MAIN, bars: 8, mask: drums | L_LEAD | L_CTR, energy: 0.75 },
            Sec { kind: MAIN, bars: 8, mask: drums | L_PERC | L_CTR, energy: 0.7 },
            Sec {
                kind: BREAK,
                bars: 4,
                mask: L_KEYS | L_TEX | if r.chance(0.5) { L_LEAD } else { L_BASS | L_HAT },
                energy: 0.4,
            },
            Sec { kind: MAIN, bars: 8, mask: drums | L_LEAD | L_PERC | L_CTR, energy: 0.8 },
        ];
        if r.chance(0.5) {
            self.plan.push(Sec { kind: MAIN, bars: 8, mask: drums | L_LEAD, energy: 0.75 });
        }
        self.plan.push(Sec { kind: OUTRO, bars: 4, mask: L_KEYS | L_TEX | L_BASS, energy: 0.35 });
        // two boom-bap kicks (A and B), snares on two and four with more
        // ghosts in B; hats in 8ths with a few 16ths (A) or swung 16ths (B)
        let kicks: [&[usize]; 6] =
            [&[0, 7, 10], &[0, 10, 11], &[0, 6, 9], &[0, 3, 10], &[0, 7, 9, 10], &[0, 8, 11, 14]];
        let ka = r.below(kicks.len());
        let kb = (ka + 1 + r.below(kicks.len() - 1)) % kicks.len();
        self.kick = [0.0; 16];
        self.kick2 = [0.0; 16];
        for (p, k) in [(&mut self.kick, ka), (&mut self.kick2, kb)] {
            for &st in kicks[k] {
                p[st] = if st == 0 { 1.0 } else { 0.8 };
            }
        }
        self.snare = [0.0; 16];
        self.snare[4] = 0.85;
        self.snare[12] = 0.9;
        self.snare2 = self.snare;
        self.snare2[7] = 0.18;
        self.snare2[15] = 0.2;
        self.snare_kind = if r.chance(0.3) { 1 } else { 0 };
        self.hat = std::array::from_fn(|i| match i % 4 {
            0 => 0.55,
            2 => 0.4,
            _ => 0.0,
        });
        self.hat2 = std::array::from_fn(|i| [0.5, 0.22, 0.38, 0.26][i % 4]);
        self.perc = std::array::from_fn(|i| if i % 2 == 1 { 0.35 } else { 0.0 });
        self.perc2 = std::array::from_fn(|i| [0.0, 0.3, 0.2, 0.35][i % 4]);
        self.lead_center = r.pick(&[72, 74, 76]);
        self.phrase = if self.opts.varied {
            phrasing::arch_melody_16(r, 0.4, -2, 8, TU_SONG)
        } else {
            make_melody(r, 0.4, -2, 8)
        };
        self.anticipated = false;
        sounds_lofi(r, s);
        self.band = band_lofi(r, s);
        self.prange = (-2, 8);
        let echo = r.pick(&[4.0, 3.0, 6.0]);
        s.dly.target = (self.step_len() * echo) as f32;
        self.draw_progs();
    }

    fn lofi(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let e = sec.energy;
        let i = self.sec_bar;
        let h = self.human;
        let vb = self.var_b();
        let fill = self.fill(sec);
        // an 8-bar group closes with the drums out on the last beat (or a
        // snare pickup), a 4-bar group with the kick dropped and ghosts
        let gap = fill == 2 && self.rng.chance(0.5);
        s.ch[CH_KEYS].cut = (0.5 * self.walk[0]).exp2();
        if m & L_KICK != 0 {
            let p = if vb { self.kick2 } else { self.kick };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(fill > 0 && st >= 12) {
                    let j = self.rng.range(0.0, h * 0.3);
                    b.hit(st as f32, j, CH_KICK, 0, v * self.rng.range(0.9, 1.0));
                }
            }
        }
        if m & L_SNARE != 0 {
            let p = if vb { self.snare2 } else { self.snare };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(gap && st >= 12) {
                    let j = self.rng.range(0.004, h + 0.004);
                    let kind = if v < 0.5 { 0 } else { self.snare_kind };
                    b.hit(st as f32, j, CH_SNARE, kind, v * self.rng.range(0.85, 1.0));
                }
            }
            for st in [3usize, 9] {
                if self.rng.chance(0.1 + 0.15 * e) {
                    b.hit(st as f32, self.rng.range(0.0, h), CH_SNARE, 0, self.rng.range(0.12, 0.22));
                }
            }
            if fill == 1 || (fill == 2 && !gap) {
                for (k, st) in [13.0, 14.0, 15.0].iter().enumerate() {
                    b.hit(*st, self.rng.range(0.0, h), CH_SNARE, 0, 0.14 + 0.06 * k as f32);
                }
            }
        }
        if m & L_HAT != 0 {
            let p = if vb { self.hat2 } else { self.hat };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && !(gap && st >= 12) {
                    let j = self.rng.range(0.0, h);
                    b.hit(st as f32, j, CH_HAT, HAT_C, v * self.rng.range(0.7, 1.0));
                }
            }
            if vb || gap {
                b.hit(14.0, self.rng.range(0.0, h), CH_HAT, HAT_O, 0.4);
            }
        }
        if m & L_PERC != 0 {
            let p = if vb { self.perc2 } else { self.perc };
            for (st, &v) in p.iter().enumerate() {
                if v > 0.0 && self.rng.chance(0.8) {
                    b.hit(st as f32, self.rng.range(0.0, h), CH_PERC, SHAKER, v * self.rng.range(0.6, 1.0));
                }
            }
        }
        if m & L_KEYS != 0 {
            let c0 = self.chord(i * 2);
            let c1 = self.chord(i * 2 + 1);
            let next = self.chord(i * 2 + 2);
            if !self.anticipated {
                let len = if c1 == c0 { 15.0 } else { 7.5 };
                self.strum(b, 0.0, c0, len, 0.6);
            }
            self.anticipated = false;
            if c1 != c0 {
                self.strum(b, 8.0, c1, 7.5, 0.55);
            } else if self.rng.chance(if vb { 0.75 } else { 0.45 }) {
                let st = self.rng.pick(&[6.0, 10.0, 11.0]);
                self.strum(b, st, c0, 16.0 - st, 0.42);
            }
            if next != c1 && self.rng.chance(if vb { 0.5 } else { 0.25 }) && i + 1 < sec.bars {
                self.strum(b, 14.0, next, 16.0, 0.55);
                self.anticipated = true;
            }
            let k = s.ch[CH_KEYS].patch;
            if k.ks > 0.0 || k.s < 0.1 {
                // a guitar or a piano dies away: strum again on the off-beats
                for st in [6.0, 11.0] {
                    let c = if st < 8.0 { c0 } else { c1 };
                    self.strum(b, st, c, 4.0, 0.4);
                }
            }
            if m & L_KICK == 0 {
                // with no drums the keys keep moving: a broken chord over the second half
                let tones = self.arp_tones(c1, 60);
                let up = self.rng.bit_chance();
                for (k, st) in [8.0, 10.0, 12.0].iter().enumerate() {
                    let n = tones[if up { k + 1 } else { 3 - k }.min(tones.len() - 1)];
                    b.note(*st, self.rng.range(0.0, h), CH_KEYS, n, 0.35, 3.5, false);
                }
            }
        }
        if m & L_BASS != 0 {
            let lo = self.tonic_near(42) - 5;
            let next_root = self.bass_note(self.chord(i * 2 + 2), lo);
            // the B groups push into the next chord a 16th early, or walk to it
            let push = vb && next_root != self.bass_note(self.chord(i * 2 + 1), lo) && self.rng.chance(0.6);
            let approach = !push && self.rng.chance(0.35) && next_root != self.bass_note(self.chord(i * 2 + 1), lo);
            for hh in 0..2u32 {
                let c = self.chord(i * 2 + hh);
                let root = self.bass_note(c, lo);
                let st0 = hh as f32 * 8.0;
                if hh == 1 && c == self.chord(i * 2) && self.rng.chance(0.4) {
                    // the second half answers with the fifth, or the octave pops
                    let n = root + self.rng.pick(&[7, 12]);
                    b.note(st0 + 2.0, h * 0.5, CH_BASS, n, 0.65, 2.0, false);
                    continue;
                }
                b.note(st0, h * 0.3, CH_BASS, root, 0.85, if hh == 1 && push { 5.0 } else { 5.8 }, false);
                if !(hh == 1 && (approach || push)) && self.rng.chance(0.6) {
                    let n = root + self.rng.pick(&[7, 12, 7, 10]);
                    b.note(st0 + 6.0, h * 0.5, CH_BASS, n, 0.6, 1.8, false);
                }
            }
            if approach {
                let n = next_root + self.rng.pick(&[-1, 1, -2]);
                b.note(14.0, h * 0.5, CH_BASS, n, 0.6, 2.0, false);
            }
            if push {
                b.note(15.0, h * 0.3, CH_BASS, next_root, 0.8, 1.6, false);
            }
        }
        if m & L_LEAD != 0 {
            self.melody(b, CH_LEAD, 0.8, h, 0.9);
        }
        if m & L_CTR != 0 {
            self.counter(b, CH_BELL, self.lead_center - 8, 0.6, m & L_LEAD != 0);
        }
    }

    // -- polka

    fn piece_polka(&mut self, s: &mut Synth) {
        let tonic = self.tonic_near(74);
        let mode = self.mode;
        let minor = mode != IONIAN;
        let r = &mut self.rng;
        self.bpm = r.range(110.0, 130.0) as f64;
        self.swing = 0.0;
        self.human = 0.003;
        let (a_plans, b_plans) = if minor { (POLKA_MINOR, POLKA_MINOR) } else { (POLKA_A, POLKA_B) };
        // strain lengths, and whether a dogfight and a last trio follow: the
        // piece lasts a minute and a half at least (bars of two beats)
        let mut lens: [usize; 3] = std::array::from_fn(|_| if r.chance(0.6) { 16 } else { 8 });
        let mut dog = r.chance(0.5);
        let bar_s = 120.0 / self.bpm;
        let total = |l: &[usize; 3], dog: bool| 10 + 2 * (l[0] + l[1] + l[2]) + if dog { 8 + l[2] } else { 0 };
        while total(&lens, dog) as f64 * bar_s < 95.0 {
            match lens.iter().position(|&x| x == 8) {
                _ if !dog => dog = true,
                Some(k) => lens[k] = 16,
                None => break,
            }
        }
        let [la, lb, lc] = lens;
        let a = polka_strain(r, a_plans, la, 0, mode, self.opts.varied);
        let mut b = polka_strain(r, b_plans, lb, 0, mode, self.opts.varied);
        for _ in 0..4 {
            if b.chords != a.chords {
                break;
            }
            b = polka_strain(r, b_plans, lb, 0, mode, self.opts.varied);
        }
        // the trio: in the subdominant (a minor polka's, in its relative
        // major), up or down so the tune stays in its range
        let (up, down) = if minor { (3, -9) } else { (5, -7) };
        let tk = if tonic + up < 80 { up } else { down };
        let c = polka_strain(r, POLKA_A, lc, tk, IONIAN, self.opts.varied);
        let na = a.chords.len() as u32;
        let (nb, nc) = (b.chords.len() as u32, c.chords.len() as u32);
        let all = L_KICK | L_SNARE | L_HAT | L_BASS | L_KEYS | L_LEAD | L_ARP;
        let sec = |kind: u8, bars: u32, energy: f32| Sec { kind, bars, mask: all, energy };
        let mut plan = vec![
            (sec(INTRO, 4, 0.8), (0, 0, na - 4)),
            (sec(MAIN, na, 0.8), (0, 0, 0)),
            (sec(MAIN, na, 0.85), (0, 1, 0)),
            (sec(MAIN, nb, 0.85), (1, 0, 0)),
            (sec(MAIN, nb, 0.9), (1, 1, 0)),
        ];
        if r.chance(0.7) {
            // two bars on the trio's dominant lead into it
            plan.push((sec(BUILD, 2, 0.8), (2, 0, 0)));
        }
        plan.push((sec(MAIN, nc, 0.7), (2, 0, 0)));
        plan.push((sec(MAIN, nc, 0.95), (2, 1, 0)));
        // a dogfight (the instruments trading phrases) and the trio once more
        let d = polka_strain(r, POLKA_B, 8, tk, IONIAN, self.opts.varied);
        if dog {
            plan.push((sec(MAIN, 8, 0.9), (3, 0, 0)));
            plan.push((sec(MAIN, nc, 1.0), (2, 2, 0)));
        }
        plan.push((sec(OUTRO, 2, 1.0), (2, 0, 0)));
        self.plan = plan.iter().map(|x| x.0).collect();
        self.pk = Polka {
            strains: vec![a, b, c, d],
            map: plan.iter().map(|x| x.1).collect(),
            tonic,
            hats: r.chance(0.5),
            b_other: r.chance(0.5),
            lead: CH_LEAD,
            ..Polka::default()
        };
        let trumpet = r.chance(0.5);
        sounds_polka(r, s, trumpet);
        self.band = band_polka(r, s);
    }

    /// A polka section begins: its tune as it goes this time through (a
    /// repeat re-figures a bar, adds graces and turns the answers round), who
    /// leads, and whether the other instrument doubles a third below.
    fn polka_section(&mut self) {
        let sec = self.plan[self.sec];
        let (si, rep, _) = self.pk.map[self.sec];
        let (chords, mode) = (self.pk.strains[si].chords.clone(), self.pk.strains[si].mode);
        let mut mel = self.pk.strains[si].mel.clone();
        let mut ans = self.pk.strains[si].ans.clone();
        let r = &mut self.rng;
        if rep > 0 && sec.kind == MAIN {
            let bars = chords.len();
            let b = r.below(bars - 1);
            if b % 4 != 3 && r.chance(0.7) {
                let prev = mel.iter().filter(|n| (n.step as usize) < 8 * b).last().map_or(7, |n| n.pitch);
                let kind = r.pick(&MID_FIGS);
                let fig = polka_figure(r, kind, chords[b], mode, prev, None, self.opts.varied);
                mel.retain(|n| n.step as usize / 8 != b);
                mel.extend(fig.iter().map(|n| PNote { step: n.step + 8 * b as u16, ..*n }));
                mel.sort_by_key(|n| n.step);
            }
            polka_graces(r, &mut mel, 0.12);
            // each answer's notes in reverse order: an upward figure turned down
            let mut k = 0;
            while k < ans.len() {
                let bar = ans[k].step / 8;
                let end = (k..ans.len()).find(|&j| ans[j].step / 8 != bar).unwrap_or(ans.len());
                let pitches: Vec<i32> = ans[k..end].iter().map(|n| n.pitch).rev().collect();
                for (n, p) in ans[k..end].iter_mut().zip(pitches) {
                    n.pitch = p;
                }
                k = end;
            }
        }
        let other_leads = (si == 1 && self.pk.b_other) || (si == 2 && rep == 2);
        self.pk.lead = if other_leads { CH_ARP } else { CH_LEAD };
        self.pk.trade = si == 3;
        self.pk.thirds = sec.kind == MAIN && rep > 0 && (si == 2 || r.chance(0.5)) && !self.pk.trade;
        self.pk.mel = mel;
        self.pk.ans = ans;
    }

    /// A bar of polka: oom on the beats (the bass, root then fifth, walking
    /// into a new strain now and then; the kick), pah off them (the chord,
    /// short, with the snare), the tune, answers and thirds; rolls into a new
    /// strain, a crash at its top; the trio's dominant leading in; a button
    /// to end on.
    fn polka(&mut self, b: &mut Bar, sec: Sec) {
        let (si, rep, first) = self.pk.map[self.sec];
        let (key, mode, bars) = {
            let st = &self.pk.strains[si];
            (st.key, st.mode, st.chords.len() as u32)
        };
        let e = sec.energy;
        let i = self.sec_bar;
        let bi = (i + first) % bars;
        let last = i + 1 == sec.bars;
        let dom = Harm { root: 7, q: Q_DOM7, inv: 0 };
        let h = match sec.kind {
            BUILD => dom,
            OUTRO if i == 0 => dom,
            OUTRO => Harm { root: 0, q: Q_MAJ, inv: 0 },
            _ => self.pk.strains[si].chords[bi as usize],
        };
        let tonic_pc = self.root + key;
        self.pk.mask = h.mask(tonic_pc);
        let tune = self.pk.tonic + key;
        let mut lead = self.pk.lead;
        let mut other = if lead == CH_LEAD { CH_ARP } else { CH_LEAD };
        if self.pk.trade && (bi / 2) % 2 == 1 {
            (lead, other) = (other, lead);
        }
        let blo = 34;
        let root = blo + (tonic_pc + h.bass() - blo).rem_euclid(12);
        if sec.kind == OUTRO && i == 1 {
            // the button: one stab, everyone
            b.hit(0.0, 0.0, CH_KICK, 0, 1.0);
            b.hit(0.0, 0.0, CH_SNARE, 0, 0.8);
            b.hit(0.0, 0.0, CH_CYM, 0, 0.8);
            b.note(0.0, 0.0, CH_BASS, root, 1.0, 3.0, false);
            let pcs: Vec<i32> = h.pcs().iter().map(|p| (tonic_pc + p).rem_euclid(12)).collect();
            for &n in &voicing_pcs(&pcs, 55, 70, &self.keys_v, false, self.opts.varied) {
                b.note(0.0, 0.0, CH_KEYS, n, 0.9, 3.0, false);
            }
            let t = tune + if tune - self.pk.tonic > 6 { 0 } else { 12 };
            b.note(0.0, 0.0, CH_LEAD, t, 0.95, 4.0, false);
            b.note(0.0, 0.0, CH_ARP, t - 8, 0.85, 4.0, false);
            return;
        }
        // the beats and the off-beats: the bass drum light under the tuba's
        // oom, the one a little heavier (a loud one on every beat reads as a
        // dance track's four on the floor), a drummer's few ms either way
        let r = &mut self.rng;
        b.hit(0.0, r.range(0.0, 0.008), CH_KICK, 0, 0.2 + 0.06 * e);
        b.hit(4.0, r.range(0.0, 0.008), CH_KICK, 0, 0.14 + 0.06 * e);
        let roll = last && r.chance(0.75);
        for st in [2.0, 6.0] {
            if !(roll && st == 6.0) {
                b.hit(st, r.range(0.0, 0.008), CH_SNARE, 0, 0.35 + 0.35 * e);
            }
            if self.pk.hats && e > 0.75 {
                b.hit(st, r.range(0.0, 0.008), CH_HAT, HAT_C, 0.4);
            }
        }
        if roll {
            for k in 0..8 {
                b.hit(4.0 + 0.5 * k as f32, 0.0, CH_SNARE, 1, 0.3 + 0.07 * k as f32);
            }
        }
        if i == 0 && sec.kind == MAIN && (si > 0 && (rep == 0 || si >= 2)) {
            b.hit(0.0, 0.0, CH_CYM, 0, 0.6 + 0.2 * e);
        }
        // the bass: root and fifth, or a walk into the next strain's first chord
        let next = self.pk.map.get(self.sec + 1).filter(|_| last && sec.kind == MAIN).map(|&(s2, _, f2)| {
            let st = &self.pk.strains[s2];
            if self.opts.varied && matches!(self.plan[self.sec + 1].kind, BUILD | OUTRO) {
                st.key + dom.bass()
            } else {
                st.key + st.chords[f2 as usize].bass()
            }
        });
        let sc: Vec<i32> = in_range(&chord_scale(mode, h), blo - 6 - tonic_pc, blo + 18 - tonic_pc)
            .into_iter()
            .map(|p| p + tonic_pc)
            .collect();
        match next.filter(|&n| (n + self.root - root).rem_euclid(12) != 0 && self.rng.chance(0.6)) {
            Some(n) if self.opts.varied => {
                let target = blo + (n + self.root - blo).rem_euclid(12);
                for (j, p) in polka_walk(&sc, root, target).into_iter().enumerate() {
                    b.note(2.0 * j as f32, 0.0, CH_BASS, p, [0.9, 0.72, 0.82, 0.76][j], 1.7, false);
                }
            }
            Some(n) => {
                let target = root - 6 + (n + self.root - (root - 6)).rem_euclid(12);
                let d: isize = if target >= root { 1 } else { -1 };
                let k = nearest(&sc, root) as isize;
                for j in 0..4 {
                    let p = sc[(k + d * j).clamp(0, sc.len() as isize - 1) as usize];
                    b.note(2.0 * j as f32, 0.0, CH_BASS, if j == 0 { root } else { p }, 0.85, 1.7, false);
                }
            }
            None => {
                let fifth = (tonic_pc + h.root + 7).rem_euclid(12);
                let f = root - 7 + (fifth - (root - 7)).rem_euclid(12);
                let f = if f < 30 { f + 12 } else { f };
                b.note(0.0, 0.0, CH_BASS, root, 0.9, 1.8, false);
                b.note(4.0, 0.0, CH_BASS, f, 0.8, 1.8, false);
            }
        }
        // the pah: the chord, short and bright (a seventh as its shell)
        let iv: &[i32] = if h.q == Q_DOM7 { &[0, 4, 10] } else { &q_iv(h.q)[..3] };
        let pcs: Vec<i32> = iv.iter().map(|x| (tonic_pc + h.root + x).rem_euclid(12)).collect();
        let v = voicing_pcs(&pcs, 55, 70, &self.keys_v, false, self.opts.varied);
        for (st, acc) in [(2.0, 1.0), (6.0, 0.9)] {
            for &n in &v {
                b.note(st, 0.0, CH_KEYS, n, (0.5 + 0.25 * e) * acc, 1.0, false);
            }
        }
        self.keys_v = v;
        // the tune
        let vel = 0.7 + 0.3 * e;
        let mel: Vec<PNote> = match sec.kind {
            BUILD | OUTRO => {
                let kind = if i == 0 { F_ARP_UP } else { F_RUN_HALF };
                let prev = self.pk.mel.last().map_or(4, |n| n.pitch);
                polka_figure(&mut self.rng, kind, h, mode, prev, None, self.opts.varied)
            }
            _ => self
                .pk
                .mel
                .iter()
                .filter(|n| n.step as u32 / 8 == bi)
                .map(|n| PNote { step: n.step % 8, ..*n })
                .collect(),
        };
        let csc = in_range(&chord_scale(mode, h), PK_LO - 12, PK_HI);
        let grace_steps = 0.06 / b.secs(1.0);
        for n in &mel {
            let st = n.step as f32;
            // A little daylight after the offbeat lets the next oom speak.
            let len = n.len as f32
                * if self.opts.varied && n.step % 4 == 2 && n.len == 2 {
                    0.7
                } else if lead == CH_ARP {
                    0.95
                } else {
                    0.85
                };
            let mut late = 0.0;
            if n.grace != 0 {
                b.note(st, 0.0, lead, tune + n.pitch + n.grace as i32, n.vel * vel * 0.7, grace_steps, false);
                late = 0.045;
            }
            b.note(st, late, lead, tune + n.pitch, n.vel * vel, len, n.grace != 0 && lead == CH_ARP);
            if self.pk.thirds {
                let third = if self.opts.varied && n.len >= 4 && h.pcs().contains(&n.pitch.rem_euclid(12)) {
                    self.below(n.pitch, h, true)
                } else {
                    csc[nearest(&csc, n.pitch).saturating_sub(2)]
                };
                b.note(st, late, other, tune + third, n.vel * vel * 0.8, len, false);
            }
        }
        if matches!(sec.kind, MAIN | INTRO) && !self.pk.trade {
            for n in self.pk.ans.iter().filter(|n| n.step as u32 / 8 == bi) {
                b.note((n.step % 8) as f32, 0.0, other, tune + n.pitch, n.vel * vel, n.len as f32 * 0.9, false);
            }
        }
    }

    // -- tavern

    fn piece_tavern(&mut self, s: &mut Synth) {
        let r = &mut self.rng;
        // the dance: its meter and tempo
        let kind = r.weighted(&[3.0, 1.5, 3.0, 1.5, 1.0]) as u8;
        let (bar_steps, beat_steps) = match kind {
            T_JIG => (12, 6),
            T_SLIP => (18, 6),
            T_REEL => (16, 4),
            T_WALTZ => (12, 4),
            _ => {
                if r.bit_chance() {
                    (12, 4)
                } else {
                    (16, 4)
                }
            }
        };
        self.bpm = if kind == T_BALLAD { r.range(64.0, 80.0) } else { r.range(100.0, 130.0) } as f64;
        self.swing = if kind == T_REEL { r.range(0.05, 0.15) } else { 0.0 };
        self.human = 0.012;
        // a fiddler's and a piper's keys
        self.root = r.pick(&[2, 7, 9, 4, 0, 2, 7, 5]);
        let mode = self.mode;
        let pools = match mode {
            IONIAN => TAV_ION,
            MIXOLYDIAN => TAV_MIX,
            AEOLIAN => TAV_AEO,
            _ => TAV_DOR,
        };
        self.tv = Tavern { kind, bar_steps, beat_steps, drone: r.chance(0.75), ..Tavern::default() };
        let mut strains = Vec::new();
        for (k, pool) in pools.iter().enumerate() {
            let chords = halves(r.pick(pool));
            // the B strain sits higher
            let (lo, hi) = if k == 0 { (-3, 12) } else { (0, 15) };
            let (mel, ans) = tavern_tune(r, &self.tv, &chords, mode, lo, hi, self.opts.varied);
            strains.push(TStrain { chords, mel, ans });
        }
        self.tv.strains = strains;
        // AABB as many times through as a minute and a half takes; each time
        // round more join (the answering instrument, the tambourine, the
        // spoons, a harmony above, at last the claps)
        let bar_s = bar_steps as f64 / beat_steps as f64 * 60.0 / self.bpm;
        let rounds = ((95.0 / (32.0 * bar_s)).ceil() as u32).clamp(1, 4);
        let ballad = kind == T_BALLAD;
        let drone = if self.tv.drone { L_DRONE } else { 0 };
        let bass = if r.chance(0.4) { L_BASS } else { 0 };
        let mut plan = vec![(
            Sec { kind: INTRO, bars: if ballad { 4 } else { 2 }, mask: L_KEYS | drone | L_KICK, energy: 0.5 },
            (0, 0),
        )];
        for round in 0..rounds {
            for (si, half) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let q = 2 * round + half;
                let mut mask = L_LEAD | L_KEYS | drone;
                if !ballad || q >= 1 {
                    mask |= L_KICK;
                }
                if q >= 1 {
                    mask |= L_BELL;
                }
                if q >= 1 && !ballad {
                    mask |= L_HAT;
                }
                if q >= 2 {
                    mask |= bass | L_CTR | if ballad { 0 } else { L_PERC };
                }
                if round + 1 == rounds && si == 1 && half == 1 && !ballad {
                    mask |= L_SNARE;
                }
                let energy = (0.55 + 0.12 * q as f32 + 0.05 * si as f32).min(1.0);
                plan.push((Sec { kind: MAIN, bars: 8, mask, energy }, (si, q)));
            }
        }
        plan.push((Sec { kind: OUTRO, bars: 2, mask: L_LEAD | L_KEYS | drone | L_KICK | L_BELL, energy: 0.8 }, (0, 0)));
        self.plan = plan.iter().map(|x| x.0).collect();
        self.tv.map = plan.iter().map(|x| x.1).collect();
        sounds_tavern(r, s);
        self.band = band_tavern(r, s);
    }

    /// A tavern section begins: the strain's tune this time through (a bar
    /// re-figured on repeats, more ornaments each time), a harmony above
    /// (a third or a sixth) where the second instrument doubles, the B
    /// strain up an octave late on.
    fn tavern_section(&mut self) {
        let sec = self.plan[self.sec];
        let (si, rep) = self.tv.map[self.sec];
        let st = self.tv.strains[si].clone();
        let (bs, beat) = (self.tv.bar_steps as u16, self.tv.beat_steps as u16);
        let beats = bs / beat;
        let mode = self.mode;
        let r = &mut self.rng;
        let mut mel = st.mel;
        if sec.kind == MAIN && rep > 0 && r.chance(0.7) {
            let bar = r.pick(&[0u16, 1, 2, 4, 5, 6]);
            let mut p = mel.iter().filter(|n| n.step / bs < bar).last().map_or(4, |n| n.pitch);
            let mut dir = if r.bit_chance() { 1 } else { -1 };
            let (lo, hi) = if si == 0 { (-3, 12) } else { (0, 15) };
            let mut v = Vec::new();
            for k in 0..beats {
                let h = st.chords[bar as usize * 2 + ((k * 2) / beats) as usize];
                for (s0, len, pitch) in tavern_beat(r, self.tv.kind, beat as u32, h, mode, p, dir, lo, hi) {
                    v.push(PNote {
                        step: bar * bs + k * beat + s0,
                        len,
                        pitch,
                        vel: if s0 == 0 { 0.9 } else { 0.75 },
                        grace: 0,
                    });
                    p = pitch;
                }
                if !(lo + 2..=hi - 2).contains(&p) {
                    dir = -dir;
                }
            }
            mel.retain(|n| n.step / bs != bar);
            mel.extend(v);
            mel.sort_by_key(|n| n.step);
        }
        if self.opts.varied {
            let (lo, hi) = if si == 0 { (-3, 12) } else { (0, 15) };
            phrasing::dance_line(&mut mel, &st.chords, mode, bs, beat, lo, hi);
        }
        tavern_ornaments(r, &mut mel, 0.06 + 0.07 * rep as f32);
        self.tv.harmony = if sec.mask & L_CTR != 0 { r.pick(&[2, 5, 2]) } else { 0 };
        self.tv.up = if si == 1 && rep >= 3 && r.chance(0.5) { 12 } else { 0 };
        self.tv.mel = mel;
        self.tv.ans = st.ans;
    }

    /// A bar of tavern music: the bodhran (and tambourine, spoons, claps)
    /// in the dance's pattern, the lute's bass on the beat and chord after it
    /// (or a broken chord), the drone, the bass viol, the tune with its cuts
    /// and rolls, and the second instrument answering or in harmony.
    fn tavern(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let (si, rep) = self.tv.map[self.sec];
        let (bs, beat) = (self.tv.bar_steps, self.tv.beat_steps);
        let beats = bs / beat;
        let kind = self.tv.kind;
        let i = self.sec_bar;
        let e = sec.energy;
        let h = self.human;
        let bi = (i % 8) as usize;
        let minor = MODES[self.mode][2] == 3;
        let home = Harm { root: 0, q: if minor { Q_MIN } else { Q_MAJ }, inv: 0 };
        let chords: [Harm; 2] = match sec.kind {
            MAIN => [self.tv.strains[si].chords[bi * 2], self.tv.strains[si].chords[bi * 2 + 1]],
            OUTRO if i == 0 => {
                let last = self.tv.strains[1].chords[15];
                [last, last]
            }
            _ => [home, home],
        };
        let chord_at = |k: u32| chords[((k * 2) / beats) as usize];
        self.tv.mask = chords[0].mask(self.root);
        // the drone buzzes with the beat (a hurdy-gurdy's trompette)
        let d = &mut s.ch[CH_DRONE];
        d.swell = 0.25;
        d.swell_rate = (self.bpm / 60.0) as f32;
        d.swell_ph = 0.25;
        let vb = rep % 2 == 1;
        if m & L_KICK != 0 {
            let soft = if kind == T_BALLAD { 0.6 } else { 1.0 };
            for k in 0..beats {
                let at = (k * beat) as f32;
                let v = if k == 0 { 0.9 } else { 0.72 };
                match (kind, beat) {
                    (T_BALLAD, _) => {
                        if k == 0 {
                            b.hit(0.0, 0.0, CH_KICK, 0, 0.55);
                        }
                    }
                    (_, 6) => {
                        b.hit(at, self.rng.range(0.0, h), CH_KICK, 0, v * soft);
                        b.hit(at + 2.0, self.rng.range(0.0, h), CH_KICK, 1, 0.42);
                        b.hit(at + 4.0, self.rng.range(0.0, h), CH_KICK, 1, 0.5);
                        if vb && self.rng.chance(0.35) {
                            b.hit(at + 3.0, self.rng.range(0.0, h), CH_KICK, 1, 0.3);
                        }
                    }
                    (T_WALTZ, _) => {
                        b.hit(at, self.rng.range(0.0, h), CH_KICK, if k == 0 { 0 } else { 1 }, v);
                    }
                    _ => {
                        b.hit(
                            at,
                            self.rng.range(0.0, h),
                            CH_KICK,
                            if k % 2 == 0 { 0 } else { 1 },
                            if k % 2 == 0 { v } else { 0.6 },
                        );
                        b.hit(at + 2.0, self.rng.range(0.0, h), CH_KICK, 1, 0.4);
                        if vb && self.rng.chance(0.3) {
                            b.hit(at + 3.0, self.rng.range(0.0, h), CH_KICK, 1, 0.28);
                        }
                    }
                }
            }
        }
        if m & L_HAT != 0 {
            for k in 0..beats {
                let at = (k * beat) as f32;
                if beat == 6 {
                    b.hit(at + 2.0, self.rng.range(0.0, h), CH_HAT, 0, 0.35);
                    b.hit(at + 4.0, self.rng.range(0.0, h), CH_HAT, 0, 0.3);
                    if k % 2 == 1 {
                        b.hit(at, self.rng.range(0.0, h), CH_HAT, 1, 0.45);
                    }
                } else {
                    b.hit(at + 2.0, self.rng.range(0.0, h), CH_HAT, 0, 0.35);
                    if k % 2 == 1 {
                        b.hit(at, self.rng.range(0.0, h), CH_HAT, 1, 0.45);
                    }
                }
            }
        }
        if m & L_PERC != 0 {
            for st in (0..bs).step_by(2) {
                let on_beat = st % beat == 0;
                if on_beat || self.rng.chance(0.7) {
                    b.hit(st as f32, self.rng.range(0.0, h), CH_PERC, 0, if on_beat { 0.55 } else { 0.32 });
                }
            }
        }
        if m & L_SNARE != 0 {
            for k in 1..beats {
                if beat == 6 || k % 2 == 1 {
                    b.hit((k * beat) as f32, self.rng.range(0.0, h), CH_SNARE, 0, 0.6);
                }
            }
        }
        if i == 0 && sec.kind == MAIN && rep == 0 {
            b.hit(0.0, 0.0, CH_PERC, 3, 0.45);
        }
        if m & L_DRONE != 0 && i % 4 == 0 {
            let t = self.tonic_near(45);
            let len = if self.opts.varied { ((sec.bars - i).min(4) * bs) as f32 } else { 4.0 * bs as f32 + 4.0 };
            b.note(0.0, 0.0, CH_DRONE, t, 0.6, len, false);
            b.note(0.0, 0.0, CH_DRONE, t + 7, 0.45, len, false);
        }
        if m & L_KEYS != 0 {
            let arpeggio = kind == T_BALLAD || s.ch[CH_KEYS].patch.ks > 2.0;
            for k in 0..beats {
                let c = chord_at(k);
                let lo = self.tonic_near(48) - 5;
                let bass = lo + (self.root + c.bass() - lo).rem_euclid(12);
                let v = self.voicing(c, 55, 69, &self.keys_v, false);
                let at = (k * beat) as f32;
                let j = self.rng.range(0.0, h);
                if arpeggio {
                    let tones = self.arp_tones(c, 55);
                    b.note(at, j, CH_KEYS, bass, 0.6, beat as f32, false);
                    for (n, x) in (2..beat).step_by(2).enumerate() {
                        b.note(at + x as f32, j, CH_KEYS, tones[(n + k as usize) % tones.len()], 0.45, 3.0, false);
                    }
                } else if beat == 6 {
                    // strings ring until the next stroke
                    b.note(at, j, CH_KEYS, bass, 0.7, 5.5, false);
                    for x in [2.0, 4.0] {
                        for &n in &v {
                            b.note(at + x, j, CH_KEYS, n, 0.38, 1.9, false);
                        }
                    }
                } else if kind == T_WALTZ {
                    if k == 0 {
                        b.note(at, j, CH_KEYS, bass, 0.7, bs as f32 - 0.5, false);
                    } else {
                        for &n in &v {
                            b.note(at, j, CH_KEYS, n, 0.4, beat as f32 - 0.2, false);
                        }
                    }
                } else {
                    b.note(at, j, CH_KEYS, bass, 0.7, 3.8, false);
                    for &n in &v {
                        b.note(at + 2.0, j, CH_KEYS, n, 0.4, 1.9, false);
                    }
                }
                self.keys_v = v;
            }
        }
        if m & L_BASS != 0 {
            let lo = self.tonic_near(38) - 5;
            for k in [0, beats / 2].iter().take(if beats >= 4 { 2 } else { 1 }) {
                let c = chord_at(*k);
                let n = lo + (self.root + c.bass() - lo).rem_euclid(12);
                b.note((k * beat) as f32, 0.0, CH_BASS, n, 0.7, (beats / 2).max(1) as f32 * beat as f32 * 0.9, false);
            }
        }
        // the tune (silent in the intro; in the outro, the cadence and a last long tonic)
        let tune = self.tonic_near(74) + self.tv.up;
        let lead = CH_LEAD;
        let mel: Vec<PNote> = match sec.kind {
            MAIN => self
                .tv
                .mel
                .iter()
                .filter(|n| n.step as usize / bs as usize == bi)
                .map(|n| PNote { step: n.step % bs as u16, ..*n })
                .collect(),
            OUTRO if i == 0 => self.tv.strains[1]
                .mel
                .iter()
                .filter(|n| n.step as usize / bs as usize == 7)
                .map(|n| PNote { step: n.step % bs as u16, ..*n })
                .collect(),
            OUTRO => vec![PNote { step: 0, len: bs as u16, pitch: 0, vel: 0.85, grace: 0 }],
            _ => Vec::new(),
        };
        if m & L_LEAD != 0 {
            let vel = 0.7 + 0.25 * e;
            let mono = s.ch[lead].mono;
            let st_s = b.secs(1.0);
            for n in &mel {
                let st = n.step as f32;
                let len = n.len as f32 * 0.92;
                let p = tune + n.pitch;
                let j = self.rng.range(0.0, h);
                let (above, below) = if self.opts.varied && n.grace != 0 {
                    let scale = chord_scale(self.mode, chord_at(n.step as u32 / beat));
                    let neighbour = |dir: i32| {
                        (1..=12).map(|d| n.pitch + dir * d).find(|p| scale.contains(&p.rem_euclid(12))).unwrap() + tune
                    };
                    (neighbour(1), neighbour(-1))
                } else {
                    (p + if n.grace == 9 { 2 } else { n.grace as i32 }, p - 1)
                };
                match n.grace {
                    0 => b.note(st, j, lead, p, n.vel * vel, len, false),
                    9 => {
                        // a roll: cut, the note, a tap below, the note
                        let g = 0.045 / st_s;
                        b.note(st, j, lead, above, n.vel * vel * 0.7, g, false);
                        b.note(st, j + 0.045, lead, p, n.vel * vel * 0.8, g, mono);
                        b.note(st, j + 0.09, lead, below, n.vel * vel * 0.7, g, mono);
                        b.note(st, j + 0.135, lead, p, n.vel * vel, len - 0.135 / st_s, mono);
                    }
                    _ => {
                        // a cut: a grace above, slid off into the note
                        b.note(st, j, lead, above, n.vel * vel * 0.7, 0.05 / st_s, false);
                        b.note(st, j + 0.04, lead, p, n.vel * vel, len - 0.04 / st_s, mono);
                    }
                }
            }
            // the second instrument: a harmony above, or answers under the long notes
            if m & L_CTR != 0 && self.tv.harmony > 0 {
                for n in &mel {
                    let c = chord_at(n.step as u32 / beat);
                    let sc = in_range(&chord_scale(self.mode, c), PK_LO - 2, PK_HI + 12);
                    let k = nearest(&sc, n.pitch);
                    let p = sc[(k + self.tv.harmony as usize).min(sc.len() - 1)];
                    b.note(
                        n.step as f32,
                        self.rng.range(0.0, h),
                        CH_BELL,
                        tune + p - 12 * (self.tv.harmony == 5) as i32,
                        n.vel * vel * 0.75,
                        n.len as f32 * 0.9,
                        false,
                    );
                }
            }
        }
        if m & L_BELL != 0 && sec.kind == MAIN && !(m & L_CTR != 0 && self.tv.harmony > 0) {
            for n in self.tv.ans.iter().filter(|n| n.step as usize / bs as usize == bi) {
                b.note(
                    (n.step % bs as u16) as f32,
                    self.rng.range(0.0, h),
                    CH_BELL,
                    tune + n.pitch,
                    n.vel * 0.8,
                    n.len as f32 * 0.9,
                    false,
                );
            }
        }
    }

    // -- ska

    /// A ska piece: first-wave (Jamaica, the early sixties: a shuffle at 110
    /// to 130 bpm, a jazz band's horns, the piano and the guitar on the
    /// off-beats, a Hammond), 2-tone (Britain, the late seventies: nearly
    /// straight, 132 to 158, a Farfisa or a Vox bubbling, a picked bass, the
    /// kick now and then on every beat) or the third wave (ska-punk, the
    /// nineties on: straight, 135 to 148, the skank in the verses and the
    /// punk drive in the choruses, a four-piece horn section in close
    /// harmony carrying the tune). An intro (a vamp, a horn riff over it, or
    /// the drums leading in), the head (AB or AABA, eight bars a strain), a
    /// solo or two over its changes, now and then a breakdown, the head out
    /// (from the bridge, when long) and a tag ending on a final hit: a minute
    /// and a half to two and a half. (The third wave's form is its own.)
    fn piece_ska(&mut self, s: &mut Synth) {
        let mode = self.mode;
        let minor = MODES[mode][2] == 3;
        let shuffled = self.guest.is_none();
        let r = &mut self.rng;
        // the style: the third wave and 2-tone lean minor, the first wave major
        let style = if r.chance(if minor { 0.6 } else { 0.21 }) {
            SKS_THIRD
        } else if r.chance(if minor { 0.7 } else { 0.4 }) {
            SKS_TWO
        } else {
            SKS_FIRST
        };
        let (two_tone, third) = (style == SKS_TWO, style == SKS_THIRD);
        self.bpm = match style {
            SKS_THIRD => r.range(135.0, 148.0),
            SKS_TWO => r.range(132.0, 158.0),
            _ => r.range(110.0, 130.0),
        } as f64;
        self.swing = 0.0;
        self.human = match style {
            SKS_FIRST => 0.007,
            SKS_TWO => 0.004,
            _ => 0.003,
        };
        // the drummer's shuffle (the off-beat eighths late); none under a
        // mix's drummer, nor in the third wave
        let shuffle = match (shuffled, style) {
            (false, _) | (_, SKS_THIRD) => 0.0,
            (_, SKS_TWO) => r.range(0.0, 0.06),
            _ => r.range(0.12, 0.32),
        };
        // the horns' keys (Bb, Eb, F, C, G, Ab, D), and the minor keys a guitar likes
        self.root = if minor { r.pick(&[9, 2, 7, 4, 0, 5]) } else { r.pick(&[10, 3, 5, 0, 7, 8, 2]) };
        let (pa, pb, pv) = match mode {
            _ if third && minor => (SKA_TW_MIN_A, SKA_TW_MIN_B, SKA_TW_VAMP_MIN),
            _ if third => (SKA_TW_MAJ_A, SKA_TW_MAJ_B, SKA_TW_VAMP_MAJ),
            _ if minor => (SKA_MIN_A, SKA_MIN_B, SKA_VAMP_MIN),
            MIXOLYDIAN => (SKA_MIX_A, SKA_MIX_B, SKA_VAMP_MIX),
            _ => (SKA_MAJ_A, SKA_MAJ_B, SKA_VAMP_MAJ),
        };
        let a = halves(r.pick(pa));
        let b = halves(r.pick(pb));
        let vamp = halves(r.pick(pv));
        // the A strain comes home, the bridge (higher) ends on the dominant
        let (am, aa) = ska_tune(r, &a, mode, SK_LO, SK_HI, true, self.opts.varied);
        let (bm, ba) = ska_tune(r, &b, mode, SK_LO + 2, SK_HI + 2, false, self.opts.varied);
        // the form (at the tempo a mix's drummer will pull it to)
        let bpm = self.guest.map_or(self.bpm, |g| self.bpm + 0.6 * (mid_bpm(g) - self.bpm));
        let (plan, form, solos, intro) =
            if third { (ska_third_form(r), vec![0, 1], 0, SKI_RIFF) } else { ska_form(r, 240.0 / bpm, two_tone) };
        self.plan = plan.iter().map(|x| x.0).collect();
        // the riffs: the intro's (on the lead's register; the third wave's
        // a run) and the one behind the solos
        let home = Harm { root: 0, q: if minor { Q_MIN } else { Q_MAJ }, inv: 0 };
        let riff = ska_riff(r, home, mode, SK_LO + 2, SK_HI, if third { SKA_TW_RUNS } else { SKA_RIFFS });
        let back = ska_riff(r, home, mode, SK_LO - 5, SK_HI - 7, SKA_RIFFS);
        let mut strains = vec![SkaStrain { chords: a, mel: am, ans: aa }, SkaStrain { chords: b, mel: bm, ans: ba }];
        let mut run = Vec::new();
        if third {
            // the bridge's chords, and the horn break's runs over the chorus's
            let pc = if minor { SKA_TW_MIN_C } else { SKA_TW_MAJ_C };
            strains.push(SkaStrain { chords: halves(r.pick(pc)), mel: Vec::new(), ans: Vec::new() });
            run = ska_runs(r, &strains[1].chords, mode, SK_LO, SK_HI + 2, self.opts.varied);
        }
        self.sk = Ska {
            bar_steps: 16,
            beat_steps: 4,
            meter: match style {
                SKS_THIRD => "4/4 third wave",
                SKS_TWO => "4/4 2-tone",
                _ => "4/4 first wave",
            },
            two_tone,
            third,
            shuffle,
            four: third || (two_tone && self.bpm > 140.0 && r.chance(0.6)),
            open: r.chance(0.4),
            bubble: two_tone || r.chance(0.4),
            intro,
            end: r.below(3) as u8,
            strains,
            vamp,
            form,
            map: plan.iter().map(|x| x.1).collect(),
            riff,
            back,
            run,
            ..Ska::default()
        };
        sounds_ska(r, s, style);
        self.band = band_ska(r, s, style);
        // the soloists, each in its register, as loud as the lead's horn
        let orig = s.ch[CH_LEAD].patch;
        let mut who: Vec<usize> = (0..SKA_SOLOISTS.len()).collect();
        for k in 0..solos as usize {
            let j = k + r.below(who.len() - k);
            who.swap(k, j);
            let (_, make, center) = SKA_SOLOISTS[who[k]];
            self.sk.solos.push((levelled(&orig, center as f32, make(r)), center));
        }
        // the recorded instruments brought to the balance the synthesiser's had
        for (ch, pair, _) in self.band.tones.iter_mut() {
            for p in pair.iter_mut().filter(|p| p.samp != 0) {
                p.gain *= ska_rec_trim(style, *ch) * ska_rec_more(style, *ch, p);
            }
        }
        for c in [CH_KEYS, CH_PAD, CH_DRONE, CH_BASS, CH_LEAD, CH_BELL, CH_ARP] {
            if s.ch[c].patch.samp != 0 {
                s.ch[c].patch.gain *= ska_rec_trim(style, c) * ska_rec_more(style, c, &s.ch[c].patch);
            }
        }
        for (p, _) in self.sk.solos.iter_mut().filter(|(p, _)| p.samp != 0) {
            p.gain *= ska_rec_trim(style, CH_LEAD) * ska_rec_more(style, CH_LEAD, p);
        }
        if style == SKS_FIRST {
            // the first wave's recordings in mono, as its records are
            let tones = self.band.tones.iter_mut().flat_map(|t| t.1.iter_mut());
            let solos = self.sk.solos.iter_mut().map(|x| &mut x.0);
            for p in tones.chain(solos).filter(|p| p.samp != 0) {
                ska_mono(p);
            }
            for c in [CH_KEYS, CH_PAD, CH_DRONE, CH_BASS, CH_LEAD, CH_BELL, CH_ARP] {
                if s.ch[c].patch.samp != 0 {
                    ska_mono(&mut s.ch[c].patch);
                }
            }
        }
        self.progs = vec![self.sk.strains[0].chords.clone(), self.sk.strains[1].chords.clone()];
        self.prog = self.progs[0].clone();
        // the third wave's last chorus now and then a half or a whole step up
        self.lifts.clear();
        if third && r.chance(0.35) {
            let up = r.pick(&[1, 2, 2]);
            let k = plan.len() - 2;
            self.lifts = (0..plan.len()).map(|j| if j >= k { up } else { 0 }).collect();
        }
        s.dly.target = (self.step_len() * 3.0) as f32;
    }

    /// A ska section begins: its chords (the vamp, a strain, the whole
    /// chorus under a solo, the tag: the head's last two bars and home),
    /// the head as it goes this time through (a bar re-figured and the
    /// ending made anew on repeats, more scoops each time, falls off the
    /// long notes in the head out), how the horns voice it, and whether the
    /// organ holds chords under a solo.
    fn ska_section(&mut self) {
        let x = self.sk.map[self.sec];
        let sec = self.plan[self.sec];
        let home = self.ska_home();
        let st = &self.sk.strains;
        self.prog = match x.part {
            SK_INTRO => self.sk.vamp.clone(),
            SK_HEAD | SK_BREAK | SK_RUN => st[x.strain as usize].chords.clone(),
            SK_SOLO => self.sk.form.iter().flat_map(|&k| st[k as usize].chords.iter().copied()).collect(),
            _ => {
                let tail = &st[0].chords[12..16];
                (0..(sec.bars - 1) / 2).flat_map(|_| tail.iter().copied()).chain([home, home]).collect()
            }
        };
        let mode = self.mode;
        let r = &mut self.rng;
        if matches!(x.part, SK_HEAD | SK_TAG) {
            let si = x.strain as usize;
            let (lo, hi) = (SK_LO + 2 * si as i32, SK_HI + 2 * si as i32);
            let strain = &self.sk.strains[si];
            let mut mel = strain.mel.clone();
            let chords = &strain.chords;
            let refigure = |r: &mut Rng, mel: &mut Vec<PNote>, bar: u16| {
                let b2 = bar as usize * 2;
                let c = [chords[b2], chords[b2 + 1], chords[(b2 + 2) % chords.len()]];
                let prev = mel.iter().filter(|n| n.step / 16 < bar).last().map_or(4, |n| n.pitch);
                let mut dir = if r.bit_chance() { 1 } else { -1 };
                let cell = if bar == 7 { r.pick(SKA_CADENCE) } else { r.pick(SKA_CELLS) };
                let mut fig = ska_figure(r, cell, c, mode, prev, &mut dir, lo, hi);
                if bar == 7 {
                    ska_land(&mut fig, c, if si == 0 { &[0, 12, 4] } else { &[7, 11, 2] }, lo, hi);
                }
                mel.retain(|n| n.step / 16 != bar);
                mel.extend(fig.iter().map(|n| PNote { step: n.step + 16 * bar, ..*n }));
                mel.sort_by_key(|n| n.step);
            };
            if x.rep > 0 && x.part == SK_HEAD {
                if r.chance(0.7) {
                    let bar = r.pick(&[1u16, 2, 5, 6]);
                    refigure(r, &mut mel, bar);
                }
                // a new ending, now and then
                if r.chance(0.4) {
                    refigure(r, &mut mel, 6);
                    refigure(r, &mut mel, 7);
                }
            }
            ska_scoops(r, &mut mel, 0.05 + 0.05 * x.rep.min(3) as f32);
            if x.out || x.part == SK_TAG {
                // falls off the phrases' last long notes
                for bar in [3u16, 7] {
                    if let Some(n) = mel.iter_mut().filter(|n| n.step / 16 == bar && n.len >= 4).last()
                        && r.chance(0.55)
                    {
                        n.grace = SKA_FALL;
                    }
                }
            }
            self.sk.mel = mel;
            self.sk.ans = strain.ans.clone();
        }
        self.sk.harmony = match x.part {
            SK_INTRO => r.pick(&[SKH_OCT, SKH_OCT, SKH_THIRD]),
            SK_HEAD if x.out => r.pick(&[SKH_TRIAD, SKH_THIRD, SKH_OCT]),
            SK_HEAD if x.strain == 1 => r.pick(&[SKH_THIRD, SKH_SIXTH, SKH_TRIAD]),
            SK_HEAD if x.rep == 0 => r.pick(&[SKH_OCT, SKH_OCT, SKH_THIRD]),
            SK_HEAD => r.pick(&[SKH_THIRD, SKH_SIXTH, SKH_TRIAD]),
            SK_TAG => SKH_TRIAD,
            _ => r.pick(&[SKH_SIXTH, SKH_OCT]),
        };
        if x.part == SK_RUN {
            self.sk.mel = self.sk.run.clone();
            self.sk.ans.clear();
        }
        if self.sk.third {
            // the third wave's horns: the lines in unison and octaves or in
            // thirds, the choruses in close harmony; the punk beat (a rock
            // beat more often than the skank beat) and the power chords
            self.sk.harmony = match x.part {
                SK_HEAD if x.strain == 1 => r.pick(&[SKH_TRIAD, SKH_TRIAD, SKH_THIRD]),
                SK_HEAD | SK_INTRO | SK_RUN => r.pick(&[SKH_OCT, SKH_THIRD]),
                _ => SKH_TRIAD,
            };
            self.sk.drive = r.weighted(&[0.15, 0.85]) as u8;
            self.sk.ring = r.chance(0.35);
        }
        self.sk.hold = x.part == SK_SOLO && r.chance(0.4);
        if x.part == SK_SOLO {
            self.sk.solo_prev = r.pick(&[4, 7, 0, 9]);
            self.sk.solo_dir = 1;
        }
    }

    /// The home chord.
    fn ska_home(&self) -> Harm {
        Harm { root: 0, q: if MODES[self.mode][2] == 3 { Q_MIN } else { Q_MAJ }, inv: 0 }
    }

    /// The chord the next bar opens on (across a section's end, the next
    /// section's first; home after the piece).
    fn ska_next(&self, sec: Sec) -> Harm {
        let i = self.sec_bar;
        if i + 1 < sec.bars {
            return self.chord(i * 2 + 2);
        }
        let st = &self.sk.strains;
        match self.sk.map.get(self.sec + 1) {
            Some(x) if matches!(x.part, SK_HEAD | SK_BREAK | SK_RUN) => st[x.strain as usize].chords[0],
            Some(x) if x.part == SK_SOLO => st[0].chords[0],
            Some(x) if x.part == SK_TAG && !self.sk.third => st[0].chords[12],
            _ => self.ska_home(),
        }
    }

    /// How late a 16th comes in the shuffle, in seconds: the off-beat eighth
    /// `shuffle` 16ths late, the 16ths either side of it half as late.
    fn ska_late(&self, b: &Bar, st: f32) -> f32 {
        let x = st.rem_euclid(4.0);
        let f = if x <= 2.0 { 0.5 * x } else { 0.5 * (4.0 - x) };
        self.sk.shuffle * f * b.secs(1.0)
    }

    /// A drum hit on the shuffle's grid, a little loose.
    fn ska_hit(&mut self, b: &mut Bar, st: f32, ch: usize, kind: u8, vel: f32) {
        let late = self.ska_late(b, st) + self.rng.range(0.0, self.human);
        b.hit(st, late, ch, kind, vel);
    }

    /// A bar of ska: the drums, the walking bass, the skank (the guitar's
    /// chop on every off-beat, the organ's bubble, the piano), and the
    /// horns: the head in unison or harmony with stabs answering it, the
    /// intro's riff, a solo with a riff behind it, the tag and its last hit.
    fn ska(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let x = self.sk.map[self.sec];
        let i = self.sec_bar;
        let c = [self.chord(i * 2), self.chord(i * 2 + 1), self.ska_next(sec)];
        // the third wave's distorted guitar and fourth horn never sit a phrase out
        let m = if self.sk.third { m | (sec.mask & (L_DRONE | L_PAD)) } else { m };
        if sec.kind == OUTRO && i + 1 == sec.bars {
            self.ska_button(b, m);
            return;
        }
        if x.punk {
            self.ska_punk(b, sec, m);
        } else {
            self.ska_drums(b, sec, m);
        }
        if x.part == SK_INTRO && self.sk.intro == SKI_DRUMS && i == 0 {
            // the drums lead in alone
            return;
        }
        if m & L_BASS != 0 {
            if x.punk {
                self.ska_drive(b, c, sec.energy, x.half);
            } else {
                self.ska_walk(b, c, sec.energy, x.part == SK_BREAK && i < 4);
            }
        }
        self.ska_skank(s, b, c, sec, m);
        if x.punk && m & L_DRONE != 0 {
            self.ska_power(b, c, sec, x.half);
        }
        if x.part == SK_SOLO
            && i == 0
            && let Some(&(p, _)) = self.sk.solos.get(x.solo as usize)
        {
            // the soloist steps up: the lead's sound for this chorus
            s.ch[CH_LEAD].patch = p;
        }
        match x.part {
            SK_HEAD | SK_RUN => self.ska_horns(b, sec, m, c, i % 8),
            SK_TAG => self.ska_horns(b, sec, m, c, 6 + i % 2),
            SK_SOLO => self.ska_solo(b, sec, m, c),
            SK_BREAK if self.sk.third => self.ska_swell(b, sec, m, c, x.half),
            SK_INTRO if self.sk.intro == SKI_RIFF => self.ska_riff_bar(b, m, c, true, 0.7 + 0.25 * sec.energy),
            SK_INTRO if i + 1 == sec.bars => self.ska_pickup(b, m, c),
            _ => {}
        }
    }

    /// Ska's drums, its own: the kick on one and three (on every beat in a
    /// fast 2-tone piece), the backbeat on two and four on the kit's snare
    /// or cross-stick (on the rim in a breakdown), ghost notes in the B
    /// groups, hats in eighths with the open one on the off-beats in places,
    /// a tambourine's jingle on them when everyone plays; a roll or the toms
    /// into each new eight bars, a "ba-dap" closing four, a crash at a
    /// section's top. A drum intro opens with a bar of them alone, the
    /// cross-stick on two and a roll over the second half.
    fn ska_drums(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let x = self.sk.map[self.sec];
        let (i, e) = (self.sec_bar, sec.energy);
        let vb = self.var_b();
        let fill = self.fill(sec);
        let lead_in = x.part == SK_INTRO && self.sk.intro == SKI_DRUMS && i == 0;
        let quiet = if sec.kind == BREAK { 0.65 } else { 1.0 };
        let roll = fill == 2 || lead_in;
        let toms = roll && !lead_in && self.rng.chance(0.35);
        // where the fill takes over
        let from = if lead_in {
            8.0
        } else if roll {
            12.0
        } else {
            16.0
        };
        if m & L_KICK != 0 {
            for k in 0..4 {
                if self.sk.four || k % 2 == 0 {
                    let v = [0.9, 0.62, 0.8, 0.62][k] * (0.85 + 0.15 * e) * quiet;
                    self.ska_hit(b, (4 * k) as f32, CH_KICK, 0, v);
                }
            }
            if vb && !roll && !self.sk.third && self.rng.chance(0.3) {
                self.ska_hit(b, 14.0, CH_KICK, 0, 0.5 * quiet);
            }
        }
        if m & L_SNARE != 0 {
            for st in [4.0, 12.0] {
                if st < from {
                    if sec.kind == BREAK || lead_in {
                        self.ska_hit(b, st, CH_PERC, RIM, 0.6);
                    } else {
                        let v = (0.78 + 0.12 * e) * self.rng.range(0.92, 1.0);
                        self.ska_hit(b, st, CH_SNARE, 0, v);
                    }
                }
            }
            if vb {
                for st in [7.0, 10.0, 15.0] {
                    if st < from && self.rng.chance(0.3) {
                        let v = self.rng.range(0.13, 0.22);
                        self.ska_hit(b, st, CH_SNARE, 1, v);
                    }
                }
            }
            if fill == 1 && sec.kind != BREAK {
                // ba-dap
                self.ska_hit(b, 14.0, CH_SNARE, 1, 0.4);
                self.ska_hit(b, 15.0, CH_SNARE, 0, 0.55);
            }
        }
        if roll && (m & L_SNARE != 0 || lead_in) {
            if toms {
                for (st, kind) in [(12.0, TOM_HI), (13.0, TOM_HI), (14.0, TOM_MID), (15.0, TOM_LO)] {
                    self.ska_hit(b, st, CH_PERC, kind, 0.8);
                }
            } else {
                // 16ths, then 32nds over the last beat, louder as they go
                let mut st = from;
                while st < 16.0 {
                    let v = 0.25 + 0.55 * (st - from) / (16.0 - from);
                    self.ska_hit(b, st, CH_SNARE, 1, v * quiet);
                    st += if st >= 14.0 && e >= 0.7 { 0.5 } else { 1.0 };
                }
            }
        }
        if m & (L_HAT | L_OHAT) != 0 {
            for k in 0..4 {
                let on = (4 * k) as f32;
                if lead_in && on >= from {
                    break;
                }
                self.ska_hit(b, on, CH_HAT, HAT_C, if k == 0 { 0.5 } else { 0.42 });
                // (the third wave's verses keep it closed, the beat ahead of the skank)
                let open = m & L_OHAT != 0
                    && sec.kind != BREAK
                    && !self.sk.third
                    && (self.sk.open || (vb && k % 2 == 1) || e >= 0.9);
                let (kind, v) = if open { (HAT_O, 0.42) } else { (HAT_C, 0.42) };
                let v = v * self.rng.range(0.9, 1.0);
                self.ska_hit(b, on + 2.0, CH_HAT, kind, v);
            }
        }
        if m & L_PERC != 0 && e >= 0.75 && sec.kind != BREAK {
            for k in 0..4 {
                if !(roll && k == 3) {
                    let v = 0.3 * self.rng.range(0.8, 1.0);
                    self.ska_hit(b, (4 * k + 2) as f32, CH_PERC, SHAKER, v);
                }
            }
        }
        let top = (i == 0 && matches!(sec.kind, MAIN | OUTRO))
            || (x.part == SK_INTRO && self.sk.intro == SKI_DRUMS && i == 1);
        if top {
            self.ska_hit(b, 0.0, CH_CYM, 0, 0.6 + 0.2 * e);
        }
    }

    /// A bar of walking bass: quarter notes, the chord's root on the one
    /// (and on the three when the chord changes), chord and scale tones
    /// between, the fourth beat leading into the next bar's root (a
    /// semitone from below or above, a scale step, or its fifth). A 2-tone
    /// bass pushes two eighths into the next bar now and then; a breakdown
    /// opens in half notes.
    fn ska_walk(&mut self, b: &mut Bar, c: [Harm; 3], e: f32, halves: bool) {
        let lo = self.tonic_near(38) - 5;
        let hi = lo + 19;
        let tonic = self.root;
        let fit = |p: i32| {
            let mut p = p;
            while p < lo {
                p += 12;
            }
            while p > lo + 14 {
                p -= 12;
            }
            p
        };
        let near = |pc: i32, to: i32| to - 6 + (pc - (to - 6)).rem_euclid(12);
        let abs = |h: Harm, scale: bool| -> Vec<i32> {
            let pcs = if scale { chord_scale(self.mode, h) } else { h.pcs() };
            in_range(&pcs, lo - 3 - tonic, hi - tonic).iter().map(|p| p + tonic).collect()
        };
        let at = |v: &[i32], k: isize| v[k.clamp(0, v.len() as isize - 1) as usize];
        let prev = if self.sk.bass_prev > 0 { self.sk.bass_prev } else { lo + 5 };
        let r0 = fit(near(tonic + c[0].bass(), prev));
        let tgt = fit(near(tonic + c[2].bass(), r0));
        let (ct0, sc0, sc2) = (abs(c[0], false), abs(c[0], true), abs(c[2], true));
        let r = &mut self.rng;
        let mut n = [r0; 4];
        if c[1] != c[0] {
            n[2] = fit(near(tonic + c[1].bass(), r0));
            let between: Vec<i32> = sc0.iter().copied().filter(|&p| p > n[0].min(n[2]) && p < n[0].max(n[2])).collect();
            n[1] = if !between.is_empty() && r.chance(0.75) {
                between[r.below(between.len())]
            } else {
                at(&ct0, nearest(&ct0, r0) as isize + if n[2] >= r0 { 1 } else { -1 })
            };
        } else {
            let up = if r0 > lo + 10 {
                false
            } else if tgt > r0 + 2 || r0 < lo + 3 {
                true
            } else if tgt < r0 - 2 {
                false
            } else {
                r.bit_chance()
            };
            let (k, j) = (nearest(&ct0, r0) as isize, nearest(&sc0, r0) as isize);
            // turning where the range ends
            let d: isize = match (up, k + 2 < ct0.len() as isize, k >= 2) {
                (true, true, _) | (false, _, false) => 1,
                _ => -1,
            };
            match r.weighted(&[0.45, 0.3, 0.25]) {
                // up or down the chord, or the scale, or root-fifth-third
                0 => (n[1], n[2]) = (at(&ct0, k + d), at(&ct0, k + 2 * d)),
                1 => (n[1], n[2]) = (at(&sc0, j + d), at(&sc0, j + 2 * d)),
                _ => (n[1], n[2]) = (at(&ct0, k + 2 * d), at(&ct0, k + d)),
            }
        }
        let from = n[2];
        let j = nearest(&sc2, tgt) as isize;
        n[3] = match r.weighted(&[0.55, 0.25, 0.2]) {
            0 => tgt + if from > tgt { 1 } else { -1 },
            1 => at(&sc2, j + if from > tgt { 1 } else { -1 }),
            _ => {
                if tgt + 7 <= hi {
                    tgt + 7
                } else {
                    tgt - 5
                }
            }
        };
        let push = (self.sk.two_tone || self.sk.third) && r.chance(0.2);
        self.sk.bass_prev = n[3];
        let lift = 0.85 + 0.15 * e;
        let h = self.human;
        if halves {
            for (st, p) in [(0.0, n[0]), (8.0, n[2])] {
                let late = self.ska_late(b, st) + self.rng.range(0.0, h);
                b.note(st, late, CH_BASS, p, 0.85 * lift, 7.0, false);
            }
            return;
        }
        for k in 0..4 {
            let st = 4.0 * k as f32;
            let late = self.ska_late(b, st) + self.rng.range(0.0, h);
            let v = [0.9, 0.68, 0.8, 0.7][k] * lift * self.rng.range(0.93, 1.0);
            if k == 3 && push {
                // two eighths: a chord tone, then the approach
                b.note(st, late, CH_BASS, n[2] + 12 * (n[2] + 12 <= hi) as i32, v, 1.7, false);
                let late = self.ska_late(b, st + 2.0) + self.rng.range(0.0, h);
                b.note(st + 2.0, late, CH_BASS, n[3], v, 1.7, false);
            } else {
                b.note(st, late, CH_BASS, n[k], v, 3.5, false);
            }
        }
    }

    /// Off-beat chords on channel `ch` (voiced in `range`, led on from
    /// `prev`), `len` 16ths long; on the off-beats in `twice` (bit k: beat
    /// k) a second stab on the 16th after, softer (the organ's bubble, the
    /// guitar's double chop); spread `spread` seconds a string, top first
    /// (an upstroke). Held chords instead when `hold`, or when the sound
    /// swells in too slowly to stab. The original first-wave part stays
    /// straight. With more variety it shares the horns' shuffle. Returns
    /// the last voicing.
    #[allow(clippy::too_many_arguments)]
    fn ska_offbeats(
        &mut self,
        s: &Synth,
        b: &mut Bar,
        ch: usize,
        c: [Harm; 3],
        range: (i32, i32),
        prev: &[i32],
        vel: f32,
        len: f32,
        twice: u8,
        spread: f32,
        hold: bool,
    ) -> Vec<i32> {
        let v0 = self.voicing(c[0], range.0, range.1, prev, false);
        let v1 = self.voicing(c[1], range.0, range.1, &v0, false);
        let h = self.human;
        if hold || s.ch[ch].patch.a > 0.08 {
            let split = c[1] != c[0];
            for (st, v) in [(0.0, &v0), (8.0, &v1)] {
                if st == 8.0 && !split {
                    break;
                }
                let late = self.rng.range(0.0, h);
                for &n in v {
                    b.note(st, late, ch, n, vel * 0.75, if split { 8.0 } else { 16.0 }, false);
                }
            }
            return v1;
        }
        // First-wave guitar and organ share the drums' delayed eighth.
        let swung = self.opts.varied || self.sk.two_tone || self.sk.third;
        // the third wave's upstroke looser
        let h = if self.sk.third && ch == CH_KEYS { 0.012 } else { h };
        for k in 0..4 {
            let st = (4 * k + 2) as f32;
            let v = if k < 2 { &v0 } else { &v1 };
            let late = if swung { self.ska_late(b, st) } else { 0.004 } + self.rng.range(0.0, h);
            let double = twice >> k & 1 == 1;
            let chop = if self.opts.varied && double { len.min(0.72) } else { len };
            for (j, &n) in v.iter().rev().enumerate() {
                let vv = vel * self.rng.range(0.88, 1.0);
                b.note(st, late + spread * j as f32, ch, n, vv, chop, false);
            }
            if double {
                let late = if swung { self.ska_late(b, st + 1.0) } else { 0.004 } + self.rng.range(0.0, h);
                for &n in v.iter() {
                    b.note(st + 1.0, late, ch, n, vel * 0.68, len * 0.8, false);
                }
            }
        }
        v1
    }

    /// The skank: the guitar's chop on every off-beat (an upstroke; in a
    /// 2-tone piece's B groups doubled on the 16th after beats two and
    /// four), the organ's bubble (two stabs an off-beat) or its stab, held
    /// chords under a solo now and then, and the piano with the guitar.
    fn ska_skank(&mut self, s: &Synth, b: &mut Bar, c: [Harm; 3], sec: Sec, m: u32) {
        let e = sec.energy;
        let vb = self.var_b();
        let straight = self.sk.two_tone || self.sk.third;
        if m & L_KEYS != 0 {
            let twice = if straight && vb { 0b1010 } else { 0 };
            let prev = std::mem::take(&mut self.keys_v);
            // the first wave's chop tighter
            // the first wave's chop tighter, the third wave's upstroke a wider sweep
            let wide = match (straight, self.sk.third) {
                (_, true) => 2.5,
                (true, _) => 1.0,
                _ => 0.4,
            };
            let spread = self.rng.range(0.004, 0.008) * wide;
            self.keys_v =
                self.ska_offbeats(s, b, CH_KEYS, c, (57, 72), &prev, 0.6 + 0.2 * e, 1.2, twice, spread, false);
        }
        // (the third wave's organ and piano channels are a horn and a guitar)
        if m & L_PAD != 0 && !self.sk.third {
            let (twice, len) = if self.sk.bubble { (0b1111, 0.7) } else { (0, 1.7) };
            let prev = std::mem::take(&mut self.pad_v);
            let hold = self.sk.hold;
            self.pad_v = self.ska_offbeats(s, b, CH_PAD, c, (55, 70), &prev, 0.42 + 0.15 * e, len, twice, 0.0, hold);
        }
        if m & L_DRONE != 0 && !self.sk.third {
            let twice = if vb && !self.sk.two_tone { 0b1000 } else { 0 };
            let prev = std::mem::take(&mut self.sk.piano_v);
            self.sk.piano_v =
                self.ska_offbeats(s, b, CH_DRONE, c, (52, 67), &prev, 0.42 + 0.15 * e, 1.0, twice, 0.0, false);
        }
    }

    /// The second and third horns' notes under the lead's `p` (over chord
    /// `h`), above the tonic: an octave and two below (the lowest an octave
    /// up when it would go too low), a third or a sixth below in the chord's
    /// scale with the third horn an octave down, or close harmony (a third
    /// below, and the chord tone under that).
    fn ska_voices(&self, p: i32, h: Harm, how: u8, tune: i32) -> (i32, i32) {
        let sc = in_range(&chord_scale(self.mode, h), p - 14, p);
        let k = nearest(&sc, p);
        let third = sc[k.saturating_sub(2)];
        let low = |q: i32| if tune + q - 24 >= 40 { q - 24 } else { q - 12 };
        match how {
            SKH_OCT => (p - 12, low(p)),
            SKH_THIRD => (third, low(p)),
            SKH_SIXTH => (sc[k.saturating_sub(5)], low(p)),
            SKH_TRIAD if self.opts.varied && h.pcs().contains(&p.rem_euclid(12)) => {
                let middle = self.below(p, h, true);
                (middle, self.below(middle, h, true))
            }
            _ => {
                let under = in_range(&h.pcs(), third - 9, third - 2);
                (third, under.last().copied().unwrap_or(p - 12))
            }
        }
    }

    /// The head's bar `bi` (of eight) on the horns: the lead with its scoops
    /// and falls, the others under it as this time through has them; in the
    /// lead's rests the two low horns answer with stabs.
    fn ska_horns(&mut self, b: &mut Bar, sec: Sec, m: u32, c: [Harm; 3], bi: u32) {
        let tune = self.tonic_near(SK_TUNE);
        let vel = 0.72 + 0.25 * sec.energy;
        let h = self.human;
        for k in 0..self.sk.mel.len() {
            let mut n = self.sk.mel[k];
            if (n.step / 16) as u32 != bi {
                continue;
            }
            // An anticipated downbeat may lead to a different section
            // from the one the eight-bar head was written to repeat into.
            if self.opts.varied && ska_half(n.step % 16, n.len) == 2 {
                let tones = in_range(&c[2].pcs(), n.pitch - 5, n.pitch + 5);
                n.pitch = tones[nearest(&tones, n.pitch)];
            }
            let st = (n.step % 16) as f32;
            let late = self.ska_late(b, st) + self.rng.range(0.0, h);
            let len = ska_len(n.len);
            let v = n.vel * vel;
            let p = tune + n.pitch;
            if m & L_LEAD != 0 {
                match n.grace {
                    0 => b.note(st, late, CH_LEAD, p, v, len, false),
                    SKA_FALL => {
                        // held, then slid off downward
                        let held = (len - 1.0).max(0.8);
                        b.note(st, late, CH_LEAD, p, v, held + 0.3, false);
                        let at = (st + held).min(15.0);
                        for (j, d) in [1, 3, 6].iter().enumerate() {
                            b.note(at + 0.25 * j as f32, late, CH_LEAD, p - d, v * (0.7 - 0.15 * j as f32), 0.35, true);
                        }
                    }
                    g => {
                        // a scoop: up from below, slid into the note
                        b.note(st, late, CH_LEAD, p + g as i32, v * 0.6, 0.6, false);
                        b.note(st, late + 0.035, CH_LEAD, p, v, len, true);
                    }
                }
            }
            let hc = c[ska_half(n.step % 16, n.len)];
            if self.sk.third {
                // the third wave's four: the sax, the trombone, the baritone under the trumpet
                let [p2, p3, p4] = self.ska_voices4(n.pitch, hc, self.sk.harmony, tune);
                for (ch, layer, q, f) in
                    [(CH_PAD, L_PAD, p2, 0.85), (CH_BELL, L_BELL, p3, 0.85), (CH_ARP, L_ARP, p4, 0.8)]
                {
                    if m & layer != 0 {
                        b.note(st, late, ch, tune + q, v * f, len, false);
                    }
                }
                continue;
            }
            let (p2, p3) = self.ska_voices(n.pitch, hc, self.sk.harmony, tune);
            if m & L_BELL != 0 {
                b.note(st, late, CH_BELL, tune + p2, v * 0.85, len, false);
            }
            if m & L_ARP != 0 {
                b.note(st, late, CH_ARP, tune + p3, v * 0.8, len, false);
            }
        }
        if m & (L_BELL | L_ARP) != 0 {
            for k in 0..self.sk.ans.len() {
                let n = self.sk.ans[k];
                // Rewriting a bar on the repeat can fill the original rest.
                if (n.step / 16) as u32 != bi
                    || (self.opts.varied
                        && self.sk.mel.iter().any(|call| call.step <= n.step && n.step < call.step + call.len))
                {
                    continue;
                }
                let st = (n.step % 16) as f32;
                let late = self.ska_late(b, st) + self.rng.range(0.0, h);
                let hc = c[ska_half(n.step % 16, n.len)];
                let (_, under) = self.ska_voices(n.pitch, hc, SKH_TRIAD, tune);
                let v = n.vel * vel;
                if !self.opts.varied || m & L_BELL != 0 {
                    b.note(st, late, CH_BELL, tune + n.pitch, v * 0.85, 0.8, false);
                }
                if !self.opts.varied || m & L_ARP != 0 {
                    b.note(st, late, CH_ARP, tune + under, v * 0.8, 0.8, false);
                }
            }
        }
    }

    /// The third wave's four horns under the trumpet's `p` (over chord `h`):
    /// the sax, the trombone and the baritone. In octaves the sax with the
    /// trumpet, the trombone an octave down, the baritone two; in thirds or
    /// sixths the sax under the trumpet, the others in octaves; in close
    /// harmony the sax a third under, the trombone the chord tone below, the
    /// baritone on the chord's root.
    fn ska_voices4(&self, p: i32, h: Harm, how: u8, tune: i32) -> [i32; 3] {
        let (p2, p3) = self.ska_voices(p, h, how, tune);
        match how {
            SKH_OCT => [p, p2, p3],
            SKH_TRIAD => {
                let root = in_range(&[h.root.rem_euclid(12)], p3 - 12, p3 - 1);
                [p2, p3, root.first().copied().unwrap_or(p3 - 12)]
            }
            _ => [p2, p - 12, p3],
        }
    }

    /// A power chord on `h`'s root for the distorted guitar: the root (E2
    /// to Eb3), the fifth, the octave.
    fn ska_fifths(&self, h: Harm) -> [i32; 3] {
        let root = 40 + (self.root + h.root - 40).rem_euclid(12);
        [root, root + 7, root + 12]
    }

    /// The third wave's drums in the punk drive: the skank beat now and then
    /// (the kick on every beat, the snare on every off-beat, the crash
    /// riding the beats) or a rock beat (the kick on one and three, on every
    /// beat in the B groups, the snare on two and four, the crash riding the
    /// beats when it is strong), else the hats in eighths; in half time the
    /// kick on one, the snare on three, the hats in quarters; a crash on each
    /// bar's one (every other bar when it is less strong), the toms or a
    /// roll into each new eight bars, a "ba-dap" closing four.
    fn ska_punk(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let x = self.sk.map[self.sec];
        let (i, e) = (self.sec_bar, sec.energy);
        let vb = self.var_b();
        let fill = self.fill(sec);
        let roll = fill == 2;
        let toms = roll && self.rng.chance(0.6);
        let from = if roll { 12.0 } else { 16.0 };
        let lv = 0.85 + 0.15 * e;
        let skank = self.sk.drive == 0 && !x.half;
        let ride = !x.half && (skank || e >= 0.85);
        let mut hits: Vec<(f32, usize, u8, f32)> = Vec::with_capacity(32);
        if m & L_KICK != 0 {
            let ks: &[f32] = match (x.half, skank || vb) {
                (true, _) => &[0.0],
                (_, true) => &[0.0, 4.0, 8.0, 12.0],
                _ => &[0.0, 8.0],
            };
            for &st in ks.iter().filter(|&&st| st < from || st == 0.0) {
                hits.push((st, CH_KICK, 0, if st % 8.0 == 0.0 { 0.95 } else { 0.78 } * lv));
            }
        }
        if m & L_SNARE != 0 {
            let ss: &[f32] = match (x.half, skank) {
                (true, _) => &[8.0],
                (_, true) => &[2.0, 6.0, 10.0, 14.0],
                _ => &[4.0, 12.0],
            };
            for &st in ss.iter().filter(|&&st| st < from) {
                hits.push((st, CH_SNARE, 0, if skank { 0.75 } else { 0.9 } * lv));
            }
            if fill == 1 && !x.half {
                // ba-dap
                hits.push((14.0, CH_SNARE, 1, 0.45));
                hits.push((15.0, CH_SNARE, 0, 0.6));
            }
        }
        if m & (L_HAT | L_OHAT) != 0 {
            for k in 0..8 {
                let st = 2.0 * k as f32;
                if st >= from {
                    break;
                }
                if ride {
                    // the crash on the beats, the hat's foot between
                    if k % 2 == 0 && k > 0 {
                        hits.push((st, CH_CYM, 0, 0.4));
                    }
                } else if !x.half || k % 2 == 0 {
                    let open = k % 2 == 1 && m & L_OHAT != 0 && (vb || self.sk.open);
                    let v = if k % 2 == 0 { 0.5 } else { 0.36 };
                    hits.push((st, CH_HAT, if open { HAT_O } else { HAT_C }, v));
                }
            }
        }
        if i % if e >= 0.85 { 1 } else { 2 } == 0 {
            hits.push((0.0, CH_CYM, 0, 0.55 + 0.3 * e));
        }
        if roll && m & L_SNARE != 0 {
            if toms {
                for (st, kind) in [(12.0, TOM_HI), (13.0, TOM_HI), (14.0, TOM_MID), (15.0, TOM_LO)] {
                    hits.push((st, CH_PERC, kind, 0.85));
                }
            } else {
                // 16ths, louder as they go
                for k in 0..4 {
                    hits.push((12.0 + k as f32, CH_SNARE, 1, 0.35 + 0.15 * k as f32));
                }
            }
        }
        let h = self.human;
        for (st, ch, kind, v) in hits {
            let late = self.rng.range(0.0, h);
            b.hit(st, late, ch, kind, v * self.rng.range(0.93, 1.0));
        }
    }

    /// The third wave's bass in the punk drive: eighths on each half bar's
    /// root, the beats dug in a little, the last now and then a semitone from
    /// the next bar's root; in half time the root on the one and the three.
    fn ska_drive(&mut self, b: &mut Bar, c: [Harm; 3], e: f32, half: bool) {
        let lo = self.tonic_near(38) - 5;
        let fit = |p: i32| lo + (p - lo).rem_euclid(12);
        let roots = [fit(self.root + c[0].bass()), fit(self.root + c[1].bass())];
        let next = fit(self.root + c[2].bass());
        let lift = 0.85 + 0.15 * e;
        let h = self.human;
        if half {
            for (st, k, len) in [(0.0, 0, 7.0), (8.0, 1, 7.0)] {
                let late = self.rng.range(0.0, h);
                b.note(st, late, CH_BASS, roots[k], 0.9 * lift, len, false);
            }
            return;
        }
        let walk = next != roots[1] && self.rng.chance(0.3);
        for k in 0..8 {
            let mut p = roots[k / 4];
            if k == 7 && walk {
                p = next + if next > p { -1 } else { 1 };
            }
            let v = if k % 2 == 0 { 0.92 } else { 0.88 } * lift * self.rng.range(0.94, 1.0);
            let late = self.rng.range(0.0, h);
            b.note(2.0 * k as f32, late, CH_BASS, p, v, 1.6, false);
        }
        self.sk.bass_prev = roots[1];
    }

    /// The third wave's distorted guitar in the punk drive: power chords on
    /// each half bar's root, palm-muted eighths with the beats dug in, or
    /// rung out on the one and the three; in half time a bar rung out (or
    /// two halves).
    fn ska_power(&mut self, b: &mut Bar, c: [Harm; 3], sec: Sec, half: bool) {
        let vel = 0.75 + 0.2 * sec.energy;
        let split = c[1] != c[0];
        let hits: Vec<(f32, f32, f32, usize)> = if half || self.sk.ring {
            match (half, split) {
                (true, false) => vec![(0.0, 15.5, 1.0, 0)],
                _ => vec![(0.0, 7.5, 1.0, 0), (8.0, 7.5, 0.95, 1)],
            }
        } else {
            (0..8).map(|k| (2.0 * k as f32, 0.9, if k % 2 == 0 { 1.0 } else { 0.7 }, k / 4)).collect()
        };
        let h = self.human;
        for (st, len, f, k) in hits {
            let late = self.rng.range(0.0, h);
            for n in self.ska_fifths(c[k]) {
                b.note(st, late, CH_DRONE, n, vel * f, len, false);
            }
        }
    }

    /// The third wave's bridge on the horns: the four holding each chord in
    /// close harmony, swelling as it goes (a quiet bridge's from its second
    /// half), the trumpet moving as little as it can.
    fn ska_swell(&mut self, b: &mut Bar, sec: Sec, m: u32, c: [Harm; 3], half: bool) {
        let i = self.sec_bar;
        if !half && i < sec.bars / 2 {
            return;
        }
        let tune = self.tonic_near(SK_TUNE);
        let vel = 0.45 + 0.45 * (i + 1) as f32 / sec.bars as f32;
        let split = c[1] != c[0];
        for (k, st) in [(0usize, 0.0f32), (1, 8.0)] {
            if k == 1 && !split {
                break;
            }
            let h = c[k];
            let ct = in_range(&h.pcs(), SK_LO + 2, SK_HI);
            let top = ct[nearest(&ct, self.sk.solo_prev)];
            self.sk.solo_prev = top;
            let len = if split { 7.5 } else { 15.5 };
            let [p2, p3, p4] = self.ska_voices4(top, h, SKH_TRIAD, tune);
            for (ch, layer, n, f) in [
                (CH_LEAD, L_LEAD, top, 1.0),
                (CH_PAD, L_PAD, p2, 0.9),
                (CH_BELL, L_BELL, p3, 0.9),
                (CH_ARP, L_ARP, p4, 0.85),
            ] {
                if m & layer != 0 {
                    b.note(st, 0.0, ch, tune + n, vel * f, len, false);
                }
            }
        }
    }

    /// A bar of a horn riff fitted to this bar's chords (the riffs are two
    /// bars over the home chord): the intro's on all three horns as this
    /// section voices them, or the one behind a solo on the second horn
    /// with the third under it.
    fn ska_riff_bar(&mut self, b: &mut Bar, m: u32, c: [Harm; 3], intro: bool, vel: f32) {
        let home = self.ska_home();
        let bar = (self.sec_bar % 2) as u16;
        let src = if intro { &self.sk.riff } else { &self.sk.back };
        let notes: Vec<PNote> =
            src.iter().filter(|n| n.step / 16 == bar).map(|n| PNote { step: n.step % 16, ..*n }).collect();
        let (lo, hi) = if intro { (SK_LO, SK_HI + 2) } else { (SK_LO - 7, SK_HI - 5) };
        let fit = ska_refit(&notes, [home; 3], c, self.mode, lo, hi, self.opts.varied);
        let tune = self.tonic_near(SK_TUNE);
        let h = self.human;
        for n in &fit {
            let st = n.step as f32;
            let late = self.ska_late(b, st) + self.rng.range(0.0, h);
            let len = ska_len(n.len) * 0.85;
            let v = n.vel * vel;
            let how = if intro { self.sk.harmony } else { SKH_THIRD };
            let (p2, p3) = self.ska_voices(n.pitch, c[ska_half(n.step, n.len)], how, tune);
            if intro && self.sk.third {
                let [q2, q3, q4] = self.ska_voices4(n.pitch, c[ska_half(n.step, n.len)], how, tune);
                for (ch, layer, q, f) in [
                    (CH_LEAD, L_LEAD, n.pitch, 1.0),
                    (CH_PAD, L_PAD, q2, 0.85),
                    (CH_BELL, L_BELL, q3, 0.85),
                    (CH_ARP, L_ARP, q4, 0.8),
                ] {
                    if m & layer != 0 {
                        b.note(st, late, ch, tune + q, v * f, len, false);
                    }
                }
            } else if intro {
                if m & L_LEAD != 0 {
                    b.note(st, late, CH_LEAD, tune + n.pitch, v, len, false);
                }
                if m & L_BELL != 0 {
                    b.note(st, late, CH_BELL, tune + p2, v * 0.85, len, false);
                }
                if m & L_ARP != 0 {
                    b.note(st, late, CH_ARP, tune + p3, v * 0.8, len, false);
                }
            } else {
                b.note(st, late, CH_BELL, tune + n.pitch, v * 0.8, len, false);
                b.note(st, late, CH_ARP, tune + p2 - 12 * (tune + p2 >= 60) as i32, v * 0.75, len, false);
            }
        }
    }

    /// The intro's last bar: the horns' pickup into the head, two or three
    /// eighths climbing the scale to its first note.
    fn ska_pickup(&mut self, b: &mut Bar, m: u32, c: [Harm; 3]) {
        let Some(first) = self.sk.strains[0].mel.first().copied() else { return };
        if first.step > 2 || !self.rng.chance(0.7) {
            return;
        }
        let tune = self.tonic_near(SK_TUNE);
        let sc = in_range(&chord_scale(self.mode, c[1]), SK_LO - 5, SK_HI + 2);
        let j = nearest(&sc, first.pitch);
        let count = if self.rng.bit_chance() { 2 } else { 3 };
        for k in 0..count {
            let st = (16 - 2 * (count - k)) as f32;
            let p = sc[j.saturating_sub(count - k)];
            let late = self.ska_late(b, st) + self.rng.range(0.0, self.human);
            let (p2, p3) = self.ska_voices(p, c[1], SKH_OCT, tune);
            for (ch, layer, note, v) in
                [(CH_LEAD, L_LEAD, p, 0.8), (CH_BELL, L_BELL, p2, 0.7), (CH_ARP, L_ARP, p3, 0.65)]
            {
                if m & layer != 0 {
                    b.note(st, late, ch, tune + note, v, 1.5, false);
                }
            }
        }
    }

    /// A bar of a solo over the chorus's changes: phrases of two to four
    /// bars with a breath between (a pickup into the next), mostly eighths
    /// (a run of 16ths now and then, three against four), chord tones on
    /// the beats, scale tones and chromatic approaches between, the blue
    /// third slid into; the chorus's last bar comes to rest. Behind it, once
    /// it is under way (the second solo all through), the other horns' riff.
    fn ska_solo(&mut self, b: &mut Bar, sec: Sec, m: u32, c: [Harm; 3]) {
        let x = self.sk.map[self.sec];
        let i = self.sec_bar;
        let last = i + 1 == sec.bars;
        let center = self.sk.solos.get(x.solo as usize).map_or(SK_TUNE, |s| s.1);
        let base = self.tonic_near(center);
        if m & L_LEAD != 0 {
            let mode = self.mode;
            let major = MODES[mode][2] == 4;
            let r = &mut self.rng;
            let breathe = !last && ((i % 4 == 3 && r.chance(0.45)) || r.chance(0.06));
            let cell = if last {
                r.pick(SKA_CADENCE)
            } else if breathe {
                r.pick(SKA_PICKUPS)
            } else {
                r.pick(SKA_SOLO_CELLS)
            };
            let mut dir = self.sk.solo_dir;
            let mut v = ska_figure(r, cell, c, mode, self.sk.solo_prev, &mut dir, -5, 14);
            for k in 0..v.len().saturating_sub(1) {
                let nx = v[k + 1];
                if nx.step.is_multiple_of(4) && nx.step - v[k].step <= 2 && r.chance(0.3) {
                    // a chromatic approach from below
                    v[k].pitch = nx.pitch - 1;
                }
            }
            for n in v.iter_mut() {
                if major && n.pitch.rem_euclid(12) == 4 && n.len >= 2 && r.chance(0.35) {
                    // the blue third
                    n.grace = -1;
                }
                if n.step % 4 == 2 {
                    n.vel = (n.vel + 0.06).min(1.0);
                }
            }
            if let Some(n) = v.last() {
                self.sk.solo_prev = n.pitch;
            }
            self.sk.solo_dir = dir;
            let vel = 0.7 + 0.25 * sec.energy;
            let h = self.human;
            for n in &v {
                let st = n.step as f32;
                let late = self.ska_late(b, st) + self.rng.range(0.0, h);
                let len = ska_len(n.len);
                if n.grace != 0 {
                    b.note(st, late, CH_LEAD, base + n.pitch + n.grace as i32, n.vel * vel * 0.6, 0.6, false);
                    b.note(st, late + 0.035, CH_LEAD, base + n.pitch, n.vel * vel, len, true);
                } else {
                    b.note(st, late, CH_LEAD, base + n.pitch, n.vel * vel, len, false);
                }
            }
        }
        if m & L_CTR != 0 && (x.solo % 2 == 1 || i >= sec.bars / 2) && !last {
            self.ska_riff_bar(b, m, c, false, 0.55 + 0.25 * sec.energy);
        }
    }

    /// The last bar: the band's final hit (on the one; or the Charleston's
    /// one and the and-of-two; or the chord held over a roll and cut off on
    /// the four), the tonic chord (a sixth chord when held) everywhere, a
    /// crash; the lead now and then falls off it.
    fn ska_button(&mut self, b: &mut Bar, m: u32) {
        let minor = MODES[self.mode][2] == 3;
        let six = self.sk.end == SKE_HOLD || self.rng.chance(0.3);
        let q = match (minor, six) {
            (false, true) => Q_SIX,
            (false, false) => Q_MAJ,
            (true, true) => Q_MIN6,
            (true, false) => Q_MIN,
        };
        let h = Harm { root: 0, q, inv: 0 };
        let tune = self.tonic_near(SK_TUNE);
        let bass = self.tonic_near(36);
        let pcs = self.pcs(h);
        let hit: f32 = match self.sk.end {
            SKE_CHARLESTON => 6.0,
            SKE_HOLD => 12.0,
            _ => 0.0,
        };
        // the horns' top: the tonic, the third or the sixth, near the tune's tonic an octave up
        let top = in_range(&h.pcs(), 7, 16);
        let lead = top[self.rng.below(top.len())];
        if self.sk.third {
            // the third wave stops dead: one hit, an eighth long, everyone
            let [q2, q3, q4] = self.ska_voices4(lead, h, SKH_TRIAD, tune);
            for (ch, layer, n) in
                [(CH_LEAD, L_LEAD, lead), (CH_PAD, L_PAD, q2), (CH_BELL, L_BELL, q3), (CH_ARP, L_ARP, q4)]
            {
                if m & layer != 0 {
                    b.note(0.0, 0.0, ch, tune + n, 0.95, 1.8, false);
                }
            }
            if m & L_DRONE != 0 {
                for n in self.ska_fifths(h) {
                    b.note(0.0, 0.0, CH_DRONE, n, 0.95, 1.8, false);
                }
            }
            if m & L_BASS != 0 {
                b.note(0.0, 0.0, CH_BASS, bass, 0.95, 1.8, false);
            }
            b.hit(0.0, 0.0, CH_KICK, 0, 1.0);
            b.hit(0.0, 0.0, CH_SNARE, 0, 0.9);
            b.hit(0.0, 0.0, CH_CYM, 0, 0.9);
            return;
        }
        let (p2, p3) = self.ska_voices(lead, h, SKH_TRIAD, tune);
        // the chord: the rhythm section's `len` long, the horns' and the organ's `ring`
        let chord = |b: &mut Bar, st: f32, len: f32, ring: f32, vel: f32, v: &[Vec<i32>; 3]| {
            for (ch, layer, notes, l) in
                [(CH_KEYS, L_KEYS, &v[0], len), (CH_PAD, L_PAD, &v[1], ring), (CH_DRONE, L_DRONE, &v[2], len)]
            {
                if m & layer != 0 {
                    for &n in notes {
                        b.note(st, 0.0, ch, n, vel, l, false);
                    }
                }
            }
            for (ch, layer, n) in [(CH_LEAD, L_LEAD, lead), (CH_BELL, L_BELL, p2), (CH_ARP, L_ARP, p3)] {
                if m & layer != 0 {
                    b.note(st, 0.0, ch, tune + n, vel, ring, false);
                }
            }
            if m & L_BASS != 0 {
                b.note(st, 0.0, CH_BASS, bass, vel, len, false);
            }
        };
        let v = [
            voicing_pcs(&pcs, 57, 72, &self.keys_v, false, self.opts.varied),
            voicing_pcs(&pcs, 55, 70, &self.pad_v, false, self.opts.varied),
            voicing_pcs(&pcs, 52, 67, &self.sk.piano_v, false, self.opts.varied),
        ];
        match self.sk.end {
            SKE_HOLD => {
                // held over a roll, then cut off
                chord(b, 0.0, 11.5, 11.5, 0.8, &v);
                b.hit(0.0, 0.0, CH_KICK, 0, 0.8);
                b.hit(0.0, 0.0, CH_CYM, 0, 0.45);
                let mut st = 0.0;
                while st < 12.0 {
                    b.hit(st, 0.0, CH_SNARE, 1, 0.18 + 0.5 * st / 12.0);
                    st += 0.5;
                }
            }
            SKE_CHARLESTON => chord(b, 0.0, 1.5, 1.5, 0.85, &v),
            _ => {}
        }
        let ring: f32 = (16.0 - hit - 4.0).max(3.5);
        chord(b, hit, 4.0, ring, 0.95, &v);
        b.hit(hit, 0.0, CH_KICK, 0, 1.0);
        b.hit(hit, 0.0, CH_SNARE, 0, 0.85);
        b.hit(hit, 0.0, CH_CYM, 0, 0.85);
        if m & L_LEAD != 0 && self.rng.chance(0.4) {
            let at = hit + ring - 1.5;
            for (j, d) in [1, 3, 6, 10].iter().enumerate() {
                b.note(at + 0.3 * j as f32, 0.0, CH_LEAD, tune + lead - d, 0.6 - 0.12 * j as f32, 0.4, true);
            }
        }
    }

    /// Ska's beat in any meter, for a mix: the kick on the one (and the
    /// middle beat of four; on every beat in some pieces), the backbeat on
    /// the snare (two and four; in three, the second and third; in two, the
    /// second), the hats on the beats and on the off-beats (the skank's
    /// place: open there in some pieces, in the B groups, when it is
    /// strong), ghosts before the backbeat in the B groups, a tambourine on
    /// the off-beats when strong; a roll or the toms into each new eight
    /// bars, a "ba-dap" closing four, a crash at a full section's top. Each
    /// layer plays where ska's sense of the section says, or where the
    /// writer's arrangement has its own drums: in an intro the hats and the
    /// cross-stick (and the roll into what follows), in a break the kick and
    /// the cross-stick, quietly.
    fn ska_beat(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i, h) = (sec.energy, self.sec_bar, self.human);
        let vb = self.var_b();
        let fill = self.fill(sec);
        let full = matches!(sec.kind, MAIN | BUILD | OUTRO);
        // this piece's drummer: four on the floor, the hat open on every
        // off-beat; a third-wave one's punk drive (the kick on every beat,
        // the snare on every off-beat) where the band is in full
        let (four, open) = (self.dr.snare_kind == 1, self.dr.tambourine);
        let punk = self.sk.third && full;
        let r = &mut self.rng;
        let last = (beats - 1) * beat;
        let off = beat / 2;
        let roll = fill == 2 && (full || sec.kind == INTRO);
        let toms = roll && full && r.chance(0.35);
        let cut = |st: u32| roll && st >= last;
        let kick = full || m & L_KICK != 0;
        if kick || sec.kind == BREAK {
            let soft = if kick { 1.0 } else { 0.6 };
            for k in 0..beats {
                let on = k == 0 || four || punk || (beats == 4 && k == 2);
                if on && !(cut(k * beat) && k > 0) {
                    let v = if k == 0 { 0.9 } else { 0.75 } * (0.85 + 0.15 * e) * soft;
                    b.hit((k * beat) as f32, r.range(0.0, h), CH_KICK, 0, v);
                }
            }
        }
        let backs: Vec<u32> = if punk {
            (0..beats).map(|k| k * beat + off).collect()
        } else {
            (1..beats).filter(|&k| beats == 3 || k % 2 == 1).map(|k| k * beat).collect()
        };
        let snare = full || m & L_SNARE != 0;
        for st in backs {
            if cut(st) {
                continue;
            }
            if snare {
                b.hit(st as f32, r.range(0.0, h), CH_SNARE, 0, (0.78 + 0.12 * e) * r.range(0.92, 1.0));
                if vb && r.chance(0.35) {
                    b.hit((st - 1) as f32, r.range(0.0, h), CH_SNARE, 1, r.range(0.13, 0.22));
                }
            } else if matches!(sec.kind, INTRO | BREAK) {
                b.hit(st as f32, r.range(0.0, h), CH_PERC, RIM, 0.5);
            }
        }
        if sec.kind != BREAK || m & (L_HAT | L_OHAT) != 0 {
            for k in 0..beats {
                let at = k * beat;
                if cut(at) && toms {
                    break;
                }
                b.hit(at as f32, r.range(0.0, h), CH_HAT, HAT_C, if k == 0 { 0.5 } else { 0.42 });
                let opened = full && (open || (vb && k % 2 == 1) || e >= 0.9);
                let (kind, v) = if opened { (HAT_O, 0.42) } else { (HAT_C, 0.4) };
                b.hit((at + off) as f32, r.range(0.0, h), CH_HAT, kind, v * r.range(0.9, 1.0));
            }
        }
        if (full && e >= 0.8) || m & L_PERC != 0 {
            for k in 0..beats {
                if !cut(k * beat) {
                    b.hit((k * beat + off) as f32, r.range(0.0, h), CH_PERC, SHAKER, 0.3 * r.range(0.8, 1.0));
                }
            }
        }
        if toms {
            let subs: [u32; 4] = if beat == 6 { [0, 2, 3, 5] } else { [0, 1, 2, 3] };
            for (st, kind) in subs.iter().zip([TOM_HI, TOM_HI, TOM_MID, TOM_LO]) {
                b.hit((last + st) as f32, r.range(0.0, h), CH_PERC, kind, 0.8);
            }
        } else if roll {
            // 16ths, then 32nds over the beat's second half, louder as they go
            let mut st = last as f32;
            while st < bs as f32 {
                let x = (st - last as f32) / beat as f32;
                b.hit(st, r.range(0.0, h), CH_SNARE, 1, 0.25 + 0.55 * x);
                st += if x >= 0.5 && e >= 0.7 { 0.5 } else { 1.0 };
            }
        } else if fill == 1 && full {
            // ba-dap
            b.hit((bs - 2) as f32, r.range(0.0, h), CH_SNARE, 1, 0.4);
            b.hit((bs - 1) as f32, r.range(0.0, h), CH_SNARE, 0, 0.55);
        }
        if full && i == 0 {
            b.hit(0.0, 0.0, CH_CYM, 0, 0.6 + 0.2 * e);
        }
    }

    /// The electric piano's chord, rolled upward.
    fn strum(&mut self, b: &mut Bar, step: f32, c: Harm, steps: f32, vel: f32) {
        let v = self.voicing(c, 50, 74, &self.keys_v, true);
        let gap = self.rng.range(0.006, 0.02);
        let late = self.rng.range(0.0, self.human);
        for (k, &n) in v.iter().enumerate() {
            let vv = vel * self.rng.range(0.85, 1.05);
            b.note(step, late + gap * k as f32, CH_KEYS, n, vv, steps, false);
        }
        self.keys_v = v;
    }

    // -- the mixes

    /// A mix's piece, once its writer has planned it: 60 % of the way to
    /// the drummer's tempo, the drummer's drums and the effects its beat
    /// drives, its patterns in the writer's meter, and in each part's pair
    /// of instruments one of the drummer's (now and then both).
    fn fuse(&mut self, s: &mut Synth) {
        let (Some(g), Some(x)) = (self.guest, self.scratch.as_deref()) else { return };
        self.bpm += 0.6 * (mid_bpm(g) - self.bpm);
        s.dly.target = (self.step_len() * 3.0) as f32;
        let (bs, beats) = (self.bar_steps() as usize, (self.bar_steps() / self.beat_steps()) as usize);
        let compound = self.beat_steps() == 6;
        let r = &mut self.rng;
        // the drums, the second reverb as the drummer has it (techno's
        // rumble, synthwave's gate) and its sidechain's release
        for c in [CH_KICK, CH_SNARE, CH_HAT, CH_PERC, CH_CYM] {
            let (to, from) = (&mut s.ch[c], &x.ch[c]);
            to.drums.clone_from(&from.drums);
            (to.gain, to.pan, to.rev, to.dly, to.rev2) = (from.gain, from.pan, from.rev, from.dly, from.rev2);
            (to.lp_base, to.lp) = (from.lp_base, from.lp);
        }
        (s.r2mode, s.r2gain, s.rev2.fb, s.rev2.damp, s.gate_hold) =
            (x.r2mode, x.r2gain, x.rev2.fb, x.rev2.damp, x.gate_hold);
        s.sc_rel = x.sc_rel;
        // the leveller more thorough: one genre's levels were set for its own
        // drums (techno's music under ambient's would be 6 dB down)
        (s.m.lk, s.m.lmax) = (0.75, 2.8);
        // the channel the riser, wind, rain, crackle and hiss play on: the
        // drummer's if it has one, else the writer's, else opened
        let fx = &x.ch[CH_FX];
        if fx.gain > 0.0 {
            mix(&mut s.ch[CH_FX], fx.gain, fx.pan, fx.rev, fx.dly, 0.0);
        } else if s.ch[CH_FX].gain == 0.0 {
            mix(&mut s.ch[CH_FX], 0.5, 0.0, 0.4, 0.0, 0.0);
        }
        // the pump under the kick is the drummer's (a techno writer's music
        // ducking under a frame drum's strokes fights its beat), and a drum
        // machine plays the band tight
        for c in [CH_BASS, CH_PAD, CH_ARP, CH_LEAD, CH_BELL, CH_KEYS, CH_DRONE] {
            s.ch[c].duck = 0.0;
        }
        if matches!(g, TECHNO | SYNTHWAVE) {
            self.human = self.human.min(0.003);
        }
        match g {
            AMBIENT => s.rev_wet = (s.rev_wet + 0.15).min(0.5),
            TECHNO => {
                // everything ducking under the kick
                for (c, d) in [
                    (CH_BASS, 0.35),
                    (CH_KEYS, 0.35),
                    (CH_PAD, 0.5),
                    (CH_ARP, 0.25),
                    (CH_LEAD, 0.2),
                    (CH_BELL, 0.2),
                    (CH_DRONE, 0.3),
                ] {
                    s.ch[c].duck = d;
                }
            }
            SYNTHWAVE => {
                for (c, d) in [(CH_BASS, 0.25), (CH_PAD, 0.45), (CH_ARP, 0.2), (CH_BELL, 0.2)] {
                    s.ch[c].duck = d;
                }
            }
            LOFI => {
                // the record's crackle and hiss, the tape's wow, a dull top, a swing
                (s.fx.crackle, s.fx.crackle_rate, s.fx.hiss) = (x.fx.crackle, x.fx.crackle_rate, x.fx.hiss);
                (s.m.wow_to, s.m.wrate) = (x.m.wow_to, x.m.wrate);
                s.m.set_lp(x.m.lp + 1000.0);
                for (c, d) in [(CH_BASS, 0.15), (CH_KEYS, 0.2), (CH_LEAD, 0.1), (CH_BELL, 0.1)] {
                    s.ch[c].duck = d;
                }
                if !compound {
                    self.swing = self.swing.max(r.range(0.12, 0.22));
                }
            }
            SKA => {
                // a third-wave drummer a third of the time: the punk drive on a rock kit
                self.sk.third = r.chance(0.33);
                if self.sk.third {
                    s.ch[CH_KICK].drums = ska_kit_punk_kick(r);
                    s.ch[CH_SNARE].drums = ska_kit_punk_snare(r);
                    (s.ch[CH_KICK].gain, s.ch[CH_SNARE].gain) = (0.45, 1.4);
                }
            }
            g if is_styled(g) => {
                // the drummer's style's pump under its kick, and its swing
                let st = &styles_of(g)[self.sy.dstyle].1;
                for (c, k) in [(CH_BASS, 0.8), (CH_PAD, 1.0), (CH_KEYS, 0.7), (CH_ARP, 0.5), (CH_DRONE, 0.6)] {
                    s.ch[c].duck = (st.pump * k).min(0.9);
                }
                if !compound && st.swing.1 > 0.0 {
                    self.swing = self.swing.max(r.range(st.swing.0, st.swing.1));
                }
            }
            _ => {}
        }
        // the patterns: a euclidean percussion line (over two bars of a
        // two-beat meter), the boom-bap kicks (16ths of four beats, or of
        // three), lo-fi's snare
        let n = bs * if beats == 2 { 2 } else { 1 };
        let e = euclid(r.pick(&[3, 5, 7]), n, r.below(n));
        self.dr.perc = e.iter().map(|&on| if on { 0.6 } else { 0.0 }).collect();
        self.dr.perc_kind = r.pick(&[RIM, RIM, TOM_MID, SHAKER]);
        let kicks: &[&[u16]] = if beats == 3 {
            &[&[0, 7], &[0, 6, 10], &[0, 3, 8], &[0, 9, 11]]
        } else {
            &[&[0, 7, 10], &[0, 10, 11], &[0, 6, 9], &[0, 3, 10], &[0, 7, 9, 10], &[0, 8, 11, 14]]
        };
        let ka = r.below(kicks.len());
        let kb = (ka + 1 + r.below(kicks.len() - 1)) % kicks.len();
        self.dr.kicks = [kicks[ka].to_vec(), kicks[kb].to_vec()];
        self.dr.snare_kind = if r.chance(0.3) { 1 } else { 0 };
        self.dr.tambourine = r.bit_chance();
        self.period = r.pick(&[8.0, 16.0, 32.0]);
        // the instruments
        for k in 0..self.band.tones.len() {
            let (ch, mut pair, note) = self.band.tones[k];
            let Some(pal) = palette(g, ch) else { continue };
            let orig = s.ch[ch].patch;
            let pick = |r: &mut Rng| levelled(&orig, note, (pal[r.below(pal.len())].1)(r));
            match r.weighted(&[2.0, 2.0, 1.0]) {
                0 => pair[0] = pick(r),
                1 => pair[1] = pick(r),
                _ => pair = [pick(r), pick(r)],
            }
            self.band.tones[k] = (ch, pair, note);
        }
        // the kits: the drummer's own and another, the kick's the drummer's,
        // the others' as often the writer's
        self.band.kits.clear();
        for c in [CH_KICK, CH_SNARE, CH_HAT, CH_PERC, CH_CYM] {
            if s.ch[c].drums.is_empty() {
                continue;
            }
            let pal = match (kit_palette(g, c), kit_palette(self.genre, c)) {
                (Some(a), Some(b)) => {
                    if c != CH_KICK && r.bit_chance() {
                        b
                    } else {
                        a
                    }
                }
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => continue,
            };
            self.band.kit(r, s, c, pal);
        }
    }

    /// A mix's bar of drums, in the writer's meter. Each beat plays a layer
    /// where its own sense of the section says, and wherever the writer's
    /// arrangement (`m`) has its own drums play one (a techno intro is
    /// drums alone).
    fn drum(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        // the drums' sends as the drummer has them (a techno writer opens
        // its kick's rumble each section)
        if let Some(x) = self.scratch.as_deref() {
            for c in [CH_KICK, CH_SNARE, CH_HAT, CH_PERC, CH_CYM] {
                s.ch[c].rev2 = x.ch[c].rev2;
            }
        }
        match self.guest {
            Some(AMBIENT) => self.ambient_beat(b, sec, m),
            Some(TECHNO) => self.techno_beat(s, b, sec, m),
            Some(SYNTHWAVE) => self.synthwave_beat(b, sec, m),
            Some(LOFI) => self.lofi_beat(s, b, sec, m),
            Some(POLKA) => self.polka_beat(b, sec, m),
            Some(SKA) => self.ska_beat(b, sec, m),
            Some(MARIACHI) => self.mariachi_beat(s, b, sec, m),
            Some(INDONESIAN) => self.indonesian_beat(s, b, sec, m),
            Some(STARCONFLICT) => self.starconflict_beat(s, b, sec, m),
            Some(CELTIC) => self.celtic_beat(s, b, sec, m),
            Some(WESTERN) => self.western_beat(s, b, sec, m),
            Some(g) if is_styled(g) => self.styled_beat(s, b, sec, m),
            Some(_) => self.tavern_drums(b, sec, m),
            None => {}
        }
    }

    /// Ambient's beat in any meter, soft and sparse: a frame drum on the one
    /// (every other bar but in a full section; halfway too when it is
    /// strong), a shaker in eighths (16ths in the B groups) and the
    /// percussion line, quietly, once it is under way; a roll on the hand
    /// drums closing a group. Nothing in an intro or a break.
    fn ambient_beat(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i, h) = (sec.energy, self.sec_bar, self.human);
        let vb = self.var_b();
        let fill = self.fill(sec);
        let quiet = matches!(sec.kind, INTRO | BREAK);
        let full = sec.kind == MAIN;
        let r = &mut self.rng;
        let last = (beats - 1) * beat;
        if (!quiet || m & L_KICK != 0) && (full || i % 2 == 0) {
            b.hit(0.0, r.range(0.0, h), CH_KICK, 0, 0.6);
        }
        if full && e >= 0.6 && beats >= 4 {
            b.hit((2 * beat) as f32, r.range(0.0, h), CH_KICK, 0, 0.42);
        }
        if (full && e >= 0.5) || m & (L_HAT | L_OHAT) != 0 {
            for st in (0..bs).step_by(if vb { 1 } else { 2 }) {
                let v = if st % beat == 0 { 0.4 } else { 0.22 };
                b.hit(st as f32, r.range(0.0, h), CH_HAT, HAT_C, v * r.range(0.7, 1.0));
            }
        }
        if (full && (e >= 0.7 || vb)) || m & L_PERC != 0 {
            let span = (self.dr.perc.len() as u32 / bs).max(1);
            let off = (i % span) * bs;
            for st in 0..bs {
                let v = self.dr.perc.get((off + st) as usize).copied().unwrap_or(0.0);
                if v > 0.0 && !(fill == 2 && st >= last) {
                    b.hit(st as f32, r.range(0.0, h), CH_PERC, self.dr.perc_kind, 0.5 * v * r.range(0.8, 1.0));
                }
            }
        }
        if fill == 2 && full {
            for (k, st) in (last..bs).enumerate() {
                let kind = if k % 2 == 0 { TOM_MID } else { TOM_LO };
                b.hit(st as f32, r.range(0.0, h), CH_PERC, kind, 0.22 + 0.25 * k as f32 / beat as f32);
            }
        }
    }

    /// Synthwave's beat in any meter: the kick on the odd beats (one and
    /// three; in three, the one), the gated snare on the even ones (in
    /// three, the last), hats in eighths (16ths when strong or in the B
    /// groups) with an open one at the bar's end, an extra kick and a ghost
    /// snare in the B groups, a rim on the last off-beat; toms or a snare run
    /// closing a group, a crash at a full section's top. The kick and hats
    /// alone in an intro, the hats in a break.
    fn synthwave_beat(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i) = (sec.energy, self.sec_bar);
        let vb = self.var_b();
        let fill = self.fill(sec);
        let full = sec.kind == MAIN;
        let (big, small) = (fill == 2 && full, fill == 1 && full);
        let r = &mut self.rng;
        let last = (beats - 1) * beat;
        let kick = sec.kind != BREAK || m & L_KICK != 0;
        let snare = matches!(sec.kind, MAIN | BUILD | OUTRO) || m & L_SNARE != 0;
        let sixteens = full && (vb || e >= 0.85);
        let hats: &[(u32, f32)] = match (beat, sixteens) {
            (6, false) => &[(0, 0.45), (2, 0.3), (4, 0.35)],
            (6, true) => &[(0, 0.45), (1, 0.2), (2, 0.3), (3, 0.22), (4, 0.35), (5, 0.2)],
            (_, false) => &[(0, 0.5), (2, 0.38)],
            _ => &[(0, 0.45), (1, 0.25), (2, 0.4), (3, 0.25)],
        };
        for k in 0..beats {
            let at = k * beat;
            let back = if beats == 3 { k == 2 } else { (i * beats + k) % 2 == 1 };
            let on = if beats == 3 { k == 0 } else { !back };
            if kick && on && !(big && at >= last) {
                b.hit(at as f32, 0.0, CH_KICK, 0, if k == 0 { 1.0 } else { 0.9 });
            }
            if snare && back && !(big && at >= last) {
                b.hit(at as f32, 0.0, CH_SNARE, 0, 0.95);
            }
            for &(sd, v) in hats {
                b.hit((at + sd) as f32, 0.0, CH_HAT, HAT_C, v * r.range(0.85, 1.0));
            }
        }
        if full && vb {
            b.hit((last - beat / 2) as f32, 0.0, CH_KICK, 0, 0.75);
            if !big {
                b.hit((bs - 1) as f32, 0.0, CH_SNARE, 1, 0.22);
            }
        }
        if full && e >= 0.8 {
            b.hit((last + beat / 2) as f32, 0.0, CH_PERC, RIM, 0.5);
            if !small {
                b.hit((bs - 2) as f32, 0.0, CH_HAT, HAT_O, 0.45);
            }
        }
        if big {
            if r.chance(0.6) {
                let subs: [u32; 4] = if beat == 6 { [0, 2, 3, 5] } else { [0, 1, 2, 3] };
                for (st, kind) in subs.iter().zip([TOM_HI, TOM_HI, TOM_MID, TOM_LO]) {
                    b.hit((last + st) as f32, 0.0, CH_PERC, kind, 0.85);
                }
            } else {
                for st in last..bs {
                    b.hit(st as f32, 0.0, CH_SNARE, 1, 0.5 + 0.4 * (st - last) as f32 / beat as f32);
                }
            }
        } else if small {
            b.hit((bs - 1) as f32, 0.0, CH_SNARE, 1, 0.35);
            b.hit((bs - 2) as f32, 0.0, CH_HAT, HAT_O, 0.4);
        }
        if full && i % 8 == 0 {
            b.hit(0.0, 0.0, CH_CYM, 0, if i == 0 { 0.75 } else { 0.5 });
        }
    }

    /// Polka's beat in any meter: oom on the beat (the bass drum), pah off it
    /// (the snare on the off-eighth; in a compound meter the second and third
    /// eighths; in three, oom-pah-pah), the tambourine with the pahs when it
    /// is strong (or the writer has hats); a roll into each new section, a
    /// crash at a full one's top. The ooms alone in an intro, the pahs alone
    /// in a break.
    fn polka_beat(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i, h) = (sec.energy, self.sec_bar, self.human);
        let fill = self.fill(sec);
        let full = sec.kind == MAIN;
        let waltz = beats == 3 && beat == 4;
        let r = &mut self.rng;
        let last = (beats - 1) * beat;
        let roll = fill == 2 && (full || sec.kind == BUILD) && r.chance(0.75);
        if sec.kind != BREAK || m & L_KICK != 0 {
            // light, under the tuba's oom (as a polka band's drummer plays
            // it, the one a little heavier): a loud one on every beat reads
            // as a dance track's four on the floor
            for k in 0..beats {
                if !(waltz && k > 0) {
                    let v = if k == 0 { 0.2 } else { 0.14 } + 0.06 * e;
                    b.hit((k * beat) as f32, r.range(0.0, h), CH_KICK, 0, v);
                }
            }
        }
        let pah = sec.kind != INTRO || m & L_SNARE != 0;
        let tambourine = (self.dr.tambourine && e > 0.75 && full) || m & (L_HAT | L_OHAT) != 0;
        let quiet = if sec.kind == BREAK { 0.6 } else { 1.0 };
        for k in 0..beats {
            let at = k * beat;
            let pahs: &[u32] = match (beat, waltz) {
                (6, _) => &[2, 4],
                (_, true) if k == 0 => &[],
                (_, true) => &[0],
                _ => &[2],
            };
            for &p in pahs {
                let st = at + p;
                if roll && st >= last {
                    continue;
                }
                if pah {
                    b.hit(st as f32, r.range(0.0, h), CH_SNARE, 0, (0.35 + 0.35 * e) * quiet);
                }
                if tambourine {
                    b.hit(st as f32, r.range(0.0, h), CH_HAT, HAT_C, 0.4);
                }
            }
        }
        if roll {
            for k in 0..2 * beat {
                b.hit(last as f32 + 0.5 * k as f32, 0.0, CH_SNARE, 1, 0.3 + 0.55 * k as f32 / (2 * beat) as f32);
            }
        }
        if full && i == 0 {
            b.hit(0.0, 0.0, CH_CYM, 0, 0.6 + 0.2 * e);
        }
    }

    /// Tavern's beat in any meter, a bodhran's: the frame drum's low stroke on
    /// the beat and lighter ones between (three to a beat in a compound
    /// meter; one a beat in three), a ghost in the B groups, a shaker off the
    /// beat once it is under way, bones in eighths when it is strong, claps
    /// at its height; loosely timed. The drum alone on the one in an intro,
    /// softly in a break.
    fn tavern_drums(&mut self, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, h) = (sec.energy, self.human);
        let vb = self.var_b();
        let waltz = beats == 3 && beat == 4;
        let r = &mut self.rng;
        if sec.kind == INTRO && m & L_KICK == 0 {
            b.hit(0.0, r.range(0.0, h), CH_KICK, 0, 0.7);
            return;
        }
        let quiet = if sec.kind == BREAK && m & L_KICK == 0 { 0.6 } else { 1.0 };
        for k in 0..beats {
            let at = (k * beat) as f32;
            let v = quiet * if k == 0 { 0.9 } else { 0.72 };
            if beat == 6 {
                b.hit(at, r.range(0.0, h), CH_KICK, 0, v);
                b.hit(at + 2.0, r.range(0.0, h), CH_KICK, 1, 0.42 * quiet);
                b.hit(at + 4.0, r.range(0.0, h), CH_KICK, 1, 0.5 * quiet);
                if vb && r.chance(0.35) {
                    b.hit(at + 3.0, r.range(0.0, h), CH_KICK, 1, 0.3 * quiet);
                }
            } else if waltz {
                b.hit(at, r.range(0.0, h), CH_KICK, if k == 0 { 0 } else { 1 }, v);
            } else {
                let strong = k % 2 == 0;
                b.hit(at, r.range(0.0, h), CH_KICK, if strong { 0 } else { 1 }, if strong { v } else { 0.6 * quiet });
                b.hit(at + 2.0, r.range(0.0, h), CH_KICK, 1, 0.4 * quiet);
                if vb && r.chance(0.3) {
                    b.hit(at + 3.0, r.range(0.0, h), CH_KICK, 1, 0.28 * quiet);
                }
            }
        }
        if (sec.kind != BREAK && e >= 0.6) || m & (L_HAT | L_OHAT) != 0 {
            for k in 0..beats {
                let at = (k * beat) as f32;
                b.hit(at + 2.0, r.range(0.0, h), CH_HAT, HAT_C, 0.35);
                if beat == 6 {
                    b.hit(at + 4.0, r.range(0.0, h), CH_HAT, HAT_C, 0.3);
                }
                if k % 2 == 1 {
                    b.hit(at, r.range(0.0, h), CH_HAT, HAT_O, 0.45);
                }
            }
        }
        if (sec.kind == MAIN && e >= 0.75) || m & L_PERC != 0 {
            for st in (0..bs).step_by(2) {
                let on_beat = st % beat == 0;
                if on_beat || r.chance(0.7) {
                    b.hit(st as f32, r.range(0.0, h), CH_PERC, 0, if on_beat { 0.55 } else { 0.32 });
                }
            }
        }
        if sec.kind == MAIN && e >= 0.9 {
            for k in 1..beats {
                if beat == 6 || k % 2 == 1 {
                    b.hit((k * beat) as f32, r.range(0.0, h), CH_SNARE, 0, 0.6);
                }
            }
        }
    }

    /// Techno's beat in any meter: the kick on every beat, claps on every
    /// other, hats in 16ths with an open one between the beats, the
    /// percussion line, all busier in the B groups; a clap run closing a
    /// group, a roll into a full section, a crash at its top, a riser over
    /// the bars before it, the kick's rumble when everything plays, and the
    /// bass's and chords' filters sweeping as acid's do.
    fn techno_beat(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i) = (sec.energy, self.sec_bar);
        let left = sec.bars - i;
        let vb = self.var_b();
        let fill = self.fill(sec);
        let next_main = self.plan.get(self.sec + 1).is_some_and(|x| x.kind == MAIN);
        let full = sec.kind == MAIN;
        self.phase = (self.phase + 1.0 / self.period).fract();
        let sweep = sin01(self.phase);
        s.ch[CH_BASS].cut = (1.2 * sweep - 0.3 + 0.5 * self.walk[0]).exp2();
        s.ch[CH_KEYS].cut = (0.6 * self.walk[2] + 0.4 * sweep).exp2();
        s.ch[CH_KICK].rev2 = if full && e >= 0.85 { 0.6 } else { 0.0 };
        let rolling = next_main && !full && left <= 2;
        let big = fill == 2 && full;
        let r = &mut self.rng;
        let drop = big && r.chance(0.35);
        // the last beat's first step
        let last = (beats - 1) * beat;
        let hats: &[f32] = match (beat, vb) {
            (6, _) => &[0.3, 0.18, 0.75, 0.2, 0.55, 0.2],
            (_, false) => &[0.3, 0.2, 0.8, 0.22],
            _ => &[0.32, 0.26, 0.8, 0.28],
        };
        for k in 0..beats {
            let at = k * beat;
            if (sec.kind != BREAK || m & L_KICK != 0) && !(drop && at >= last) {
                b.hit(at as f32, 0.0, CH_KICK, 0, if k == 0 { 1.0 } else { 0.9 });
            }
            let claps = full || sec.kind == BUILD || m & L_SNARE != 0;
            if claps && (i * beats + k) % 2 == 1 && !rolling && !(big && at >= last) {
                b.hit(at as f32, 0.0, CH_SNARE, 0, 0.9);
            }
            if sec.kind != BREAK || vb || m & (L_HAT | L_OHAT) != 0 {
                for (sub, &v) in hats.iter().enumerate() {
                    let main = sub == 2 || (beat == 6 && sub == 4);
                    if main || vb || r.chance(0.15 + 0.75 * e) {
                        b.hit((at + sub as u32) as f32, 0.0, CH_HAT, HAT_C, v * r.range(0.8, 1.0));
                    }
                }
            }
            if full && e >= 0.8 && !(fill == 1 && k + 1 == beats) {
                b.hit((at + if beat == 6 { 3 } else { 2 }) as f32, 0.0, CH_HAT, HAT_O, 0.5);
            }
        }
        if (full && (e >= 0.85 || vb)) || m & L_PERC != 0 {
            let span = (self.dr.perc.len() as u32 / bs).max(1);
            let off = (i % span) * bs;
            for st in 0..bs {
                let v = self.dr.perc.get((off + st) as usize).copied().unwrap_or(0.0);
                if v > 0.0 {
                    b.hit(st as f32, 0.0, CH_PERC, self.dr.perc_kind, v * r.range(0.8, 1.0));
                }
            }
        }
        if big {
            for st in last..bs {
                b.hit(st as f32, 0.0, CH_SNARE, 1, 0.3 + 0.5 * (st - last) as f32 / beat as f32);
            }
        } else if fill == 1 && full {
            if r.chance(0.5) {
                for (k, st) in (bs - 3..bs).enumerate() {
                    b.hit(st as f32, 0.0, CH_SNARE, 1, 0.25 + 0.1 * k as f32);
                }
            } else {
                b.hit((bs - 1) as f32, 0.0, CH_HAT, HAT_O, 0.5);
            }
        }
        if rolling {
            // into the drop: eighths, then 16ths, louder as they go
            let div = if left == 2 { 2 } else { 1 };
            for st in (0..bs).step_by(div) {
                let x = ((2 - left) * bs + st) as f32 / (2 * bs) as f32;
                b.hit(st as f32, 0.0, CH_SNARE, 1, 0.25 + 0.65 * x);
            }
        }
        if full && i % 8 == 0 {
            b.hit(0.0, 0.0, CH_CYM, 0, if i == 0 { 0.8 } else { 0.55 });
        }
        if next_main && !full && left == sec.bars.min(4) {
            b.ev.push((b.at(0.0, 0.0), Ev::Riser { secs: b.secs((bs * left) as f32), vel: 0.45 }));
        }
    }

    /// Lo-fi's beat in any meter: the boom-bap kick (its A and B patterns,
    /// over two bars of a two-beat meter), the snare on every other beat (in
    /// three, the last) with ghosts before it in the B groups, eighths of
    /// hats with 16ths among them in the B groups, a shaker when everything
    /// plays; the drums out for the last beat or a pickup closing a group.
    /// No drums in an intro, only the hats in a break.
    fn lofi_beat(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let (e, i, h) = (sec.energy, self.sec_bar, self.human);
        let vb = self.var_b();
        let fill = self.fill(sec);
        s.ch[CH_KEYS].cut = (0.5 * self.walk[0]).exp2();
        if sec.kind == INTRO && m & (L_KICK | L_SNARE | L_HAT | L_OHAT | L_PERC) == 0 {
            return;
        }
        let r = &mut self.rng;
        let gap = fill == 2 && r.chance(0.5);
        let last = (beats - 1) * beat;
        let drums = matches!(sec.kind, MAIN | OUTRO | BUILD) || m & L_KICK != 0;
        // a 16th of a quarter to a step of this beat
        let sub = |q: u32| if beat == 6 { [0, 2, 4, 5][q as usize] } else { q };
        if drums {
            let span = if beats == 2 { 2 } else { 1 };
            for &p in &self.dr.kicks[vb as usize] {
                let (q, s16) = (p as u32 / 4, p as u32 % 4);
                let st = (q % beats) * beat + sub(s16);
                if q / beats == i % span && !(fill > 0 && st >= last && p != 0) {
                    let v = if p == 0 { 1.0 } else { 0.8 };
                    b.hit(st as f32, r.range(0.0, h * 0.3), CH_KICK, 0, v * r.range(0.9, 1.0));
                }
            }
        }
        if (drums && (e >= 0.6 || sec.kind != MAIN)) || m & L_SNARE != 0 {
            let backs: &[u32] = match beats {
                3 => &[2],
                4 => &[1, 3],
                _ => &[1],
            };
            for &k in backs.iter().filter(|&&k| k < beats) {
                let at = k * beat;
                if !(gap && at >= last) {
                    let v = 0.88 * r.range(0.85, 1.0);
                    b.hit(at as f32, r.range(0.004, h + 0.004), CH_SNARE, self.dr.snare_kind, v);
                }
                if vb {
                    b.hit((at - 1) as f32, r.range(0.0, h), CH_SNARE, 0, r.range(0.14, 0.22));
                }
            }
            if fill == 1 || (fill == 2 && !gap) {
                for (k, st) in (bs - 3..bs).enumerate() {
                    b.hit(st as f32, r.range(0.0, h), CH_SNARE, 0, 0.14 + 0.06 * k as f32);
                }
            }
        }
        let hats: &[(u32, f32)] = match (beat, vb) {
            (6, false) => &[(0, 0.5), (2, 0.3), (4, 0.4)],
            (6, true) => &[(0, 0.5), (2, 0.3), (3, 0.2), (4, 0.4), (5, 0.22)],
            (_, false) => &[(0, 0.55), (2, 0.4)],
            _ => &[(0, 0.5), (1, 0.22), (2, 0.38), (3, 0.26)],
        };
        for k in 0..beats {
            for &(sd, v) in hats {
                let st = k * beat + sd;
                if !(gap && st >= last) {
                    b.hit(st as f32, r.range(0.0, h), CH_HAT, HAT_C, v * r.range(0.7, 1.0));
                }
            }
        }
        if vb || gap {
            b.hit((last + beat / 2) as f32, r.range(0.0, h), CH_HAT, HAT_O, 0.4);
        }
        if (sec.kind == MAIN && e >= 0.75) || m & L_PERC != 0 {
            for st in (1..bs).step_by(2) {
                if r.chance(0.8) {
                    b.hit(st as f32, r.range(0.0, h), CH_PERC, SHAKER, 0.3 * r.range(0.6, 1.0));
                }
            }
        }
    }

    // -- mariachi

    /// A mariachi piece: its style (and so its meter and tempo), its strains
    /// (verse, chorus, the contrasting part, the fanfare) with their tunes,
    /// and its form: the fanfare; verses and choruses, AABB or ABAB, the
    /// fanfare's end again between them; the contrasting part; the last
    /// chorus with everyone; the ending. A minute and a half to two and a half.
    fn piece_mariachi(&mut self, s: &mut Synth) {
        let center = self.rng.pick(&[67, 69, 70, 72]);
        let tonic = self.tonic_near(center);
        let minor = self.mode != IONIAN;
        let mode = if minor { MARIACHI_MINOR } else { IONIAN };
        self.mode = mode;
        let r = &mut self.rng;
        let style = r.weighted(&[3.0, 2.0, 2.0, 2.0, 2.0]) as u8;
        let (bs, beat, bpm, meter) = match style {
            MARIACHI_SON => (12u32, 6u32, r.range(108.0, 132.0), "6/8 son jalisciense"),
            MARIACHI_HUAPANGO => (12, 6, r.range(88.0, 108.0), "6/8 huapango"),
            MARIACHI_VALS => (12, 4, r.range(115.0, 145.0), "3/4 ranchera valseada"),
            MARIACHI_POLKA => (8, 4, r.range(125.0, 145.0), "2/4 ranchera polkeada"),
            _ => (16, 4, r.range(70.0, 88.0), "4/4 bolero ranchero"),
        };
        self.bpm = bpm as f64;
        self.swing = 0.0;
        self.human = 0.008;
        // the son's bars in 3/4 against its 6/8: alternating (the
        // sesquialtera), two and two, or the cadence's alone; a huapango's
        // cadences now and then
        let hemi: u8 = match style {
            MARIACHI_SON => r.pick(&[0b1010, 0b1010, 0b1000, 0b1100]),
            MARIACHI_HUAPANGO if r.chance(0.5) => 0b1000,
            _ => 0,
        };
        let bar_s = bs as f64 / beat as f64 * 60.0 / self.bpm;
        // strains of sixteen bars, eight for the bolero's long ones
        let lb: usize = if bar_s < 1.8 { 16 } else { 8 };
        let lc = if lb == 16 && r.chance(0.4) { 8 } else { lb };
        let lf = lb / 2;
        let (pa, pb, pc, pf) = if minor {
            (MARIACHI_MIN_A, MARIACHI_MIN_B, MARIACHI_MIN_C, MARIACHI_FANFARE_MIN)
        } else {
            (MARIACHI_MAJ_A, MARIACHI_MAJ_B, MARIACHI_MAJ_C, MARIACHI_FANFARE)
        };
        let dom = Harm { root: 7, q: Q_DOM7, inv: 0 };
        let polkeada = style == MARIACHI_POLKA;
        // a strain's chords: a plan, or two (the first closing on the
        // dominant); a polkeada's a chord a bar
        let chords_of = |r: &mut Rng, pool: &[&str], bars: usize| {
            let mut v = halves(r.pick(pool));
            if bars == 16 {
                let n = v.len();
                v[n - 2] = dom;
                v[n - 1] = dom;
                v.extend(halves(r.pick(pool)));
            }
            if polkeada {
                for k in (0..v.len()).step_by(2) {
                    v[k + 1] = v[k];
                }
            }
            v
        };
        let a = chords_of(r, pa, lb);
        let mut bc = chords_of(r, pb, lb);
        for _ in 0..4 {
            if bc != a {
                break;
            }
            bc = chords_of(r, pb, lb);
        }
        let c = chords_of(r, pc, lc);
        let mut f = halves(r.pick(pf));
        if lf == 8 {
            f.extend(halves(r.pick(pf)));
        }
        let mut strains = Vec::with_capacity(4);
        for (k, (chords, fanfare)) in [(a, false), (bc, false), (c, false), (f, true)].into_iter().enumerate() {
            let (mel, ans) = if polkeada && !fanfare {
                // the polkeada's tunes are a polka's
                let per_bar: Vec<Harm> = chords.iter().step_by(2).copied().collect();
                let (mut mel, ans) = polka_tune(r, &per_bar, mode, self.opts.varied);
                polka_graces(r, &mut mel, 0.06);
                (mel, ans)
            } else {
                mariachi_tune(r, style, hemi, &chords, bs as u16, beat as u16, mode, fanfare, k == 1, self.opts.varied)
            };
            strains.push(MariachiStrain { chords, mel, ans });
        }
        // the form: (section, its part, how soon it goes when the piece runs long: 0 never)
        let rs = L_KEYS | L_PAD | L_BASS;
        let tunes = L_LEAD | L_ARP;
        let harp = if r.chance(if style == MARIACHI_BOLERO { 1.0 } else { 0.6 }) { L_BELL } else { 0 };
        let zap = if matches!(style, MARIACHI_SON | MARIACHI_HUAPANGO) { L_KICK } else { 0 };
        let claps = match style {
            MARIACHI_SON | MARIACHI_POLKA => L_SNARE,
            MARIACHI_HUAPANGO if r.chance(0.4) => L_SNARE,
            _ => 0,
        };
        let shake = match style {
            MARIACHI_BOLERO => r.pick(&[L_HAT, L_HAT | L_PERC, 0]),
            MARIACHI_VALS if r.chance(0.3) => L_PERC,
            _ => 0,
        };
        let (lb, lc, lf) = (lb as u32, lc as u32, lf as u32);
        let li = lb / 4;
        let mk = |kind: u8, bars: u32, mask: u32, energy: f32| Sec { kind, bars, mask, energy };
        let part = |strain: usize, rep: u32, first: u32, role: u8, dress: usize| MariachiSection {
            strain,
            rep,
            first,
            role,
            dress,
        };
        let intro_role = if r.chance(0.65) { MARIACHI_TRUMPETS } else { MARIACHI_VIOLINS };
        let verse2 = if r.chance(0.35) { MARIACHI_TRADE } else { MARIACHI_VIOLINS };
        let chorus = if r.chance(0.6) { MARIACHI_TRUMPETS } else { MARIACHI_TRADE };
        let bridge = if r.chance(0.7) { MARIACHI_VIOLINS } else { MARIACHI_TRUMPETS };
        let intro = (mk(INTRO, lf, rs | tunes | L_CTR | harp, 0.65), part(3, 0, 0, intro_role, 1), 0u8);
        let a0 = (mk(MAIN, lb, rs | tunes | L_DRONE | harp, 0.6), part(0, 0, 0, MARIACHI_VIOLINS, 0), 0);
        let a1 = (mk(MAIN, lb, rs | tunes | L_CTR | harp, 0.7), part(0, 1, 0, verse2, 0), 4);
        let inter = |rep: u32, drop: u8| {
            (mk(BUILD, li, rs | tunes | L_CTR | harp, 0.8), part(3, rep, lf - li, MARIACHI_TRUMPETS, 1), drop)
        };
        let full = rs | tunes | L_CTR | L_DRONE | harp;
        let b0 = (mk(MAIN, lb, full | zap | (shake & L_HAT), 0.85), part(1, 0, 0, chorus, 1), 0);
        let b1 = (mk(MAIN, lb, full | zap | shake, 0.9), part(1, 1, 0, MARIACHI_TUTTI, 1), 2);
        let cc = (mk(MAIN, lc, full, 0.6), part(2, 0, 0, bridge, 2), 0);
        let b2 = (mk(MAIN, lb, full | zap | claps | shake, 1.0), part(1, 2, 0, MARIACHI_TUTTI, 1), 0);
        let outro = (mk(OUTRO, 2, full | zap | claps, 1.0), part(1, 3, 0, MARIACHI_TUTTI, 1), 0);
        let mut plan = if r.chance(0.55) {
            vec![intro, a0, a1, inter(1, 0), b0, b1, cc, inter(2, 3), b2, outro]
        } else {
            vec![intro, a0, b0, inter(1, 0), a1, b1, cc, b2, outro]
        };
        let secs = |p: &[(Sec, MariachiSection, u8)]| p.iter().map(|x| x.0.bars).sum::<u32>() as f64 * bar_s;
        while secs(&plan) > 150.0 {
            let Some(k) = (0..plan.len()).filter(|&k| plan[k].2 > 0).max_by_key(|&k| plan[k].2) else { break };
            plan.remove(k);
        }
        if secs(&plan) < 90.0 {
            let verse3 = (mk(MAIN, lb, rs | tunes | L_CTR | harp, 0.75), part(0, 2, 0, MARIACHI_TRADE, 0), 0);
            let k = plan.len() - 2;
            plan.insert(k, verse3);
        }
        self.plan = plan.iter().map(|x| x.0).collect();
        // the trumpets an octave down if the tunes climb past their comfort
        let top = strains.iter().flat_map(|s| s.mel.iter().chain(&s.ans)).map(|n| n.pitch).max().unwrap_or(12);
        self.mc = Mariachi {
            bar_steps: bs,
            beat_steps: beat,
            meter,
            style,
            hemi,
            strains,
            map: plan.iter().map(|x| x.1).collect(),
            tonic,
            tr_oct: if tonic + top > 84 { -12 } else { 0 },
            button: r.chance(match style {
                MARIACHI_BOLERO => 0.0,
                MARIACHI_VALS => 0.4,
                _ => 0.6,
            }),
            call: if r.chance(0.4) { lf / 4 } else { 0 },
            ..Mariachi::default()
        };
        sounds_mariachi(r, s);
        // the slow styles' guitarrón (a note or three a bar) louder, its low
        // end as full as the others'
        s.ch[CH_BASS].gain *= match style {
            MARIACHI_VALS => 1.3,
            MARIACHI_BOLERO => 1.25,
            _ => 1.0,
        };
        self.band = band_mariachi(r, s);
        s.dly.target = (self.step_len() * 3.0) as f32;
    }

    /// A mariachi section begins: its tune this time through (on a repeat a
    /// bar figured anew, the answers turned round; ornaments, more each
    /// time), who leads, a third or a sixth under the tune, which mánico.
    fn mariachi_section(&mut self) {
        let sec = self.plan[self.sec];
        let ms = self.mc.map[self.sec];
        let (bs, beat) = (self.mc.bar_steps as u16, self.mc.beat_steps as u16);
        let (style, hemi, mode) = (self.mc.style, self.mc.hemi, self.mode);
        let st = self.mc.strains[ms.strain].clone();
        let r = &mut self.rng;
        let (mut mel, mut ans) = (st.mel, st.ans);
        let bars = (st.chords.len() / 2) as u16;
        if ms.rep > 0 && sec.kind == MAIN && r.chance(0.75) {
            let bar = r.pick(&[1u16, 2, 5, 6]) + if bars > 8 && r.bit_chance() { 8 } else { 0 };
            let prev = mel.iter().filter(|n| n.step / bs < bar).last().map_or(4, |n| n.pitch);
            let chord_at = |s0: u16| st.chords[bar as usize * 2 + (s0 as usize * 2 / bs as usize).min(1)];
            let fig = if style == MARIACHI_POLKA {
                let kind = r.pick(&MID_FIGS);
                polka_figure(r, kind, chord_at(0), mode, prev, None, self.opts.varied)
            } else {
                let hb = (hemi >> (bar % 4)) & 1 == 1;
                let three = hb || (bs == 12 && beat == 4);
                let tpl = r.pick(mariachi_rhythms(style, bs, three, false, false));
                let mut dir = if r.bit_chance() { 1 } else { -1 };
                let leaps = style == MARIACHI_HUAPANGO;
                mariachi_figure(
                    r,
                    tpl,
                    &chord_at,
                    mode,
                    prev,
                    &mut dir,
                    if three { 4 } else { beat },
                    false,
                    None,
                    leaps,
                )
            };
            mel.retain(|n| n.step / bs != bar);
            mel.extend(fig.iter().map(|n| PNote { step: n.step + bar * bs, ..*n }));
            mel.sort_by_key(|n| n.step);
        }
        if ms.rep % 2 == 1 {
            // each bar's answer turned round (a run up now runs down)
            let mut k = 0;
            while k < ans.len() {
                let bar = ans[k].step / bs;
                let end = (k..ans.len()).find(|&j| ans[j].step / bs != bar).unwrap_or(ans.len());
                let pitches: Vec<i32> = ans[k..end].iter().map(|n| n.pitch).rev().collect();
                for (n, p) in ans[k..end].iter_mut().zip(pitches) {
                    n.pitch = p;
                }
                k = end;
            }
        }
        mariachi_ornaments(r, &mut mel, style, 0.06 + 0.05 * ms.rep.min(3) as f32);
        self.mc.role = ms.role;
        self.mc.harm = if sec.mask & L_CTR != 0 { r.pick(&[2, 2, 5]) } else { 0 };
        self.mc.alt = r.bit_chance();
        self.mc.mel = mel;
        self.mc.ans = ans;
        self.mc.sus_v.clear();
    }

    /// A bar of mariachi: the vihuela's and guitar's mánico, the
    /// guitarrón's roots and fifths (walking into a new chord at a phrase's
    /// end), the harp, the tune (violins or trumpets leading, a third or a
    /// sixth under it, the other section answering), the second violins
    /// holding the harmony, the zapateado, palmas, maracas or guiro where
    /// asked; at the end, the closing figure and the last chord.
    fn mariachi(&mut self, s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let ms = self.mc.map[self.sec];
        let i = self.sec_bar;
        let last = i + 1 == sec.bars;
        let minor = MODES[self.mode][2] == 3;
        let home = Harm { root: 0, q: if minor { Q_MIN } else { Q_MAJ }, inv: 0 };
        let dom = Harm { root: 7, q: Q_DOM7, inv: 0 };
        let (chords, next, bi, hold) = {
            let ch = &self.mc.strains[ms.strain].chords;
            let nb = (ch.len() / 2) as u32;
            let bi = (i + ms.first) % nb;
            let at = |k: u32| ch[(k % (2 * nb)) as usize];
            let chords = match sec.kind {
                OUTRO if i == 0 => [dom, dom],
                OUTRO => [home, home],
                _ => [at(2 * bi), at(2 * bi + 1)],
            };
            let next = if sec.kind == OUTRO {
                home
            } else if !last {
                at(2 * bi + 2)
            } else {
                match self.mc.map.get(self.sec + 1) {
                    Some(n) if self.plan[self.sec + 1].kind != OUTRO => {
                        self.mc.strains[n.strain].chords[2 * n.first as usize]
                    }
                    Some(_) => dom,
                    None => home,
                }
            };
            // how many half bars each of the bar's chords is held from here
            // (0: held over from before)
            let hold = [0u32, 1].map(|hh| {
                let k = 2 * bi + hh;
                if !((i == 0 && hh == 0) || at(k + 2 * nb - 1) != at(k)) {
                    return 0;
                }
                let left = 2 * (sec.bars - i) - hh;
                let mut n = 1;
                while n < 8 && n < left && at(k + n) == at(k) {
                    n += 1;
                }
                n
            });
            (chords, next, bi, hold)
        };
        self.mc.mask = [chords[0].mask(self.root), chords[1].mask(self.root)];
        let hemi = (self.mc.hemi >> (bi % 4)) & 1 == 1;
        if sec.kind == OUTRO && last {
            self.mariachi_ending(s, b, m, home);
            return;
        }
        let vb = self.var_b();
        let alt = self.mc.alt != vb;
        let strength = 0.85 + 0.15 * sec.energy;
        // the fanfare's call, alone, before the band comes in
        let m = if sec.kind == INTRO && i < self.mc.call { m & !(L_KEYS | L_PAD | L_BASS | L_BELL) } else { m };
        if m & L_KEYS != 0 {
            self.mariachi_strums(s, b, CH_KEYS, chords, hemi, alt, last && sec.kind != OUTRO, strength);
        }
        if m & L_PAD != 0 {
            self.mariachi_strums(s, b, CH_PAD, chords, hemi, alt, false, strength);
        }
        if m & L_BASS != 0 {
            let walk = last || bi % 4 == 3 || sec.kind == OUTRO;
            self.mariachi_bass(b, chords, next, hemi, vb, walk, hold[0] == 0);
        }
        if m & L_BELL != 0 {
            // a bolero's requinto runs from an eighth after the tune's last
            // note in the bar, where it holds and nothing answers it
            let bs = self.mc.bar_steps;
            let run = if self.mc.style == MARIACHI_BOLERO && sec.kind != OUTRO {
                let notes = self.mc.mel.iter().chain(&self.mc.ans);
                let last = notes.filter(|n| n.step as u32 / bs == bi).map(|n| n.step as u32 % bs).max();
                last.map_or(bs / 2, |l| (l / 2 + 1) * 2)
            } else {
                bs
            };
            self.mariachi_harp(b, chords, hemi, vb, run);
        }
        if sec.kind == OUTRO {
            self.mariachi_closing(s, b, m, dom);
        } else {
            self.mariachi_lines(s, b, sec, m, chords, bi, hold);
        }
        let fill = if matches!(sec.kind, MAIN | BUILD) { self.fill(sec) } else { 0 };
        self.mariachi_hits(b, m & (L_KICK | L_SNARE | L_HAT | L_PERC), hemi, fill, sec.energy, 1.0);
    }

    /// The vihuela's chord (its five strings within A3-E5, any inversion) or
    /// the guitar's (from the root on its low strings up, six at most).
    fn mariachi_voicing(&self, c: Harm, guitar: bool) -> Vec<i32> {
        let pcs = self.pcs(c);
        if guitar {
            let lo = 40 + (self.root + c.root - 40).rem_euclid(12);
            let mut v = in_range(&pcs, lo, lo + 19);
            v.truncate(6);
            v
        } else {
            let mut v = in_range(&pcs, 57, 76);
            let n = v.len();
            if n > 5 {
                v.drain(..n - 5);
            }
            v
        }
    }

    /// A stroke on `ch` across voicing `v` (low to high), ringing `len` steps.
    fn mariachi_stroke(&mut self, b: &mut Bar, ch: usize, st: f32, v: &[i32], len: f32, vel: f32, kind: u8) {
        let r = &mut self.rng;
        let late = r.range(0.0, self.human);
        let gap = if ch == CH_KEYS { 0.005 } else { 0.009 } * r.range(0.8, 1.25);
        match kind {
            MARIACHI_UP => {
                for (k, &p) in v.iter().rev().take(3).enumerate() {
                    b.note(st, late + gap * k as f32, ch, p, vel * r.range(0.85, 1.0), len, false);
                }
            }
            MARIACHI_CHOP => {
                for (k, &p) in v.iter().enumerate() {
                    b.note(st, late + 0.3 * gap * k as f32, ch, p, vel * 0.8, 0.3, false);
                }
            }
            MARIACHI_RASGUEO => {
                // down, down, up in a 16th, the last left ringing
                let third = b.secs(1.0) / 3.0;
                for j in 0..3 {
                    let t = late + third * j as f32;
                    for k in 0..v.len() {
                        let p = if j == 2 { v[v.len() - 1 - k] } else { v[k] };
                        let start = t + 0.6 * gap * k as f32;
                        // Each sweep releases before the next. The last
                        // one rings only to the change on the downbeat.
                        let gate = if self.opts.varied {
                            let end = if j == 2 { b.secs(len) } else { t + third };
                            ((end - start) / b.secs(1.0)).max(0.05)
                        } else if j == 2 {
                            len
                        } else {
                            0.35
                        };
                        b.note(st, start, ch, p, vel * if j == 0 { 0.8 } else { 1.0 }, gate, false);
                    }
                }
            }
            _ => {
                // the guitar's down strokes weighted to its bass strings (the
                // thumb on the lowest)
                let w: &[f32] = if ch == CH_PAD { &[1.6, 1.25, 1.0, 0.8, 0.8, 0.8] } else { &[1.0] };
                for (k, &p) in v.iter().enumerate() {
                    let t = w[k.min(w.len() - 1)];
                    b.note(st, late + gap * k as f32, ch, p, vel * t * r.range(0.88, 1.0), len, false);
                }
            }
        }
    }

    /// A bar of a strummed part (the vihuela on CH_KEYS, the guitar on
    /// CH_PAD) in the style's mánico, its last stroke a rasgueo when
    /// `rasgueo`; held chords where the instrument at hand cannot be
    /// strummed (a mix's pad, its attack slow).
    fn mariachi_strums(
        &mut self,
        s: &Synth,
        b: &mut Bar,
        ch: usize,
        chords: [Harm; 2],
        hemi: bool,
        alt: bool,
        rasgueo: bool,
        vel: f32,
    ) {
        let bs = self.mc.bar_steps as f32;
        let guitar = ch == CH_PAD;
        let v = [self.mariachi_voicing(chords[0], guitar), self.mariachi_voicing(chords[1], guitar)];
        if s.ch[ch].patch.a > 0.08 {
            let two = chords[1] != chords[0];
            for (hh, vv) in v.iter().enumerate().take(if two { 2 } else { 1 }) {
                for &n in vv {
                    b.note(hh as f32 * bs / 2.0, 0.0, ch, n, 0.45 * vel, if two { bs / 2.0 } else { bs }, false);
                }
            }
            return;
        }
        let pat = mariachi_manico(self.mc.style, hemi, guitar, alt);
        for (k, &(st, kind, v0)) in pat.iter().enumerate() {
            let st = st as f32;
            let end = pat.get(k + 1).map_or(bs, |x| x.0 as f32);
            let kind = if rasgueo && k + 1 == pat.len() { MARIACHI_RASGUEO } else { kind };
            let half = (st * 2.0 >= bs) as usize;
            self.mariachi_stroke(b, ch, st, &v[half], end - st, v0 * vel, kind);
        }
    }

    /// The guitarrón: roots and fifths where the style puts them (the root
    /// often doubled an octave up, plucked hard), the second chord's root
    /// where it changes; walking by step into the next chord when `walk` and
    /// it moves. A waltz's bar on a chord held over plays its fifth.
    fn mariachi_bass(
        &mut self,
        b: &mut Bar,
        chords: [Harm; 2],
        next: Harm,
        hemi: bool,
        vb: bool,
        walk: bool,
        held: bool,
    ) {
        let (bs, style) = (self.mc.bar_steps, self.mc.style);
        // roots in the octave up from C2 (fundamentals of 65-125 Hz), the
        // octave above them doubling
        let lo = MARIACHI_BASS_LO;
        let root = |c: Harm| lo + (self.root + c.bass() - lo).rem_euclid(12);
        let fifth = |c: Harm| {
            let r0 = root(c);
            let f = r0 - 7 + (self.root + c.root + 7 - (r0 - 7)).rem_euclid(12);
            if f < lo { f + 12 } else { f }
        };
        let (rn, roots, fifths) =
            (root(next), [root(chords[0]), root(chords[1])], [fifth(chords[0]), fifth(chords[1])]);
        let scale = |p: i32| MODES[self.mode].contains(&(p - self.root).rem_euclid(12));
        // (16th, the fifth rather than the root)
        let pat: &[(u32, bool)] = match style {
            MARIACHI_SON | MARIACHI_HUAPANGO if hemi => &[(0, false), (4, true), (8, false)],
            MARIACHI_SON | MARIACHI_HUAPANGO => &[(0, false), (6, true)],
            MARIACHI_VALS if held => &[(0, true)],
            MARIACHI_VALS => &[(0, false)],
            MARIACHI_POLKA => &[(0, false), (4, true)],
            _ if vb => &[(0, false), (6, true), (8, true)],
            _ => &[(0, false), (8, true), (12, true)],
        };
        let mut notes: Vec<(u32, i32, f32)> = Vec::with_capacity(6);
        let mut second = false;
        for &(st, fifth_) in pat {
            let hh = (st * 2 >= bs) as usize;
            let changed = hh == 1 && chords[1] != chords[0] && !second;
            second |= hh == 1;
            let p = if changed || !fifth_ { roots[hh] } else { fifths[hh] };
            notes.push((st, p, if st == 0 { 0.95 } else { 0.8 }));
        }
        let cur = notes.last().map_or(roots[1], |n| n.1);
        if walk && rn != cur {
            // two steps of the scale into the next root, from below or above;
            // a waltz's on its second and third beats
            let wa = if style == MARIACHI_VALS { 4 } else { bs - 4 };
            let q = if style == MARIACHI_VALS { 4 } else { 2 };
            notes.retain(|n| n.0 < wa || n.0 == 0);
            // (into a root near the bottom from above: the guitarrón's
            // lowest string is A1)
            let up = rn >= cur && rn - 4 >= 33;
            let path: Vec<i32> = if up {
                (rn - 4..rn).rev().filter(|&p| scale(p)).take(2).collect()
            } else {
                (rn + 1..rn + 5).filter(|&p| scale(p)).take(2).collect()
            };
            for (k, &p) in path.iter().rev().enumerate() {
                notes.push((wa + q * k as u32, p, 0.75));
            }
        }
        let octave = self.rng.chance(match style {
            MARIACHI_BOLERO => 0.25,
            MARIACHI_VALS => 0.4,
            _ => 0.55,
        });
        for (k, &(st, p, v)) in notes.iter().enumerate() {
            let end = notes.get(k + 1).map_or(bs, |n| n.0);
            let len = (end - st) as f32 * 0.92;
            let j = self.rng.range(0.0, self.human * 0.5);
            b.note(st as f32, j, CH_BASS, p, v, len, false);
            if st == 0 && octave {
                b.note(0.0, j + 0.004, CH_BASS, p + 12, 0.7 * v, len, false);
            }
        }
    }

    /// The harp: its bass (the root, low) on the bar's accents, the chord's
    /// tones climbing in eighths between (a bolero's in 16ths), falling in
    /// the B groups. From 16th `run` on, a run instead (the requinto's, where
    /// the tune holds): down the chord-scale in 16th triplets into the next
    /// bar, up in the B groups.
    fn mariachi_harp(&mut self, b: &mut Bar, chords: [Harm; 2], hemi: bool, vb: bool, run: u32) {
        let (bs, beat, style) = (self.mc.bar_steps, self.mc.beat_steps, self.mc.style);
        let acc = if hemi { 4 } else { beat };
        let q = if style == MARIACHI_BOLERO { 1 } else { 2 };
        let lo = self.tonic_near(48) - 5;
        let tones = [self.arp_tones(chords[0], 55), self.arp_tones(chords[1], 55)];
        let roots = chords.map(|c| lo + (self.root + c.bass() - lo).rem_euclid(12));
        let down = vb;
        if run < bs {
            let sc = chord_scale(self.mode, chords[1]);
            let mut v: Vec<i32> = in_range(&sc, 62 - self.root, 86 - self.root).iter().map(|p| p + self.root).collect();
            let n = ((bs - run) * 3 / 2) as usize;
            v.drain(..v.len().saturating_sub(n));
            if !vb {
                v.reverse();
            }
            for (k, &p) in v.iter().enumerate() {
                let st = run as f32 + k as f32 * 2.0 / 3.0;
                let j = self.rng.range(0.0, self.human * 0.5);
                b.note(st, j, CH_BELL, p, if k % 3 == 0 { 0.55 } else { 0.47 }, 1.5, false);
            }
        }
        let mut k = 0;
        for st in (0..run.min(bs)).step_by(q as usize) {
            let hh = (st * 2 >= bs) as usize;
            let j = self.rng.range(0.0, self.human);
            if st == 0 || (st * 2 == bs && st % acc == 0) {
                b.note(st as f32, j, CH_BELL, roots[hh], 0.6, (2 * acc) as f32, false);
            } else {
                let t = &tones[hh];
                let n = if down { t[t.len() - 1 - k % t.len()] } else { t[k % t.len()] };
                let v = if st % acc == 0 { 0.55 } else { 0.45 };
                b.note(st as f32, j, CH_BELL, n, v, (3 * q) as f32, false);
                k += 1;
            }
        }
    }

    /// The bar's tune and what goes with it: the leading section (violins or
    /// trumpets; trading two-bar phrases; or everyone, the violins an octave
    /// above the trumpets), a third or a sixth under it (the second trumpet,
    /// or the second violins), the other section's answers (the trumpets'
    /// in thirds), the second violins holding the chords' thirds and
    /// sevenths where they do not play under the tune.
    fn mariachi_lines(&mut self, s: &Synth, b: &mut Bar, sec: Sec, m: u32, chords: [Harm; 2], bi: u32, hold: [u32; 2]) {
        let bs = self.mc.bar_steps;
        let (tune, tro, role, harm, mode) = (self.mc.tonic, self.mc.tr_oct, self.mc.role, self.mc.harm, self.mode);
        let pick = |v: &[PNote]| -> Vec<PNote> {
            v.iter()
                .filter(|n| n.step as u32 / bs == bi)
                .map(|n| PNote { step: (n.step as u32 % bs) as u16, ..*n })
                .collect()
        };
        let mel = pick(&self.mc.mel);
        let mut ans = pick(&self.mc.ans);
        if self.opts.varied
            && let Some(call) = mel.last()
        {
            // Leave the attack of the last note clear even when the
            // repeat has a newly written call.
            ans.retain(|n| n.step >= call.step + 2);
            // Answers were written against the end of the bar, but the
            // first notes can sound before a mid-bar change.
            if chords[0] != chords[1] {
                ans = phrasing::refit(
                    &ans,
                    |n| (chords[1], chords[(n.step as u32 * 2 / bs) as usize]),
                    mode,
                    MARIACHI_LO - 7,
                    MARIACHI_HI - 5,
                    true,
                );
            }
        }
        let trumpets = match role {
            MARIACHI_VIOLINS => false,
            MARIACHI_TRADE => (bi / 2) % 2 == 1,
            _ => true,
        };
        let tutti = role == MARIACHI_TUTTI;
        let (lead, other) = if trumpets { (CH_ARP, CH_LEAD) } else { (CH_LEAD, CH_ARP) };
        let plays = |ch: usize| m & if ch == CH_ARP { L_ARP } else { L_LEAD } != 0;
        let oct = |ch: usize| if ch == CH_ARP { tro } else { 0 };
        let legato = |ch: usize| if ch == CH_ARP { 0.85 } else { 0.95 };
        let chord_at = |st: u16| chords[(st as u32 * 2 / bs).min(1) as usize];
        // Lean into the third bar of the phrase and ease off for the answer.
        let arc = if self.opts.varied { [0.97, 1.0, 1.06, 0.93][bi as usize % 4] } else { 1.0 };
        let vel = (0.72 + 0.25 * sec.energy) * arc;
        // a drone at hand (a mix's, its attack slow) cannot follow a tune: it holds
        let second = if trumpets { CH_ARP } else { CH_DRONE };
        let under = harm > 0 && m & L_CTR != 0 && (trumpets || s.ch[CH_DRONE].patch.a <= 0.08);
        if plays(lead) {
            for n in &mel {
                let h = chord_at(n.step);
                self.mariachi_note(s, b, lead, n, tune + oct(lead) + n.pitch, n.vel * vel, legato(lead), h, false);
                if under {
                    // a sixth below too low for the second trumpet: a third above
                    let lower = mariachi_below(mode, h, n.pitch, harm);
                    let lower = if self.opts.varied && n.len >= 4 && h.pcs().contains(&n.pitch.rem_euclid(12)) {
                        // Settle held thirds and sixths on the nearest member
                        // of the chord, retaining the moving parallel lines.
                        let tones = in_range(&h.pcs(), n.pitch - 10, n.pitch - 3);
                        tones[nearest(&tones, lower)]
                    } else {
                        lower
                    };
                    let mut p = tune + oct(lead) + lower;
                    if second == CH_ARP && p < 55 {
                        p += 12;
                    }
                    let j = self.rng.range(0.0, self.human);
                    let len = n.len as f32 * legato(lead);
                    b.note(n.step as f32, j, second, p, n.vel * vel * 0.75, len, false);
                }
                // everyone: the violins an octave above the trumpets
                if tutti && plays(CH_LEAD) && tune + tro + n.pitch + 12 <= 98 {
                    self.mariachi_note(s, b, CH_LEAD, n, tune + tro + n.pitch + 12, n.vel * vel * 0.85, 0.95, h, false);
                }
            }
        }
        if !tutti && plays(other) {
            // the trumpets' answer an octave up if it would go below their range
            let low = ans.iter().map(|n| n.pitch).min().unwrap_or(0) - 4;
            let up = if other == CH_ARP && tune + tro + low < 55 { 12 } else { 0 };
            for n in &ans {
                let j = self.rng.range(0.0, self.human);
                let len = n.len as f32 * legato(other);
                b.note(n.step as f32, j, other, tune + oct(other) + up + n.pitch, n.vel * vel * 0.9, len, false);
                if other == CH_ARP && m & L_CTR != 0 {
                    let p = mariachi_below(mode, chord_at(n.step), n.pitch, 2);
                    b.note(n.step as f32, j, CH_ARP, tune + tro + up + p, n.vel * vel * 0.7, len, false);
                }
            }
        }
        if m & L_DRONE != 0 && !(under && second == CH_DRONE) {
            for (hh, &c) in chords.iter().enumerate() {
                if hold[hh] == 0 {
                    continue;
                }
                let iv = q_iv(c.q);
                let pcs: Vec<i32> = [iv[1], *iv.get(3).unwrap_or(&iv[2])]
                    .iter()
                    .map(|x| (self.root + c.root + x).rem_euclid(12))
                    .collect();
                let v = voicing_pcs(&pcs, tune - 5, tune + 9, &self.mc.sus_v, false, self.opts.varied);
                let len = hold[hh] as f32 * bs as f32 / 2.0 + 0.5;
                for &p in &v {
                    b.note(hh as f32 * bs as f32 / 2.0, 0.0, CH_DRONE, p, 0.35 + 0.1 * sec.energy, len, false);
                }
                self.mc.sus_v = v;
            }
        }
    }

    /// A note of a tune on `ch` with its ornament (unless `plain`): a grace
    /// note, a trill or a turn (on the chord-scale's neighbours), a falsete;
    /// slid into on a mono channel (the first violins).
    fn mariachi_note(
        &mut self,
        s: &Synth,
        b: &mut Bar,
        ch: usize,
        n: &PNote,
        p: i32,
        vel: f32,
        legato: f32,
        h: Harm,
        plain: bool,
    ) {
        let mono = s.ch[ch].mono;
        let st = n.step as f32;
        let len = n.len as f32 * legato;
        let j = self.rng.range(0.0, self.human);
        let step_s = b.secs(1.0);
        let g = match n.grace {
            _ if plain => 0,
            MARIACHI_TRILL if !mono => 0,
            g => g,
        };
        match g {
            0 => b.note(st, j, ch, p, vel, len, false),
            g @ (MARIACHI_TRILL | MARIACHI_TURN) => {
                let sc = chord_scale(self.mode, h);
                let inscale = |q: i32| sc.contains(&(q - self.root).rem_euclid(12));
                let up = (1..=3).map(|d| p + d).find(|&q| inscale(q)).unwrap_or(p + 2);
                let down = (1..=3).map(|d| p - d).find(|&q| inscale(q)).unwrap_or(p - 2);
                let d = 0.06;
                let k = if g == MARIACHI_TRILL { ((len * step_s * 0.5) / d).clamp(2.0, 10.0) as usize } else { 3 };
                for x in 0..k {
                    let q = if g == MARIACHI_TURN {
                        [up, p, down][x]
                    } else if x % 2 == 0 {
                        p
                    } else {
                        up
                    };
                    b.note(
                        st,
                        j + d * x as f32,
                        ch,
                        q,
                        vel * if x == 0 { 1.0 } else { 0.85 },
                        1.5 * d / step_s,
                        mono && x > 0,
                    );
                }
                let t = d * k as f32;
                b.note(st, j + t, ch, p, vel, (len - t / step_s).max(0.5), mono);
            }
            MARIACHI_FALSETE => {
                b.note(st, j, ch, p - 5, vel * 0.7, 0.08 / step_s, false);
                b.note(st, j + 0.06, ch, p, vel, (len - 0.06 / step_s).max(0.5), mono);
            }
            g => {
                b.note(st, j, ch, p + g as i32, vel * 0.7, 0.06 / step_s, false);
                b.note(st, j + 0.045, ch, p, vel, (len - 0.045 / step_s).max(0.5), mono);
            }
        }
    }

    /// The bar before the last, on the dominant: the trumpets (in thirds)
    /// and the violins (an octave above) climb its arpeggio to the leading
    /// tone; the second violins hold its seventh.
    fn mariachi_closing(&mut self, s: &Synth, b: &mut Bar, m: u32, dom: Harm) {
        let (bs, style) = (self.mc.bar_steps, self.mc.style);
        let (tune, tro) = (self.mc.tonic, self.mc.tr_oct);
        let q = if style == MARIACHI_BOLERO { 4 } else { 2 };
        let n = (bs / q) as usize;
        let ct = in_range(&dom.pcs(), -20, 11);
        let fig = &ct[ct.len().saturating_sub(n)..];
        for (k, &p) in fig.iter().enumerate() {
            let st = (k as u32 * q) as f32;
            let lastn = k + 1 == fig.len();
            let len = if lastn { (bs as f32 - st) + 0.5 } else { q as f32 * 0.85 };
            let v = 0.75 + 0.25 * k as f32 / fig.len() as f32;
            let j = self.rng.range(0.0, self.human);
            if m & L_ARP != 0 {
                b.note(st, j, CH_ARP, tune + tro + p, v, len, false);
                if k > 0 {
                    b.note(st, j, CH_ARP, tune + tro + fig[k - 1], v * 0.75, len, false);
                }
            }
            if m & L_LEAD != 0 {
                let note = PNote {
                    step: st as u16,
                    len: if lastn { bs as u16 - st as u16 } else { q as u16 },
                    pitch: p,
                    vel: v,
                    grace: 0,
                };
                self.mariachi_note(s, b, CH_LEAD, &note, tune + 12 + p, v, 0.9, dom, true);
            }
        }
        if m & L_DRONE != 0 {
            let v = voicing_pcs(
                &[(self.root + 11).rem_euclid(12), (self.root + 5).rem_euclid(12)],
                tune - 5,
                tune + 9,
                &self.mc.sus_v,
                false,
                self.opts.varied,
            );
            for &p in &v {
                b.note(0.0, 0.0, CH_DRONE, p, 0.5, bs as f32 + 0.5, false);
            }
            self.mc.sus_v = v;
        }
    }

    /// The last bar: everyone on the tonic. Held (the vihuela's rasgueo and
    /// the guitar left ringing, the guitarrón's octave, the harp swept up,
    /// the trumpets high, the violins trilling), or two stabs, the second the
    /// louder; a stomp and palmas with them.
    fn mariachi_ending(&mut self, s: &Synth, b: &mut Bar, m: u32, home: Harm) {
        let bs = self.mc.bar_steps as f32;
        let (tune, tro, button) = (self.mc.tonic, self.mc.tr_oct, self.mc.button);
        let third = if home.q == Q_MIN { 3 } else { 4 };
        let beat = self.mc.beat_steps as f32;
        let second = if bs / beat == 3.0 { 2.0 * beat } else { bs / 2.0 };
        let stabs: &[(f32, f32, f32)] =
            if button { &[(0.0, 1.5, 0.85), (second, bs - second + 2.0, 1.0)] } else { &[(0.0, bs + 4.0, 1.0)] };
        let mixed = self.guest.is_some();
        let vk = [self.mariachi_voicing(home, false), self.mariachi_voicing(home, true)];
        let root = MARIACHI_BASS_LO + (self.root - MARIACHI_BASS_LO).rem_euclid(12);
        for &(st, len, v) in stabs {
            if m & L_KICK != 0 || mixed {
                b.hit(st, 0.0, CH_KICK, 0, v);
            }
            if m & L_SNARE != 0 || mixed {
                b.hit(st, 0.0, CH_SNARE, 0, 0.8 * v);
            }
            if m & L_KEYS != 0 {
                let kind = if button { MARIACHI_DOWN } else { MARIACHI_RASGUEO };
                self.mariachi_stroke(b, CH_KEYS, st, &vk[0], len, v, kind);
            }
            if m & L_PAD != 0 {
                self.mariachi_stroke(b, CH_PAD, st, &vk[1], len, v * 0.9, MARIACHI_DOWN);
            }
            if m & L_BASS != 0 {
                b.note(st, 0.0, CH_BASS, root, v, len, false);
                b.note(st, 0.004, CH_BASS, root + 12, 0.75 * v, len, false);
            }
            if m & L_ARP != 0 {
                for p in [tune + tro + third, tune + tro + 7] {
                    b.note(st, 0.0, CH_ARP, p, 0.95 * v, len, false);
                }
            }
            if m & L_LEAD != 0 {
                let n = PNote {
                    step: st as u16,
                    len: len as u16,
                    pitch: 12,
                    vel: v,
                    grace: if button { 0 } else { MARIACHI_TRILL },
                };
                self.mariachi_note(s, b, CH_LEAD, &n, tune + 12, v, 1.0, home, false);
            }
            if m & L_DRONE != 0 {
                b.note(st, 0.0, CH_DRONE, tune + third, 0.6 * v, len, false);
                b.note(st, 0.0, CH_DRONE, tune + 7, 0.55 * v, len, false);
            }
        }
        if !button && m & L_BELL != 0 {
            // the harp swept up the chord, into the downbeat's ring
            for (k, &p) in in_range(&self.pcs(home), 48, 84).iter().enumerate() {
                b.note(0.0, 0.025 * k as f32, CH_BELL, p, 0.55, bs, false);
            }
        }
    }

    /// Mariachi's percussion, the `layers` asked for, in any meter: L_KICK
    /// the zapateado (heel stomps on the accents, toe taps on the eighths
    /// between, a shuffle in the B groups, a run of taps closing a group:
    /// `fill`), L_SNARE palmas (on a compound meter's accents, else off the
    /// beat), L_HAT maracas in eighths, L_PERC the guiro (a long scrape on
    /// the accents, short ones between); in 6/8 turned to 3/4 (`hemi`) the
    /// accents are the three quarters.
    fn mariachi_hits(&mut self, b: &mut Bar, layers: u32, hemi: bool, fill: u8, e: f32, quiet: f32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        let beats = bs / beat;
        let vb = self.var_b();
        let h = self.human;
        let r = &mut self.rng;
        let acc = if hemi { 4 } else { beat };
        let last = bs - acc;
        let lift = quiet * (0.8 + 0.2 * e);
        if layers & L_KICK != 0 {
            for st in (0..bs).step_by(2) {
                let on = st % acc == 0;
                if fill == 2 && st > last {
                    continue;
                }
                if on {
                    b.hit(st as f32, r.range(0.0, h), CH_KICK, 0, lift * if st == 0 { 0.95 } else { 0.82 });
                } else if r.chance(0.85) {
                    b.hit(st as f32, r.range(0.0, h), CH_KICK, 1, lift * r.range(0.4, 0.55));
                }
                if vb && !on && st + 1 < bs && r.chance(0.3) {
                    b.hit((st + 1) as f32, r.range(0.0, h), CH_KICK, 1, lift * 0.35);
                }
            }
            if fill == 2 {
                // a redoble: taps in 16ths, louder to the bar line
                for st in last + 1..bs {
                    b.hit(
                        st as f32,
                        r.range(0.0, h),
                        CH_KICK,
                        1,
                        lift * (0.35 + 0.45 * (st - last) as f32 / acc as f32),
                    );
                }
            }
        }
        if layers & L_SNARE != 0 {
            let at: &[u32] = match (beat, beats) {
                _ if hemi => &[0, 4, 8],
                (4, 2) => &[2, 6],
                (4, 3) => &[4, 8],
                (4, _) => &[4, 12],
                (_, 3) => &[0, 6, 12],
                _ => &[0, 6],
            };
            for &st in at.iter().filter(|&&st| st < bs) {
                b.hit(st as f32, r.range(0.0, h), CH_SNARE, 0, lift * (0.55 + 0.25 * e));
            }
            if vb {
                b.hit((bs - 2) as f32, r.range(0.0, h), CH_SNARE, 1, lift * 0.4);
            }
        }
        if layers & L_HAT != 0 {
            for st in (0..bs).step_by(2) {
                let on = st % acc == 0;
                let kind = if fill > 0 && st + 2 >= bs { HAT_O } else { HAT_C };
                b.hit(st as f32, r.range(0.0, h), CH_HAT, kind, lift * if on { 0.5 } else { 0.32 } * r.range(0.8, 1.0));
                if vb && !on && r.chance(0.5) {
                    b.hit((st + 1) as f32, r.range(0.0, h), CH_HAT, HAT_C, lift * 0.22);
                }
            }
        }
        if layers & L_PERC != 0 {
            for st in (0..bs).step_by(2) {
                let on = st % acc == 0;
                if on || r.chance(0.6) {
                    b.hit(st as f32, r.range(0.0, h), CH_PERC, SHAKER, lift * if on { 0.5 } else { 0.3 });
                }
            }
        }
    }

    /// Mariachi's beat in any meter, for a mix: the zapateado where there is
    /// a beat at all (in 6/8, every other bar turned to 3/4 in half the
    /// sections: the son's hemiola), palmas when it is strong, maracas once
    /// under way (softly in a break), the guiro in a strong section's B
    /// groups; each where the section asks or the writer's arrangement (`m`)
    /// has those drums (nothing in an intro, else).
    fn mariachi_beat(&mut self, _s: &mut Synth, b: &mut Bar, sec: Sec, m: u32) {
        let (bs, beat) = (self.bar_steps(), self.beat_steps());
        if self.sec_bar == 0 {
            self.mc.dhemi = bs == 12 && beat == 6 && self.rng.chance(0.5);
        }
        let hemi = self.mc.dhemi && self.sec_bar % 2 == 1;
        let (e, full) = (sec.energy, sec.kind == MAIN);
        let vb = self.var_b();
        let fill = if full || sec.kind == BUILD { self.fill(sec) } else { 0 };
        let mut layers = 0;
        if full || matches!(sec.kind, BUILD | OUTRO) || m & L_KICK != 0 {
            layers |= L_KICK;
        }
        if (full && e >= 0.8) || (sec.kind == BUILD && e >= 0.7) || m & L_SNARE != 0 {
            layers |= L_SNARE;
        }
        if (full && (e >= 0.6 || vb)) || sec.kind == BREAK || m & (L_HAT | L_OHAT) != 0 {
            layers |= L_HAT;
        }
        if (full && e >= 0.75 && vb) || m & L_PERC != 0 {
            layers |= L_PERC;
        }
        let quiet = if sec.kind == BREAK && m & (L_KICK | L_HAT | L_OHAT) == 0 { 0.6 } else { 1.0 };
        self.mariachi_hits(b, layers, hemi, fill, e, quiet);
    }
}

/// A mix's drummer, this piece: a percussion line (a bar, or two of a
/// two-beat meter), lo-fi's kicks (A and B: 16ths of four beats, or three)
/// and which of its snares, whether polka's tambourine plays.
#[derive(Clone, Default)]
struct Drummer {
    perc: Vec<f32>,
    perc_kind: u8,
    kicks: [Vec<u16>; 2],
    snare_kind: u8,
    /// polka's tambourine
    tambourine: bool,
}

// -- polka

/// A note of a polka line: a 16th within its strain, a length in 16ths, a
/// pitch in semitones above the strain's tonic, and a grace note's offset
/// (0: none) played on the beat with the note itself just after.
#[derive(Clone, Copy)]
struct PNote {
    step: u16,
    len: u16,
    pitch: i32,
    vel: f32,
    grace: i8,
}

/// A strain: 8 or 16 bars of 2/4, a chord a bar, in a key (semitones from the
/// piece's tonic) and mode, with its tune and the other instrument's answers.
#[derive(Clone)]
struct Strain {
    key: i32,
    mode: usize,
    chords: Vec<Harm>,
    mel: Vec<PNote>,
    ans: Vec<PNote>,
}

/// The polka in play.
#[derive(Clone, Default)]
struct Polka {
    strains: Vec<Strain>,
    /// per section: the strain, which time through, its first bar
    map: Vec<(usize, u32, u32)>,
    /// this time through: the tune and answers (varied on repeats), whether
    /// the other instrument doubles a third below, which channel leads
    mel: Vec<PNote>,
    ans: Vec<PNote>,
    thirds: bool,
    lead: usize,
    /// the tune's tonic (MIDI), whether the hats play, the bar's chord (for the stats)
    tonic: i32,
    hats: bool,
    mask: u16,
    /// the other instrument leads the B strain
    b_other: bool,
    /// a dogfight: the two instruments trade two-bar phrases
    trade: bool,
}

/// Eight-bar chord plans: major A strains, B strains (away from the tonic
/// at first), and minor ones.
const POLKA_A: &[&str] = &[
    "I I V7 V7 V7 V7 I I",
    "I I I V7 V7 V7 V7 I",
    "I IV I V7 I IV V7 I",
    "I I V7/V V7 I I V7 I",
    "I I IV IV V7 V7 I I",
    "I V7 I V7 I IV V7 I",
    "I I ii V7 V7 V7 I I",
    "I I^1 IV V7 I vi V7/V^1 V7",
    "I vi ii V7 I vi V7 I",
    "I I7 IV IV I V7/V V7 I",
];
const POLKA_B: &[&str] = &[
    "V7 V7 I I V7 V7 I I",
    "IV IV I I V7 V7 I I",
    "V7/V V7/V V7 V7 V7 V7 I I",
    "IV I V7 I IV I V7 I",
    "vi vi V7/V V7 I IV V7 I",
    "V7 I V7 I IV IV V7 I",
    "IV iv I vi ii V7 I I",
    "V7/vi vi V7/V V7 I IV V7 I",
];
const POLKA_MINOR: &[&str] = &[
    "i i V7 V7 V7 V7 i i",
    "i iv V7 i i iv V7 i",
    "i i iv iv V7 V7 i i",
    "i bVI iv V7 i bVI V7 i",
    "i V7 i V7 iv i V7 i",
    "bIII bIII bVII bVII iv iv V7 V7",
];

/// Figures a bar of tune is made of.
const F_ARP_UP: u8 = 0;
const F_ARP_DOWN: u8 = 1;
const F_RUN: u8 = 2;
const F_RUN_HALF: u8 = 3;
const F_REPEAT: u8 = 4;
const F_DOTTED: u8 = 5;
const F_TURN: u8 = 6;
const F_QUARTERS: u8 = 7;
const F_QE: u8 = 8;
const F_LONG: u8 = 9;
const F_HALF: u8 = 10;
const MID_FIGS: [u8; 8] = [F_ARP_UP, F_ARP_DOWN, F_RUN, F_RUN_HALF, F_DOTTED, F_TURN, F_QE, F_REPEAT];

/// A tuba walk to the next downbeat in its actual octave. For a
/// short move circle in from beyond the target. Work backwards from
/// the landing so the final eighth is always a step away.
fn polka_walk(scale: &[i32], root: i32, target: i32) -> [i32; 4] {
    let toward = (target - root).signum();
    let dir = if (target - root).abs() > 4 { toward } else { -toward };
    let back = |p: i32| {
        scale.iter().copied().filter(|&q| (p - q).signum() == dir).min_by_key(|&q| (p - q).abs()).unwrap_or(p - dir)
    };
    let last = back(target);
    let beat = back(last);
    let mid = (root + beat) / 2;
    let passing =
        scale.iter().copied().filter(|&p| p != root && p != beat).min_by_key(|&p| (p - mid).abs()).unwrap_or(mid);
    [root, passing, beat, last]
}

/// One bar of tune over chord `h`, starting near `prev`: arpeggios, scale
/// runs, repeated notes, dotted rhythms, turns, or a cadence (`target`, if
/// given, is where a cadence lands).
fn polka_figure(
    r: &mut Rng,
    kind: u8,
    h: Harm,
    mode: usize,
    prev: i32,
    target: Option<i32>,
    varied: bool,
) -> Vec<PNote> {
    let (lo, hi) = (PK_LO, PK_HI);
    let ct = in_range(&h.pcs(), lo, hi);
    let sc = in_range(&chord_scale(mode, h), lo, hi);
    let i = nearest(&ct, prev);
    let at = |v: &[i32], k: isize| phrasing::run_note(v, k, varied);
    let j = nearest(&sc, ct[i]) as isize;
    let ii = i as isize;
    let up = (prev as f32) < (lo + hi) as f32 / 2.0 || r.chance(0.3);
    let d: isize = if up { 1 } else { -1 };
    let n = |step: u16, len: u16, pitch: i32| PNote { step, len, pitch, vel: 0.0, grace: 0 };
    let mut v = match kind {
        F_ARP_UP => {
            let b = ii.min(ct.len() as isize - 4).max(0);
            (0..4).map(|k| n(2 * k as u16, 2, at(&ct, b + k))).collect()
        }
        F_ARP_DOWN => {
            let b = ii.max(3);
            (0..4).map(|k| n(2 * k as u16, 2, at(&ct, b - k))).collect()
        }
        F_RUN => (0..8).map(|k| n(k as u16, 1, at(&sc, j + d * k as isize))).collect(),
        F_RUN_HALF => {
            let mut v: Vec<PNote> = (0..4).map(|k| n(k as u16, 1, at(&sc, j + d * k as isize))).collect();
            let land = at(&sc, j + d * 4);
            v.push(n(4, 4, ct[nearest(&ct, land)]));
            v
        }
        F_REPEAT => {
            let (p, q) = (ct[i], at(&ct, ii + d));
            if r.chance(0.5) {
                vec![n(0, 2, p), n(2, 2, p), n(4, 2, p), n(6, 2, p)]
            } else {
                vec![n(0, 2, p), n(2, 2, q), n(4, 2, p), n(6, 2, q)]
            }
        }
        F_DOTTED => {
            let p2 = at(&ct, ii + d);
            let j2 = nearest(&sc, p2) as isize;
            vec![n(0, 3, ct[i]), n(3, 1, at(&sc, j + d)), n(4, 3, p2), n(7, 1, at(&sc, j2 + d))]
        }
        F_TURN => vec![
            n(0, 1, at(&sc, j + 1)),
            n(1, 1, at(&sc, j)),
            n(2, 1, at(&sc, j - 1)),
            n(3, 1, at(&sc, j)),
            n(4, 4, at(&ct, ii + d)),
        ],
        F_QUARTERS => vec![n(0, 4, ct[i]), n(4, 4, at(&ct, ii + d))],
        F_QE => vec![n(0, 4, ct[i]), n(4, 2, at(&sc, j + d)), n(6, 2, at(&sc, j + 2 * d))],
        F_LONG => vec![n(0, 8, target.map_or(ct[i], |t| ct[nearest(&ct, t)]))],
        _ => vec![n(0, 4, target.map_or(ct[i], |t| ct[nearest(&ct, t)]))],
    };
    for x in v.iter_mut() {
        x.vel = match x.step {
            0 => 0.95,
            4 => 0.85,
            _ => 0.75,
        } + r.range(-0.05, 0.05);
    }
    v
}

/// The melody's range and the answering instrument's, semitones about the strain's tonic.
const PK_LO: i32 = -3;
const PK_HI: i32 = 14;
const PK_ALO: i32 = -9;
const PK_AHI: i32 = 9;

/// A strain's tune: four-bar phrases opening on a two-bar motif (which comes
/// back fitted to the chords), a free bar, then a cadence: half (on V) mid
/// strain, home at its end. A sixteen-bar strain repeats its first eight with
/// a new ending. Where the tune rests on the second beat of a cadence bar the
/// other instrument answers.
fn polka_tune(r: &mut Rng, chords: &[Harm], mode: usize, varied: bool) -> (Vec<PNote>, Vec<PNote>) {
    let bars = chords.len();
    let motif: [u8; 2] = r.pick(&[
        [F_RUN_HALF, F_REPEAT],
        [F_ARP_UP, F_DOTTED],
        [F_DOTTED, F_DOTTED],
        [F_REPEAT, F_ARP_DOWN],
        [F_TURN, F_QUARTERS],
        [F_ARP_UP, F_RUN],
        [F_RUN, F_QE],
        [F_QE, F_ARP_DOWN],
        [F_REPEAT, F_REPEAT],
        [F_DOTTED, F_RUN_HALF],
        [F_ARP_UP, F_ARP_DOWN],
    ]);
    let mut bar_notes: Vec<Vec<PNote>> = Vec::with_capacity(bars);
    let mut prev = r.pick(&[4, 7, 0, 12, 7]);
    for b in 0..bars {
        let pos = b % 4;
        let fig = if b >= 8 && b < bars - 2 {
            // the second half of a long strain: its first half again
            phrasing::refit(&bar_notes[b - 8], |_| (chords[b - 8], chords[b]), mode, PK_LO, PK_HI, varied)
        } else if b >= 4 && pos < 2 && r.chance(0.8) {
            phrasing::refit(&bar_notes[pos], |_| (chords[pos], chords[b]), mode, PK_LO, PK_HI, varied)
        } else {
            let (kind, target) = match pos {
                0 | 1 => (motif[pos], None),
                2 => (r.pick(&MID_FIGS), None),
                _ if b == bars - 1 => (if r.chance(0.6) { F_HALF } else { F_LONG }, Some(r.pick(&[0, 12, 4]))),
                _ => (if r.chance(0.7) { F_HALF } else { F_QUARTERS }, None),
            };
            polka_figure(r, kind, chords[b], mode, prev, target, varied)
        };
        prev = fig.last().map_or(prev, |n| n.pitch);
        bar_notes.push(fig);
    }
    let mut mel = Vec::new();
    let mut ans = Vec::new();
    for (b, notes) in bar_notes.iter().enumerate() {
        let st0 = 8 * b as u16;
        mel.extend(notes.iter().map(|n| PNote { step: n.step + st0, ..*n }));
        // a free second beat: the other instrument answers, leading on
        if notes.iter().all(|n| n.step < 4 && n.step + n.len <= 4) && r.chance(0.8) {
            let h = chords[b];
            let ct = in_range(&h.pcs(), PK_ALO, PK_AHI);
            let sc = in_range(&chord_scale(mode, h), PK_ALO, PK_AHI);
            let start = nearest(&ct, notes[0].pitch - 7) as isize;
            let at = |v: &[i32], k: isize| phrasing::run_note(v, k, varied);
            let fill: Vec<(u16, u16, i32)> = match r.below(3) {
                0 => (0..4).map(|k| (4 + k as u16, 1, at(&ct, start + k))).collect(),
                1 => {
                    let j = nearest(&sc, at(&ct, start + 2)) as isize;
                    (0..4).map(|k| (4 + k as u16, 1, at(&sc, j - k))).collect()
                }
                _ => vec![(4, 2, at(&ct, start + 1)), (6, 2, at(&ct, start + 2))],
            };
            ans.extend(fill.into_iter().map(|(st, len, pitch)| PNote {
                step: st0 + st,
                len,
                pitch,
                vel: 0.75 + r.range(-0.05, 0.05),
                grace: 0,
            }));
        }
    }
    (mel, ans)
}

/// Grace notes on a few strong, long enough notes: a semitone below or the
/// scale tone above.
fn polka_graces(r: &mut Rng, mel: &mut [PNote], p: f32) {
    for n in mel.iter_mut() {
        if n.step % 4 == 0 && n.len >= 2 && n.grace == 0 && r.chance(p) {
            n.grace = r.pick(&[-1, -1, 2, 1]);
        }
    }
}

/// A strain of `bars` (8 or 16) from the plans.
fn polka_strain(r: &mut Rng, plans: &[&str], bars: usize, key: i32, mode: usize, varied: bool) -> Strain {
    let mut chords = harms(r.pick(plans));
    if bars == 16 {
        // the first eight close on the dominant, the second at home
        chords[7] = Harm { root: 7, q: Q_DOM7, inv: 0 };
        chords[6] = r.pick(&[chords[6], Harm { root: 2, q: Q_DOM7, inv: 0 }, Harm { root: 0, q: Q_MAJ, inv: 0 }]);
        if mode != IONIAN && chords[6].root == 2 {
            chords[6] = Harm { root: 5, q: Q_MIN, inv: 0 };
        }
        let second = harms(r.pick(plans));
        chords.extend(second);
    }
    let (mut mel, ans) = polka_tune(r, &chords, mode, varied);
    polka_graces(r, &mut mel, 0.08);
    Strain { key, mode, chords, mel, ans }
}

// -- tavern

/// Tavern dances: jig (6/8), slip jig (9/8), reel (4/4), a dance in 3/4,
/// and now and then a slow ballad.
const T_JIG: u8 = 0;
const T_SLIP: u8 = 1;
const T_REEL: u8 = 2;
const T_WALTZ: u8 = 3;
const T_BALLAD: u8 = 4;

/// Eight-bar strains for the modes, A and B (the B away from home at
/// first), with modal cadences (bVII-I, i-bVII-i).
const TAV_ION: [&[&str]; 2] = [
    &["I I IV V I I IV+V I", "I IV I V I IV V I", "I vi IV V I vi IV+V I", "I I V V I I IV+V I"],
    &["IV IV I I IV IV V V", "vi vi IV IV I I V I", "IV V I vi IV V I I"],
];
const TAV_MIX: [&[&str]; 2] = [
    &["I bVII I bVII I bVII IV I", "I I bVII bVII I I bVII+IV I", "I IV I bVII I IV bVII I"],
    &["bVII bVII I I bVII bVII IV I", "IV IV I I bVII bVII I I", "bVII IV I I bVII IV bVII I"],
];
const TAV_DOR: [&[&str]; 2] = [
    &["i bVII i bVII i bVII IV i", "i i bVII bVII i i IV+bVII i", "i IV i IV bIII bVII IV i", "i i IV IV i bVII i i"],
    &["bIII bIII bVII bVII IV IV i i", "bVII bVII i i bVII bVII IV+bVII i", "IV IV i i bIII bVII i i"],
];
const TAV_AEO: [&[&str]; 2] = [
    &[
        "i bVII bVI bVII i bVII bVI+bVII i",
        "i i bVII bVII bVI bVII i i",
        "i iv i bVII i iv bVII i",
        "i bVII i v i bVII bVI+v i",
    ],
    &["bIII bIII bVII bVII bVI bVI v i", "bVI bVII i i bVI bVII v+bVII i", "bIII bVII iv i bIII bVII v i"],
];

/// A tavern tune's strain: its chords (two a bar) and tune (and the answers).
#[derive(Clone)]
struct TStrain {
    chords: Vec<Harm>,
    mel: Vec<PNote>,
    ans: Vec<PNote>,
}

/// The tavern piece in play.
#[derive(Clone, Default)]
struct Tavern {
    kind: u8,
    /// 16ths a bar and a beat
    bar_steps: u32,
    beat_steps: u32,
    strains: Vec<TStrain>,
    /// per section: the strain, which time through
    map: Vec<(usize, u32)>,
    /// this time through: the tune (varied), answers, a harmony above (semitone
    /// steps of the chord-scale: 2 a third, 5 a sixth; 0 none), the B strain up an octave
    mel: Vec<PNote>,
    ans: Vec<PNote>,
    harmony: i32,
    up: i32,
    /// the bar's chords (for the stats), the lute's last voicing, the drone
    mask: u16,
    drone: bool,
}

/// One beat of a tavern tune: a rhythm cell (16th steps, lengths) for the
/// meter, its notes moving from `prev` by step in the chord-scale, by chord
/// tone, or repeated; the beat's first note on a chord tone.
fn tavern_beat(
    r: &mut Rng,
    kind: u8,
    beat_steps: u32,
    h: Harm,
    mode: usize,
    prev: i32,
    dir: i32,
    lo: i32,
    hi: i32,
) -> Vec<(u16, u16, i32)> {
    let cells: &[(&[(u16, u16)], f32)] = if beat_steps == 6 {
        &[
            (&[(0, 2), (2, 2), (4, 2)], 0.45),
            (&[(0, 4), (4, 2)], 0.3),
            (&[(0, 2), (2, 1), (3, 1), (4, 2)], 0.12),
            (&[(0, 3), (3, 1), (4, 2)], 0.08),
            (&[(0, 6)], 0.05),
        ]
    } else if kind == T_BALLAD {
        &[(&[(0, 4)], 0.45), (&[(0, 2), (2, 2)], 0.35), (&[(0, 3), (3, 1)], 0.2)]
    } else {
        &[(&[(0, 2), (2, 2)], 0.55), (&[(0, 4)], 0.2), (&[(0, 1), (1, 1), (2, 2)], 0.15), (&[(0, 3), (3, 1)], 0.1)]
    };
    let w: Vec<f32> = cells.iter().map(|c| c.1).collect();
    let cell = cells[r.weighted(&w)].0;
    let ct = in_range(&h.pcs(), lo, hi);
    let sc = in_range(&chord_scale(mode, h), lo, hi);
    let mut p = ct[nearest(&ct, prev + dir)];
    let mut out = Vec::with_capacity(cell.len());
    for (k, &(st, len)) in cell.iter().enumerate() {
        if k > 0 {
            let j = nearest(&sc, p) as isize;
            p = match r.weighted(&[0.6, 0.25, 0.15]) {
                0 => sc[(j + dir as isize).clamp(0, sc.len() as isize - 1) as usize],
                1 => {
                    let i = nearest(&ct, p) as isize;
                    ct[(i + dir as isize).clamp(0, ct.len() as isize - 1) as usize]
                }
                _ => p,
            };
        }
        out.push((st, len, p));
    }
    out
}

/// A tavern strain's tune: eight bars in two four-bar phrases; the first
/// two bars a motif that comes back fitted to the chords in bars 5 and 6;
/// bar 4 rests on a chord tone (half cadence), bar 8 comes home long. The
/// line climbs and falls in arcs. Where it rests the answering instrument
/// plays.
fn tavern_tune(
    r: &mut Rng,
    t: &Tavern,
    chords: &[Harm],
    mode: usize,
    lo: i32,
    hi: i32,
    varied: bool,
) -> (Vec<PNote>, Vec<PNote>) {
    let (bs, beat) = (t.bar_steps as u16, t.beat_steps as u16);
    let beats = bs / beat;
    let chord_at = |bar: usize, b: u16| chords[bar * 2 + ((b * 2) / beats) as usize];
    let mut bars: Vec<Vec<PNote>> = Vec::new();
    let mut prev = r.pick(&[0, 4, 7, 7, 12]).clamp(lo, hi);
    let mut dir = 1;
    for bar in 0..8 {
        let notes: Vec<PNote> = if (bar == 4 || bar == 5) && r.chance(0.8) {
            // the motif again, its notes moved onto these chords
            phrasing::refit(
                &bars[bar - 4],
                |n| (chord_at(bar - 4, n.step / beat), chord_at(bar, n.step / beat)),
                mode,
                lo,
                hi,
                varied,
            )
        } else if bar == 3 || bar == 7 {
            // a cadence: the first beat's figure, then a long note
            let h = chord_at(bar, 0);
            let mut v: Vec<PNote> = tavern_beat(r, t.kind, t.beat_steps, h, mode, prev, dir, lo, hi)
                .into_iter()
                .map(|(st, len, pitch)| PNote { step: st, len, pitch, vel: 0.85, grace: 0 })
                .collect();
            let hl = chord_at(bar, beats - 1);
            let target = if bar == 7 { [0, 12, 7] } else { [7, 4, 2] };
            let ct = in_range(&hl.pcs(), lo, hi);
            let want = target.iter().map(|&x| x + 12 * ((prev - x) as f32 / 12.0).round() as i32).collect::<Vec<_>>();
            let goal = want[nearest(&want, prev)].clamp(lo, hi);
            let land = ct[nearest(&ct, goal)];
            v.push(PNote { step: beat, len: bs - beat, pitch: land, vel: 0.9, grace: 0 });
            v
        } else {
            let mut v = Vec::new();
            for b in 0..beats {
                let h = chord_at(bar, b);
                for (st, len, pitch) in tavern_beat(r, t.kind, t.beat_steps, h, mode, prev, dir, lo, hi) {
                    v.push(PNote { step: b * beat + st, len, pitch, vel: if st == 0 { 0.9 } else { 0.75 }, grace: 0 });
                    prev = pitch;
                }
                // arcs: turn at the edges, sometimes on a whim
                if prev >= hi - 2 {
                    dir = -1;
                } else if prev <= lo + 2 {
                    dir = 1;
                } else if r.chance(0.25) {
                    dir = -dir;
                }
            }
            v
        };
        prev = notes.last().map_or(prev, |n| n.pitch);
        bars.push(notes);
    }
    let mut mel = Vec::new();
    let mut ans = Vec::new();
    for (bar, notes) in bars.iter().enumerate() {
        let st0 = bs * bar as u16;
        mel.extend(notes.iter().map(|n| PNote { step: n.step + st0, ..*n }));
        // the long note of a cadence: the other instrument answers under it
        if (bar == 3 || bar == 7) && r.chance(0.75) {
            let h = chords[bar * 2 + 1];
            let sc = in_range(&chord_scale(mode, h), lo - 7, hi - 5);
            let j = nearest(&sc, notes.last().map_or(0, |n| n.pitch) - 5) as isize;
            let up = r.bit_chance();
            // The call takes one full beat, including all three eighths
            // of a jig. Stop the answer before the next downbeat.
            let start = if varied { beat } else { 4 };
            for k in 0..((bs - start) / 2) as isize {
                let p = phrasing::run_note(&sc, j + if up { k } else { -k }, varied);
                ans.push(PNote { step: st0 + beat + 2 * k as u16, len: 2, pitch: p, vel: 0.7, grace: 0 });
            }
        }
    }
    (mel, ans)
}

/// Tavern ornaments on long notes: a cut (a grace a step above) or a roll
/// (cut, the note, a tap below, the note).
fn tavern_ornaments(r: &mut Rng, mel: &mut [PNote], p: f32) {
    for n in mel.iter_mut() {
        if n.len >= 3 && n.grace == 0 && r.chance(p) {
            n.grace = r.pick(&[2, 2, 1, 9]);
        }
    }
}

const P_TAV_LEAD: &[(&str, Make)] = &[
    ("fiddle", fiddle),
    ("tin whistle", whistle),
    ("recorder", recorder),
    ("wooden flute", flute),
    ("bagpipe chanter", chanter),
    ("hurdy-gurdy", gurdy),
    ("gemshorn", ocarina),
    ("crumhorn", crumhorn),
];
const P_TAV_SECOND: &[(&str, Make)] = &[
    ("recorder", recorder),
    ("tin whistle", whistle),
    ("fiddle", fiddle),
    ("harp", harp),
    ("hammered dulcimer", dulcimer),
    ("psaltery", psaltery),
];
const P_TAV_PLUCK: &[(&str, Make)] = &[
    ("lute", lute),
    ("cittern", cittern),
    ("harp", harp),
    ("hammered dulcimer", dulcimer),
    ("nylon-strung guitar", nylon),
];
const P_TAV_DRONE: &[(&str, Make)] =
    &[("hurdy-gurdy drone", tav_drone_gurdy), ("bagpipe drone", pipe_drone), ("voices", drone_choir)];
const P_TAV_BASS: &[(&str, Make)] = &[("bass viol", viol), ("plucked bass", bass_upright)];
const K_TAV_KICK: &[(&str, MakeKit)] = &[("frame drum", kit_frame)];
const K_TAV_HAT: &[(&str, MakeKit)] = &[("shaker", tav_kit_shaker)];
const K_TAV_PERC: &[(&str, MakeKit)] = &[("woodblock and bones", kit_bones)];

fn chanter_synth(r: &mut Rng) -> Patch {
    // a bagpipe's chanter: a narrow pulse, nasal, loud and steady
    Patch {
        wave: Wave::Square,
        pw: r.range(0.2, 0.3),
        vowel: 2,
        cutoff: 3500.0,
        keytrack: 0.3,
        a: 0.01,
        d: 0.2,
        s: 1.0,
        r: 0.05,
        glide: 0.008,
        gain: 0.4,
        ..PATCH
    }
}

fn chanter(r: &mut Rng) -> Patch {
    rec(chanter_synth(r), samples::gm("Bagpipe"), 74.0)
}

fn gurdy_synth(r: &mut Rng) -> Patch {
    // a hurdy-gurdy's melody string: a saw buzzing through a nasal vowel
    Patch {
        unison: 2,
        detune: r.range(3.0, 6.0),
        width: 0.2,
        vowel: 3,
        noise: 0.03,
        cutoff: 3000.0,
        keytrack: 0.3,
        a: 0.03,
        d: 0.3,
        s: 0.95,
        r: 0.1,
        vib: 0.05,
        vib_rate: 6.0,
        glide: 0.015,
        gain: 0.45,
        ..PATCH
    }
}

fn gurdy(r: &mut Rng) -> Patch {
    rec_gurdy(gurdy_synth(r), 74.0)
}

fn crumhorn_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.5,
        cutoff: r.range(1200.0, 1600.0),
        res: 0.3,
        keytrack: 0.5,
        a: 0.02,
        d: 0.2,
        s: 0.95,
        r: 0.05,
        glide: 0.01,
        gain: 0.4,
        ..PATCH
    }
}

fn crumhorn(r: &mut Rng) -> Patch {
    rec_crumhorn(crumhorn_synth(r))
}

fn psaltery_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(2.5, 3.5), ks_tone: 0.85, a: 0.001, d: 4.0, s: 1.0, r: 0.5, gain: 0.45, ..PATCH }
}

/// The psaltery (and mariachi's salterio): a psaltery's recording, plucked
/// (else a hammered dulcimer's, the nearest).
fn psaltery(r: &mut Rng) -> Patch {
    rec(psaltery_synth(r), multi_or("psaltery", "pluck", "Dulcimer"), 74.0)
}

fn pipe_drone_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.35,
        unison: 2,
        detune: r.range(2.0, 4.0),
        vowel: 5,
        cutoff: 2200.0,
        keytrack: 0.0,
        a: 0.6,
        d: 1.0,
        s: 1.0,
        r: 1.0,
        gain: 0.4,
        ..PATCH
    }
}

fn pipe_drone(r: &mut Rng) -> Patch {
    rec(pipe_drone_synth(r), samples::gm("Bagpipe"), 45.0)
}

fn viol_synth(r: &mut Rng) -> Patch {
    Patch {
        vowel: 4,
        noise: 0.02,
        cutoff: r.range(900.0, 1300.0),
        keytrack: 0.4,
        a: 0.05,
        d: 0.4,
        s: 0.8,
        r: 0.15,
        vib: 0.08,
        vib_rate: 5.0,
        gain: 0.6,
        ..PATCH
    }
}

/// The bass viol: a cello's recording.
fn viol(r: &mut Rng) -> Patch {
    rec(viol_synth(r), samples::gm("Cello"), 43.0)
}

/// The hurdy-gurdy's melody string: no recording of one; a fiddle's,
/// through the patch's nasal vowel and low-pass, a little buzz on it (the
/// wheel's).
fn rec_gurdy(p: Patch, note: f32) -> Patch {
    let keep = |q| Patch { vowel: p.vowel, filter: true, cutoff: p.cutoff, keytrack: p.keytrack, drive: 0.4, ..q };
    rec_keep(p, samples::gm("Fiddle"), note, keep)
}

/// The crumhorn: no recording of one; a clarinet's (a capped reed in a
/// cylinder, the odd harmonics, as the crumhorn's) through the patch's
/// resonant low-pass, an octave up (its buzz).
fn rec_crumhorn(p: Patch) -> Patch {
    rec_lp(p, samples::gm("Clarinet"), 74.0, 2.0, p.res)
}

/// The hurdy-gurdy's drones: a cello's recording through the reed drone's
/// nasal vowel and low-pass (the wheel bowing two strings).
fn tav_drone_gurdy(r: &mut Rng) -> Patch {
    let p = drone_reed_synth(r);
    let keep = |q| Patch { vowel: p.vowel, filter: true, cutoff: p.cutoff, res: p.res, keytrack: p.keytrack, ..q };
    rec_keep(p, samples::gm("Cello"), 45.0, keep)
}

/// The bodhran (or a frame drum): [the open bass stroke, the muted high one].
fn kit_bodhran_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let bass = DrumPatch {
        tone: 1.0,
        f0: r.range(130.0, 150.0),
        f1: r.range(80.0, 95.0),
        pdec: 0.03,
        tdec: 0.35,
        noise: 0.5,
        nmode: 0,
        ncut: 400.0,
        ndec: 0.12,
        gain: 0.9,
        ..DRUM
    };
    let top = DrumPatch { f0: 260.0, f1: 220.0, tdec: 0.08, noise: 0.6, ncut: 1200.0, ndec: 0.05, gain: 0.55, ..bass };
    vec![bass, top]
}

fn kit_bodhran(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_bodhran_synth(r), &[frame_drum(0, 4.7), frame_drum(1, 4.7)])
}
fn kit_frame_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let bass = kit_kick_frame_synth(r)[0];
    vec![bass, DrumPatch { f0: 240.0, f1: 200.0, tdec: 0.1, noise: 0.5, ncut: 1500.0, ndec: 0.06, gain: 0.5, ..bass }]
}

fn kit_frame(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_frame_synth(r), &[frame_drum(0, 6.6), frame_drum(1, 6.6)])
}
/// Percussion: [spoons, a low and a high frame-drum stroke, finger cymbals, shaker].
fn kit_bones_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let mut v = kit_spoons_synth(r);
    v[0] = DrumPatch {
        tone: 0.6,
        f0: 1800.0,
        f1: 1700.0,
        tdec: 0.04,
        noise: 0.5,
        nmode: 1,
        ncut: 2500.0,
        ndec: 0.02,
        claps: 2,
        gain: 0.55,
        ..DRUM
    };
    v
}

/// The bones (castanets' recording), the frame drum's strokes, finger
/// cymbals, a shaker.
fn kit_bones(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(
        kit_bones_synth(r),
        &[
            (samples::gm("Castanets"), -7.9),
            frame_drum(1, 4.9),
            frame_drum(2, 3.5),
            finger_cymbals(7.1),
            shaker_rec(0, -10.2),
        ],
    )
}

fn band_tavern(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_LEAD, P_TAV_LEAD, 74.0);
    b.tone(r, s, CH_BELL, P_TAV_SECOND, 74.0);
    b.tone(r, s, CH_KEYS, P_TAV_PLUCK, 60.0);
    b.tone(r, s, CH_DRONE, P_TAV_DRONE, 45.0);
    b.tone(r, s, CH_BASS, P_TAV_BASS, 43.0);
    b.kit(r, s, CH_KICK, K_TAV_KICK);
    b.kit(r, s, CH_HAT, K_TAV_HAT);
    b.kit(r, s, CH_PERC, K_TAV_PERC);
    band_trim(&mut b, s, TAVERN_REC_TRIMS, &[]);
    b
}

fn sounds_tavern(r: &mut Rng, s: &mut Synth) {
    let ch = &mut s.ch;
    ch[CH_LEAD].patch = fiddle(r);
    ch[CH_LEAD].mono = true;
    ch[CH_BELL].patch = recorder(r);
    ch[CH_KEYS].patch = lute(r);
    ch[CH_DRONE].patch = tav_drone_gurdy(r);
    ch[CH_BASS].patch = viol(r);
    ch[CH_BASS].mono = true;
    ch[CH_KICK].drums = kit_bodhran(r);
    ch[CH_HAT].drums = kit_trim(kit_tambourine(r), -4.8);
    ch[CH_PERC].drums = kit_spoons(r);
    ch[CH_SNARE].drums = kit_hand_clap(r);
    // (the frame drum and the bass lighter: early-music records' low end is
    // under a third of the whole, the melody instruments' middle over half)
    mix(&mut ch[CH_KICK], 0.42, 0.0, 0.1, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.3, 0.35, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.35, -0.35, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.35, 0.1, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_KEYS], 0.45, -0.2, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_LEAD], 0.42, 0.1, 0.22, 0.05, 0.0);
    mix(&mut ch[CH_BELL], 0.32, 0.3, 0.22, 0.05, 0.0);
    mix(&mut ch[CH_DRONE], 0.22, -0.1, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.24, 0.0, 0.1, 0.0, 0.0);
    // a room, not a hall
    s.rev.fb = r.range(0.72, 0.78);
    s.rev.damp = 0.5;
    s.rev_wet = r.range(0.14, 0.2);
    s.dly.fb = 0.0;
    s.dly_rev = 0.0;
    s.r2mode = R2_OFF;
    s.fx.crackle = 0.0;
    s.fx.wind_to = 0.0;
    s.fx.rain_to = 0.0;
    s.m.gain = 2.1;
    s.m.target = 0.21;
}

// -- ska

/// What a ska section plays: the intro, the head, a solo, the breakdown
/// (the third wave's bridge), the tag, the third wave's horn break.
const SK_INTRO: u8 = 0;
const SK_HEAD: u8 = 1;
const SK_SOLO: u8 = 2;
const SK_BREAK: u8 = 3;
const SK_TAG: u8 = 4;
const SK_RUN: u8 = 5;
/// Ska's styles: the first wave, 2-tone, the third wave (ska-punk).
const SKS_FIRST: u8 = 0;
const SKS_TWO: u8 = 1;
const SKS_THIRD: u8 = 2;
/// Intros: the rhythm section's vamp (the horns' pickup into the head), a
/// horn riff over it, a bar of the drums alone first.
const SKI_VAMP: u8 = 0;
const SKI_RIFF: u8 = 1;
const SKI_DRUMS: u8 = 2;
/// Endings (and 0: a hit on the one): the Charleston (the one and the
/// and-of-two), a chord held over a roll and cut off.
const SKE_CHARLESTON: u8 = 1;
const SKE_HOLD: u8 = 2;
/// How the second and third horns go under the lead: octaves, a third
/// below, a sixth below, close harmony.
const SKH_OCT: u8 = 0;
const SKH_THIRD: u8 = 1;
const SKH_SIXTH: u8 = 2;
const SKH_TRIAD: u8 = 3;
/// The head's range (semitones about the tonic) and about where its tonic sits (MIDI).
const SK_LO: i32 = -3;
const SK_HI: i32 = 12;
const SK_TUNE: i32 = 67;
/// A note's grace marking a fall off its end.
const SKA_FALL: i8 = -12;

/// Ska strains, eight bars (a chord a bar; A+B two): A strains come home,
/// bridges (B) leave it and end on the dominant; major, mixolydian, minor
/// (2-tone's and the dorian first wave's).
const SKA_MAJ_A: &[&str] = &[
    "I I IV IV V7 V7 I I",
    "I vi IV V7 I vi IV+V7 I",
    "I IV I V7 I IV V7 I",
    "I I7 IV iv I V7/V V7 I",
    "I vi ii V7 I vi ii+V7 I",
    "I IV+V7 I IV+V7 I IV ii+V7 I",
    "I I IV IV I vi ii+V7 I",
    "I V7/vi vi IV I V7/V V7 I",
    "I+IV V7+IV I+IV V7+IV I+IV V7+IV ii+V7 I",
    "I I V7 V7 I I7 IV+iv I",
];
const SKA_MAJ_B: &[&str] = &[
    "IV IV I I IV IV V7 V7",
    "vi vi IV IV ii ii V7 V7",
    "IV iv I vi ii ii V7 V7",
    "I7 I7 IV IV V7/V V7/V V7 V7",
    "vi V7/vi vi V7/vi IV IV V7 V7",
    "IV V7 I vi IV V7 I V7",
    "ii ii V7 V7 I I V7/V V7",
];
const SKA_MIX_A: &[&str] = &[
    "I bVII IV I I bVII IV+V7 I",
    "I I bVII bVII IV IV I I",
    "I bVII I IV I bVII IV+bVII I",
    "I IV bVII IV I IV bVII+IV I",
    "I I7 IV bVII I IV V7 I",
];
const SKA_MIX_B: &[&str] = &["bVII bVII IV IV I I V7 V7", "IV IV bVII bVII I I V7 V7", "IV bVII I I IV bVII V7 V7"];
const SKA_MIN_A: &[&str] = &[
    "i i iv iv V7 V7 i i",
    "i bVII bVI V7 i bVII bVI+V7 i",
    "i iv i V7 i iv V7 i",
    "i i bVII bVII bVI bVI V7 i",
    "i+bVII bVI+V7 i+bVII bVI+V7 i+bVII bVI+V7 iv+V7 i",
    "i i IV IV i i V7 i",
    "i iv bVII bIII bVI iv V7 i",
    "i bIII iv V7 i bIII iv+V7 i",
    "i iv v iv i iv v i",
];
const SKA_MIN_B: &[&str] = &[
    "iv iv i i bVI bVI V7 V7",
    "bIII bIII bVII bVII iv iv V7 V7",
    "bVI bVII i i bVI bVII V7 V7",
    "iv bVII bIII bVI iim7b5 iim7b5 V7 V7",
    "bVI bVI bIII bIII iv iv V7 V7",
];
/// Four-bar vamps, for the intro.
const SKA_VAMP_MAJ: &[&str] = &["I+IV V7+IV I+IV V7+IV", "I I IV V7", "I IV V7 IV", "I vi IV V7"];
const SKA_VAMP_MIX: &[&str] = &["I bVII IV I", "I+bVII IV+I I+bVII IV+V7", "I I bVII IV"];
const SKA_VAMP_MIN: &[&str] = &["i+bVII bVI+V7 i+bVII bVI+V7", "i i iv V7", "i iv V7 iv", "i bVII bVI V7"];
/// The third wave's: verses (A, home again), choruses (B, ending on the
/// dominant or the bVII), bridges (C), minor mostly (i-bVI-bIII-bVII and
/// its kin), and intros.
const SKA_TW_MIN_A: &[&str] = &[
    "i bVI bIII bVII i bVI bVII i",
    "i i bVI bVI bIII bIII bVII i",
    "i bVII bVI bVII i bVII bVI+bVII i",
    "i iv bVII bIII bVI iv V7 i",
    "i+bVI bIII+bVII i+bVI bIII+bVII i+bVI bIII+bVII iv+bVII i",
    "i bIII bVII iv i bIII bVII+V7 i",
];
const SKA_TW_MIN_B: &[&str] = &[
    "bVI bVII i i bVI bVII V7 V7",
    "bVI bVII bIII bIII bVI bVII V7 V7",
    "iv iv i i bVI bVII V7 V7",
    "bIII bVII bVI bVI bIII bVII bVI bVII",
    "bVI bIII bVII i bVI bIII bVII bVII",
];
const SKA_TW_MIN_C: &[&str] = &[
    "bVI bVI bVII bVII i i bVII bVII",
    "iv iv bVI bVI bVII bVII V7 V7",
    "bIII bIII bVII bVII bVI bVI V7 V7",
    "i i bVI bVI iv iv V7 V7",
];
const SKA_TW_MAJ_A: &[&str] =
    &["I V vi IV I V IV+V I", "I IV vi V I IV V I", "I iii IV V I iii IV+V I", "I I IV IV vi vi V I"];
const SKA_TW_MAJ_B: &[&str] = &["IV V vi IV IV V V7 V7", "vi IV I V vi IV V7 V7", "IV IV I I vi vi V7 V7"];
const SKA_TW_MAJ_C: &[&str] = &["vi vi IV IV I I V V", "ii ii IV IV vi vi V7 V7", "IV IV vi vi IV IV V7 V7"];
const SKA_TW_VAMP_MIN: &[&str] = &["i bVI bIII bVII", "i bVII bVI bVII", "i i bVI bVII"];
const SKA_TW_VAMP_MAJ: &[&str] = &["I V vi IV", "I IV I V", "vi IV I V"];

/// Rhythms a bar of a head is made of (16th steps, lengths): quarters and
/// eighths, the 3+3+2 push, dotted figures, a bar starting on the
/// off-beat, one ending on the last off-beat (pushed onto the next one).
const SKA_CELLS: &[&[(u16, u16)]] = &[
    &[(0, 4), (4, 4), (8, 2), (10, 2), (12, 4)],
    &[(0, 3), (3, 3), (6, 2), (8, 4), (12, 2)],
    &[(0, 2), (2, 2), (4, 2), (6, 6), (14, 2)],
    &[(0, 6), (6, 2), (8, 2), (10, 4)],
    &[(2, 2), (4, 2), (6, 4), (10, 2), (12, 4)],
    &[(0, 3), (3, 1), (4, 3), (7, 1), (8, 4), (12, 2)],
    &[(0, 4), (6, 2), (8, 4), (14, 2)],
    &[(0, 2), (2, 4), (6, 2), (8, 2), (10, 4), (14, 2)],
    &[(4, 2), (6, 2), (8, 4), (12, 2), (14, 2)],
    &[(0, 2), (2, 2), (4, 4), (8, 2), (10, 2), (12, 2)],
];
/// A phrase's last bar: a long note, with room after it for an answer.
const SKA_CADENCE: &[&[(u16, u16)]] = &[
    &[(0, 4), (4, 4), (8, 4)],
    &[(0, 2), (2, 2), (4, 8)],
    &[(0, 3), (3, 3), (6, 6)],
    &[(0, 2), (2, 2), (4, 2), (6, 6)],
    &[(0, 8)],
];
/// A solo's bars: running eighths, a run of 16ths, three against four.
const SKA_SOLO_CELLS: &[&[(u16, u16)]] = &[
    &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 2), (10, 2), (12, 4)],
    &[(2, 2), (4, 1), (5, 1), (6, 2), (8, 4), (12, 2), (14, 2)],
    &[(0, 4), (4, 2), (6, 2), (8, 2), (10, 2), (12, 2), (14, 2)],
    &[(0, 1), (1, 1), (2, 1), (3, 1), (4, 2), (6, 2), (8, 6), (14, 2)],
    &[(0, 6), (6, 2), (8, 2), (10, 2), (12, 4)],
    &[(0, 2), (3, 3), (6, 2), (8, 2), (11, 3), (14, 2)],
    &[(0, 3), (3, 3), (6, 3), (9, 3), (12, 4)],
    &[(2, 2), (6, 2), (8, 1), (9, 1), (10, 2), (12, 2), (14, 2)],
];
/// A soloist's breath: nothing, or a pickup into the next bar.
const SKA_PICKUPS: &[&[(u16, u16)]] =
    &[&[], &[(12, 2), (14, 2)], &[(10, 2), (12, 1), (13, 1), (14, 2)], &[(9, 1), (10, 2), (12, 2), (14, 2)]];
/// A riff's bars: stabs on the off-beats, pushes.
const SKA_RIFFS: &[&[(u16, u16)]] = &[
    &[(2, 1), (4, 1), (6, 2), (10, 1), (12, 2)],
    &[(0, 2), (3, 1), (6, 2), (14, 2)],
    &[(2, 2), (6, 1), (8, 1), (10, 4)],
    &[(0, 1), (2, 1), (4, 1), (6, 4), (12, 1), (14, 1)],
    &[(6, 2), (8, 1), (10, 1), (12, 4)],
    &[(0, 3), (3, 3), (6, 2), (10, 2), (14, 2)],
];

/// The third wave's horn runs, a bar each: 16ths up or down the scale and
/// into eighths, eighths straight through, pairs of 16ths, a syncopated
/// line breaking into 16ths.
const SKA_TW_RUNS: &[&[(u16, u16)]] = &[
    &[(0, 1), (1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1), (7, 1), (8, 2), (10, 2), (12, 4)],
    &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 2), (10, 2), (12, 2), (14, 2)],
    &[(0, 2), (2, 1), (3, 1), (4, 2), (6, 1), (7, 1), (8, 2), (10, 1), (11, 1), (12, 4)],
    &[(0, 3), (3, 3), (6, 2), (8, 1), (9, 1), (10, 1), (11, 1), (12, 4)],
    &[(2, 1), (3, 1), (4, 1), (5, 1), (6, 2), (8, 2), (10, 2), (12, 2), (14, 2)],
    &[(0, 2), (2, 2), (4, 1), (5, 1), (6, 1), (7, 1), (8, 4), (12, 1), (13, 1), (14, 2)],
];

/// A ska section: its part, the strain it plays (0 A, 1 B, the third
/// wave's bridge 2 C), which time through that strain, whether it is the
/// head out, its instruments (the band's A or B: `which`), its soloist;
/// whether it is in the third wave's punk drive, and in half time.
#[derive(Clone, Copy, Default)]
struct SkaSec {
    part: u8,
    strain: u8,
    rep: u8,
    out: bool,
    dress: u8,
    solo: u8,
    punk: bool,
    half: bool,
}

/// A ska strain: eight bars of chords (two a bar), the head over them and
/// the stabs answering it (16ths from the strain's start, semitones above
/// the tonic).
#[derive(Clone)]
struct SkaStrain {
    chords: Vec<Harm>,
    mel: Vec<PNote>,
    ans: Vec<PNote>,
}

/// The ska piece in play.
#[derive(Clone, Default)]
struct Ska {
    /// 16ths a bar and a beat, and the meter's (and the style's) name
    bar_steps: u32,
    beat_steps: u32,
    meter: &'static str,
    two_tone: bool,
    third: bool,
    /// how late the off-beat eighths come (16ths): the first wave's shuffle
    shuffle: f32,
    /// the kick on every beat, the open hat on every off-beat, the organ's
    /// bubble (two stabs an off-beat), the organ holding chords this section
    four: bool,
    open: bool,
    bubble: bool,
    hold: bool,
    /// the intro's kind and the ending's
    intro: u8,
    end: u8,
    strains: Vec<SkaStrain>,
    /// the intro's vamp, the head's strains in order (AB or AABA), the sections
    vamp: Vec<Harm>,
    form: Vec<u8>,
    map: Vec<SkaSec>,
    /// this time through: the head, the answers, how the horns voice it
    mel: Vec<PNote>,
    ans: Vec<PNote>,
    harmony: u8,
    /// two-bar riffs over the home chord: the intro's, and the one behind a solo
    riff: Vec<PNote>,
    back: Vec<PNote>,
    /// the soloists (as loud as the lead's horn) and their registers (MIDI, about)
    solos: Vec<(Patch, i32)>,
    /// the walking bass's last note, the soloist's (above the tonic) and
    /// which way it goes, the piano's voicing
    bass_prev: i32,
    solo_prev: i32,
    solo_dir: i32,
    piano_v: Vec<i32>,
    /// the third wave's: this section's punk beat (0 the skank beat, 1 a
    /// rock beat), whether its power chords ring (or are palm-muted), the
    /// horn break's line
    drive: u8,
    ring: bool,
    run: Vec<PNote>,
}

/// A first-wave or 2-tone piece's form: an intro (a vamp, a horn riff
/// over it, or the drums leading in), the head (AB or AABA), as many solo
/// choruses (and a breakdown) as a minute and a half to two and a half
/// holds at bars `bar_s` seconds long (an AABA too long comes back from the
/// bridge, or is AB), the head out and the tag. The sections, the head's
/// strains in order, the solos, the intro's kind.
fn ska_form(r: &mut Rng, bar_s: f64, two_tone: bool) -> (Vec<(Sec, SkaSec)>, Vec<u8>, u32, u8) {
    let tag = if r.bit_chance() { 3 } else { 5 };
    let mut aaba = r.chance(0.5);
    let mut from_bridge = aaba && r.chance(0.5);
    let (mut solos, brk);
    loop {
        let n = if aaba { 32 } else { 16 };
        let base = 4 + n + if from_bridge { 16 } else { n } + tag;
        solos = 1;
        while ((base + solos * n) as f64) * bar_s < 95.0 && solos < 3 {
            solos += 1;
        }
        let t = (base + solos * n) as f64 * bar_s;
        if t > 150.0 && aaba {
            (aaba, from_bridge) = (!from_bridge, !from_bridge);
            continue;
        }
        brk = t + 8.0 * bar_s <= 150.0 && r.chance(0.5);
        break;
    }
    let form: Vec<u8> = if aaba { vec![0, 0, 1, 0] } else { vec![0, 1] };
    let organ = if two_tone || r.chance(0.5) { L_PAD } else { 0 };
    let piano = if !two_tone || r.chance(0.35) { L_DRONE } else { 0 };
    let rhythm = L_KICK | L_SNARE | L_HAT | L_OHAT | L_BASS | L_KEYS;
    let horns = L_LEAD | L_BELL | L_ARP;
    let intro = r.weighted(&[1.0, 1.2, 0.8]) as u8;
    let sx = |part: u8, strain: u8, rep: u8, dress: u8| SkaSec { part, strain, rep, dress, ..SkaSec::default() };
    let riffing = if intro == SKI_RIFF { horns } else { 0 };
    let mut plan = vec![(
        Sec {
            kind: INTRO,
            bars: 4,
            mask: rhythm | organ | riffing | if intro == SKI_VAMP { 0 } else { L_PERC },
            energy: 0.65,
        },
        sx(SK_INTRO, 0, 0, 0),
    )];
    // the head: the organ joins after the first strain, the piano leaves the bridge to it
    let mut reps = [0u8; 2];
    for (k, &st) in form.iter().enumerate() {
        let keys =
            if k == 0 { piano | if piano == 0 { organ } else { 0 } } else { organ | if st == 0 { piano } else { 0 } };
        let sec = Sec { kind: MAIN, bars: 8, mask: rhythm | horns | keys, energy: 0.72 + 0.04 * k as f32 };
        plan.push((sec, sx(SK_HEAD, st, reps[st as usize], st)));
        reps[st as usize] += 1;
    }
    // the solos, a chorus each, the riffs behind them
    let n = 8 * form.len() as u32;
    for k in 0..solos {
        let mask = rhythm | L_PERC | L_LEAD | L_CTR | if organ != 0 { organ } else { piano };
        let x = SkaSec { part: SK_SOLO, solo: k as u8, dress: 1 + (k % 2) as u8, ..SkaSec::default() };
        plan.push((Sec { kind: MAIN, bars: n, mask, energy: 0.8 + 0.05 * k as f32 }, x));
    }
    // the breakdown: the bass, the guitar and the drums, quietly
    if brk {
        let mask = L_KICK | L_SNARE | L_HAT | L_BASS | L_KEYS | L_PERC;
        plan.push((Sec { kind: BREAK, bars: 8, mask, energy: 0.5 }, sx(SK_BREAK, 0, 0, 2)));
    }
    for (k, &st) in form.iter().enumerate().skip(if from_bridge { 2 } else { 0 }) {
        let sec =
            Sec { kind: MAIN, bars: 8, mask: rhythm | horns | organ | piano | L_PERC, energy: 0.86 + 0.03 * k as f32 };
        plan.push((sec, SkaSec { out: true, ..sx(SK_HEAD, st, reps[st as usize], st) }));
        reps[st as usize] += 1;
    }
    let mask = rhythm | horns | organ | piano | L_PERC;
    plan.push((Sec { kind: OUTRO, bars: tag, mask, energy: 1.0 }, sx(SK_TAG, 0, 0, 0)));
    (plan, form, solos, intro)
}

/// The third wave's form: a horn line over the band in the punk drive, two
/// verses (A, the skank under the horns' tune, once or twice through) each
/// answered by a chorus (B, in the punk drive), the horn break (runs over
/// the chorus's chords), the bridge (C: a half-time breakdown, or quiet
/// and building back), the last chorus (once or twice through) and one hit
/// to end it.
fn ska_third_form(r: &mut Rng) -> Vec<(Sec, SkaSec)> {
    let ska = L_KICK | L_SNARE | L_HAT | L_OHAT | L_BASS | L_KEYS;
    let punk = L_KICK | L_SNARE | L_HAT | L_OHAT | L_BASS | L_DRONE | L_PERC;
    let horns = L_LEAD | L_BELL | L_ARP | L_PAD;
    // the band's B instruments in the punk drive
    let sx = |part: u8, strain: u8, rep: u8, punk: bool| SkaSec {
        part,
        strain,
        rep,
        punk,
        dress: punk as u8,
        ..SkaSec::default()
    };
    let mut plan = vec![(Sec { kind: INTRO, bars: 4, mask: punk | horns, energy: 0.8 }, sx(SK_INTRO, 0, 0, true))];
    for k in 0..2u8 {
        let e = 0.05 * k as f32;
        plan.push((Sec { kind: MAIN, bars: 8, mask: ska | horns, energy: 0.7 + e }, sx(SK_HEAD, 0, k, false)));
        plan.push((Sec { kind: MAIN, bars: 8, mask: punk | horns, energy: 0.85 + e }, sx(SK_HEAD, 1, k, true)));
    }
    plan.push((Sec { kind: MAIN, bars: 8, mask: punk | horns, energy: 0.9 }, sx(SK_RUN, 1, 0, true)));
    let bridge = if r.chance(0.55) {
        let x = SkaSec { half: true, dress: 2, ..sx(SK_BREAK, 2, 0, true) };
        (Sec { kind: BREAK, bars: 8, mask: punk | horns, energy: 0.75 }, x)
    } else {
        let mask = L_KICK | L_SNARE | L_HAT | L_BASS | L_KEYS | horns;
        (Sec { kind: BREAK, bars: 8, mask, energy: 0.5 }, SkaSec { dress: 2, ..sx(SK_BREAK, 2, 0, false) })
    };
    plan.push(bridge);
    let x = SkaSec { out: true, ..sx(SK_HEAD, 1, 2, true) };
    plan.push((Sec { kind: MAIN, bars: 16, mask: punk | horns, energy: 1.0 }, x));
    plan.push((Sec { kind: OUTRO, bars: 1, mask: punk | horns, energy: 1.0 }, sx(SK_TAG, 0, 0, true)));
    plan
}

/// Which of a bar's chords a note sounds over: 0 the first half's, 1 the
/// second's, 2 the next bar's (a note pushed onto it from the last off-beat).
fn ska_half(st: u16, len: u16) -> usize {
    if st >= 14 && len >= 2 {
        2
    } else if st >= 8 {
        1
    } else {
        0
    }
}

/// How long a horn holds a note `len` 16ths long: the short ones clipped (ska's horns are punchy).
fn ska_len(len: u16) -> f32 {
    match len {
        0 | 1 => 0.7,
        2 => 1.5,
        3 => 2.4,
        l => l as f32 - 0.6,
    }
}

/// A bar of a horn line in `cell`'s rhythm over the bar's chords `c` (its
/// halves', and the next bar's for a note pushed onto it), from `prev`
/// going `dir`: the first note and the strong ones (on the beat, long, or
/// pushed) on chord tones (the same, the next one along, or the one after),
/// the others stepping through the chord-scale, leaping by chord tones or
/// repeating (a riff does); turning at the edges of [lo, hi], and now and
/// then on a whim.
#[allow(clippy::too_many_arguments)]
fn ska_figure(
    r: &mut Rng,
    cell: &[(u16, u16)],
    c: [Harm; 3],
    mode: usize,
    prev: i32,
    dir: &mut i32,
    lo: i32,
    hi: i32,
) -> Vec<PNote> {
    let at = |v: &[i32], k: isize| v[k.clamp(0, v.len() as isize - 1) as usize];
    let mut p = prev.clamp(lo, hi);
    let mut v = Vec::with_capacity(cell.len());
    for (k, &(st, len)) in cell.iter().enumerate() {
        let h = c[ska_half(st, len)];
        let ct = in_range(&h.pcs(), lo, hi);
        let sc = in_range(&chord_scale(mode, h), lo, hi);
        let strong = st.is_multiple_of(4) || len >= 4 || ska_half(st, len) == 2;
        let d = *dir as isize;
        p = if k == 0 || strong {
            let i = nearest(&ct, p) as isize;
            at(&ct, i + d * r.weighted(&[0.25, 0.55, 0.2]) as isize)
        } else {
            match r.weighted(&[0.5, 0.3, 0.2]) {
                0 => at(&sc, nearest(&sc, p) as isize + d),
                1 => at(&ct, nearest(&ct, p) as isize + d),
                _ => sc[nearest(&sc, p)],
            }
        };
        let vel = match st % 4 {
            0 => 0.9,
            2 => 0.86,
            _ => 0.78,
        } + r.range(-0.04, 0.04);
        v.push(PNote { step: st, len, pitch: p, vel, grace: 0 });
        if p >= hi - 2 {
            *dir = -1;
        } else if p <= lo + 2 {
            *dir = 1;
        } else if r.chance(0.2) {
            *dir = -*dir;
        }
    }
    v
}

/// A phrase's last note brought to rest on the nearest of `targets`
/// (semitones above the tonic, in any octave), a tone of its chord.
fn ska_land(v: &mut [PNote], c: [Harm; 3], targets: &[i32], lo: i32, hi: i32) {
    if let Some(n) = v.last_mut() {
        let ct = in_range(&c[ska_half(n.step, n.len)].pcs(), lo, hi);
        let want: Vec<i32> = targets.iter().map(|&x| x + 12 * ((n.pitch - x) as f32 / 12.0).round() as i32).collect();
        let goal = want[nearest(&want, n.pitch)].clamp(lo, hi);
        n.pitch = ct[nearest(&ct, goal)];
    }
}

/// Include the next downbeat's harmony on a pushed horn note.
fn ska_refit(
    notes: &[PNote],
    from: [Harm; 3],
    to: [Harm; 3],
    mode: usize,
    lo: i32,
    hi: i32,
    varied: bool,
) -> Vec<PNote> {
    phrasing::refit(
        notes,
        |n| {
            let k = ska_half(n.step % 16, n.len);
            (from[k], to[k])
        },
        mode,
        lo,
        hi,
        varied,
    )
}

/// A strain's head: eight bars in two four-bar phrases, the first two bars
/// a motif that comes back fitted to the chords in bars five and six (bar
/// seven now and then in its rhythm again); bar four a half cadence, bar
/// eight home (a bridge's, on the dominant's tones). Where the head rests
/// at a bar's end (a cadence's, mostly) the low horns answer: two or three
/// stabs on the off-beats.
fn ska_tune(
    r: &mut Rng,
    chords: &[Harm],
    mode: usize,
    lo: i32,
    hi: i32,
    home: bool,
    varied: bool,
) -> (Vec<PNote>, Vec<PNote>) {
    let ch = |bar: usize| [chords[bar * 2], chords[bar * 2 + 1], chords[(bar * 2 + 2) % chords.len()]];
    let motif = [r.pick(SKA_CELLS), r.pick(SKA_CELLS)];
    let mut bars: Vec<Vec<PNote>> = Vec::with_capacity(8);
    let mut prev = r.pick(&[4, 7, 7, 12, 0]).clamp(lo, hi);
    let mut dir = if prev > (lo + hi) / 2 { -1 } else { 1 };
    for bar in 0..8 {
        let notes = if (bar == 4 || bar == 5) && r.chance(0.85) {
            ska_refit(&bars[bar - 4], ch(bar - 4), ch(bar), mode, lo, hi, varied)
        } else if bar == 3 || bar == 7 {
            let cell = r.pick(SKA_CADENCE);
            let mut v = ska_figure(r, cell, ch(bar), mode, prev, &mut dir, lo, hi);
            let targets: &[i32] = match (bar, home) {
                (7, true) => &[0, 12, 4],
                (7, false) => &[7, 11, 2],
                _ => &[7, 4, 2],
            };
            ska_land(&mut v, ch(bar), targets, lo, hi);
            v
        } else {
            let cell = match bar {
                0 | 1 => motif[bar],
                6 if r.chance(0.4) => motif[0],
                _ => r.pick(SKA_CELLS),
            };
            ska_figure(r, cell, ch(bar), mode, prev, &mut dir, lo, hi)
        };
        prev = notes.last().map_or(prev, |n| n.pitch);
        bars.push(notes);
    }
    let mut mel = Vec::new();
    let mut ans = Vec::new();
    for (bar, notes) in bars.iter().enumerate() {
        let st0 = 16 * bar as u16;
        mel.extend(notes.iter().map(|n| PNote { step: n.step + st0, ..*n }));
        let end = notes.last().map_or(0, |n| n.step + n.len);
        let last = notes.last().map_or(prev, |n| n.pitch);
        let k: u16 = if end <= 10 && r.chance(0.4) { 3 } else { 2 };
        if end + 2 * k <= 16 && r.chance(if bar % 4 == 3 { 0.85 } else { 0.4 }) {
            let c = ch(bar);
            let shape = r.below(3);
            for j in 0..k {
                let st = 16 - 2 * (k - j);
                let ct = in_range(&c[ska_half(st, 1)].pcs(), lo - 7, hi - 3);
                let j0 = nearest(&ct, last - 4) as isize;
                let d = match shape {
                    0 => 0,
                    1 => (j + 1 == k) as isize,
                    _ => 1 - j as isize,
                };
                let pitch = phrasing::run_note(&ct, j0 + d, varied);
                ans.push(PNote { step: st0 + st, len: 1, pitch, vel: if j + 1 == k { 0.95 } else { 0.85 }, grace: 0 });
            }
        }
    }
    (mel, ans)
}

/// Scoops: a few long notes on the beat or the off-beat come up from a
/// semitone or two below.
fn ska_scoops(r: &mut Rng, mel: &mut [PNote], p: f32) {
    for n in mel.iter_mut() {
        if n.len >= 3 && n.step.is_multiple_of(2) && n.grace == 0 && r.chance(p) {
            n.grace = r.pick(&[-1, -1, -2]);
        }
    }
}

/// A two-bar riff over the home chord: a cell of `cells` (stabs and
/// pushes; the third wave's runs), its second bar the same rhythm from
/// another chord tone (or another cell).
fn ska_riff(r: &mut Rng, home: Harm, mode: usize, lo: i32, hi: i32, cells: &[&[(u16, u16)]]) -> Vec<PNote> {
    let c = [home; 3];
    let ct = in_range(&home.pcs(), lo + 3, hi - 3);
    let mut dir = 1;
    let cell = r.pick(cells);
    let p = ct[r.below(ct.len())];
    let a = ska_figure(r, cell, c, mode, p, &mut dir, lo, hi);
    let cell2 = if r.chance(0.6) { cell } else { r.pick(cells) };
    let p = ct[r.below(ct.len())];
    let b = ska_figure(r, cell2, c, mode, p, &mut dir, lo, hi);
    a.into_iter().chain(b.into_iter().map(|n| PNote { step: n.step + 16, ..n })).collect()
}

/// The third wave's horn break: eight bars of runs over a strain's chords
/// (the first two bars back in the fifth and sixth, fitted to theirs), each
/// four-bar phrase closing on a long note.
fn ska_runs(r: &mut Rng, chords: &[Harm], mode: usize, lo: i32, hi: i32, varied: bool) -> Vec<PNote> {
    let ch = |bar: usize| [chords[bar * 2], chords[bar * 2 + 1], chords[(bar * 2 + 2) % chords.len()]];
    let mut bars: Vec<Vec<PNote>> = Vec::with_capacity(8);
    let mut prev = r.pick(&[0, 4, 7, 12]).clamp(lo, hi);
    let mut dir = if prev > (lo + hi) / 2 { -1 } else { 1 };
    for bar in 0..8 {
        let notes = if (bar == 4 || bar == 5) && r.chance(0.7) {
            ska_refit(&bars[bar - 4], ch(bar - 4), ch(bar), mode, lo, hi, varied)
        } else {
            let cell = if bar % 4 == 3 { r.pick(SKA_CADENCE) } else { r.pick(SKA_TW_RUNS) };
            ska_figure(r, cell, ch(bar), mode, prev, &mut dir, lo, hi)
        };
        prev = notes.last().map_or(prev, |n| n.pitch);
        bars.push(notes);
    }
    let mut run = Vec::new();
    for (bar, notes) in bars.iter().enumerate() {
        run.extend(notes.iter().map(|n| PNote { step: n.step + 16 * bar as u16, ..*n }));
    }
    run
}

/// A clean electric guitar's upstroke, muted after it speaks (a short
/// gate, a quick release): a bright string, the filter closing quickly.
fn ska_guitar_chop(r: &mut Rng) -> Patch {
    let p = Patch {
        ks: r.range(0.35, 0.6),
        ks_tone: r.range(0.72, 0.85),
        cutoff: r.range(2800.0, 4000.0),
        res: 0.15,
        env_amt: 0.8,
        fdec: 0.06,
        keytrack: 0.3,
        a: 0.001,
        d: 0.12,
        s: 0.4,
        r: 0.035,
        gain: 0.55,
        ..PATCH
    };
    // recorded: a guitar muted at the bridge
    ska_rec(p, samples::gm("Palm Muted Guitar"))
}

/// The skank on a clean guitar left to ring a little (a bridge pickup's twang).
fn ska_guitar_clean(r: &mut Rng) -> Patch {
    let p = Patch {
        filter: false,
        ks: r.range(0.5, 0.8),
        ks_tone: 0.88,
        a: 0.001,
        d: 0.3,
        s: 0.7,
        r: 0.07,
        gain: 0.5,
        ..PATCH
    };
    // recorded: a clean, bright electric guitar
    ska_rec(p, samples::gm("Funk Guitar"))
}

/// The third wave's skank: a guitar's chop with some crunch (an amp turned up).
fn ska_guitar_crunch(r: &mut Rng) -> Patch {
    let p = Patch {
        ks: r.range(0.3, 0.5),
        ks_tone: r.range(0.8, 0.9),
        cutoff: r.range(3000.0, 4200.0),
        res: 0.15,
        env_amt: 0.8,
        fdec: 0.06,
        keytrack: 0.3,
        a: 0.001,
        d: 0.12,
        s: 0.45,
        r: 0.035,
        drive: r.range(1.5, 3.0),
        gain: 0.45,
        ..PATCH
    };
    // recorded: the clean guitar into the drive
    match samples::gm("Clean Guitar") {
        Some(id) => Patch { drive: p.drive, ..ska_rec(p, Some(id)) },
        None => p,
    }
}

/// A distorted guitar for power chords, double-tracked (two saws a few
/// cents apart, left and right, the amp's mids pushed ahead of it, an "a"
/// formant, and driven hard).
fn ska_guitar_dist(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Saw,
        unison: 2,
        detune: r.range(6.0, 10.0),
        width: 1.0,
        wave2: Wave::Square,
        mix2: 0.3,
        vowel: 1,
        cutoff: r.range(3000.0, 4000.0),
        res: 0.2,
        env_amt: 1.0,
        fdec: 0.08,
        keytrack: 0.4,
        a: 0.002,
        d: 0.6,
        s: 0.7,
        r: 0.06,
        drive: r.range(5.0, 8.0),
        gain: 0.3,
        ..PATCH
    };
    ska_rec(p, samples::gm("Distortion Guitar"))
}

/// A fuzzier take: squares, an "o" ahead of the amp, driven harder.
fn ska_guitar_fuzz(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Square,
        pw: r.range(0.3, 0.45),
        vowel: 4,
        unison: 2,
        detune: r.range(5.0, 9.0),
        width: 1.0,
        wave2: Wave::Saw,
        mix2: 0.25,
        semi2: 12.0,
        cutoff: r.range(1200.0, 1800.0),
        res: 0.25,
        env_amt: 1.2,
        fdec: 0.1,
        keytrack: 0.4,
        a: 0.002,
        d: 0.7,
        s: 0.75,
        r: 0.06,
        drive: r.range(8.0, 12.0),
        gain: 0.28,
        ..PATCH
    };
    ska_rec(p, samples::gm("Overdrive Guitar"))
}

/// An upright piano, bright and a little hard (a high partial ringing on).
fn ska_piano_bright(r: &mut Rng) -> Patch {
    let p = Patch {
        filter: false,
        fm: r.range(1.5, 2.0),
        ratio: 1.0,
        fm_dec: 0.5,
        fm2: 1.0,
        ratio2: 4.0,
        fm2_dec: 0.04,
        a: 0.002,
        d: 2.0,
        s: 0.0,
        r: 0.25,
        gain: 0.3,
        ..PATCH
    };
    // recorded: an upright a little out of tune
    ska_rec(p, samples::gm("Honky-Tonk Piano"))
}

/// A Farfisa: thin, bright and buzzing (a narrow pulse, a saw an octave
/// up), a quick vibrato.
fn ska_farfisa_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: r.range(0.22, 0.32),
        wave2: Wave::Saw,
        mix2: 0.35,
        semi2: 12.0,
        cutoff: r.range(4000.0, 5500.0),
        res: 0.1,
        keytrack: 0.3,
        a: 0.003,
        d: 0.1,
        s: 1.0,
        r: 0.04,
        vib: 0.06,
        vib_rate: 6.5,
        gain: 0.11,
        ..PATCH
    }
}

/// The Farfisa: no recording of one; the nearest reeds, an accordion's
/// (one reed, not the musette's), its quick vibrato kept.
fn ska_farfisa(r: &mut Rng) -> Patch {
    let p = ska_farfisa_synth(r);
    rec_keep(p, samples::gm("Accordion"), 62.0, |q| Patch { vib: p.vib, vib_rate: p.vib_rate, ..q })
}

/// A Vox Continental: hollow (squares at the note and the octave), reedy, still.
fn ska_vox_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.5,
        wave2: Wave::Square,
        mix2: 0.45,
        semi2: 12.0,
        cutoff: r.range(3000.0, 4200.0),
        res: 0.12,
        keytrack: 0.3,
        a: 0.003,
        d: 0.1,
        s: 1.0,
        r: 0.05,
        gain: 0.11,
        ..PATCH
    }
}

/// The Vox Continental: no recording of one; a reed organ's (hollow,
/// reedy, still).
fn ska_vox(r: &mut Rng) -> Patch {
    rec(ska_vox_synth(r), samples::gm("Reed Organ"), 62.0)
}

/// A Hammond: drawbars (sines at the note and the octave, the sub-octave
/// under them), the Leslie's wobble.
fn ska_hammond(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: r.range(0.4, 0.7),
        semi2: 12.0,
        sub: r.range(0.3, 0.6),
        cutoff: 5000.0,
        keytrack: 0.0,
        a: 0.002,
        d: 0.1,
        s: 1.0,
        r: 0.06,
        vib: 0.05,
        vib_rate: 6.8,
        trem: 0.12,
        drive: 0.3,
        gain: 0.16,
        ..PATCH
    };
    Patch { a: p.a, ..ska_rec(p, samples::gm("Drawbar Organ")) }
}

/// An electric bass played with a pick: a saw's edge, the filter snapping shut.
fn ska_bass_pick(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Saw,
        wave2: Wave::Sine,
        mix2: 0.6,
        cutoff: r.range(500.0, 750.0),
        res: 0.15,
        env_amt: 1.6,
        fdec: 0.07,
        keytrack: 0.3,
        a: 0.002,
        d: 0.6,
        s: 0.45,
        r: 0.06,
        drive: 0.25,
        gain: 0.6,
        ..PATCH
    };
    ska_rec(p, samples::gm("Picked Bass"))
}

/// An electric bass played with the fingers: round, a little growl.
fn ska_bass_finger(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Tri,
        wave2: Wave::Saw,
        mix2: 0.15,
        sub: 0.35,
        cutoff: r.range(450.0, 650.0),
        res: 0.1,
        env_amt: 0.9,
        fdec: 0.12,
        keytrack: 0.3,
        a: 0.003,
        d: 0.9,
        s: 0.5,
        r: 0.07,
        drive: 0.2,
        gain: 0.75,
        ..PATCH
    };
    ska_rec(p, samples::gm("Fingered Bass"))
}

/// Flatwound strings muted at the bridge: a thump and a short tone.
fn ska_bass_flat(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.35,
        cutoff: r.range(350.0, 500.0),
        env_amt: 0.8,
        fdec: 0.05,
        keytrack: 0.2,
        a: 0.002,
        d: 0.35,
        s: 0.3,
        r: 0.05,
        gain: 0.85,
        ..PATCH
    };
    // recorded: a fingered bass, its top rolled off
    match samples::gm("Fingered Bass") {
        Some(id) => {
            Patch { filter: true, cutoff: 2.0 * p.cutoff, keytrack: p.keytrack, res: 0.0, ..ska_rec(p, Some(id)) }
        }
        None => p,
    }
}

/// An alto sax: brighter and lighter than the tenor.
fn ska_alto(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(2.4, 3.0),
        ratio: 1.0,
        fm_dec: 2.0,
        cutoff: r.range(3200.0, 4000.0),
        res: 0.2,
        keytrack: 0.4,
        a: 0.03,
        d: 0.4,
        s: 0.85,
        r: 0.1,
        vib: 0.2,
        vib_rate: 5.8,
        glide: 0.025,
        gain: 0.26,
        ..PATCH
    };
    ska_rec(p, samples::gm("Alto Sax"))
}

/// A melodica: a free reed blown, plain and a little nasal.
fn ska_melodica_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: r.range(0.38, 0.45),
        wave2: Wave::Saw,
        mix2: 0.25,
        vowel: 3,
        cutoff: 3200.0,
        keytrack: 0.3,
        a: 0.025,
        d: 0.3,
        s: 0.9,
        r: 0.06,
        trem: 0.06,
        vib_rate: 5.0,
        glide: 0.01,
        gain: 0.4,
        ..PATCH
    }
}

/// The melodica: no recording of one; a harmonica's, held straight (the
/// same free reed, blown).
fn ska_melodica(r: &mut Rng) -> Patch {
    rec(ska_melodica_synth(r), harmonica_rec("sus"), 72.0)
}

/// A flugelhorn: a trumpet's darker, rounder cousin.
fn ska_flugel(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 2,
        detune: 3.0,
        width: 0.1,
        wave2: Wave::Sine,
        mix2: 0.5,
        cutoff: r.range(850.0, 1100.0),
        res: 0.1,
        env_amt: 1.0,
        fdec: 0.15,
        keytrack: 0.6,
        a: 0.03,
        d: 0.4,
        s: 0.85,
        r: 0.1,
        vib: 0.12,
        vib_rate: 5.2,
        glide: 0.02,
        gain: 0.33,
        ..PATCH
    };
    // recorded: a trumpet, darker
    match samples::multi("trumpet", "auto") {
        Some(id) => Patch { filter: true, cutoff: 1.8 * p.cutoff, keytrack: 0.5, res: 0.0, ..ska_rec(p, Some(id)) },
        None => p,
    }
}

/// A baritone sax: low and reedy, a growl in it.
fn ska_bari(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(2.8, 3.4),
        ratio: 1.0,
        fm_dec: 1.5,
        cutoff: r.range(1500.0, 2000.0),
        res: 0.15,
        keytrack: 0.3,
        a: 0.03,
        d: 0.4,
        s: 0.85,
        r: 0.1,
        vib: 0.08,
        vib_rate: 5.0,
        glide: 0.03,
        gain: 0.3,
        ..PATCH
    };
    ska_rec(p, samples::gm("Baritone Sax"))
}

/// A jazz kit's bass drum, tuned and damped: a felt beater's thud.
fn ska_kit_kick_synth(r: &mut Rng) -> Vec<DrumPatch> {
    vec![DrumPatch {
        noise: 0.12,
        nmode: 0,
        ncut: 900.0,
        ndec: 0.03,
        ..kick(r, (100.0, 125.0), (55.0, 64.0), (0.28, 0.4), 0.1, 0.25)
    }]
}

/// The jazz kick: recorded, a jazz kit's.
fn ska_kit_kick(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(ska_kit_kick_synth(r), "Jazz", &[36])
}

/// 2-tone's kick: recorded, a rock kit's in a room (the synthesiser's the jazz kick).
fn ska_kit_kick_room(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(ska_kit_kick_synth(r), "Room", &[36])
}

/// The soft kick: recorded, a jazz kit's other bass drum.
fn ska_kit_kick_soft(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(kit_kick_soft_synth(r), "Jazz", &[35])
}

/// The cross-stick (the stick laid across the rim: a woody click with a
/// ring) and the snare, softly, for rolls and ghosts.
fn ska_kit_cross(r: &mut Rng) -> Vec<DrumPatch> {
    // recorded: a jazz kit's side stick and snare
    ska_kit_rec(ska_kit_cross_synth(r), "Jazz", &[37, 38])
}

fn ska_kit_cross_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let f = r.range(430.0, 540.0);
    let cross = DrumPatch {
        tone: 0.8,
        f0: f,
        f1: f,
        pdec: 1.0,
        tdec: 0.06,
        tone2: 0.5,
        ratio2: 2.3,
        noise: 0.5,
        nmode: 1,
        ncut: r.range(1800.0, 2500.0),
        nres: 0.35,
        ndec: 0.025,
        click: 0.25,
        gain: 0.8,
        ..DRUM
    };
    vec![cross, ska_kit_snare_synth(r)[1]]
}

/// A tight, high snare (a rimshot's crack) and its soft stroke.
fn ska_kit_snare(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(ska_kit_snare_synth(r), "Room", &[38, 38])
}

fn ska_kit_snare_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        tone: 0.5,
        f0: r.range(290.0, 330.0),
        f1: r.range(235.0, 260.0),
        pdec: 0.008,
        tdec: 0.08,
        tone2: 0.25,
        ratio2: 1.6,
        noise: 0.95,
        nmode: 1,
        ncut: r.range(3000.0, 4000.0),
        nres: 0.15,
        ndec: r.range(0.11, 0.15),
        click: 0.15,
        drive: 0.3,
        gain: 0.85,
        ..DRUM
    };
    vec![c, DrumPatch { tone: 0.3, ndec: 0.07, click: 0.0, gain: 0.55, ..c }]
}

/// Hi-hats, bright and tight; the open one a short "tss" with the skank.
fn ska_kit_hats(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(hats(r, 8500.0, 0.035, 0.16, 0.35, 0.7), "Standard", &[42, 46])
}

/// A ride: recorded, a standard kit's.
fn ska_kit_ride(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(kit_ride_synth(r), "Standard", &[51, 51])
}

/// A crash: recorded, a standard kit's.
fn ska_kit_crash(r: &mut Rng) -> Vec<DrumPatch> {
    ska_kit_rec(crash(r), "Standard", &[49])
}

/// Percussion: [the cross-stick, three toms, a tambourine's jingle].
fn ska_kit_toms(r: &mut Rng) -> Vec<DrumPatch> {
    let tom = |f: f32| DrumPatch {
        tone: 1.0,
        f0: f * 1.4,
        f1: f,
        pdec: 0.04,
        tdec: 0.35,
        noise: 0.15,
        nmode: 0,
        ncut: 1800.0,
        ndec: 0.05,
        gain: 0.75,
        ..DRUM
    };
    let base = r.range(95.0, 115.0);
    let jingle = kit_tambourine_synth(r)[0];
    let cross = ska_kit_cross_synth(r)[0];
    let v = vec![cross, tom(base), tom(base * 1.33), tom(base * 1.7), DrumPatch { gain: 0.5, ..jingle }];
    // recorded: a kit in a room, its side stick, three toms, a tambourine
    ska_kit_rec(v, "Room", &[37, 45, 48, 50, 54])
}

/// A splash: a small cymbal, bright and quick.
fn ska_kit_splash(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![DrumPatch { ndec: r.range(0.7, 1.0), ncut: r.range(5500.0, 7000.0), ..crash(r)[0] }];
    ska_kit_rec(v, "Standard", &[55])
}

/// The third wave's trumpet: bright and hard-edged, a section player's.
fn ska_trumpet(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 2,
        detune: 4.0,
        width: 0.1,
        cutoff: r.range(2200.0, 2800.0),
        res: 0.2,
        env_amt: 1.6,
        fdec: 0.08,
        keytrack: 0.6,
        a: 0.012,
        d: 0.3,
        s: 0.8,
        r: 0.06,
        vib: 0.08,
        vib_rate: 5.5,
        glide: 0.012,
        gain: 0.28,
        ..PATCH
    };
    ska_rec(p, samples::multi("trumpet", "auto"))
}

/// The third wave's tenor sax: more reed in it than the jazz band's.
fn ska_tenor(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(3.0, 3.8),
        ratio: 1.0,
        fm_dec: 2.0,
        cutoff: r.range(3500.0, 4500.0),
        res: 0.2,
        keytrack: 0.4,
        a: 0.025,
        d: 0.4,
        s: 0.85,
        r: 0.1,
        vib: 0.15,
        vib_rate: 5.5,
        glide: 0.02,
        gain: 0.26,
        ..PATCH
    };
    ska_rec(p, samples::multi("tenor_sax", "auto"))
}

/// The third wave's trombone: brassier, blown harder.
fn ska_bone(r: &mut Rng) -> Patch {
    let p = Patch {
        cutoff: r.range(1500.0, 2000.0),
        res: 0.2,
        env_amt: 1.4,
        fdec: 0.12,
        keytrack: 0.5,
        a: 0.02,
        d: 0.4,
        s: 0.85,
        r: 0.08,
        vib: 0.06,
        vib_rate: 5.0,
        glide: 0.04,
        gain: 0.3,
        ..PATCH
    };
    ska_rec(p, samples::multi("trombone", "auto"))
}

/// The third wave's rock kick: punchy, the beater's snap on top.
fn ska_kit_punk_kick(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![DrumPatch {
        noise: 0.5,
        nmode: 0,
        ncut: 6000.0,
        ndec: 0.02,
        ..kick(r, (130.0, 160.0), (50.0, 58.0), (0.22, 0.3), 1.0, 0.4)
    }];
    ska_kit_rec(v, "Power", &[36])
}

/// The third wave's rock snare: a fat crack, the wires ringing; and its soft stroke.
fn ska_kit_punk_snare(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        tone: 0.6,
        f0: r.range(220.0, 260.0),
        f1: r.range(180.0, 200.0),
        pdec: 0.01,
        tdec: 0.1,
        tone2: 0.3,
        ratio2: 1.5,
        noise: 1.0,
        nmode: 1,
        ncut: r.range(2500.0, 3500.0),
        nres: 0.1,
        ndec: r.range(0.16, 0.22),
        click: 0.2,
        drive: 0.4,
        gain: 0.9,
        ..DRUM
    };
    ska_kit_rec(vec![c, DrumPatch { tone: 0.3, ndec: 0.08, click: 0.0, gain: 0.55, ..c }], "Power", &[38, 38])
}

/// `p` played on a recorded instrument (`id`) when the samples are in: its
/// gain (the levelling sets it), glide, bend and release kept.
fn ska_rec(p: Patch, id: Option<u16>) -> Patch {
    match id {
        Some(samp) => Patch { samp, gain: p.gain, glide: p.glide, bend: p.bend, r: p.r, ..SAMPLED },
        None => p,
    }
}

/// A kit's hits played on a recorded kit's `keys` (one for each kind) when
/// the samples are in, each as loud as its patch's gain has it.
fn ska_kit_rec(v: Vec<DrumPatch>, kit: &str, keys: &[u8]) -> Vec<DrumPatch> {
    v.into_iter()
        .zip(keys)
        .map(|(d, &key)| match samples::drum(kit, key) {
            Some(samp) => DrumPatch { samp, gain: d.gain, ..DRUM },
            None => d,
        })
        .collect()
}

/// A recording summed to mono, through the patch's four-pole low-pass (at
/// the top of its range, 9 kHz, unless it has a cutoff of its own).
fn ska_mono(p: &mut Patch) {
    if !p.filter {
        (p.filter, p.cutoff, p.keytrack, p.env_amt, p.res) = (true, 9000.0, 0.0, 0.0, 0.0);
    }
    p.poles4 = true;
}

/// A recorded instrument's level (or a recorded kit's) on channel `ch` in
/// `style`, against the synthesiser's there: measured over whole pieces, a
/// channel alone, the recordings against the synthesiser's patches
/// levelled alike (the levelling's long note and early window read short
/// chops, plucks and horn stabs, and the recordings' own decays, otherwise
/// than the music plays them). But the third wave's snare 4 dB under the
/// synthesiser's: that one was up to brighten a dark mix, and the recorded
/// kit is bright.
fn ska_rec_trim(style: u8, ch: usize) -> f32 {
    let db = match (ch, style) {
        (CH_KEYS, SKS_FIRST) => -0.4,
        (CH_KEYS, SKS_TWO) => 3.0,
        (CH_KEYS, _) => 4.5,
        (CH_PAD, SKS_FIRST) => 1.0,
        (CH_PAD, SKS_TWO) => 0.5,
        (CH_PAD, _) => -8.1,
        (CH_DRONE, SKS_FIRST) => 2.0,
        (CH_DRONE, SKS_TWO) => 1.0,
        (CH_DRONE, _) => 2.3,
        (CH_BASS, SKS_FIRST) => -1.3,
        (CH_BASS, SKS_TWO) => 1.4,
        (CH_BASS, _) => 4.7,
        (CH_ARP, SKS_FIRST) => -1.6,
        (CH_ARP, SKS_TWO) => -3.4,
        (CH_ARP, _) => -4.1,
        (CH_LEAD, SKS_FIRST) => -3.4,
        (CH_LEAD, SKS_TWO) => -2.8,
        (CH_LEAD, _) => -1.3,
        (CH_BELL, SKS_THIRD) => -5.8,
        (CH_BELL, _) => -3.0,
        (CH_KICK, SKS_FIRST) => 0.6,
        (CH_KICK, SKS_TWO) => 3.9,
        (CH_KICK, _) => 1.6,
        (CH_SNARE, SKS_FIRST) => -2.6,
        (CH_SNARE, SKS_TWO) => -2.5,
        (CH_SNARE, _) => -5.1,
        (CH_HAT, SKS_FIRST) => -8.2,
        (CH_HAT, _) => -3.0,
        (CH_PERC, SKS_TWO) => 2.9,
        (CH_PERC, _) => 4.7,
        (CH_CYM, SKS_FIRST) => -3.3,
        (CH_CYM, _) => 3.4,
        _ => 0.0,
    };
    10f32.powf(db / 20.0)
}

/// `ska_rec_trim`'s, more for each recording on a channel in a style
/// (dB): measured as the acoustic genres' trims are (each forced on both
/// halves of its channel's pair, the channel alone, K-weighted against its
/// synthesiser's twin; 20-70 seeds' first 90 s by style), on the bank that
/// evens each CC0 root and velocity layer. The stand-ins: the Farfisa's
/// accordion, the melodica's harmonica, the Wurlitzer's FM piano; the CC0
/// horns, saxes and bass (`ska_rec_trim`'s channel levels were measured on
/// the bank before it was evened); `lp`: the tenor horn's trombone and the
/// flugelhorn's trumpet, darker through their low-pass, which the
/// levelling reads otherwise.
fn ska_rec_more(style: u8, ch: usize, p: &Patch) -> f32 {
    let is = |key: &str| rec_is(p.samp, key);
    let lp = p.filter;
    // (a recording standing in for a SoundFont preset, `samples::GM_RECORDED`'s:
    // the skank's guitars, 2026-11-12, over 12 seeds' first 100 s, the
    // channel alone. `loudness` passes over a note's first 30 ms, where the
    // SoundFont's muted guitar had most of its sound: it was levelled 9.8 dB
    // up, the chop's balance was set there, and a recording that speaks
    // after 20 ms is levelled as it sounds)
    let stands = |key: &str| is(key) && samples::stands_in(key);
    let db = match (ch, style) {
        (CH_KEYS, _) if stands("Palm Muted Guitar") => 8.8,
        (CH_KEYS, SKS_FIRST | SKS_TWO) if stands("Funk Guitar") => 4.0,
        (CH_DRONE, SKS_THIRD) if stands("Distortion Guitar") || stands("Overdrive Guitar") => -1.8,
        (CH_PAD, SKS_TWO) if is("Accordion") => 2.2,
        (CH_PAD, SKS_THIRD) if is("tenor_sax:auto") => 6.5,
        (CH_LEAD, SKS_TWO) if is("harmonica:sus") => 3.8,
        (CH_LEAD, SKS_FIRST) if is("harmonica:sus") => 9.1,
        (CH_LEAD, SKS_TWO) if is("trumpet:auto") && lp => -1.3,
        (CH_LEAD, SKS_TWO) if is("trumpet:auto") => -1.5,
        (CH_LEAD, SKS_FIRST) if is("trumpet:auto") && lp => 1.9,
        (CH_LEAD, SKS_FIRST) if is("trumpet:auto") => 2.3,
        (CH_LEAD, SKS_THIRD) if is("trumpet:auto") => -1.0,
        (CH_LEAD, SKS_FIRST) if is("tenor_sax:auto") => 3.7,
        (CH_BELL, _) if is("trombone:auto") && lp => 3.7,
        (CH_BELL, _) if is("trombone:auto") => 1.4,
        (CH_BELL, SKS_TWO) if is("tenor_sax:auto") => 2.6,
        (CH_BELL, SKS_FIRST) if is("tenor_sax:auto") => 6.0,
        (CH_BELL, SKS_THIRD) if is("tenor_sax:auto") => 3.5,
        (CH_BELL, SKS_TWO) if is("trumpet:auto") => 2.6,
        (CH_BELL, SKS_FIRST) if is("trumpet:auto") => 5.0,
        (CH_ARP, SKS_TWO) if is("trombone:auto") => -4.4,
        (CH_ARP, SKS_FIRST) if is("trombone:auto") => -2.7,
        (CH_ARP, SKS_THIRD) if is("trombone:auto") => -1.9,
        (CH_ARP, SKS_TWO) if is("tenor_sax:auto") => 0.8,
        (CH_ARP, SKS_FIRST) if is("tenor_sax:auto") => 2.2,
        (CH_ARP, SKS_THIRD) if is("tenor_sax:auto") => 2.8,
        (CH_BASS, SKS_FIRST) if is("contrabass:pizz") => 1.3,
        (CH_BASS, SKS_TWO) if is("contrabass:pizz") => -1.8,
        (CH_DRONE, SKS_TWO) if is("FM Electric Piano") => -1.1,
        (CH_DRONE, SKS_FIRST) if is("FM Electric Piano") => -2.5,
        _ => 0.0,
    };
    10f32.powf(db / 20.0)
}

/// The band's instruments that are other genres' too, recorded for ska: the
/// grand piano, the organs (their swells kept), the upright bass (a
/// contrabass plucked), the trumpet, the tenor sax, the trombone, the tenor
/// horn (a trombone, mellower), the muted trumpet.
fn ska_piano_rec(r: &mut Rng) -> Patch {
    ska_rec(piano_synth(r), samples::gm("Grand Piano"))
}

fn ska_organ_rec(r: &mut Rng) -> Patch {
    let p = pad_organ_synth(r);
    Patch { a: p.a, ..ska_rec(p, samples::gm("Rock Organ")) }
}

fn ska_organ_stab_rec(r: &mut Rng) -> Patch {
    let p = stab_organ_synth(r);
    Patch { a: p.a, ..ska_rec(p, samples::gm("Percussive Organ")) }
}

fn ska_upright_rec(r: &mut Rng) -> Patch {
    ska_rec(bass_upright_synth(r), samples::multi("contrabass", "pizz"))
}

fn ska_trumpet_rec(r: &mut Rng) -> Patch {
    ska_rec(trumpet_synth(r), samples::multi("trumpet", "auto"))
}

fn ska_sax_rec(r: &mut Rng) -> Patch {
    ska_rec(sax_synth(r), samples::multi("tenor_sax", "auto"))
}

fn ska_trombone_rec(r: &mut Rng) -> Patch {
    ska_rec(trombone_synth(r), samples::multi("trombone", "auto"))
}

fn ska_horn_rec(r: &mut Rng) -> Patch {
    let p = horn_synth(r);
    match samples::multi("trombone", "auto") {
        Some(id) => Patch { filter: true, cutoff: 1.5 * p.cutoff, keytrack: 0.5, res: 0.0, ..ska_rec(p, Some(id)) },
        None => p,
    }
}

fn ska_muted_rec(r: &mut Rng) -> Patch {
    ska_rec(muted_trumpet_synth(r), samples::gm("Harmon Mute Trumpet"))
}

/// Ska's instruments: the skank's (guitars, pianos, an organ stab; the
/// first wave's guitars alone), the organs, the pianos, the basses, the
/// lead horns, the second horns, the low ones; the kits; the soloists (and
/// their registers).
const P_SKA_CHOP: &[(&str, Make)] = &[
    ("muted guitar chop", ska_guitar_chop),
    ("clean guitar skank", ska_guitar_clean),
    ("piano", ska_piano_rec),
    ("bright upright piano", ska_piano_bright),
    ("organ stab", ska_organ_stab_rec),
];
const P_SKA_GUITAR: &[(&str, Make)] =
    &[("muted guitar chop", ska_guitar_chop), ("clean guitar skank", ska_guitar_clean)];
/// The third wave's: the skank, the distorted guitars, the sax beside the
/// trumpet, the bass, the lead and second horns; its kick and snare.
const P_SKA_PUNK_CHOP: &[(&str, Make)] =
    &[("crunchy guitar skank", ska_guitar_crunch), ("muted guitar chop", ska_guitar_chop)];
const P_SKA_DIST: &[(&str, Make)] = &[("distorted guitar", ska_guitar_dist), ("fuzz guitar", ska_guitar_fuzz)];
const P_SKA_SAX: &[(&str, Make)] = &[("tenor sax", ska_tenor), ("alto sax", ska_alto)];
const P_SKA_PUNK_BASS: &[(&str, Make)] =
    &[("electric bass, picked", ska_bass_pick), ("electric bass, fingers", ska_bass_finger)];
const P_SKA_TW_LEAD: &[(&str, Make)] = &[("trumpet", ska_trumpet), ("alto sax", ska_alto)];
const P_SKA_TW_HORN: &[(&str, Make)] = &[("trombone", ska_bone), ("tenor sax", ska_tenor)];
const K_SKA_PUNK_KICK: &[(&str, MakeKit)] = &[("rock kick", ska_kit_punk_kick)];
const K_SKA_PUNK_SNARE: &[(&str, MakeKit)] = &[("rock snare", ska_kit_punk_snare), ("tight snare", ska_kit_snare)];
const P_SKA_ORGAN: &[(&str, Make)] =
    &[("Farfisa", ska_farfisa), ("Vox Continental", ska_vox), ("Hammond", ska_hammond), ("organ", ska_organ_rec)];
const P_SKA_PIANO: &[(&str, Make)] =
    &[("piano", ska_piano_rec), ("bright upright piano", ska_piano_bright), ("Wurlitzer", ep_wurli)];
const P_SKA_BASS: &[(&str, Make)] = &[
    ("electric bass, picked", ska_bass_pick),
    ("electric bass, fingers", ska_bass_finger),
    ("flatwound bass", ska_bass_flat),
    ("upright bass", ska_upright_rec),
];
const P_SKA_LEAD: &[(&str, Make)] = &[
    ("trumpet", ska_trumpet_rec),
    ("alto sax", ska_alto),
    ("tenor sax", ska_sax_rec),
    ("melodica", ska_melodica),
    ("flugelhorn", ska_flugel),
    ("muted trumpet", ska_muted_rec),
];
const P_SKA_HORN: &[(&str, Make)] = &[
    ("trombone", ska_trombone_rec),
    ("tenor sax", ska_sax_rec),
    ("tenor horn", ska_horn_rec),
    ("alto sax", ska_alto),
    ("flugelhorn", ska_flugel),
];
const P_SKA_LOW: &[(&str, Make)] =
    &[("baritone sax", ska_bari), ("trombone", ska_trombone_rec), ("tenor sax", ska_sax_rec)];
const K_SKA_KICK: &[(&str, MakeKit)] = &[("jazz kick", ska_kit_kick), ("soft kick", ska_kit_kick_soft)];
const K_SKA_ROOM_KICK: &[(&str, MakeKit)] = &[("rock kick", ska_kit_kick_room), ("soft kick", ska_kit_kick_soft)];
const K_SKA_SNARE: &[(&str, MakeKit)] = &[("cross-stick", ska_kit_cross), ("tight snare", ska_kit_snare)];
const K_SKA_HAT: &[(&str, MakeKit)] = &[("hi-hats", ska_kit_hats), ("ride", ska_kit_ride)];
const K_SKA_PERC: &[(&str, MakeKit)] = &[("cross-stick, toms, tambourine", ska_kit_toms)];
const K_SKA_CYM: &[(&str, MakeKit)] = &[("crash", ska_kit_crash), ("splash", ska_kit_splash)];
const SKA_SOLOISTS: &[(&str, Make, i32)] = &[
    ("tenor sax", ska_sax_rec, 62),
    ("trumpet", ska_trumpet_rec, 72),
    ("trombone", ska_trombone_rec, 58),
    ("alto sax", ska_alto, 67),
];

fn band_ska(r: &mut Rng, s: &Synth, style: u8) -> Band {
    let third = style == SKS_THIRD;
    let mut b = Band::default();
    // the first wave's skank always a guitar's (the piano plays it on its own)
    let chop = match style {
        SKS_FIRST => P_SKA_GUITAR,
        SKS_TWO => P_SKA_CHOP,
        _ => P_SKA_PUNK_CHOP,
    };
    b.tone(r, s, CH_KEYS, chop, 64.0);
    b.tone(r, s, CH_PAD, if third { P_SKA_SAX } else { P_SKA_ORGAN }, 62.0);
    if third {
        b.tone(r, s, CH_DRONE, P_SKA_DIST, 48.0);
    } else {
        b.tone(r, s, CH_DRONE, P_SKA_PIANO, 60.0);
    }
    b.tone(r, s, CH_BASS, if third { P_SKA_PUNK_BASS } else { P_SKA_BASS }, 40.0);
    b.tone(r, s, CH_LEAD, if third { P_SKA_TW_LEAD } else { P_SKA_LEAD }, 72.0);
    b.tone(r, s, CH_BELL, if third { P_SKA_TW_HORN } else { P_SKA_HORN }, 62.0);
    b.tone(r, s, CH_ARP, P_SKA_LOW, 50.0);
    let kick = match style {
        SKS_FIRST => K_SKA_KICK,
        SKS_TWO => K_SKA_ROOM_KICK,
        _ => K_SKA_PUNK_KICK,
    };
    b.kit(r, s, CH_KICK, kick);
    b.kit(r, s, CH_SNARE, if third { K_SKA_PUNK_SNARE } else { K_SKA_SNARE });
    b.kit(r, s, CH_HAT, K_SKA_HAT);
    b.kit(r, s, CH_PERC, K_SKA_PERC);
    b.kit(r, s, CH_CYM, K_SKA_CYM);
    b
}

/// Ska's sounds: a jazz kit (the cross-stick more often in the first
/// wave; the third wave's a rock kit), the muted guitar's chop (the third
/// wave's crunchy, and its distorted guitar), a Hammond (first wave) or a
/// Farfisa or Vox (2-tone), the piano (the third wave's sax instead of the
/// organ, its guitar instead of the piano), an upright or fingered bass (a
/// picked one after the first wave), trumpet or alto, trombone or tenor,
/// baritone; a room; the first wave's record a little dull and crackling,
/// light in the bass, the chop forward; 2-tone and the third wave spread
/// wide. With the samples in, recordings play nearly all of it (each
/// instrument says which), brought to this balance by `ska_rec_trim`.
fn sounds_ska(r: &mut Rng, s: &mut Synth, style: u8) {
    let (first, two_tone, third) = (style == SKS_FIRST, style == SKS_TWO, style == SKS_THIRD);
    let ch = &mut s.ch;
    ch[CH_KICK].drums = match style {
        SKS_FIRST => ska_kit_kick(r),
        SKS_TWO => ska_kit_kick_room(r),
        _ => ska_kit_punk_kick(r),
    };
    ch[CH_SNARE].drums = if third {
        ska_kit_punk_snare(r)
    } else if r.chance(if two_tone { 0.2 } else { 0.6 }) {
        ska_kit_cross(r)
    } else {
        ska_kit_snare(r)
    };
    ch[CH_HAT].drums = ska_kit_hats(r);
    ch[CH_PERC].drums = ska_kit_toms(r);
    ch[CH_CYM].drums = ska_kit_crash(r);
    ch[CH_BASS].patch = match (first, r.bit_chance()) {
        (false, true) => ska_bass_pick(r),
        (true, true) => ska_upright_rec(r),
        _ => ska_bass_finger(r),
    };
    ch[CH_KEYS].patch = if third { ska_guitar_crunch(r) } else { ska_guitar_chop(r) };
    ch[CH_PAD].patch = match (style, r.bit_chance()) {
        (SKS_FIRST, _) => ska_hammond(r),
        (SKS_TWO, true) => ska_farfisa(r),
        (SKS_TWO, false) => ska_vox(r),
        (_, true) => ska_tenor(r),
        _ => ska_alto(r),
    };
    ch[CH_DRONE].patch = if third { ska_guitar_dist(r) } else { ska_piano_rec(r) };
    ch[CH_LEAD].patch = if third {
        ska_trumpet(r)
    } else if two_tone && r.bit_chance() {
        ska_alto(r)
    } else {
        ska_trumpet_rec(r)
    };
    ch[CH_BELL].patch = if third {
        ska_bone(r)
    } else if r.chance(0.6) {
        ska_trombone_rec(r)
    } else {
        ska_sax_rec(r)
    };
    ch[CH_ARP].patch = ska_bari(r);
    // each role as loud whichever instrument it drew (the band's others are
    // levelled to these); on a first-wave record the bass thinner and the
    // chop forward, up in the middle with the horns
    for (c, note, db) in [
        (CH_BASS, 40.0, if two_tone { -18.0 } else { -21.0 }),
        (
            CH_KEYS,
            64.0,
            match style {
                SKS_FIRST => -21.0,
                SKS_TWO => -26.0,
                _ => -25.0,
            },
        ),
        (CH_PAD, 62.0, -21.0),
        (CH_DRONE, if third { 48.0 } else { 60.0 }, if third { -21.0 } else { -19.0 }),
        (CH_LEAD, 72.0, -19.0),
        (CH_BELL, 62.0, -19.0),
        (CH_ARP, 50.0, -18.0),
    ] {
        let p = ch[c].patch;
        ch[c].patch = Patch { gain: p.gain * 10f32.powf(db / 20.0) / loudness(&p, note), ..p };
    }
    for (c, mono) in [
        (CH_BASS, true),
        (CH_LEAD, true),
        (CH_BELL, true),
        (CH_ARP, true),
        (CH_KEYS, false),
        (CH_PAD, third),
        (CH_DRONE, false),
    ] {
        ch[c].mono = mono;
    }
    // the first wave's jazz kit light (a felt beater's thud, the cross-stick
    // soft), the third wave's rock kit up front
    let (kick, snare) = match style {
        SKS_FIRST => (0.35, 0.32),
        SKS_TWO => (0.6, 0.45),
        _ => (0.45, 1.4),
    };
    mix(&mut ch[CH_KICK], kick, 0.0, 0.05, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], snare, 0.08, 0.18, 0.0, 0.0);
    mix(&mut ch[CH_HAT], if third { 0.98 } else { 0.7 }, 0.25, 0.06, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.35, -0.2, 0.12, 0.0, 0.0);
    mix(&mut ch[CH_CYM], 0.32, -0.3, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.5, 0.0, 0.04, 0.0, 0.0);
    mix(&mut ch[CH_KEYS], 0.4, -0.35, if third { 0.3 } else { 0.15 }, 0.04, 0.0);
    mix(&mut ch[CH_PAD], 0.5, 0.35, 0.18, 0.0, 0.0);
    mix(&mut ch[CH_DRONE], 0.4, 0.15, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_LEAD], if third { 0.88 } else { 0.7 }, 0.12, 0.22, 0.05, 0.0);
    mix(&mut ch[CH_BELL], 0.5, -0.22, 0.22, 0.03, 0.0);
    mix(&mut ch[CH_ARP], 0.36, -0.05, 0.18, 0.0, 0.0);
    // 2-tone spread wide: the guitar and the organ either side, the horns
    // apart, the piano and the hats out; the third wave's horn section
    // spread across, its distorted guitar wide of itself (left and right);
    // each as loud as nearer the middle
    let pans: &[(usize, f32)] = match style {
        SKS_TWO => &[
            (CH_KEYS, -0.8),
            (CH_PAD, 0.8),
            (CH_LEAD, 0.4),
            (CH_BELL, -0.7),
            (CH_ARP, 0.5),
            (CH_DRONE, 0.55),
            (CH_HAT, 0.55),
            (CH_PERC, -0.45),
            (CH_CYM, -0.45),
        ],
        SKS_THIRD => &[
            (CH_KEYS, -0.6),
            (CH_PAD, -0.35),
            (CH_LEAD, 0.3),
            (CH_BELL, 0.55),
            (CH_ARP, -0.5),
            (CH_DRONE, 0.0),
            (CH_HAT, 0.45),
            (CH_PERC, -0.4),
            (CH_CYM, -0.35),
        ],
        _ => &[],
    };
    let power = |p: f32| ((1.0 - p.abs()).powi(2) + 1.0) / 2.0;
    for &(c, pan) in pans {
        ch[c].gain *= (power(ch[c].pan) / power(pan)).sqrt();
        ch[c].pan = pan;
    }
    // a recorded kit brought to the balance the synthesiser's had
    for c in [CH_KICK, CH_SNARE, CH_HAT, CH_PERC, CH_CYM] {
        if ch[c].drums.iter().any(|d| d.samp != 0) {
            ch[c].gain *= ska_rec_trim(style, c);
        }
    }
    // the distorted guitar's speaker
    ch[CH_DRONE].lp = if third { 6500.0 } else { 20000.0 };
    if first {
        mix(&mut ch[CH_FX], 0.8, 0.0, 0.0, 0.0, 0.0);
        s.m.set_lp(r.range(10000.0, 14000.0));
        s.fx.crackle = r.range(0.02, 0.05);
        s.fx.crackle_rate = r.range(3.0, 8.0);
        s.fx.hiss = r.range(0.0008, 0.0015);
    } else {
        s.m.set_lp(20000.0);
        s.fx.crackle = 0.0;
        s.fx.hiss = 0.0;
    }
    s.rev.fb = r.range(0.76, 0.82);
    s.rev.damp = 0.45;
    s.rev_wet = match style {
        SKS_FIRST => 0.24,
        SKS_TWO => 0.18,
        _ => 0.22,
    };
    s.dly.fb = 0.15;
    s.dly.lpk = 0.3;
    s.dly_rev = 0.2;
    s.r2mode = R2_OFF;
    s.fx.wind_to = 0.0;
    s.fx.rain_to = 0.0;
    s.m.wow_to = 0.0;
    s.m.gain = 1.3;
    s.m.target = 0.195;
}

/// A bassline changed in `k` places: a note on or off, another note, an
/// accent or a slide.
fn mutate_bass(r: &mut Rng, p: &[Step; 16], mode: usize, k: usize) -> [Step; 16] {
    let mut p = *p;
    for _ in 0..k {
        let i = r.below(16);
        let x = &mut p[i];
        match r.below(4) {
            0 => x.on = !x.on || i == 0,
            1 => x.note = deg_semi(mode, r.pick(&[0, 0, 0, 7, 7, 2, 4, 6, -1])),
            2 => x.accent = !x.accent,
            _ => x.slide = !x.slide,
        }
    }
    p
}

/// A bassline for techno: acid (16ths, accents, slides) or rolling (offbeats).
fn new_bass(r: &mut Rng, mode: usize, style: u8) -> [Step; 16] {
    let mut p = [Step::default(); 16];
    if style == 0 {
        let dens = r.range(0.5, 0.8);
        for (i, x) in p.iter_mut().enumerate() {
            let on = i == 0 || r.chance(dens * if i % 4 == 0 { 1.25 } else { 1.0 });
            let deg = r.pick(&[0, 0, 0, 0, 0, 0, 7, 7, 7, 2, 4, 6, -1]);
            *x = Step { on, note: deg_semi(mode, deg), accent: r.chance(0.28), slide: r.chance(0.2) };
        }
    } else {
        let cell: [bool; 4] =
            r.pick(&[[false, false, true, false], [false, false, true, true], [false, true, true, true]]);
        for (i, x) in p.iter_mut().enumerate() {
            let octave = r.chance(0.12);
            *x = Step { on: cell[i % 4], note: if octave { 12 } else { 0 }, accent: i % 4 == 2, slide: false };
        }
    }
    p
}

// ---------------------------------------------------------------- sounds

fn mix(c: &mut Channel, gain: f32, pan: f32, rev: f32, dly: f32, duck: f32) {
    c.gain = gain;
    c.chorus = 0.0;
    c.double = 0.0;
    c.pan = pan;
    c.rev = rev;
    c.dly = dly;
    c.rev2 = 0.0;
    c.duck = duck;
    c.lp_base = 20000.0;
}

fn kick(r: &mut Rng, f0: (f32, f32), f1: (f32, f32), tdec: (f32, f32), click: f32, drive: f32) -> DrumPatch {
    DrumPatch {
        tone: 1.0,
        f0: r.range(f0.0, f0.1),
        f1: r.range(f1.0, f1.1),
        pdec: r.range(0.022, 0.04),
        tdec: r.range(tdec.0, tdec.1),
        click,
        drive,
        ..DRUM
    }
}

fn hats(r: &mut Rng, cut: f32, closed: f32, open: f32, metal: f32, gain: f32) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 2,
        ncut: cut * r.range(0.85, 1.15),
        nres: 0.15,
        ndec: closed * r.range(0.8, 1.25),
        metal: metal * r.range(0.6, 1.2),
        mf: r.range(1.0, 1.6),
        gain,
        ..DRUM
    };
    vec![c, DrumPatch { ndec: open * r.range(0.8, 1.25), gain: gain * 0.85, ..c }]
}

fn percs(r: &mut Rng) -> Vec<DrumPatch> {
    let rim = DrumPatch {
        tone: 0.7,
        f0: r.range(1500.0, 2200.0),
        pdec: 1.0,
        tdec: 0.04,
        noise: 0.5,
        nmode: 1,
        ncut: 2500.0,
        nres: 0.3,
        ndec: 0.025,
        gain: 0.6,
        ..DRUM
    };
    let rim = DrumPatch { f1: rim.f0, ..rim };
    let tom = |f: f32| DrumPatch {
        tone: 1.0,
        f0: f * 1.5,
        f1: f,
        pdec: 0.05,
        tdec: 0.45,
        noise: 0.12,
        nmode: 0,
        ncut: 1500.0,
        ndec: 0.06,
        gain: 0.8,
        ..DRUM
    };
    let base = r.range(90.0, 120.0);
    let shaker = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(5500.0, 7500.0),
        nres: 0.2,
        ndec: 0.08,
        natt: 0.01,
        gain: 0.6,
        ..DRUM
    };
    vec![rim, tom(base), tom(base * 1.33), tom(base * 1.78), shaker]
}

fn crash(r: &mut Rng) -> Vec<DrumPatch> {
    vec![DrumPatch {
        noise: 1.0,
        nmode: 2,
        ncut: r.range(3500.0, 5500.0),
        nres: 0.1,
        ndec: r.range(1.6, 2.6),
        natt: 0.001,
        metal: 0.5,
        mf: r.range(2.0, 3.0),
        gain: 0.7,
        ..DRUM
    }]
}

// ---------------------------------------------------------------- the instruments

/// An instrument of a palette: its name and how to make one (each a little
/// different).
type Make = fn(&mut Rng) -> Patch;
/// A drum kit for one channel, its kinds in the channel's order.
type MakeKit = fn(&mut Rng) -> Vec<DrumPatch>;

/// How loud a patch plays: the RMS of one note at `note`, velocity 0.8, over
/// 0.12 s after a short attack (the patch's own attack would only delay it);
/// a sampled one's loudest 0.12 s of its first 0.45 s.
fn loudness(p: &Patch, note: f32) -> f32 {
    loudness_in(p, note, samples::bank())
}

/// `loudness`, a sampled patch's zones from `bank`.
fn loudness_in(p: &Patch, note: f32, bank: Option<&Bank>) -> f32 {
    let q = Patch { a: p.a.min(0.03), ..*p };
    let mut v = VOICE;
    v.start(&q, note, 0.8, (0.5 * SR) as i64, false, 0x1234_5679, bank, 0);
    if v.sm.n > 0 {
        // a recording speaks in its own time (a bowed string's swell): its
        // loudest 0.12 s of the gate's first 0.45 s
        const N: usize = (0.45 * SR) as usize / BLOCK;
        let mut e = [0.0f32; N];
        let mut buf = [[0.0f32; 2]; BLOCK];
        for x in e.iter_mut() {
            buf.fill([0.0; 2]);
            v.render(1.0, &mut buf, bank);
            *x = buf.iter().map(|x| x[0] * x[0] + x[1] * x[1]).sum::<f32>();
        }
        let (skip, w) = ((0.03 * SR) as usize / BLOCK, (0.12 * SR) as usize / BLOCK);
        let most = e[skip..].windows(w).map(|x| x.iter().sum::<f32>()).fold(0.0, f32::max);
        return (most / (2 * w * BLOCK) as f32).sqrt().max(1e-5);
    }
    let mut buf = [[0.0f32; 2]; BLOCK];
    let (mut sum, mut n) = (0.0f32, 0usize);
    for k in 0..(0.15 * SR) as usize / BLOCK {
        buf.fill([0.0; 2]);
        v.render(1.0, &mut buf, bank);
        if k * BLOCK >= (0.03 * SR) as usize {
            sum += buf.iter().map(|x| x[0] * x[0] + x[1] * x[1]).sum::<f32>();
            n += 2 * BLOCK;
        }
    }
    (sum / n.max(1) as f32).sqrt().max(1e-5)
}

/// A piece's instruments: two for each tonal role (A and B: verses one,
/// choruses and bridges the other, give or take), and two kits for each drum
/// channel; swapped at section boundaries, each note keeping the patch it
/// began with. (And the note each tonal pair was levelled at.)
#[derive(Clone, Default)]
struct Band {
    tones: Vec<(usize, [Patch; 2], f32)>,
    kits: Vec<(usize, [Vec<DrumPatch>; 2])>,
}

/// `p` brought to the loudness of `orig` at `note`.
/// The vibrato each recording has of its own, held: its pitch's standard
/// deviation in cents, as `vibrato_survey` measures it.
const OWN_VIOLINS: f32 = 4.1;
const OWN_VIOLIN: f32 = 9.8;
const OWN_GM_VIOLIN: f32 = 13.1;
const OWN_TRUMPET: f32 = 9.5;
const OWN_GM_TRUMPET: f32 = 5.4;

/// A recording (`q`) played with the vibrato its synthesiser's patch `p`
/// asks for (`vib`, a sine's depth in semitones, at `vib_rate`), less what
/// the recording has of its own (`own`, cents): the two add as their
/// squares do. Most recordings are near straight (a section's players blur
/// theirs; a held trumpet's is 2 cents), and a style's (mariachi's violins
/// and trumpets, a film score's) is wide. The synthesiser's patch as it is.
fn add_vib(q: Patch, p: &Patch, own: f32) -> Patch {
    if q.samp == 0 {
        return q;
    }
    let want = p.vib * 100.0 / std::f32::consts::SQRT_2;
    let add = (want * want - own * own).max(0.0).sqrt() * std::f32::consts::SQRT_2 / 100.0;
    Patch { vib: add, vib_rate: p.vib_rate, ..q }
}

fn levelled(orig: &Patch, note: f32, p: Patch) -> Patch {
    Patch { gain: p.gain * (loudness(orig, note) / loudness(&p, note)).clamp(0.2, 5.0), ..p }
}

/// `p` played by the recorded instrument `id` when the samples are in (else
/// `p` itself), as loud as `p` at `note`. Kept from `p`: what the composer
/// reads of a patch (the attack: whether a chord is held; the sustain and
/// the string: whether the keys die away), the release, glide and bend. The
/// recording's own tone, vibrato and decay take the oscillators' place, the
/// filter and the drive off (`rec_through` keeps them). `p` is made first
/// either way (the same draws), so a seed plays the same notes with the
/// samples or without, and without them the same music, byte for byte.
fn rec(p: Patch, id: Option<u16>, note: f32) -> Patch {
    let Some(samp) = id else { return p };
    let q = Patch {
        samp,
        gain: p.gain,
        a: p.a,
        d: p.d,
        s: p.s,
        r: p.r,
        ks: p.ks,
        ks_tone: p.ks_tone,
        glide: p.glide,
        bend: p.bend,
        ..SAMPLED
    };
    levelled(&p, note, q)
}

/// `rec`, the recording through all the patch has after its oscillators:
/// the filter and its envelope (a 303's sweep), the vowel, the drive, the
/// vibrato and tremolo. For a synthesiser's sound whose recording is a
/// synthesiser's too.
fn rec_through(p: Patch, id: Option<u16>, note: f32) -> Patch {
    let Some(samp) = id else { return p };
    levelled(&p, note, Patch { samp, ..p })
}

/// `rec_through`, the recording shaped by the patch's decay and sustain as
/// well (`Patch::shaped`): a synthesiser's pluck or stab played from a
/// recording of a synthesiser's held tone, dying away as the patch does.
fn rec_shaped(p: Patch, id: Option<u16>, note: f32) -> Patch {
    let Some(samp) = id else { return p };
    levelled(&p, note, Patch { samp, shaped: true, ..p })
}

/// A kit's kinds played by recorded hits when the samples are in (`ids`,
/// one for each kind in order; None, or a kind past the list, keeps the
/// synthesiser's), each at its kind's gain (`samples::CAL_DRUM` brings a
/// recorded hit to about a synthesised one's loudness), the drive off.
fn rec_kit(v: Vec<DrumPatch>, ids: &[Option<u16>]) -> Vec<DrumPatch> {
    v.into_iter()
        .enumerate()
        .map(|(k, d)| match ids.get(k) {
            Some(&Some(samp)) => DrumPatch { samp, gain: d.gain, ..DRUM },
            _ => d,
        })
        .collect()
}

/// A kit's recorded hits `db` louder (the synthesiser's left as they are): a
/// recorded kit brought to its synthesiser's level over whole pieces (`rec_kit`
/// sets each hit to its kind's gain, but a recording's own level and decay
/// differ from the synthesiser's hit's).
fn kit_trim(v: Vec<DrumPatch>, db: f32) -> Vec<DrumPatch> {
    let g = 10f32.powf(db / 20.0);
    v.into_iter().map(|d| if d.samp != 0 { DrumPatch { gain: d.gain * g, ..d } } else { d }).collect()
}

impl Band {
    /// Channel `ch`'s pair: the role's tuned original (sometimes) or a pick
    /// from `pal`, and another pick, both brought to the original's
    /// loudness at `note`.
    fn tone(&mut self, r: &mut Rng, s: &Synth, ch: usize, pal: &[(&str, Make)], note: f32) {
        let orig = s.ch[ch].patch;
        let level = |p: Patch| levelled(&orig, note, p);
        let ia = if r.chance(0.35) { None } else { Some(r.below(pal.len())) };
        let mut ib = r.below(pal.len());
        if Some(ib) == ia {
            ib = (ib + 1 + r.below(pal.len() - 1)) % pal.len();
        }
        let a = ia.map_or(orig, |i| level((pal[i].1)(r)));
        let b = level((pal[ib].1)(r));
        self.tones.push((ch, [a, b], note));
    }

    /// Channel `ch`'s kits: the original and one from `kits`.
    fn kit(&mut self, r: &mut Rng, s: &Synth, ch: usize, kits: &[(&str, MakeKit)]) {
        let orig = s.ch[ch].drums.clone();
        let alt = (r.pick(kits).1)(r);
        let [a, b] = if r.bit_chance() { [orig, alt] } else { [alt, orig] };
        self.kits.push((ch, [a, b]));
    }
}

// -- pads

/// A string section, slow to speak (the synthesiser's).
fn pad_strings_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 3,
        detune: r.range(18.0, 28.0),
        width: 1.0,
        cutoff: r.range(2500.0, 4000.0),
        res: 0.05,
        keytrack: 0.5,
        a: r.range(0.6, 1.2),
        d: 2.0,
        s: 0.9,
        r: 1.5,
        vib: 0.08,
        vib_rate: 5.0,
        gain: 0.14,
        ..PATCH
    }
}

fn pad_strings(r: &mut Rng) -> Patch {
    rec(pad_strings_synth(r), samples::gm("Strings Slow"), 60.0)
}

/// A brass pad: two saws through a swept low-pass; recorded, MuseScore
/// General's Synth Brass 1 (three saws, -7, 0 and +7 cents) through the same
/// filter and its sweep.
fn pad_brass(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 2,
        detune: 6.0,
        width: 0.5,
        cutoff: r.range(600.0, 900.0),
        res: 0.15,
        env_amt: 2.2,
        fdec: 0.6,
        keytrack: 0.4,
        a: 0.08,
        d: 1.0,
        s: 0.8,
        r: 0.6,
        gain: 0.15,
        ..PATCH
    };
    rec_through(p, samples::gm("Synth Brass 1"), 62.0)
}

/// Voices: "ah", "oh" or "oo" (the synthesiser's).
fn pad_choir_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 3,
        detune: r.range(8.0, 14.0),
        width: 0.8,
        vowel: r.pick(&[1, 4, 5]),
        cutoff: 3200.0,
        keytrack: 0.2,
        a: r.range(0.5, 1.2),
        d: 2.0,
        s: 0.9,
        r: 2.0,
        vib: 0.15,
        vib_rate: 5.0,
        gain: 0.3,
        ..PATCH
    }
}

/// The choir on its vowel: "ah" the choir's, "oh" and "oo" the voices'.
fn pad_choir(r: &mut Rng) -> Patch {
    let p = pad_choir_synth(r);
    rec(p, samples::gm(if p.vowel == 1 { "Choir Aahs" } else { "Voice Oohs" }), 60.0)
}

/// A glassy FM pad; recorded, Bowed Glass (a synthesiser's bell over a saw
/// stack), its swell under the pad's attack.
fn pad_glass(r: &mut Rng) -> Patch {
    let p = Patch {
        filter: false,
        fm: r.range(0.8, 1.4),
        ratio: r.pick(&[2.0, 3.0]),
        fm_dec: 3.0,
        a: r.range(0.5, 1.2),
        d: 3.0,
        s: 0.8,
        r: 2.5,
        gain: 0.2,
        ..PATCH
    };
    rec_through(p, samples::gm("Bowed Glass"), 60.0)
}

/// A shimmering pad (triangles and a sine an octave and more above, a
/// tremolo); recorded, Halo Pad (a synthesised voice over a saw stack)
/// through its filter and tremolo.
fn pad_shimmer(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Tri,
        unison: 3,
        detune: 6.0,
        width: 1.0,
        wave2: Wave::Sine,
        mix2: 0.4,
        semi2: r.pick(&[19.0, 24.0]),
        cutoff: 6000.0,
        keytrack: 0.3,
        a: r.range(0.8, 1.6),
        d: 3.0,
        s: 0.8,
        r: 3.0,
        trem: 0.25,
        vib_rate: r.range(5.0, 7.0),
        gain: 0.14,
        ..PATCH
    };
    rec_through(p, samples::gm("Halo Pad"), 60.0)
}

/// A warm triangle pad; recorded, Warm Pad (strings) through its 1.2 kHz
/// low-pass.
fn pad_warm(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Tri,
        unison: 3,
        detune: r.range(5.0, 9.0),
        width: 0.8,
        wave2: Wave::Sine,
        mix2: 0.6,
        cutoff: 1200.0,
        keytrack: 0.4,
        a: r.range(0.8, 1.8),
        d: 3.0,
        s: 0.9,
        r: 2.5,
        gain: 0.16,
        ..PATCH
    };
    rec_through(p, samples::gm("Warm Pad"), 62.0)
}

/// A drawbar organ (the synthesiser's).
fn pad_organ_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.5,
        wave2: Wave::Sine,
        mix2: 0.5,
        semi2: 12.0,
        sub: 0.3,
        cutoff: r.range(2000.0, 3000.0),
        keytrack: 0.3,
        a: 0.02,
        d: 0.1,
        s: 1.0,
        r: 0.15,
        trem: r.range(0.0, 0.15),
        vib_rate: 6.0,
        gain: 0.12,
        ..PATCH
    }
}

/// The drawbar organ recorded, its speaker's tremolo kept.
fn pad_organ(r: &mut Rng) -> Patch {
    let p = pad_organ_synth(r);
    rec_keep(p, samples::gm("Drawbar Organ"), 60.0, |q| Patch { trem: p.trem, vib_rate: p.vib_rate, ..q })
}

/// A dark pad: three saws under a resonant low-pass; recorded, Sweep Pad (two
/// detuned saw stacks) under the same filter.
fn pad_dark(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 3,
        detune: r.range(10.0, 18.0),
        width: 0.9,
        cutoff: r.range(400.0, 700.0),
        res: 0.25,
        keytrack: 0.3,
        a: 1.5,
        d: 2.0,
        s: 0.8,
        r: 2.5,
        gain: 0.16,
        ..PATCH
    };
    rec_through(p, samples::gm("Sweep Pad"), 60.0)
}

// -- keys and mallets

fn ep_rhodes_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(1.2, 2.0),
        ratio: 1.0,
        fm_dec: r.range(0.6, 1.2),
        fm2: r.range(0.4, 0.8),
        ratio2: r.pick(&[14.0, 13.0, 15.0]),
        fm2_dec: 0.05,
        a: 0.002,
        d: r.range(1.2, 2.0),
        s: r.range(0.3, 0.42),
        r: 0.35,
        trem: r.range(0.1, 0.25),
        vib_rate: r.range(3.0, 5.0),
        gain: 0.3,
        ..PATCH
    }
}

fn ep_rhodes(r: &mut Rng) -> Patch {
    rec_rhodes(ep_rhodes_synth(r), 62.0)
}

fn ep_wurli_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(2.0, 3.0),
        ratio: 1.0,
        fm_dec: 0.4,
        a: 0.002,
        d: 1.5,
        s: 0.3,
        r: 0.25,
        trem: r.range(0.15, 0.3),
        vib_rate: 5.5,
        drive: 0.6,
        gain: 0.28,
        ..PATCH
    }
}

/// The Wurlitzer: no recording of one; an FM electric piano through its
/// amplifier (the drive's bark, the tremolo).
fn ep_wurli(r: &mut Rng) -> Patch {
    rec_through(ep_wurli_synth(r), samples::gm("FM Electric Piano"), 62.0)
}

fn piano_felt_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Tri,
        wave2: Wave::Sine,
        mix2: 0.6,
        semi2: 12.0,
        cutoff: r.range(1000.0, 1600.0),
        env_amt: 1.0,
        fdec: 0.5,
        keytrack: 0.5,
        a: 0.003,
        d: 1.5,
        s: 0.35,
        r: 0.3,
        gain: 0.32,
        ..PATCH
    }
}

fn piano_felt(r: &mut Rng) -> Patch {
    rec_felt(piano_felt_synth(r), 62.0)
}

fn piano_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(1.0, 1.5),
        ratio: 1.0,
        fm_dec: 0.8,
        fm2: 0.8,
        ratio2: 3.0,
        fm2_dec: 0.03,
        a: 0.002,
        d: 3.0,
        s: 0.0,
        r: 0.3,
        gain: 0.3,
        ..PATCH
    }
}

fn piano(r: &mut Rng) -> Patch {
    rec(piano_synth(r), samples::gm("Grand Piano"), 62.0)
}

fn vibes_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(0.8, 1.2),
        ratio: 4.0,
        fm_dec: 0.4,
        a: 0.002,
        d: 1.8,
        s: 0.0,
        r: 0.5,
        trem: 0.3,
        vib_rate: 5.0,
        gain: 0.3,
        ..PATCH
    }
}

fn vibes(r: &mut Rng) -> Patch {
    rec_vibes(vibes_synth(r), 66.0)
}

fn marimba_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(2.0, 3.0),
        ratio: 4.0,
        fm_dec: 0.05,
        a: 0.001,
        d: r.range(0.4, 0.7),
        s: 0.0,
        r: 0.2,
        gain: 0.35,
        ..PATCH
    }
}

fn marimba(r: &mut Rng) -> Patch {
    rec(marimba_synth(r), multi_or("marimba", "hit", "Marimba"), 72.0)
}

fn celesta_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(1.2, 1.8),
        ratio: r.pick(&[4.0, 7.0]),
        fm_dec: 0.3,
        a: 0.001,
        d: 1.5,
        s: 0.0,
        r: 0.5,
        gain: 0.28,
        ..PATCH
    }
}

fn celesta(r: &mut Rng) -> Patch {
    rec(celesta_synth(r), samples::gm("Celesta"), 76.0)
}

fn kalimba_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(0.6, 1.0), ks_tone: 0.75, a: 0.001, d: 3.0, s: 1.0, r: 0.2, gain: 0.5, ..PATCH }
}

fn kalimba(r: &mut Rng) -> Patch {
    rec(kalimba_synth(r), multi_or("kalimba", "pluck", "Kalimba"), 72.0)
}

fn harp_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(2.0, 3.0), ks_tone: 0.55, a: 0.001, d: 4.0, s: 1.0, r: 0.6, gain: 0.5, ..PATCH }
}

fn harp(r: &mut Rng) -> Patch {
    rec(harp_synth(r), multi_or("harp", "pluck", "Harp"), 72.0)
}

fn music_box_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(0.8, 1.2),
        ratio: 5.0,
        fm_dec: 0.15,
        a: 0.001,
        d: 1.2,
        s: 0.0,
        r: 0.4,
        gain: 0.28,
        ..PATCH
    }
}

fn music_box(r: &mut Rng) -> Patch {
    rec(music_box_synth(r), samples::gm("Music Box"), 76.0)
}

fn glockenspiel_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        fm: r.range(1.5, 2.1),
        ratio: 3.5,
        fm_dec: 0.2,
        a: 0.001,
        d: 1.6,
        s: 0.0,
        r: 0.5,
        gain: 0.26,
        ..PATCH
    }
}

fn glockenspiel(r: &mut Rng) -> Patch {
    rec(glockenspiel_synth(r), multi_or("glockenspiel", "hit", "Glockenspiel"), 76.0)
}

/// An FM bell; recorded, Crystal (a synthesiser's bell), which dies away
/// in its own time, as the bell's envelope does (-30 dB in 1.2 s against
/// the synthesiser's 1.5 s).
fn bell_fm(r: &mut Rng) -> Patch {
    let p = Patch {
        filter: false,
        fm: r.range(1.5, 3.0),
        ratio: r.pick(&[3.5, 1.41, 2.0, 4.0, 2.76]),
        fm_dec: r.range(1.2, 2.5),
        a: 0.002,
        d: r.range(3.0, 5.0),
        s: 0.0,
        r: 2.0,
        gain: 0.3,
        ..PATCH
    };
    rec(p, samples::gm("Crystal"), 76.0)
}

fn dulcimer_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(1.2, 1.8), ks_tone: 0.9, a: 0.001, d: 3.0, s: 1.0, r: 0.4, gain: 0.45, ..PATCH }
}

fn dulcimer(r: &mut Rng) -> Patch {
    rec(dulcimer_synth(r), samples::gm("Dulcimer"), 74.0)
}

/// A glassy pluck; recorded, the FM electric piano (a DX7's), dying away as
/// the pluck does (-30 dB in 0.49 s against 0.50 s), under its filter.
fn glass_arp(_: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Tri,
        wave2: Wave::Sine,
        mix2: 0.6,
        semi2: 12.0,
        cutoff: 2500.0,
        res: 0.1,
        keytrack: 0.2,
        a: 0.006,
        d: 1.2,
        s: 0.0,
        r: 0.8,
        gain: 0.25,
        ..PATCH
    };
    rec_through(p, samples::gm("FM Electric Piano"), 72.0)
}

// -- plucked strings

fn nylon_synth(r: &mut Rng) -> Patch {
    Patch {
        ks: r.range(1.8, 2.5),
        ks_tone: 0.45,
        cutoff: 3000.0,
        keytrack: 0.3,
        a: 0.001,
        d: 3.0,
        s: 1.0,
        r: 0.3,
        gain: 0.5,
        ..PATCH
    }
}

fn nylon(r: &mut Rng) -> Patch {
    rec(nylon_synth(r), samples::gm("Nylon String Guitar"), 60.0)
}

fn lute_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(1.4, 2.0), ks_tone: 0.5, a: 0.001, d: 3.0, s: 1.0, r: 0.3, gain: 0.5, ..PATCH }
}

/// The lute: a nylon-strung guitar's recording, its top softened.
fn lute(r: &mut Rng) -> Patch {
    rec_lp(lute_synth(r), samples::gm("Nylon String Guitar"), 60.0, 1.5, 0.0)
}

fn cittern_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(0.8, 1.2), ks_tone: 0.8, a: 0.001, d: 2.0, s: 1.0, r: 0.25, gain: 0.45, ..PATCH }
}

/// The cittern: wire strings (the SoundFont's "Mandolin", a steel-strung guitar's).
fn cittern(r: &mut Rng) -> Patch {
    rec(cittern_synth(r), samples::gm("Mandolin"), 60.0)
}

fn banjo_synth(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        ks: r.range(0.5, 0.8),
        ks_tone: 0.92,
        drive: 0.4,
        a: 0.001,
        d: 1.5,
        s: 1.0,
        r: 0.15,
        gain: 0.45,
        ..PATCH
    }
}

fn banjo(r: &mut Rng) -> Patch {
    rec(banjo_synth(r), samples::gm("Banjo"), 62.0)
}

fn pizzicato_synth(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(0.3, 0.45), ks_tone: 0.5, a: 0.001, d: 1.0, s: 1.0, r: 0.1, gain: 0.5, ..PATCH }
}

fn pizzicato(r: &mut Rng) -> Patch {
    rec(pizzicato_synth(r), multi_or("violins", "pizz", "Strings Pizzicato"), 70.0)
}

// -- leads

/// A saw lead: three saws, a little apart (the synthesiser's).
fn lead_saw_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 3,
        detune: r.range(6.0, 10.0),
        width: 0.35,
        cutoff: r.range(2500.0, 4500.0),
        res: 0.15,
        env_amt: 1.0,
        fdec: 0.3,
        keytrack: 0.3,
        a: 0.015,
        d: 0.6,
        s: 0.75,
        r: 0.3,
        vib: r.range(0.18, 0.3),
        vib_rate: r.range(5.0, 6.0),
        glide: 0.06,
        gain: 0.3,
        ..PATCH
    }
}

/// The saw lead; recorded, Saw Lead (two saws 4 cents apart) through its
/// filter, glide and vibrato.
fn lead_saw(r: &mut Rng) -> Patch {
    rec_through(lead_saw_synth(r), samples::gm("Saw Lead"), 74.0)
}

/// A square lead; recorded, Square Lead (two squares 2 cents apart) through
/// its filter, glide and vibrato.
fn lead_square(r: &mut Rng) -> Patch {
    let p =
        Patch { wave: Wave::Square, pw: r.range(0.4, 0.5), unison: 2, detune: 6.0, width: 0.3, ..lead_saw_synth(r) };
    rec_through(p, samples::gm("Square Lead"), 74.0)
}

/// A tearing, sweeping lead (FM standing in for oscillator sync); recorded,
/// Charang (a clavinet's bite over saws) through its filter, glide and
/// vibrato: the FM's sweep goes, the bite stands in for it.
fn lead_sync(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(2.5, 3.5),
        ratio: r.pick(&[2.5, 3.5, 1.5]),
        fm_dec: r.range(0.25, 0.45),
        cutoff: 4000.0,
        keytrack: 0.3,
        a: 0.01,
        d: 0.6,
        s: 0.8,
        r: 0.25,
        vib: 0.15,
        vib_rate: 5.5,
        glide: 0.05,
        gain: 0.28,
        ..PATCH
    };
    rec_through(p, samples::gm("Charang"), 74.0)
}

fn sax_synth(r: &mut Rng) -> Patch {
    Patch {
        fm: r.range(1.8, 2.6),
        ratio: 1.0,
        fm_dec: 2.0,
        cutoff: r.range(2400.0, 3200.0),
        res: 0.2,
        keytrack: 0.4,
        a: 0.04,
        d: 0.4,
        s: 0.85,
        r: 0.12,
        vib: 0.25,
        vib_rate: 5.5,
        glide: 0.03,
        gain: 0.28,
        ..PATCH
    }
}

fn sax(r: &mut Rng) -> Patch {
    rec(sax_synth(r), multi_or("tenor_sax", "auto", "Tenor Sax"), 70.0)
}

fn flute_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.4,
        noise: r.range(0.03, 0.05),
        cutoff: 2500.0,
        keytrack: 0.3,
        a: 0.05,
        d: 0.5,
        s: 0.8,
        r: 0.2,
        vib: 0.15,
        vib_rate: 5.0,
        gain: 0.3,
        ..PATCH
    }
}

fn flute(r: &mut Rng) -> Patch {
    rec(flute_synth(r), flute_rec(), 74.0)
}

fn ocarina_synth(_: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.3,
        noise: 0.015,
        cutoff: 2500.0,
        keytrack: 0.3,
        a: 0.04,
        d: 0.5,
        s: 0.8,
        r: 0.4,
        vib: 0.12,
        vib_rate: 4.5,
        gain: 0.35,
        ..PATCH
    }
}

fn ocarina(r: &mut Rng) -> Patch {
    rec(ocarina_synth(r), ocarina_rec(), 67.0)
}

fn recorder_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.5,
        semi2: 12.0,
        noise: 0.03,
        cutoff: 4000.0,
        keytrack: 0.3,
        a: 0.025,
        d: 0.3,
        s: 0.9,
        r: 0.08,
        vib: r.range(0.05, 0.1),
        vib_rate: 5.0,
        glide: 0.012,
        gain: 0.3,
        ..PATCH
    }
}

fn recorder(r: &mut Rng) -> Patch {
    rec(recorder_synth(r), multi_or("recorder", "auto", "Recorder"), 74.0)
}

fn whistle_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Sine,
        noise: r.range(0.04, 0.06),
        cutoff: 6000.0,
        keytrack: 0.2,
        a: 0.015,
        d: 0.3,
        s: 0.9,
        r: 0.06,
        vib: 0.12,
        vib_rate: 6.0,
        glide: 0.01,
        gain: 0.32,
        ..PATCH
    }
}

/// The tin whistle (and polka's piccolo): the piccolo's recording.
fn whistle(r: &mut Rng) -> Patch {
    rec(whistle_synth(r), samples::gm("Piccolo"), 79.0)
}

fn muted_trumpet_synth(r: &mut Rng) -> Patch {
    Patch {
        vowel: 2,
        cutoff: r.range(1800.0, 2400.0),
        env_amt: 1.0,
        fdec: 0.1,
        keytrack: 0.5,
        a: 0.02,
        d: 0.4,
        s: 0.8,
        r: 0.08,
        vib: 0.1,
        vib_rate: 5.5,
        glide: 0.015,
        gain: 0.4,
        ..PATCH
    }
}

fn muted_trumpet(r: &mut Rng) -> Patch {
    rec(muted_trumpet_synth(r), samples::gm("Harmon Mute Trumpet"), 72.0)
}

fn trumpet_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 2,
        detune: 4.0,
        width: 0.1,
        cutoff: r.range(1200.0, 1600.0),
        res: 0.15,
        env_amt: 1.6,
        fdec: 0.09,
        keytrack: 0.6,
        a: 0.015,
        d: 0.4,
        s: 0.8,
        r: 0.07,
        vib: 0.1,
        vib_rate: 5.5,
        glide: 0.015,
        gain: 0.3,
        ..PATCH
    }
}

fn trumpet(r: &mut Rng) -> Patch {
    rec(trumpet_synth(r), trumpet_rec(), 72.0)
}

fn clarinet_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.5,
        cutoff: r.range(1800.0, 2600.0),
        res: 0.1,
        env_amt: 0.5,
        fdec: 0.1,
        keytrack: 0.6,
        noise: 0.012,
        a: 0.02,
        d: 0.3,
        s: 0.85,
        r: 0.06,
        vib: 0.08,
        vib_rate: 5.2,
        glide: 0.015,
        gain: 0.3,
        ..PATCH
    }
}

fn clarinet(r: &mut Rng) -> Patch {
    rec(clarinet_synth(r), clarinet_rec(), 70.0)
}

fn trombone_synth(r: &mut Rng) -> Patch {
    Patch {
        cutoff: r.range(700.0, 1000.0),
        res: 0.15,
        env_amt: 1.2,
        fdec: 0.15,
        keytrack: 0.5,
        a: 0.03,
        d: 0.4,
        s: 0.85,
        r: 0.1,
        vib: 0.08,
        vib_rate: 5.0,
        glide: 0.05,
        gain: 0.32,
        ..PATCH
    }
}

fn trombone(r: &mut Rng) -> Patch {
    rec(trombone_synth(r), multi_or("trombone", "auto", "Trombone"), 60.0)
}

fn fiddle_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 2,
        detune: 4.0,
        width: 0.2,
        vowel: 2,
        noise: 0.02,
        cutoff: 4500.0,
        keytrack: 0.3,
        a: 0.05,
        d: 0.3,
        s: 0.9,
        r: 0.15,
        vib: r.range(0.2, 0.3),
        vib_rate: 5.8,
        glide: 0.02,
        gain: 0.5,
        ..PATCH
    }
}

/// The fiddle: a solo violin's recording, bowed through every note (its
/// spiccato would chop a reel's eighths).
fn fiddle(r: &mut Rng) -> Patch {
    rec(fiddle_synth(r), multi_or("violin", "sus", "Fiddle"), 74.0)
}

// the acoustic instruments recorded: each synthesiser patch made first (the
// same draws), then played by a recording when the samples are in (`rec`;
// a CC0 multi where there is one, the SoundFont's otherwise)

/// `rec`, with `keep` given back to the recorded patch what of `p` it plays
/// through (a Rhodes amplifier's tremolo, a Farfisa's vibrato, a felt
/// piano's low-pass), levelled after.
fn rec_keep(p: Patch, id: Option<u16>, note: f32, keep: impl FnOnce(Patch) -> Patch) -> Patch {
    match id {
        Some(_) => levelled(&p, note, keep(rec(p, id, note))),
        None => p,
    }
}

/// `rec_keep`'s usual: a low-pass at `k` times the patch's cutoff, no
/// resonance unless `res`, no envelope (a felt hammer, a crumhorn's buzz).
fn rec_lp(p: Patch, id: Option<u16>, note: f32, k: f32, res: f32) -> Patch {
    rec_keep(p, id, note, |q| Patch {
        filter: true,
        cutoff: k * p.cutoff,
        keytrack: p.keytrack,
        res,
        env_amt: 0.0,
        ..q
    })
}

/// `rec_kit`, each kind (a recording and a trim, dB) as loud as its kind's
/// gain has it, `db` more: the kit's recordings measured against the
/// synthesiser's hits over whole pieces.
fn rec_kit_db(v: Vec<DrumPatch>, ids: &[(Option<u16>, f32)]) -> Vec<DrumPatch> {
    v.into_iter()
        .enumerate()
        .map(|(k, d)| match ids.get(k) {
            Some(&(Some(samp), db)) => DrumPatch { samp, gain: d.gain * 10f32.powf(db / 20.0), ..DRUM },
            _ => d,
        })
        .collect()
}

/// A CC0 multi's articulation when it is installed, else the SoundFont's
/// preset `gm`.
/// The SoundFont kit's own piece (where a recorded kit stands in for the kit).
fn sf_drum(kit: &str, key: u8) -> Option<u16> {
    samples::drum(&format!("{kit} (SoundFont)"), key).or_else(|| samples::drum(kit, key))
}

fn multi_or(instrument: &str, articulation: &str, gm: &str) -> Option<u16> {
    samples::multi(instrument, articulation).or_else(|| samples::gm(gm))
}

/// A Rhodes: the tine piano's recording, its amplifier's tremolo kept.
fn rec_rhodes(p: Patch, note: f32) -> Patch {
    rec_keep(p, samples::gm("Tine Electric Piano"), note, |q| Patch { trem: p.trem, vib_rate: p.vib_rate, ..q })
}

/// A felt piano: the mellow grand's recording through the patch's low-pass
/// (a little higher, the felt's).
fn rec_felt(p: Patch, note: f32) -> Patch {
    rec_lp(p, samples::gm("Mellow Grand Piano"), note, 2.0, 0.0)
}

/// A vibraphone, its motor's tremolo kept.
fn rec_vibes(p: Patch, note: f32) -> Patch {
    let id = multi_or("vibraphone", "soft", "Vibraphone");
    rec_keep(p, id, note, |q| Patch { trem: p.trem, vib_rate: p.vib_rate, ..q })
}

/// The flute: staccato on short notes, else held with vibrato.
fn flute_rec() -> Option<u16> {
    multi_or("flute", "auto", "Flute")
}

/// The ocarina: held with vibrato (it has no staccato).
fn ocarina_rec() -> Option<u16> {
    samples::multi("ocarina", "vib").or_else(|| samples::multi("ocarina", "sus")).or_else(|| samples::gm("Ocarina"))
}

fn trumpet_rec() -> Option<u16> {
    multi_or("trumpet", "auto", "Trumpet")
}

fn clarinet_rec() -> Option<u16> {
    multi_or("clarinet", "auto", "Clarinet")
}

fn tuba_rec() -> Option<u16> {
    multi_or("tuba", "auto", "Tuba")
}

/// A chromatic harmonica, `art` ("vib" or "sus"; it has no staccato).
fn harmonica_rec(art: &str) -> Option<u16> {
    let other = if art == "vib" { "sus" } else { "vib" };
    samples::multi("harmonica", art).or_else(|| samples::multi("harmonica", other)).or_else(|| samples::gm("Harmonica"))
}

/// A CC0 multi's hit at its trim `db` (`rec_kit_db`'s), else `alt` (a
/// fallback's, its trim unmeasured: none).
fn cc0_or(instrument: &str, articulation: &str, db: f32, alt: Option<u16>) -> (Option<u16>, f32) {
    match samples::multi(instrument, articulation) {
        Some(id) => (Some(id), db),
        None => (alt, 0.0),
    }
}

/// A shaker: 0 a short shake, 1 a long one (the CC0 large shaker's, the
/// small one's having a handling rumble under it; else the kit's maracas
/// and shaker), at `db`.
fn shaker_rec(kind: usize, db: f32) -> (Option<u16>, f32) {
    match kind {
        0 => cc0_or("shaker", "large_hit", db, samples::drum("Standard", 70)),
        _ => cc0_or("shaker", "large", db, samples::drum("Standard", 82)),
    }
}

/// A tambourine: 0 a hit, 1 a shake (the CC0 one's, else the kit's), at `db`.
fn tambourine_rec(kind: usize, db: f32) -> (Option<u16>, f32) {
    cc0_or("tambourine", if kind == 0 { "hit" } else { "shake" }, db, samples::drum("Standard", 54))
}

/// A frame drum's (or the bodhrán's) stroke: 0 the large drum's open hit,
/// 1 its muted one (the bodhrán's high stroke), 2 the small drum's muted
/// one; the CC0 frame drums' at `db`, else a taiko's and the kit's toms'.
fn frame_drum(kind: usize, db: f32) -> (Option<u16>, f32) {
    match kind {
        0 => cc0_or("frame_drum", "hit", db, samples::gm("Taiko Drum")),
        1 => cc0_or("frame_drum", "muted", db, samples::drum("Standard", 45)),
        _ => cc0_or("frame_drum", "small_muted", db, samples::drum("Standard", 48)),
    }
}

/// Finger cymbals at `db` (else the kit's open triangle).
fn finger_cymbals(db: f32) -> (Option<u16>, f32) {
    cc0_or("finger_cymbals", "hit", db, samples::drum("Standard", 81))
}

/// A musette accordion: three reeds a little apart (the synthesiser's).
fn accordion_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: r.range(0.35, 0.45),
        unison: 3,
        detune: r.range(12.0, 22.0),
        width: 0.5,
        wave2: Wave::Saw,
        mix2: 0.3,
        semi2: if r.chance(0.4) { 12.0 } else { 0.0 },
        cutoff: r.range(2600.0, 3600.0),
        res: 0.25,
        keytrack: 0.5,
        a: 0.025,
        d: 0.4,
        s: 0.9,
        r: 0.08,
        gain: 0.32,
        ..PATCH
    }
}

fn accordion(r: &mut Rng) -> Patch {
    rec(accordion_synth(r), samples::gm("Italian Accordion"), 74.0)
}

fn bandoneon_synth(r: &mut Rng) -> Patch {
    Patch { unison: 2, detune: r.range(2.0, 5.0), semi2: 0.0, cutoff: r.range(2000.0, 2600.0), ..accordion_synth(r) }
}

fn bandoneon(r: &mut Rng) -> Patch {
    rec(bandoneon_synth(r), samples::gm("Bandoneon"), 74.0)
}

fn harmonica_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.3,
        vowel: 3,
        cutoff: 3500.0,
        keytrack: 0.3,
        a: 0.03,
        d: 0.3,
        s: 0.85,
        r: 0.08,
        vib: r.range(0.1, 0.2),
        vib_rate: 5.5,
        trem: 0.1,
        gain: 0.45,
        ..PATCH
    }
}

fn harmonica(r: &mut Rng) -> Patch {
    rec(harmonica_synth(r), harmonica_rec("vib"), 74.0)
}

fn horn_synth(r: &mut Rng) -> Patch {
    Patch { cutoff: r.range(900.0, 1300.0), unison: 2, detune: 5.0, width: 0.2, ..trombone_synth(r) }
}

/// The tenor horn: a French horn's recording.
fn horn(r: &mut Rng) -> Patch {
    rec(horn_synth(r), multi_or("horn", "auto", "French Horns"), 62.0)
}

/// The hoover: detuned saws and one an octave down, diving into each note;
/// recorded, Polysynth (a stack of detuned saws) through its filter, the dive
/// (bend and glide) kept.
fn hoover(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 3,
        detune: r.range(25.0, 40.0),
        width: 1.0,
        wave2: Wave::Saw,
        mix2: 0.6,
        semi2: -12.0,
        cutoff: r.range(1500.0, 2200.0),
        res: 0.2,
        keytrack: 0.3,
        bend: -7.0,
        glide: 0.12,
        a: 0.02,
        d: 0.5,
        s: 0.8,
        r: 0.3,
        gain: 0.22,
        ..PATCH
    };
    rec_through(p, samples::gm("Polysynth"), 70.0)
}

/// A vocal chop: a saw through a vowel's formants, short; recorded, a sung
/// voice (Synth Voice), the gate cutting it short (not through the vowel:
/// the recording has its own formants).
fn vox_chop(r: &mut Rng) -> Patch {
    let p = Patch {
        vowel: r.pick(&[1, 2, 3, 4, 5]),
        cutoff: 4000.0,
        keytrack: 0.2,
        a: 0.005,
        d: 0.15,
        s: 0.0,
        r: 0.08,
        vib: 0.0,
        gain: 0.6,
        ..PATCH
    };
    rec(p, samples::gm("Synth Voice"), 70.0)
}

/// A short bright pluck (techno's hook).
///
/// Recorded: the SoundFont's square or saw lead, shaped by the patch's
/// decay (`rec_shaped`: the leads never die away by themselves) under its
/// filter's sweep.
fn pluck_hook(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: if r.chance(0.5) { Wave::Square } else { Wave::Saw },
        pw: 0.3,
        cutoff: r.range(900.0, 1600.0),
        res: 0.35,
        env_amt: 2.5,
        fdec: 0.12,
        keytrack: 0.4,
        a: 0.002,
        d: 0.2,
        s: 0.0,
        r: 0.08,
        gain: 0.3,
        ..PATCH
    };
    rec_shaped(p, samples::gm(lead_of(p.wave)), 70.0)
}

/// The SoundFont's lead for an oscillator's wave (its recordings of a
/// synthesiser's square and saw).
fn lead_of(w: Wave) -> &'static str {
    if w == Wave::Square { "Square Lead" } else { "Saw Lead" }
}

/// A saw or square pluck (synthwave's arpeggio).
///
/// Recorded: the SoundFont's square or saw lead, shaped by the patch's
/// decay (`rec_shaped`: the leads never die away by themselves) under its
/// filter's sweep.
fn arp_pluck(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: if r.chance(0.5) { Wave::Square } else { Wave::Saw },
        pw: r.range(0.3, 0.5),
        cutoff: r.range(1000.0, 2200.0),
        res: r.range(0.2, 0.35),
        env_amt: 2.0,
        fdec: r.range(0.15, 0.3),
        keytrack: 0.4,
        a: 0.002,
        d: 0.3,
        s: 0.0,
        r: 0.12,
        gain: 0.3,
        ..PATCH
    };
    rec_shaped(p, samples::gm(lead_of(p.wave)), 70.0)
}

/// A glassy FM tone; recorded, the FM electric piano (a DX7's), which dies
/// away by itself.
fn glass_fm(r: &mut Rng) -> Patch {
    let p = Patch {
        filter: false,
        fm: r.range(0.8, 1.6),
        ratio: r.pick(&[2.0, 3.0, 1.0]),
        fm_dec: 0.5,
        a: 0.003,
        d: 1.2,
        s: 0.2,
        r: 0.3,
        gain: 0.3,
        ..PATCH
    };
    rec(p, samples::gm("FM Electric Piano"), 64.0)
}

/// A chord stab: two saws, the filter snapping shut, dying away.
/// (The synthesiser's; `stab_saw` the one played.)
fn stab_saw_synth(r: &mut Rng) -> Patch {
    Patch {
        unison: 2,
        detune: 12.0,
        width: 0.7,
        cutoff: r.range(600.0, 1200.0),
        res: 0.3,
        env_amt: 2.0,
        fdec: r.range(0.12, 0.25),
        keytrack: 0.3,
        a: 0.002,
        d: 0.35,
        s: 0.0,
        r: 0.2,
        gain: 0.3,
        ..PATCH
    }
}

/// The chord stab, recorded: the SoundFont's saw lead (two saws a little
/// apart, as the patch's are), shaped by the patch's decay (`rec_shaped`)
/// under its filter snapping shut.
fn stab_saw(r: &mut Rng) -> Patch {
    rec_shaped(stab_saw_synth(r), samples::gm("Saw Lead"), 62.0)
}

/// A dub chord: the stab, darker.
fn stab_dub(r: &mut Rng) -> Patch {
    let p = Patch { cutoff: r.range(400.0, 700.0), res: 0.4, env_amt: 1.5, fdec: 0.1, d: 0.25, ..stab_saw_synth(r) };
    rec_shaped(p, samples::gm("Saw Lead"), 62.0)
}

/// An organ stab: the organ pad's patch, short (the synthesiser's; its own
/// copy of `pad_organ`'s, with the same draws, so it stays the
/// synthesiser's whatever plays that).
fn stab_organ_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.5,
        wave2: Wave::Sine,
        mix2: 0.5,
        semi2: 12.0,
        sub: 0.3,
        cutoff: r.range(2000.0, 3000.0),
        keytrack: 0.3,
        a: 0.02,
        d: 0.2,
        s: 0.0,
        r: 0.1,
        trem: r.range(0.0, 0.15),
        vib_rate: 6.0,
        gain: 0.12,
        ..PATCH
    }
}

/// The organ stab; recorded, the percussive organ (a B3's).
fn stab_organ(r: &mut Rng) -> Patch {
    rec(stab_organ_synth(r), samples::gm("Percussive Organ"), 62.0)
}

// -- basses

/// The Reese: two saws beating against each other, driven; recorded, Detuned
/// Saw (two saws 12 cents apart: the beating kept) under its filter and drive.
fn bass_reese(r: &mut Rng) -> Patch {
    let p = Patch {
        unison: 2,
        detune: r.range(14.0, 24.0),
        cutoff: r.range(450.0, 700.0),
        res: 0.2,
        keytrack: 0.3,
        a: 0.005,
        d: 0.5,
        s: 0.9,
        r: 0.08,
        drive: 0.5,
        gain: 0.6,
        ..PATCH
    };
    rec_through(p, samples::gm("Detuned Saw"), 40.0)
}

/// A sub bass: a sine. Kept the synthesiser's when the samples are in: the
/// SoundFont's Sine Wave is a looped sine, the same sound (one note's
/// envelope within 0.5 dB, its spectral centroid within 2%).
fn bass_sub(_: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Sine,
        cutoff: 300.0,
        keytrack: 0.0,
        a: 0.004,
        d: 0.4,
        s: 0.8,
        r: 0.06,
        drive: 0.3,
        gain: 0.8,
        ..PATCH
    }
}

/// An FM bass; recorded, Synth Bass 4 (a slap over a synthesiser's bass: the
/// FM's attack) under its filter.
fn bass_fm(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(2.0, 3.0),
        ratio: r.pick(&[1.0, 2.0]),
        fm_dec: 0.15,
        cutoff: 1200.0,
        keytrack: 0.3,
        a: 0.002,
        d: 0.4,
        s: 0.5,
        r: 0.06,
        gain: 0.6,
        ..PATCH
    };
    rec_through(p, samples::gm("Synth Bass 4"), 40.0)
}

/// A slap bass (FM); recorded, a slapped bass guitar.
fn bass_slap(r: &mut Rng) -> Patch {
    let p = Patch {
        fm: r.range(3.5, 4.5),
        ratio: 1.0,
        fm_dec: 0.05,
        cutoff: 2000.0,
        keytrack: 0.3,
        a: 0.002,
        d: 0.3,
        s: 0.4,
        r: 0.05,
        drive: 0.5,
        gain: 0.55,
        ..PATCH
    };
    rec(p, samples::gm("Slap Bass"), 40.0)
}

/// A sequenced saw bass, its filter snapping shut; recorded, Synth Bass 3 (a
/// saw) under the same filter and its envelope.
fn bass_seq(r: &mut Rng) -> Patch {
    let p = Patch {
        cutoff: r.range(350.0, 600.0),
        res: 0.25,
        env_amt: 2.0,
        fdec: 0.1,
        keytrack: 0.3,
        a: 0.002,
        d: 0.2,
        s: 0.0,
        r: 0.04,
        gain: 0.6,
        ..PATCH
    };
    rec_through(p, samples::gm("Synth Bass 3"), 40.0)
}

/// A Moog-ish bass: a saw and a square an octave down through a resonant
/// four-pole low-pass; recorded, Synth Bass 1 (a pulse and a saw) through the
/// same filter and drive.
fn bass_moog(r: &mut Rng) -> Patch {
    let p = Patch {
        wave2: Wave::Square,
        mix2: 0.6,
        semi2: -12.0,
        poles4: true,
        cutoff: r.range(250.0, 400.0),
        res: 0.5,
        env_amt: 1.5,
        fdec: 0.2,
        keytrack: 0.3,
        a: 0.003,
        d: 0.3,
        s: 0.6,
        r: 0.06,
        drive: 0.4,
        gain: 0.6,
        ..PATCH
    };
    rec_through(p, samples::gm("Synth Bass 1"), 40.0)
}

fn bass_upright_synth(r: &mut Rng) -> Patch {
    Patch {
        ks: r.range(1.0, 1.6),
        ks_tone: 0.35,
        cutoff: 900.0,
        keytrack: 0.2,
        a: 0.002,
        d: 2.0,
        s: 1.0,
        r: 0.12,
        gain: 0.8,
        ..PATCH
    }
}

/// An upright bass, plucked: a jazz player's double bass where its
/// recordings are in, else the orchestra's contrabass, pizzicato.
fn bass_upright(r: &mut Rng) -> Patch {
    let id = samples::multi("bass_upright", "pluck").or_else(|| multi_or("contrabass", "pizz", "Acoustic Bass"));
    rec(bass_upright_synth(r), id, 40.0)
}

/// A soft synthesiser bass; recorded, Synth Bass 2 (a synthesiser's bass,
/// recorded) under its filter and drive.
fn bass_synth(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Tri,
        wave2: Wave::Saw,
        mix2: 0.25,
        sub: 0.4,
        cutoff: r.range(450.0, 700.0),
        res: 0.1,
        env_amt: 1.2,
        fdec: 0.15,
        keytrack: 0.3,
        a: 0.004,
        d: 0.8,
        s: 0.35,
        r: 0.08,
        drive: 0.6,
        gain: 0.8,
        ..PATCH
    };
    rec_through(p, samples::gm("Synth Bass 2"), 40.0)
}

/// The 303: a saw or a square through a resonant four-pole low-pass that
/// its envelope sweeps, sliding (the synthesiser's; `bass_acid_saw` and
/// `bass_acid_sq` record it: a recorded saw or square through the same
/// filter, its sweep, slides and drive).
fn bass_acid(r: &mut Rng, wave: Wave) -> Patch {
    Patch {
        wave,
        poles4: true,
        cutoff: r.range(180.0, 320.0),
        res: r.range(0.78, 0.9),
        env_amt: r.range(2.5, 4.0),
        fdec: r.range(0.2, 0.45),
        keytrack: 0.3,
        a: 0.002,
        d: 0.5,
        s: 0.6,
        r: 0.02,
        glide: r.range(0.04, 0.07),
        drive: r.range(1.0, 2.5),
        gain: 0.55,
        ..PATCH
    }
}

fn bass_acid_sq(r: &mut Rng) -> Patch {
    rec_through(bass_acid(r, Wave::Square), samples::gm("Square Lead"), 40.0)
}

/// The saw 303 on Synth Bass 3, one saw (Saw Lead pairs two, 4 cents apart:
/// a chorus no 303 has).
fn bass_acid_saw(r: &mut Rng) -> Patch {
    rec_through(bass_acid(r, Wave::Saw), samples::gm("Synth Bass 3"), 40.0)
}

fn tuba_synth(r: &mut Rng) -> Patch {
    Patch {
        wave2: Wave::Sine,
        mix2: 0.7,
        cutoff: r.range(350.0, 550.0),
        res: 0.15,
        env_amt: 1.4,
        fdec: 0.1,
        keytrack: 0.5,
        a: 0.015,
        d: 0.25,
        s: 0.6,
        r: 0.07,
        gain: 0.8,
        ..PATCH
    }
}

fn tuba(r: &mut Rng) -> Patch {
    rec(tuba_synth(r), tuba_rec(), 40.0)
}

fn bass_accordion_synth(r: &mut Rng) -> Patch {
    Patch {
        wave: Wave::Square,
        pw: 0.4,
        cutoff: r.range(700.0, 1000.0),
        keytrack: 0.4,
        a: 0.01,
        d: 0.3,
        s: 0.9,
        r: 0.06,
        gain: 0.6,
        ..PATCH
    }
}

/// The bass accordion's reeds: a bandoneon's recording (the lowest the
/// free reeds go).
fn bass_accordion(r: &mut Rng) -> Patch {
    rec(bass_accordion_synth(r), samples::gm("Bandoneon"), 40.0)
}

/// A hum: a sine with a faint saw beating against it; recorded, Halo Pad (a
/// synthesised voice over saws) through its low-pass: a hummed drone.
fn drone_hum(r: &mut Rng) -> Patch {
    let p = Patch {
        wave: Wave::Sine,
        wave2: Wave::Saw,
        mix2: r.range(0.08, 0.18),
        semi2: 0.08,
        cutoff: r.range(250.0, 450.0),
        res: 0.1,
        keytrack: 0.0,
        a: 4.0,
        d: 2.0,
        s: 1.0,
        r: 6.0,
        gain: 0.5,
        ..PATCH
    };
    rec_through(p, samples::gm("Halo Pad"), 38.0)
}

fn drone_choir_synth(r: &mut Rng) -> Patch {
    Patch {
        vowel: r.pick(&[4, 5]),
        unison: 2,
        detune: 8.0,
        width: 0.6,
        a: 3.0,
        r: 5.0,
        keytrack: 0.0,
        ..pad_choir_synth(r)
    }
}

fn drone_choir(r: &mut Rng) -> Patch {
    rec(drone_choir_synth(r), samples::gm("Voice Oohs"), 38.0)
}

fn drone_reed_synth(r: &mut Rng) -> Patch {
    // a hurdy-gurdy or a bagpipe's drone: a buzzing, nasal saw
    Patch {
        unison: 2,
        detune: r.range(3.0, 6.0),
        vowel: r.pick(&[2, 3]),
        cutoff: r.range(1800.0, 2600.0),
        res: 0.2,
        keytrack: 0.0,
        a: 0.4,
        d: 1.0,
        s: 1.0,
        r: 1.0,
        gain: 0.4,
        ..PATCH
    }
}

/// The reed drone: a reed organ's recording.
fn drone_reed(r: &mut Rng) -> Patch {
    rec(drone_reed_synth(r), samples::gm("Reed Organ"), 45.0)
}

// -- drum kits (each channel's kinds in their order)

/// Each recorded kit's trim (`kit_trim`) is measured over whole pieces, its
/// channel alone, against the synthesiser's kit playing the same hits
/// (EBU R128 loudness, the leveller frozen; techno's and synthwave's pieces,
/// 80 seeds each, wherever the kit plays; tools of the measurement: see the
/// commit).
/// The 808's kick; recorded, the TR-808 kit's (+2.7 dB: techno +3.2, synthwave +2.2).
fn kit_kick_808(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![DrumPatch { drive: 0.2, ..kick(r, (80.0, 100.0), (43.0, 48.0), (1.0, 1.5), 0.0, 0.0) }];
    kit_trim(rec_kit(v, &[samples::drum("TR-808", 36)]), 2.7)
}
/// The 909 kick (the synthesiser's).
fn kit_kick_909_synth(r: &mut Rng) -> Vec<DrumPatch> {
    vec![kick(r, (150.0, 210.0), (46.0, 54.0), (0.5, 0.75), 0.25, 0.8)]
}
/// The 909 kick; recorded (MuseScore General has no 909), the Electronic
/// kit's key 35: of the Electronic, Standard and Room kits' kicks the one
/// that rings longest and lowest, as the 909's does (-20 and -40 dB at
/// 0.17 and 0.32 s, its peak at 66 Hz; the synthesiser's 0.24 and 0.44 s,
/// 54 Hz; Standard's 0.06-0.11 and 0.20 s; Room's 0.07-0.10 and 0.24-0.27 s).
/// +10.3 dB (techno +9.5 and +10.2, synthwave +8.8 and +10.5: two
/// measurements, the second at a trim of +9.1).
fn kit_kick_909(r: &mut Rng) -> Vec<DrumPatch> {
    kit_trim(rec_kit(kit_kick_909_synth(r), &[samples::drum("Electronic", 35)]), 10.3)
}
/// A recorded kick keeping the synthesiser's drive (`rec_kit` turns it off):
/// for a kick whose distortion is its sound.
fn rec_kick_driven(v: Vec<DrumPatch>, id: Option<u16>) -> Vec<DrumPatch> {
    let drive = v[0].drive;
    rec_kit(v, &[id]).into_iter().map(|d| if d.samp != 0 { DrumPatch { drive, ..d } } else { d }).collect()
}
/// A distorted kick; recorded, the Power kit's (a big rock kick: of the kicks
/// the nearest in decay and its 60 Hz peak), through the synthesiser's drive
/// (+2.8 dB: techno).
fn kit_kick_dist(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![kick(r, (180.0, 230.0), (50.0, 56.0), (0.4, 0.55), 0.3, 3.0)];
    kit_trim(rec_kick_driven(v, samples::drum("Power", 36)), 2.8)
}
/// A deep kick (techno's, ambient's; polka's bass drum); recorded, the
/// Orchestra Kit's concert bass drum: of the kits' bass drums the only one as
/// deep and long (its peak at 46 Hz, ringing past a second; the
/// synthesiser's 40 Hz; an 808's 52 Hz, gone in 0.4 s). +0.4 dB (techno).
fn kit_kick_deep(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![kick(r, (65.0, 80.0), (36.0, 42.0), (0.8, 1.0), 0.0, 0.3)];
    kit_trim(rec_kit(v, &[samples::drum("Orchestra Kit", 36)]), 0.4)
}
/// The LinnDrum's kick; recorded, the Electronic kit's key 36: short and
/// punchy in the low mids as the synthesiser's is (-40 dB at 0.25 s against
/// 0.21 s; 57% of its first half second's energy at 100-1000 Hz against 73%;
/// Standard's kicks 29-38%, Room's 21-23%). +6.5 dB (synthwave).
fn kit_kick_linn(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![kick(r, (150.0, 170.0), (58.0, 64.0), (0.25, 0.32), 0.3, 0.6)];
    kit_trim(rec_kit(v, &[samples::drum("Electronic", 36)]), 6.5)
}
fn kit_kick_soft_synth(r: &mut Rng) -> Vec<DrumPatch> {
    vec![kick(r, (80.0, 100.0), (45.0, 50.0), (0.4, 0.6), 0.0, 0.0)]
}

fn kit_kick_soft(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_kick_soft_synth(r), &[(samples::drum("Room", 35), 4.6)])
}
fn kit_kick_frame_synth(r: &mut Rng) -> Vec<DrumPatch> {
    vec![DrumPatch {
        tone: 1.0,
        f0: r.range(100.0, 120.0),
        f1: r.range(80.0, 95.0),
        pdec: 0.03,
        tdec: 0.6,
        noise: 0.35,
        nmode: 0,
        ncut: 800.0,
        ndec: 0.25,
        gain: 0.9,
        ..DRUM
    }]
}

fn kit_kick_frame(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_kick_frame_synth(r), &[frame_drum(0, 8.1)])
}

/// Snares and claps: [the main hit, a softer one for rolls and ghosts].
/// The 808's clap; recorded, the TR-808 kit's (key 39), both (-7.7 dB:
/// techno -8.3, synthwave -7.5).
fn kit_clap_808(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(800.0, 1000.0),
        nres: 0.3,
        ndec: 0.45,
        claps: 4,
        gain: 0.9,
        ..DRUM
    };
    kit_trim(
        rec_kit(vec![c, DrumPatch { claps: 2, ndec: 0.15, gain: 0.6, ..c }], &[samples::drum("TR-808", 39); 2]),
        -7.7,
    )
}
/// A snap; recorded, the Standard kit's sticks (key 31): no kit has a finger
/// snap, and of the short bright hits the sticks' is the nearest (as bright,
/// its spectral centroid 0.95 the synthesiser's, as short: -30 dB in 0.04 s);
/// -8.8 dB (techno).
fn kit_snap(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch { noise: 1.0, nmode: 1, ncut: r.range(2200.0, 2800.0), nres: 0.4, ndec: 0.06, gain: 0.9, ..DRUM };
    kit_trim(rec_kit(vec![c, DrumPatch { gain: 0.6, ..c }], &[samples::drum("Standard", 31); 2]), -8.8)
}
/// The LinnDrum's snare (a recorded snare's, the LM-1's); recorded, the
/// Standard kit's (key 38): of the Electronic, Standard and Room kits' the
/// nearest (the Electronic kit's is a low, ringing electronic drum). +1.8 dB
/// (techno +2.1, synthwave +1.6).
fn kit_snare_linn(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        tone: 0.55,
        f0: 200.0,
        f1: r.range(170.0, 185.0),
        pdec: 0.01,
        tdec: 0.1,
        noise: 0.9,
        nmode: 2,
        ncut: 1800.0,
        nres: 0.1,
        ndec: 0.15,
        gain: 0.8,
        ..DRUM
    };
    kit_trim(rec_kit(vec![c, DrumPatch { ndec: 0.08, gain: 0.6, ..c }], &[samples::drum("Standard", 38); 2]), 1.8)
}
fn kit_brush_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        tone: 0.15,
        f0: 220.0,
        f1: 200.0,
        tdec: 0.1,
        noise: 1.0,
        nmode: 1,
        ncut: r.range(3000.0, 4000.0),
        nres: 0.1,
        ndec: 0.25,
        natt: 0.03,
        gain: 0.8,
        ..DRUM
    };
    vec![c, DrumPatch { ndec: 0.12, gain: 0.6, ..c }]
}

fn kit_brush(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_brush_synth(r), &[(samples::drum("Brush", 39), -8.1), (samples::drum("Brush", 38), -8.1)])
}
fn kit_hand_clap_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(1300.0, 1700.0),
        nres: 0.3,
        ndec: 0.12,
        claps: 2,
        gain: 0.8,
        ..DRUM
    };
    vec![c, DrumPatch { claps: 0, gain: 0.5, ..c }]
}

fn kit_hand_clap(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(
        kit_hand_clap_synth(r),
        &[(samples::multi("claps", "solo"), -0.7), (samples::multi("claps", "solo"), -0.7)],
    )
}

/// Hats: [closed, open].
/// The 808's; recorded, the TR-808 kit's closed hat (42) and its open hat as
/// key 44 has it (shorter than 46's: -30 dB in 0.38 s, the synthesiser's
/// 0.24 s; 46's 1.5 s). -10.1 dB (synthwave -11.6, techno -8.4: the
/// difference split; the recorded hats ring longer and brighter in the ear
/// than these darker, shorter ones).
fn kit_hats_808(r: &mut Rng) -> Vec<DrumPatch> {
    let keys = [samples::drum("TR-808", 42), samples::drum("TR-808", 44)];
    kit_trim(rec_kit(hats(r, 7000.0, 0.05, 0.4, 0.7, 0.8), &keys), -10.1)
}
/// The 909's (recordings of cymbals); recorded, the Electronic kit's (42,
/// 46): a recorded pair as the 909's are (MuseScore General has no 909).
/// +4.2 dB (techno +5.8 and +6.0, synthwave +2.4 and +2.5, in two
/// measurements, the second at a trim of +3.5: the difference split).
fn kit_hats_909(r: &mut Rng) -> Vec<DrumPatch> {
    let keys = [samples::drum("Electronic", 42), samples::drum("Electronic", 46)];
    kit_trim(rec_kit(hats(r, 9500.0, 0.04, 0.3, 0.15, 0.8), &keys), 4.2)
}
fn kit_shaker_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(5500.0, 7000.0),
        nres: 0.2,
        ndec: 0.08,
        natt: 0.01,
        gain: 0.65,
        ..DRUM
    };
    vec![c, DrumPatch { ndec: 0.2, ..c }]
}

fn kit_shaker(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_shaker_synth(r), &[shaker_rec(0, -9.2), shaker_rec(1, -9.2)])
}
fn kit_tambourine_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 2,
        ncut: 6000.0,
        nres: 0.2,
        ndec: 0.12,
        metal: 0.7,
        mf: r.range(3.5, 4.5),
        natt: 0.002,
        gain: 0.7,
        ..DRUM
    };
    vec![c, DrumPatch { ndec: 0.35, ..c }]
}

fn kit_tambourine(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_tambourine_synth(r), &[tambourine_rec(0, -8.8), tambourine_rec(1, 1.4)])
}
fn kit_ride_synth(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        tone: 0.12,
        f0: 480.0,
        f1: 480.0,
        tdec: 0.8,
        noise: 1.0,
        nmode: 2,
        ncut: 5000.0,
        ndec: 0.9,
        metal: 0.6,
        mf: r.range(2.4, 2.8),
        gain: 0.5,
        ..DRUM
    };
    vec![DrumPatch { ndec: 0.25, ..c }, c]
}

fn kit_ride(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(kit_ride_synth(r), &[(samples::drum("Standard", 51), 3.6), (samples::drum("Standard", 51), 3.6)])
}

/// Percussion: [rim (or a click), tom low, mid, high, shaker].
fn kit_perc_hand_synth(r: &mut Rng) -> Vec<DrumPatch> {
    // clave, congas and a bongo, a shaker
    let conga = |f: f32| DrumPatch {
        tone: 1.0,
        f0: f * 1.25,
        f1: f,
        pdec: 0.02,
        tdec: 0.2,
        noise: 0.1,
        nmode: 1,
        ncut: 2000.0,
        ndec: 0.02,
        gain: 0.7,
        ..DRUM
    };
    let clave = DrumPatch { tone: 0.9, f0: 2500.0, f1: 2500.0, tdec: 0.05, gain: 0.6, ..DRUM };
    let base = r.range(260.0, 320.0);
    vec![clave, conga(base), conga(base * 1.3), conga(base * 1.8), kit_shaker_synth(r)[0]]
}

fn kit_perc_hand(r: &mut Rng) -> Vec<DrumPatch> {
    // a clave, the low and the open high conga, the low bongo, a shaker
    let std = |k: u8| samples::drum("Standard", k);
    rec_kit_db(
        kit_perc_hand_synth(r),
        &[(std(75), -0.5), (std(64), 1.8), (std(63), 3.7), (std(61), 5.1), shaker_rec(0, -10.2)],
    )
}
fn kit_perc_metal(r: &mut Rng) -> Vec<DrumPatch> {
    // a cowbell, electronic toms, a woodblock
    let cow = DrumPatch {
        tone: 0.7,
        f0: 560.0,
        f1: 560.0,
        tdec: 0.18,
        tone2: 0.8,
        ratio2: 1.48,
        noise: 0.2,
        nmode: 1,
        ncut: 800.0,
        ndec: 0.05,
        drive: 1.5,
        gain: 0.45,
        ..DRUM
    };
    let tom = |f: f32| DrumPatch {
        tone: 1.0,
        f0: f * 2.0,
        f1: f,
        pdec: 0.08,
        tdec: 0.4,
        noise: 0.25,
        nmode: 0,
        ncut: 3000.0,
        ndec: 0.1,
        gain: 0.75,
        ..DRUM
    };
    let wood = DrumPatch {
        tone: 0.8,
        f0: 1000.0,
        f1: 950.0,
        tdec: 0.06,
        noise: 0.3,
        nmode: 1,
        ncut: 1000.0,
        ndec: 0.03,
        gain: 0.5,
        ..DRUM
    };
    let base = r.range(90.0, 120.0);
    // recorded: the TR-808 kit's cowbell, its toms nearest these in pitch
    // (spectral centroid) and decay (45, 48, 50), and a woodblock; +1.1 dB
    // (techno +1.7, synthwave +0.5)
    let keys = [56, 45, 48, 50, 76].map(|k| samples::drum("TR-808", k));
    kit_trim(rec_kit(vec![cow, tom(base), tom(base * 1.4), tom(base * 1.9), wood], &keys), 1.1)
}
fn kit_spoons_synth(r: &mut Rng) -> Vec<DrumPatch> {
    // spoons (two clicks), a frame drum's rim, finger cymbals
    let spoons = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(2800.0, 3500.0),
        nres: 0.3,
        ndec: 0.03,
        claps: 2,
        gain: 0.6,
        ..DRUM
    };
    let ding = DrumPatch { tone: 0.6, f0: 2600.0, f1: 2600.0, tdec: 1.2, tone2: 0.5, ratio2: 2.76, gain: 0.25, ..DRUM };
    let tom = |f: f32| DrumPatch {
        tone: 0.9,
        f0: f * 1.2,
        f1: f,
        pdec: 0.03,
        tdec: 0.3,
        noise: 0.2,
        nmode: 0,
        ncut: 900.0,
        ndec: 0.1,
        gain: 0.7,
        ..DRUM
    };
    vec![spoons, tom(140.0), tom(190.0), ding, kit_shaker_synth(r)[0]]
}

/// The spoons (castanets' recording), the frame drum's strokes, finger
/// cymbals, a shaker.
fn kit_spoons(r: &mut Rng) -> Vec<DrumPatch> {
    rec_kit_db(
        kit_spoons_synth(r),
        &[
            (samples::drum("Standard", 85), -2.8),
            frame_drum(1, 4.9),
            frame_drum(2, 3.5),
            finger_cymbals(7.1),
            shaker_rec(0, -10.2),
        ],
    )
}

// -- the genres' palettes (each role's tuned original comes on top)

const P_AMB_PAD: &[(&str, Make)] = &[
    ("string ensemble", pad_strings),
    ("choir", pad_choir),
    ("glassy FM pad", pad_glass),
    ("shimmer", pad_shimmer),
    ("warm triangle pad", pad_warm),
    ("organ pad", pad_organ),
];
const P_AMB_BELL: &[(&str, Make)] = &[
    ("FM bell", bell_fm),
    ("celesta", celesta),
    ("marimba", marimba),
    ("kalimba", kalimba),
    ("harp", harp),
    ("piano", piano),
    ("music box", music_box),
    ("vibraphone", vibes),
    ("hammered dulcimer", dulcimer),
];
const P_AMB_ARP: &[(&str, Make)] = &[
    ("glass pluck", glass_arp),
    ("kalimba", kalimba),
    ("harp", harp),
    ("marimba", marimba),
    ("nylon guitar", nylon),
    ("celesta", celesta),
    ("lute", lute),
];
const P_AMB_LEAD: &[(&str, Make)] =
    &[("flute", flute), ("recorder", recorder), ("ocarina", ocarina), ("tin whistle", whistle)];
const P_AMB_BASS: &[(&str, Make)] =
    &[("sub", bass_sub), ("upright bass", bass_upright), ("soft synth bass", bass_synth)];
const P_AMB_DRONE: &[(&str, Make)] =
    &[("choir drone", drone_choir), ("hum", drone_hum), ("reed organ drone", drone_reed)];
const K_AMB_KICK: &[(&str, MakeKit)] = &[("frame drum", kit_kick_frame), ("deep kick", kit_kick_deep)];
const K_AMB_PERC: &[(&str, MakeKit)] = &[("hand percussion", kit_perc_hand), ("spoons and finger cymbals", kit_spoons)];
const K_AMB_HAT: &[(&str, MakeKit)] = &[("shaker", kit_shaker), ("tambourine", kit_tambourine)];

const P_TECH_ACID: &[(&str, Make)] = &[("303 (saw)", bass_acid_saw), ("303 (square)", bass_acid_sq)];
const P_TECH_BASS: &[(&str, Make)] =
    &[("Reese", bass_reese), ("sub", bass_sub), ("FM bass", bass_fm), ("sequenced saw", bass_seq)];
const P_TECH_STAB: &[(&str, Make)] = &[("chord stab", stab_saw), ("dub chord", stab_dub), ("organ stab", stab_organ)];
const P_TECH_PAD: &[(&str, Make)] = &[("dark pad", pad_dark), ("strings", pad_strings), ("choir", pad_choir)];
const P_TECH_LEAD: &[(&str, Make)] = &[
    ("pluck", pluck_hook),
    ("hoover", hoover),
    ("vocal chop", vox_chop),
    ("marimba blip", marimba),
    ("sync lead", lead_sync),
];
const K_TECH_KICK: &[(&str, MakeKit)] = &[
    ("808 kick", kit_kick_808),
    ("distorted kick", kit_kick_dist),
    ("deep kick", kit_kick_deep),
    ("909 kick", kit_kick_909),
];
const K_TECH_SNARE: &[(&str, MakeKit)] =
    &[("808 clap", kit_clap_808), ("snap", kit_snap), ("Linn snare", kit_snare_linn)];
const K_TECH_HAT: &[(&str, MakeKit)] =
    &[("808 hats", kit_hats_808), ("909 hats", kit_hats_909), ("shaker", techno_kit_shaker)];
const K_TECH_PERC: &[(&str, MakeKit)] =
    &[("cowbell, toms, woodblock", kit_perc_metal), ("clave, congas", kit_perc_hand)];
const K_CYM: &[(&str, MakeKit)] = &[("ride", kit_ride)];

const P_SW_BASS: &[(&str, Make)] =
    &[("Moog-ish bass", bass_moog), ("slap bass", bass_slap), ("sequenced bass", bass_seq), ("FM bass", bass_fm)];
const P_SW_PAD: &[(&str, Make)] =
    &[("strings", pad_strings), ("brass", pad_brass), ("choir", pad_choir), ("warm pad", pad_warm)];
const P_SW_ARP: &[(&str, Make)] = &[
    ("saw pluck", arp_pluck),
    ("glockenspiel", glockenspiel),
    ("electric piano", ep_rhodes),
    ("marimba", marimba),
    ("pizzicato strings", pizzicato),
];
const P_SW_LEAD: &[(&str, Make)] =
    &[("saw lead", lead_saw), ("square lead", lead_square), ("sync lead", lead_sync), ("sax", sax)];
const P_SW_BELL: &[(&str, Make)] =
    &[("glassy FM", glass_fm), ("electric piano", ep_rhodes), ("vibraphone", vibes), ("celesta", celesta)];
const K_SW_KICK: &[(&str, MakeKit)] =
    &[("Linn kick", kit_kick_linn), ("909 kick", kit_kick_909), ("808 kick", kit_kick_808)];
const K_SW_SNARE: &[(&str, MakeKit)] = &[("Linn snare", kit_snare_linn), ("808 clap", kit_clap_808)];
const K_SW_HAT: &[(&str, MakeKit)] = &[("808 hats", kit_hats_808), ("909 hats", kit_hats_909)];
const K_SW_PERC: &[(&str, MakeKit)] = &[("cowbell and electronic toms", kit_perc_metal), ("congas", kit_perc_hand)];

const P_LOFI_KEYS: &[(&str, Make)] = &[
    ("Rhodes", ep_rhodes),
    ("Wurlitzer", ep_wurli),
    ("felt piano", piano_felt),
    ("nylon guitar", nylon),
    ("piano", piano),
    ("organ", pad_organ),
];
const P_LOFI_BASS: &[(&str, Make)] = &[("upright bass", bass_upright), ("sub", bass_sub), ("synth bass", bass_synth)];
const P_LOFI_LEAD: &[(&str, Make)] = &[
    ("vibraphone", vibes),
    ("flute", flute),
    ("muted trumpet", muted_trumpet),
    ("sax", sax),
    ("harmonica", harmonica),
    ("trumpet", trumpet),
    ("clarinet", clarinet),
];
const K_LOFI_KICK: &[(&str, MakeKit)] = &[("Linn kick", kit_kick_linn), ("soft kick", kit_kick_soft)];
const K_LOFI_SNARE: &[(&str, MakeKit)] = &[("brushes", kit_brush), ("snap", kit_snap)];
const K_LOFI_HAT: &[(&str, MakeKit)] = &[("shaker", lofi_kit_shaker), ("808 hats", lofi_kit_hats_808)];
const K_LOFI_PERC: &[(&str, MakeKit)] = &[("clave, congas", kit_perc_hand)];

const P_POLKA_BASS: &[(&str, Make)] =
    &[("tuba", tuba), ("bass accordion", bass_accordion), ("upright bass", bass_upright)];
const P_POLKA_PAH: &[(&str, Make)] = &[("banjo", banjo), ("piano", piano), ("cittern", cittern)];
const P_POLKA_LEAD: &[(&str, Make)] =
    &[("musette accordion", accordion), ("bandoneon", bandoneon), ("harmonica", harmonica), ("fiddle", fiddle)];
const P_POLKA_OTHER: &[(&str, Make)] = &[
    ("clarinet", clarinet),
    ("trumpet", trumpet),
    ("trombone", trombone),
    ("tenor horn", horn),
    ("sax", sax),
    ("fiddle", fiddle),
    ("glockenspiel", glockenspiel),
    ("piccolo", whistle),
];
const K_POLKA_KICK: &[(&str, MakeKit)] = &[("deep bass drum", polka_kit_bass_drum)];
const K_POLKA_SNARE: &[(&str, MakeKit)] = &[("brushes", kit_brush), ("hand claps", kit_hand_clap)];
const K_POLKA_HAT: &[(&str, MakeKit)] = &[("tambourine", kit_tambourine), ("ride", kit_ride)];

/// Polka's deep bass drum: the deep kick's (the same draws), recorded, a
/// concert bass drum.
fn polka_kit_bass_drum(r: &mut Rng) -> Vec<DrumPatch> {
    let v = vec![kick(r, (65.0, 80.0), (36.0, 42.0), (0.8, 1.0), 0.0, 0.3)];
    rec_kit_db(v, &[(samples::gm("Concert Bass Drum"), 7.3)])
}

/// The shaker in a tavern, 2.4 dB up on its own trim: its hits come
/// softer there (measured as `TAVERN_REC_TRIMS`).
fn tav_kit_shaker(r: &mut Rng) -> Vec<DrumPatch> {
    kit_trim(kit_shaker(r), 2.4)
}

/// Lo-fi's shaker, 2 dB down on its own trim; and its 808 hats, 12.8 dB
/// down on theirs (techno's and synthwave's): the dusty low-pass takes the
/// synthesiser's hats' highs, little of the drum machine's recording's
/// (measured as `LOFI_REC_TRIMS`).
fn lofi_kit_shaker(r: &mut Rng) -> Vec<DrumPatch> {
    kit_trim(kit_shaker(r), -2.0)
}

/// Techno's shaker, 2.8 dB up on its own trim (measured in techno's pieces
/// as the acoustic genres' trims are).
fn techno_kit_shaker(r: &mut Rng) -> Vec<DrumPatch> {
    kit_trim(kit_shaker(r), 2.8)
}

fn lofi_kit_hats_808(r: &mut Rng) -> Vec<DrumPatch> {
    kit_trim(kit_hats_808(r), -12.8)
}

/// Whether the recording `samp` is `key`: "instrument:articulation" a CC0
/// multi's, else the SoundFont preset's name.
fn rec_is(samp: u16, key: &str) -> bool {
    match key.split_once(':') {
        Some((i, a)) => samples::multi(i, a) == Some(samp),
        None => samples::gm(key) == Some(samp),
    }
}

/// A recording's trim (dB) on channel `ch` from a genre's table (channel,
/// recording, dB); 0 for one not in it (a fallback's, untried).
fn trim_of(table: &[(usize, &str, f32)], ch: usize, samp: u16) -> f32 {
    table.iter().find(|t| t.0 == ch && rec_is(samp, t.1)).map_or(0.0, |t| t.2)
}

/// The band's recordings brought to the balance the synthesiser's had, by a
/// genre's table (`trim_of`): `rec_trim`'s, the band's pairs alone (the
/// channels' originals stay as levelled, so a mix's palettes level to the
/// synthesiser's loudness; the band's pairs dress the channels). `origs`:
/// more for a channel's tuned original, where its synthesiser's patch
/// (another than the palette's that plays the same recording) misreads
/// otherwise.
fn band_trim(b: &mut Band, s: &Synth, table: &[(usize, &str, f32)], origs: &[(usize, &str, f32)]) {
    for (ch, pair, _) in b.tones.iter_mut() {
        let orig = s.ch[*ch].patch;
        for p in pair.iter_mut().filter(|p| p.samp != 0) {
            let more = if p.samp == orig.samp && p.gain == orig.gain { trim_of(origs, *ch, p.samp) } else { 0.0 };
            p.gain *= 10f32.powf((trim_of(table, *ch, p.samp) + more) / 20.0);
        }
    }
}

// The recordings' trims in the acoustic genres, against the synthesiser's
// patch each replaces: measured over whole pieces, each band instrument in
// turn on both halves of its channel's pair, the channel alone and the
// leveller frozen, K-weighted (BS.1770) mean power against the
// synthesiser's twin playing the same notes (10 seeds' first 90 s; the CC0
// recordings' again since the bank evens each root and velocity layer).
// The levelling matches one note's early 0.12 s, so it misreads a swell (a
// flute's vibrato), a short note, a pluck's ring. Under half a dB left out.

/// Polka's.
const POLKA_REC_TRIMS: &[(usize, &str, f32)] = &[
    (CH_BASS, "tuba:auto", 6.6),
    (CH_BASS, "Bandoneon", 4.4),
    (CH_KEYS, "Accordion", 3.0),
    (CH_KEYS, "Banjo", 1.8),
    (CH_KEYS, "Grand Piano", 0.8),
    (CH_KEYS, "Mandolin", 6.0),
    (CH_LEAD, "Italian Accordion", -1.3),
    (CH_LEAD, "Bandoneon", -2.5),
    (CH_LEAD, "violin:sus", -2.8),
    (CH_LEAD, "harmonica:vib", 3.3),
    (CH_ARP, "clarinet:auto", -2.9),
    (CH_ARP, "trumpet:auto", -2.3),
    (CH_ARP, "trombone:auto", -1.7),
    (CH_ARP, "tenor_sax:auto", -0.8),
    (CH_ARP, "glockenspiel:hit", -1.5),
    (CH_ARP, "Piccolo", 1.3),
];

/// The tavern's.
const TAVERN_REC_TRIMS: &[(usize, &str, f32)] = &[
    (CH_LEAD, "violin:sus", -4.0),
    (CH_LEAD, "Piccolo", 1.8),
    (CH_LEAD, "recorder:auto", -1.9),
    (CH_LEAD, "flute:auto", -4.0),
    (CH_LEAD, "Bagpipe", -5.6),
    (CH_LEAD, "Fiddle", 2.4),
    (CH_LEAD, "Clarinet", -2.3),
    (CH_BELL, "recorder:auto", -2.2),
    (CH_BELL, "Piccolo", 1.6),
    (CH_BELL, "violin:sus", -3.0),
    (CH_BELL, "harp:pluck", -0.6),
    (CH_KEYS, "Nylon String Guitar", -0.7),
    (CH_KEYS, "Mandolin", 3.5),
    (CH_KEYS, "harp:pluck", 2.8),
    (CH_KEYS, "Dulcimer", 3.9),
    (CH_DRONE, "Bagpipe", 2.2),
    (CH_DRONE, "Voice Oohs", 2.1),
    (CH_BASS, "Cello", -2.2),
    (CH_BASS, "contrabass:pizz", -2.0),
];

/// Lo-fi's.
const LOFI_REC_TRIMS: &[(usize, &str, f32)] = &[
    (CH_BASS, "Fingered Bass", -1.1),
    (CH_BASS, "contrabass:pizz", -1.5),
    (CH_LEAD, "vibraphone:soft", -1.9),
    (CH_LEAD, "flute:auto", -2.7),
    (CH_LEAD, "Harmon Mute Trumpet", -8.6),
    (CH_LEAD, "harmonica:vib", 5.5),
    (CH_LEAD, "clarinet:auto", 1.0),
    (CH_BELL, "vibraphone:soft", -5.0),
    (CH_BELL, "flute:auto", -2.5),
    (CH_BELL, "Harmon Mute Trumpet", 3.0),
    (CH_BELL, "tenor_sax:auto", 2.8),
    (CH_BELL, "trumpet:auto", 1.2),
    (CH_BELL, "clarinet:auto", -1.3),
    (CH_KEYS, "Tine Electric Piano", -1.0),
    (CH_KEYS, "FM Electric Piano", 1.3),
    (CH_KEYS, "Mellow Grand Piano", 2.6),
    (CH_KEYS, "Nylon String Guitar", -3.5),
    (CH_KEYS, "Grand Piano", 0.9),
    (CH_KEYS, "Drawbar Organ", 5.2),
];

/// Ambient's.
const AMBIENT_REC_TRIMS: &[(usize, &str, f32)] = &[
    (CH_PAD, "Warm Pad", -3.0),
    (CH_PAD, "Choir Aahs", 5.4),
    (CH_PAD, "Voice Oohs", 5.4),
    (CH_PAD, "Bowed Glass", 11.6),
    (CH_PAD, "Drawbar Organ", 5.0),
    (CH_ARP, "Celesta", 0.6),
    (CH_ARP, "FM Electric Piano", -2.7),
    (CH_ARP, "kalimba:pluck", 4.6),
    (CH_ARP, "harp:pluck", 1.7),
    (CH_ARP, "marimba:hit", 1.3),
    (CH_ARP, "Nylon String Guitar", 2.1),
    (CH_LEAD, "ocarina:vib", -2.0),
    (CH_LEAD, "flute:auto", -0.7),
    (CH_LEAD, "Piccolo", -0.5),
    (CH_BELL, "vibraphone:soft", -1.3),
    (CH_BELL, "Celesta", 1.5),
    (CH_BELL, "marimba:hit", 2.7),
    (CH_BELL, "kalimba:pluck", 5.4),
    (CH_BELL, "Grand Piano", 6.2),
    (CH_BELL, "Dulcimer", -1.3),
    (CH_BELL, "Crystal", -0.5),
    (CH_BELL, "Tubular Bells", 2.0),
    (CH_BASS, "Fretless Bass", -3.3),
    (CH_BASS, "Synth Bass 2", -1.3),
    (CH_DRONE, "Contrabass", -0.8),
    (CH_DRONE, "Voice Oohs", 4.0),
    (CH_DRONE, "Reed Organ", 1.7),
];

fn band_ambient(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_PAD, P_AMB_PAD, 60.0);
    b.tone(r, s, CH_BELL, P_AMB_BELL, 76.0);
    b.tone(r, s, CH_ARP, P_AMB_ARP, 72.0);
    b.tone(r, s, CH_LEAD, P_AMB_LEAD, 67.0);
    b.tone(r, s, CH_BASS, P_AMB_BASS, 40.0);
    b.tone(r, s, CH_DRONE, P_AMB_DRONE, 38.0);
    b.kit(r, s, CH_KICK, K_AMB_KICK);
    b.kit(r, s, CH_PERC, K_AMB_PERC);
    b.kit(r, s, CH_HAT, K_AMB_HAT);
    // the bell's own: an FM bell's patch against the recording its partials chose
    band_trim(&mut b, s, AMBIENT_REC_TRIMS, &[(CH_BELL, "Celesta", 2.5), (CH_BELL, "vibraphone:soft", 1.6)]);
    b
}

fn band_techno(r: &mut Rng, s: &Synth, acid: bool) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_BASS, if acid { P_TECH_ACID } else { P_TECH_BASS }, 40.0);
    b.tone(r, s, CH_KEYS, P_TECH_STAB, 62.0);
    b.tone(r, s, CH_PAD, P_TECH_PAD, 60.0);
    b.tone(r, s, CH_LEAD, P_TECH_LEAD, 70.0);
    b.kit(r, s, CH_KICK, K_TECH_KICK);
    b.kit(r, s, CH_SNARE, K_TECH_SNARE);
    b.kit(r, s, CH_HAT, K_TECH_HAT);
    b.kit(r, s, CH_PERC, K_TECH_PERC);
    b.kit(r, s, CH_CYM, K_CYM);
    b
}

fn band_synthwave(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_BASS, P_SW_BASS, 40.0);
    b.tone(r, s, CH_PAD, P_SW_PAD, 62.0);
    b.tone(r, s, CH_ARP, P_SW_ARP, 70.0);
    b.tone(r, s, CH_LEAD, P_SW_LEAD, 74.0);
    b.tone(r, s, CH_BELL, P_SW_BELL, 64.0);
    b.kit(r, s, CH_KICK, K_SW_KICK);
    b.kit(r, s, CH_SNARE, K_SW_SNARE);
    b.kit(r, s, CH_HAT, K_SW_HAT);
    b.kit(r, s, CH_PERC, K_SW_PERC);
    b.kit(r, s, CH_CYM, K_CYM);
    b
}

fn band_lofi(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_KEYS, P_LOFI_KEYS, 62.0);
    b.tone(r, s, CH_BASS, P_LOFI_BASS, 40.0);
    b.tone(r, s, CH_LEAD, P_LOFI_LEAD, 74.0);
    b.tone(r, s, CH_BELL, P_LOFI_LEAD, 66.0);
    b.kit(r, s, CH_KICK, K_LOFI_KICK);
    b.kit(r, s, CH_SNARE, K_LOFI_SNARE);
    b.kit(r, s, CH_HAT, K_LOFI_HAT);
    b.kit(r, s, CH_PERC, K_LOFI_PERC);
    band_trim(&mut b, s, LOFI_REC_TRIMS, &[]);
    b
}

fn band_polka(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_BASS, P_POLKA_BASS, 40.0);
    b.tone(r, s, CH_KEYS, P_POLKA_PAH, 62.0);
    b.tone(r, s, CH_LEAD, P_POLKA_LEAD, 74.0);
    b.tone(r, s, CH_ARP, P_POLKA_OTHER, 70.0);
    b.kit(r, s, CH_KICK, K_POLKA_KICK);
    b.kit(r, s, CH_SNARE, K_POLKA_SNARE);
    b.kit(r, s, CH_HAT, K_POLKA_HAT);
    band_trim(&mut b, s, POLKA_REC_TRIMS, &[]);
    b
}

/// A piece's recorded instruments (its band's and its channels' own) brought
/// to the balance the synthesiser's had: `trim` gives each recording's level
/// (dB) on a channel, after the levelling (which matches a recording to its
/// synthesiser's patch over one note's early 0.12 s, and so misreads a
/// short note's, a pluck's or a swell's level as the music plays them).
fn rec_trim(band: &mut Band, s: &mut Synth, trim: impl Fn(usize, u16) -> f32) {
    let scale = |ch: usize, p: &mut Patch| {
        if p.samp != 0 {
            p.gain *= 10f32.powf(trim(ch, p.samp) / 20.0);
        }
    };
    for (ch, pair, _) in band.tones.iter_mut() {
        pair.iter_mut().for_each(|p| scale(*ch, p));
    }
    for (ch, c) in s.ch.iter_mut().enumerate() {
        scale(ch, &mut c.patch);
    }
}

/// Whether `samp` is the SoundFont preset `name`.
fn is_gm(samp: u16, name: &str) -> bool {
    samples::gm(name) == Some(samp)
}

/// A recording's level on techno's channel `ch` (dB; `acid`: the 303's
/// pieces), against its synthesiser's patch: measured over whole pieces
/// (EBU R128 loudness of the channel alone, the leveller frozen, both of
/// the band's slots the one instrument, against the synthesiser's twin
/// playing the same notes; 60-80 seeds' first two minutes). Under half a
/// dB left alone (the pads).
fn techno_rec_trim(ch: usize, acid: bool, samp: u16) -> f32 {
    match ch {
        // the 303s, saw (Synth Bass 3) and square (Square Lead) alike
        CH_BASS if acid => 0.8,
        // the rolling bass; the sequenced saw (its filter shuts on a held
        // recording); the FM bass's slap
        CH_BASS if is_gm(samp, "Synth Bass 2") => 4.0,
        CH_BASS if is_gm(samp, "Synth Bass 3") => 7.5,
        CH_BASS if is_gm(samp, "Synth Bass 4") => -4.9,
        CH_LEAD if is_gm(samp, "Charang") => -1.9,
        CH_LEAD if is_gm(samp, "Polysynth") => 3.0,
        // a sung voice speaks slowly where the chop's saw snaps
        CH_LEAD if is_gm(samp, "Synth Voice") => 10.2,
        CH_KEYS if is_gm(samp, "Percussive Organ") => 4.7,
        // the stabs (shaped by their patch's decay: +0.7 and +0.9 dB in the
        // two bass styles)
        CH_KEYS if is_gm(samp, "Saw Lead") => 0.8,
        // the CC0 recordings (the acoustic genres' method, the evened bank)
        CH_LEAD if rec_is(samp, "marimba:hit") => 2.4,
        _ => 0.0,
    }
}

/// `techno_rec_trim`'s for synthwave.
fn synthwave_rec_trim(ch: usize, samp: u16) -> f32 {
    match ch {
        CH_BASS if is_gm(samp, "Slap Bass") => -2.6,
        CH_BASS if is_gm(samp, "Synth Bass 1") => -0.8,
        CH_BASS if is_gm(samp, "Synth Bass 2") => 1.0,
        CH_BASS if is_gm(samp, "Synth Bass 3") => 6.1,
        CH_BASS if is_gm(samp, "Synth Bass 4") => -0.9,
        CH_PAD if is_gm(samp, "Polysynth") => 1.8,
        CH_PAD if is_gm(samp, "Synth Brass 1") => 2.8,
        CH_PAD if is_gm(samp, "Warm Pad") => -2.5,
        CH_LEAD if is_gm(samp, "Charang") => -1.9,
        CH_BELL if is_gm(samp, "FM Electric Piano") => -1.3,
        // the saw arpeggio, shaped by its patch's decay (the square's within
        // half a dB)
        CH_ARP if is_gm(samp, "Saw Lead") => 1.0,
        // the CC0 recordings (the acoustic genres' method, the evened bank):
        // the violins' pizzicato speaks short against the string's ring
        CH_ARP if rec_is(samp, "glockenspiel:hit") => -2.0,
        CH_ARP if rec_is(samp, "marimba:hit") => 2.4,
        CH_ARP if rec_is(samp, "violins:pizz") => 13.5,
        CH_BELL if rec_is(samp, "vibraphone:soft") => -3.9,
        _ => 0.0,
    }
}

/// Techno's basses, the acid ones among them (a mix's).
const P_TECH_BASS_ANY: &[(&str, Make)] = &[
    ("303 (saw)", bass_acid_saw),
    ("303 (square)", bass_acid_sq),
    ("Reese", bass_reese),
    ("FM bass", bass_fm),
    ("sequenced saw", bass_seq),
];

/// Genre `g`'s instruments for the part channel `ch` plays in another
/// genre (a tune, an answer, chords, a bass, a drone), for a mix.
fn palette(g: usize, ch: usize) -> Option<&'static [(&'static str, Make)]> {
    Some(match (g, ch) {
        (AMBIENT, CH_PAD) => P_AMB_PAD,
        (AMBIENT, CH_DRONE) => P_AMB_DRONE,
        (AMBIENT, CH_BELL | CH_KEYS) => P_AMB_BELL,
        (AMBIENT, CH_ARP) => P_AMB_ARP,
        (AMBIENT, CH_LEAD) => P_AMB_LEAD,
        (AMBIENT, CH_BASS) => P_AMB_BASS,
        (TECHNO, CH_BASS) => P_TECH_BASS_ANY,
        (TECHNO, CH_KEYS) => P_TECH_STAB,
        (TECHNO, CH_PAD | CH_DRONE) => P_TECH_PAD,
        (TECHNO, CH_LEAD | CH_ARP | CH_BELL) => P_TECH_LEAD,
        (SYNTHWAVE, CH_BASS) => P_SW_BASS,
        (SYNTHWAVE, CH_PAD | CH_DRONE) => P_SW_PAD,
        (SYNTHWAVE, CH_ARP | CH_KEYS) => P_SW_ARP,
        (SYNTHWAVE, CH_LEAD) => P_SW_LEAD,
        (SYNTHWAVE, CH_BELL) => P_SW_BELL,
        (LOFI, CH_KEYS | CH_PAD) => P_LOFI_KEYS,
        (LOFI, CH_BASS) => P_LOFI_BASS,
        (LOFI, CH_LEAD | CH_BELL | CH_ARP) => P_LOFI_LEAD,
        (POLKA, CH_BASS) => P_POLKA_BASS,
        (POLKA, CH_KEYS) => P_POLKA_PAH,
        (POLKA, CH_LEAD | CH_PAD) => P_POLKA_LEAD,
        (POLKA, CH_ARP | CH_BELL) => P_POLKA_OTHER,
        (SKA, CH_KEYS) => P_SKA_CHOP,
        (SKA, CH_PAD | CH_DRONE) => P_SKA_ORGAN,
        (SKA, CH_LEAD) => P_SKA_LEAD,
        (SKA, CH_BELL | CH_ARP) => P_SKA_HORN,
        (SKA, CH_BASS) => P_SKA_BASS,
        (TAVERN, CH_LEAD) => P_TAV_LEAD,
        (TAVERN, CH_BELL | CH_ARP) => P_TAV_SECOND,
        (TAVERN, CH_KEYS) => P_TAV_PLUCK,
        (TAVERN, CH_DRONE | CH_PAD) => P_TAV_DRONE,
        (TAVERN, CH_BASS) => P_TAV_BASS,
        (MARIACHI, CH_LEAD) => P_MARIACHI_LEAD,
        (MARIACHI, CH_ARP | CH_BELL) => P_MARIACHI_SECOND,
        (MARIACHI, CH_KEYS) => P_MARIACHI_STRUM,
        (MARIACHI, CH_PAD | CH_DRONE) => P_MARIACHI_SUSTAIN,
        (MARIACHI, CH_BASS) => P_MARIACHI_BASS,
        (STARCONFLICT, _) => return palette_starconflict(ch),
        (WESTERN, _) => return palette_western(ch),
        (INDONESIAN, CH_BELL | CH_ARP) => P_IDN_BARS,
        (INDONESIAN, CH_KEYS | CH_PAD) => P_IDN_KETTLES,
        (INDONESIAN, CH_LEAD) => P_IDN_LEAD,
        (INDONESIAN, CH_BASS) => P_IDN_LOW,
        (INDONESIAN, CH_DRONE) => P_IDN_GONG,
        (CELTIC, CH_LEAD) => P_CE_LEAD,
        (CELTIC, CH_BELL | CH_ARP) => P_CE_SECOND,
        (CELTIC, CH_KEYS | CH_PAD) => P_CE_STRUM,
        (CELTIC, CH_DRONE) => P_CE_DRONE,
        (CELTIC, CH_BASS) => P_CE_BASS,
        (g, _) if is_styled(g) => return palette_styled(g, ch),
        _ => return None,
    })
}

/// Genre `g`'s kits for drum channel `ch`, for a mix.
fn kit_palette(g: usize, ch: usize) -> Option<&'static [(&'static str, MakeKit)]> {
    Some(match (g, ch) {
        (AMBIENT, CH_KICK) => K_AMB_KICK,
        (AMBIENT, CH_PERC) => K_AMB_PERC,
        (AMBIENT, CH_HAT) => K_AMB_HAT,
        (TECHNO, CH_KICK) => K_TECH_KICK,
        (TECHNO, CH_SNARE) => K_TECH_SNARE,
        (TECHNO, CH_HAT) => K_TECH_HAT,
        (TECHNO, CH_PERC) => K_TECH_PERC,
        (SYNTHWAVE, CH_KICK) => K_SW_KICK,
        (SYNTHWAVE, CH_SNARE) => K_SW_SNARE,
        (SYNTHWAVE, CH_HAT) => K_SW_HAT,
        (SYNTHWAVE, CH_PERC) => K_SW_PERC,
        (TECHNO | SYNTHWAVE | POLKA, CH_CYM) => K_CYM,
        (LOFI, CH_KICK) => K_LOFI_KICK,
        (LOFI, CH_SNARE) => K_LOFI_SNARE,
        (LOFI, CH_HAT) => K_LOFI_HAT,
        (LOFI, CH_PERC) => K_LOFI_PERC,
        (POLKA, CH_KICK) => K_POLKA_KICK,
        (POLKA, CH_SNARE) => K_POLKA_SNARE,
        (POLKA, CH_HAT) => K_POLKA_HAT,
        (SKA, CH_KICK) => K_SKA_KICK,
        (SKA, CH_SNARE) => K_SKA_SNARE,
        (SKA, CH_HAT) => K_SKA_HAT,
        (SKA, CH_PERC) => K_SKA_PERC,
        (SKA, CH_CYM) => K_SKA_CYM,
        (TAVERN, CH_KICK) => K_TAV_KICK,
        (TAVERN, CH_HAT) => K_TAV_HAT,
        (TAVERN, CH_PERC) => K_TAV_PERC,
        (MARIACHI, CH_KICK) => K_MARIACHI_KICK,
        (MARIACHI, CH_SNARE) => K_MARIACHI_SNARE,
        (MARIACHI, CH_HAT) => K_MARIACHI_HAT,
        (MARIACHI, CH_PERC) => K_MARIACHI_PERC,
        (STARCONFLICT, _) => return kit_palette_starconflict(ch),
        (WESTERN, _) => return kit_palette_western(ch),
        (INDONESIAN, CH_KICK) => K_IDN_KICK,
        (INDONESIAN, CH_SNARE) => K_IDN_SNARE,
        (INDONESIAN, CH_HAT) => K_IDN_HAT,
        (INDONESIAN, CH_PERC) => K_IDN_PERC,
        (INDONESIAN, CH_CYM) => K_IDN_CYM,
        (CELTIC, CH_KICK) => K_CE_KICK,
        (CELTIC, CH_SNARE) => K_CE_SNARE,
        (CELTIC, CH_PERC) => K_CE_PERC,
        (g, _) if is_styled(g) => return kit_palette_styled(g, ch),
        _ => return None,
    })
}

/// Genre `g`'s sounds for a piece, on `s` (a mix's drummer's, on its own synthesiser).
fn sounds(g: usize, r: &mut Rng, s: &mut Synth) {
    match g {
        AMBIENT => sounds_ambient(r, s),
        TECHNO => {
            let style = if r.chance(0.65) { 0 } else { 1 };
            sounds_techno(r, s, style)
        }
        SYNTHWAVE => sounds_synthwave(r, s),
        LOFI => sounds_lofi(r, s),
        POLKA => {
            let trumpet = r.bit_chance();
            sounds_polka(r, s, trumpet)
        }
        SKA => {
            let style = if r.bit_chance() { SKS_TWO } else { SKS_FIRST };
            sounds_ska(r, s, style)
        }
        MARIACHI => sounds_mariachi(r, s),
        INDONESIAN => sounds_indonesian(r, s),
        STARCONFLICT => sounds_starconflict(r, s),
        CELTIC => sounds_celtic(r, s),
        WESTERN => sounds_western(r, s),
        g if is_styled(g) => {
            let k = pick_style(g, r);
            sounds_style(&styles_of(g)[k].1, r, s)
        }
        _ => sounds_tavern(r, s),
    }
}

/// `percs` recorded: the side stick, the low floor tom, the low and the
/// high-mid toms, a shaker (ambient's and lo-fi's).
fn rec_percs(v: Vec<DrumPatch>) -> Vec<DrumPatch> {
    let std = |k: u8| samples::drum("Standard", k);
    rec_kit_db(v, &[(std(37), -1.0), (std(41), 6.3), (std(45), 6.3), (std(48), 6.3), shaker_rec(0, -10.1)])
}

fn sounds_ambient(r: &mut Rng, s: &mut Synth) {
    let ch = &mut s.ch;
    // the pad: recorded, the string pad's (strings, slow to swell)
    let pad = Patch {
        wave: if r.chance(0.65) { Wave::Saw } else { Wave::Tri },
        unison: 3,
        detune: r.range(6.0, 12.0),
        width: 1.0,
        wave2: r.pick(&[Wave::Tri, Wave::Sine]),
        mix2: r.range(0.4, 0.8),
        semi2: r.pick(&[0.0, 12.0, 12.0, 7.0]),
        cutoff: r.range(1000.0, 2200.0),
        res: r.range(0.1, 0.25),
        keytrack: 0.4,
        a: r.range(2.0, 4.0),
        d: 3.0,
        s: 0.9,
        r: r.range(3.0, 4.5),
        vib: 0.05,
        vib_rate: r.range(0.2, 0.4),
        gain: 0.16,
        ..PATCH
    };
    ch[CH_PAD].patch = rec(pad, samples::gm("Warm Pad"), 60.0);
    // the drone: recorded, a double bass bowed, through the hum's low-pass
    let drone = Patch {
        wave: Wave::Sine,
        wave2: Wave::Saw,
        mix2: r.range(0.08, 0.18),
        semi2: 0.08,
        cutoff: r.range(250.0, 450.0),
        res: 0.1,
        keytrack: 0.0,
        a: 4.0,
        d: 2.0,
        s: 1.0,
        r: 6.0,
        gain: 0.5,
        ..PATCH
    };
    ch[CH_DRONE].patch = rec_through(drone, samples::gm("Contrabass"), 38.0);
    let bell = Patch {
        filter: false,
        fm: r.range(1.5, 3.0),
        ratio: r.pick(&[3.5, 1.41, 2.0, 4.0, 2.76]),
        fm_dec: r.range(1.2, 2.5),
        a: 0.002,
        d: r.range(3.0, 5.0),
        s: 0.0,
        r: 2.0,
        gain: 0.3,
        ..PATCH
    };
    // the bell recorded as its partials go: the even ones a vibraphone's, the
    // odd ones a celesta's, the glassy ones a glockenspiel's, the
    // inharmonic ones tubular bells'
    let id = match bell.ratio {
        x if x == 2.0 => multi_or("vibraphone", "soft", "Vibraphone"),
        x if x == 4.0 => samples::gm("Celesta"),
        x if x == 3.5 => multi_or("glockenspiel", "hit", "Glockenspiel"),
        _ => samples::gm("Tubular Bells"),
    };
    ch[CH_BELL].patch = rec(bell, id, 76.0);
    let arp = Patch {
        wave: Wave::Tri,
        wave2: Wave::Sine,
        mix2: 0.6,
        semi2: 12.0,
        cutoff: 2500.0,
        res: 0.1,
        keytrack: 0.2,
        a: 0.006,
        d: 1.2,
        s: 0.0,
        r: 0.8,
        gain: 0.25,
        ..PATCH
    };
    // the glass pluck: a celesta recorded
    ch[CH_ARP].patch = rec(arp, samples::gm("Celesta"), 72.0);
    // the pulse bass: soft round plucks (recorded, a fretless bass's)
    let bass = Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.3,
        cutoff: 450.0,
        env_amt: 0.8,
        fdec: 0.2,
        keytrack: 0.0,
        a: 0.008,
        d: 0.6,
        s: 0.4,
        r: 0.15,
        gain: 0.7,
        ..PATCH
    };
    ch[CH_BASS].patch = rec(bass, samples::gm("Fretless Bass"), 40.0);
    ch[CH_BASS].mono = true;
    // the ocarina: a sine and a little triangle, breathy, its vibrato late
    let lead = Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.3,
        noise: 0.015,
        cutoff: 2500.0,
        keytrack: 0.3,
        a: 0.04,
        d: 0.5,
        s: 0.8,
        r: 0.4,
        vib: 0.12,
        vib_rate: 4.5,
        gain: 0.35,
        ..PATCH
    };
    ch[CH_LEAD].patch = rec(lead, ocarina_rec(), 67.0);
    ch[CH_LEAD].mono = false;
    mix(&mut ch[CH_LEAD], 0.3, r.range(-0.3, 0.3), 0.6, 0.3, 0.0);
    // the drums recorded: a soft kick (a felt beater's), a shaker, a
    // side stick and toms
    let soft = vec![kick(r, (80.0, 100.0), (45.0, 50.0), (0.4, 0.6), 0.0, 0.0)];
    ch[CH_KICK].drums = rec_kit_db(soft, &[(samples::drum("Room", 35), 5.3)]);
    let hat = vec![DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(5000.0, 7000.0),
        nres: 0.2,
        ndec: 0.09,
        natt: 0.01,
        gain: 0.6,
        ..DRUM
    }];
    ch[CH_HAT].drums = rec_kit_db(hat, &[shaker_rec(0, -8.8)]);
    mix(&mut ch[CH_PAD], 0.5, 0.0, 0.6, 0.0, 0.0);
    mix(&mut ch[CH_DRONE], 0.5, 0.0, 0.3, 0.0, 0.0);
    mix(&mut ch[CH_BELL], 0.4, r.range(-0.3, 0.3), 0.8, 0.4, 0.0);
    mix(&mut ch[CH_ARP], 0.3, r.range(-0.3, 0.3), 0.6, 0.45, 0.0);
    mix(&mut ch[CH_BASS], 0.5, 0.0, 0.1, 0.0, 0.0);
    mix(&mut ch[CH_KICK], 0.45, 0.0, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.25, 0.3, 0.4, 0.2, 0.0);
    ch[CH_PERC].drums = kit_trim(rec_percs(percs(r)), 2.8);
    mix(&mut ch[CH_PERC], 0.18, -0.3, 0.5, 0.25, 0.0);
    ch[CH_PERC].lp_base = 4000.0;
    ch[CH_PERC].lp = 4000.0;
    mix(&mut ch[CH_FX], 1.0, 0.0, 0.5, 0.0, 0.0);
    ch[CH_KICK].lp_base = 2500.0;
    ch[CH_KICK].lp = 2500.0;
    s.rev.fb = r.range(0.93, 0.96);
    s.rev.damp = r.range(0.35, 0.55);
    s.rev_wet = 0.5;
    s.dly.fb = r.range(0.45, 0.6);
    s.dly.lpk = 0.25;
    s.dly.target = r.range(0.45, 0.75) * SR;
    s.dly_rev = 0.4;
    s.r2mode = R2_OFF;
    s.fx.crackle = 0.0;
    s.m.gain = 1.6;
    s.m.target = 0.18;
}

fn sounds_techno(r: &mut Rng, s: &mut Synth, bass_style: u8) {
    let ch = &mut s.ch;
    let (click, drive) = (r.range(0.1, 0.3), r.range(0.4, 1.2));
    // the drums recorded when the samples are in, each kit's kinds in the
    // channel's order: the 909 kick (the Electronic kit's, as `kit_kick_909`)
    // through the synthesiser's drive, the 808's clap and snare, its hats (as
    // `kit_hats_808`), its clave (the rim click), toms and the maracas, and a
    // splash for the crash (-30 dB in 0.84 s, the synthesiser's crash 1.0 s;
    // the kits' crashes ring 2.3-2.5 s); each kit trimmed to the
    // synthesiser's level over whole pieces as `kit_trim`'s are (kick +6.1,
    // snare -3.5, hats -6.8, percussion -2.9, crash +7.2 dB)
    let kick_ = vec![kick(r, (150.0, 210.0), (46.0, 54.0), (0.5, 0.75), click, drive)];
    ch[CH_KICK].drums = kit_trim(rec_kick_driven(kick_, samples::drum("Electronic", 35)), 6.1);
    let clap = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(1000.0, 1500.0),
        nres: 0.25,
        ndec: r.range(0.25, 0.4),
        claps: 3,
        gain: 0.9,
        ..DRUM
    };
    let snare = DrumPatch {
        tone: 0.5,
        f0: 260.0,
        f1: 200.0,
        pdec: 0.01,
        tdec: 0.12,
        tone2: 0.3,
        ratio2: 1.55,
        noise: 0.8,
        nmode: 2,
        ncut: 1800.0,
        nres: 0.1,
        ndec: 0.2,
        gain: 0.7,
        ..DRUM
    };
    let d808 = |k: u8| samples::drum("TR-808", k);
    ch[CH_SNARE].drums = kit_trim(rec_kit(vec![clap, snare], &[d808(39), d808(38)]), -3.5);
    ch[CH_HAT].drums = kit_trim(rec_kit(hats(r, 8000.0, 0.045, 0.35, 0.45, 0.8), &[d808(42), d808(44)]), -6.8);
    let percs_ = rec_kit(percs(r), &[d808(75), d808(43), d808(45), d808(48), d808(70)]);
    ch[CH_PERC].drums = kit_trim(percs_, -2.9);
    ch[CH_CYM].drums = kit_trim(rec_kit(crash(r), &[d808(55)]), 7.2);
    let bass = if bass_style == 0 {
        Patch {
            wave: if r.chance(0.6) { Wave::Saw } else { Wave::Square },
            poles4: true,
            cutoff: r.range(180.0, 320.0),
            res: r.range(0.78, 0.9),
            env_amt: r.range(2.5, 4.0),
            fdec: r.range(0.2, 0.45),
            keytrack: 0.3,
            a: 0.002,
            d: 0.5,
            s: 0.6,
            r: 0.02,
            glide: r.range(0.04, 0.07),
            drive: r.range(1.0, 2.5),
            gain: 0.55,
            ..PATCH
        }
    } else {
        Patch {
            wave: Wave::Saw,
            sub: 0.6,
            cutoff: r.range(250.0, 400.0),
            res: 0.15,
            env_amt: 2.0,
            fdec: 0.12,
            keytrack: 0.3,
            a: 0.002,
            d: 0.22,
            s: 0.0,
            r: 0.03,
            gain: 0.7,
            ..PATCH
        }
    };
    // recorded: the 303 as `bass_acid_saw` and `bass_acid_sq` have it, the
    // rolling bass Synth Bass 2 under its filter
    let rec_bass = match (bass_style, bass.wave) {
        (0, Wave::Saw) => "Synth Bass 3",
        (0, _) => "Square Lead",
        _ => "Synth Bass 2",
    };
    ch[CH_BASS].patch = rec_through(bass, samples::gm(rec_bass), 40.0);
    ch[CH_BASS].mono = true;
    // the stabs (recorded as `stab_saw` is)
    let stab = Patch {
        wave: Wave::Saw,
        unison: 2,
        detune: 12.0,
        width: 0.7,
        cutoff: r.range(600.0, 1200.0),
        res: 0.3,
        env_amt: 2.0,
        fdec: r.range(0.12, 0.25),
        keytrack: 0.3,
        a: 0.002,
        d: 0.35,
        s: 0.0,
        r: 0.2,
        gain: 0.3,
        ..PATCH
    };
    ch[CH_KEYS].patch = rec_shaped(stab, samples::gm("Saw Lead"), 62.0);
    let pad = Patch {
        wave: Wave::Saw,
        unison: 3,
        detune: r.range(10.0, 18.0),
        width: 0.9,
        cutoff: r.range(500.0, 900.0),
        res: 0.2,
        keytrack: 0.3,
        a: 1.5,
        d: 2.0,
        s: 0.8,
        r: 2.5,
        vib: 0.03,
        vib_rate: 0.2,
        gain: 0.16,
        ..PATCH
    };
    // recorded: Synth Strings 1 (two detuned saw stacks) under its filter
    ch[CH_PAD].patch = rec_through(pad, samples::gm("Synth Strings 1"), 60.0);
    // the hook: a short bright pluck (recorded as `pluck_hook` is)
    let hook = Patch {
        wave: if r.chance(0.5) { Wave::Square } else { Wave::Saw },
        pw: 0.3,
        cutoff: r.range(900.0, 1600.0),
        res: 0.35,
        env_amt: 2.5,
        fdec: 0.12,
        keytrack: 0.4,
        a: 0.002,
        d: 0.2,
        s: 0.0,
        r: 0.08,
        gain: 0.3,
        ..PATCH
    };
    ch[CH_LEAD].patch = rec_shaped(hook, samples::gm(lead_of(hook.wave)), 70.0);
    ch[CH_LEAD].mono = false;
    mix(&mut ch[CH_LEAD], 0.3, r.range(-0.3, 0.3), 0.25, 0.4, 0.3);
    mix(&mut ch[CH_KICK], 0.6, 0.0, 0.0, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.5, 0.0, 0.25, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.85, 0.15, 0.08, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.55, r.range(-0.5, 0.5), 0.2, 0.25, 0.0);
    mix(&mut ch[CH_CYM], 0.45, -0.2, 0.3, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.42, 0.0, 0.05, 0.08, 0.35);
    mix(&mut ch[CH_KEYS], 0.35, 0.0, 0.35, 0.45, 0.4);
    mix(&mut ch[CH_PAD], 0.45, 0.0, 0.5, 0.0, 0.6);
    mix(&mut ch[CH_FX], 0.5, 0.0, 0.4, 0.0, 0.0);
    s.rev.fb = r.range(0.82, 0.88);
    s.rev.damp = 0.45;
    s.rev_wet = 0.3;
    s.dly.fb = r.range(0.35, 0.5);
    s.dly.lpk = 0.3;
    s.dly_rev = 0.2;
    s.r2mode = R2_RUMBLE;
    s.rev2.fb = 0.92;
    s.rev2.damp = 0.7;
    s.r2gain = 0.8;
    s.sc_rel = (-1.0 / (0.13 * SR)).exp();
    s.fx.crackle = 0.0;
    s.m.gain = 1.05;
    s.m.target = 0.21;
}

fn sounds_synthwave(r: &mut Rng, s: &mut Synth) {
    let ch = &mut s.ch;
    // the drums recorded when the samples are in, each kit's kinds in the
    // channel's order: the Power kit's kick (an 80s kick: of the kicks the
    // nearest in decay, its peak at 60 Hz as the synthesiser's), the Room
    // kit's snares (the gated reverb on top), the Electronic kit's hats, the
    // 808's percussion as techno has it, a splash for the crash; each kit
    // trimmed as techno's are (kick +5.2, snares +5.2, hats +1.8,
    // percussion +1.5, crash +7.1 dB)
    let kick_ = vec![kick(r, (170.0, 220.0), (50.0, 58.0), (0.45, 0.6), 0.2, 0.5)];
    // (the SoundFont's own kick and snare: synthwave's sound, gated, was set on them)
    ch[CH_KICK].drums = kit_trim(rec_kit(kick_, &[sf_drum("Power", 36)]), 5.2);
    let snare = DrumPatch {
        tone: 0.6,
        f0: 240.0,
        f1: r.range(180.0, 200.0),
        pdec: 0.015,
        tdec: 0.14,
        tone2: 0.4,
        ratio2: 1.6,
        noise: 1.0,
        nmode: 2,
        ncut: 1500.0,
        nres: 0.15,
        ndec: r.range(0.22, 0.3),
        gain: 0.8,
        ..DRUM
    };
    let d808 = |k: u8| samples::drum("TR-808", k);
    let snares = [sf_drum("Room", 38), sf_drum("Room", 40)];
    ch[CH_SNARE].drums = kit_trim(rec_kit(vec![snare, DrumPatch { ndec: 0.15, ..snare }], &snares), 5.2);
    let hats_ = [samples::drum("Electronic", 42), samples::drum("Electronic", 46)];
    ch[CH_HAT].drums = kit_trim(rec_kit(hats(r, 8500.0, 0.04, 0.3, 0.25, 0.75), &hats_), 1.8);
    let percs_ = rec_kit(percs(r), &[d808(75), d808(43), d808(45), d808(48), d808(70)]);
    ch[CH_PERC].drums = kit_trim(percs_, 1.5);
    ch[CH_CYM].drums = kit_trim(rec_kit(crash(r), &[d808(55)]), 7.1);
    let bass = Patch {
        wave: Wave::Saw,
        sub: 0.3,
        cutoff: r.range(300.0, 600.0),
        res: 0.2,
        env_amt: r.range(2.0, 3.0),
        fdec: r.range(0.15, 0.25),
        keytrack: 0.3,
        a: 0.002,
        d: 0.25,
        s: 0.45,
        r: 0.05,
        gain: 0.6,
        ..PATCH
    };
    // recorded: Synth Bass 2 (a synthesiser's bass, recorded) under its filter
    ch[CH_BASS].patch = rec_through(bass, samples::gm("Synth Bass 2"), 40.0);
    ch[CH_BASS].mono = true;
    let pad = Patch {
        wave: Wave::Saw,
        unison: 3,
        detune: r.range(12.0, 22.0),
        width: 1.0,
        wave2: Wave::Saw,
        mix2: 0.25,
        semi2: 12.0,
        cutoff: r.range(1500.0, 3000.0),
        res: 0.1,
        keytrack: 0.3,
        a: r.range(0.3, 0.9),
        d: 1.5,
        s: 0.85,
        r: 1.2,
        vib: 0.04,
        vib_rate: 0.25,
        gain: 0.15,
        ..PATCH
    };
    // recorded: Polysynth (a stack of detuned saws) under its filter
    ch[CH_PAD].patch = rec_through(pad, samples::gm("Polysynth"), 62.0);
    let sq = r.chance(0.4);
    // the arpeggio (recorded as `arp_pluck` is)
    let arp = Patch {
        wave: if sq { Wave::Square } else { Wave::Saw },
        pw: r.range(0.3, 0.5),
        cutoff: r.range(1000.0, 2200.0),
        res: r.range(0.2, 0.35),
        env_amt: 2.0,
        fdec: r.range(0.15, 0.3),
        keytrack: 0.4,
        a: 0.002,
        d: 0.3,
        s: 0.0,
        r: 0.12,
        gain: 0.3,
        ..PATCH
    };
    ch[CH_ARP].patch = rec_shaped(arp, samples::gm(lead_of(arp.wave)), 70.0);
    let lead = Patch {
        wave: if sq { Wave::Saw } else { Wave::Square },
        unison: 3,
        detune: r.range(6.0, 10.0),
        width: 0.35,
        cutoff: r.range(2500.0, 4500.0),
        res: 0.15,
        env_amt: 1.0,
        fdec: 0.3,
        keytrack: 0.3,
        a: 0.015,
        d: 0.6,
        s: 0.75,
        r: 0.3,
        vib: r.range(0.18, 0.3),
        vib_rate: r.range(5.0, 6.0),
        glide: 0.06,
        gain: 0.3,
        ..PATCH
    };
    // recorded: Saw Lead or Square Lead, as `lead_saw` and `lead_square`
    let rec_lead = if sq { "Saw Lead" } else { "Square Lead" };
    ch[CH_LEAD].patch = rec_through(lead, samples::gm(rec_lead), 74.0);
    ch[CH_LEAD].mono = true;
    // the second voice: a glassy FM tone (recorded, as `glass_fm`: the FM
    // electric piano)
    let bell = Patch {
        filter: false,
        fm: r.range(0.8, 1.6),
        ratio: r.pick(&[2.0, 3.0, 1.0]),
        fm_dec: 0.5,
        a: 0.003,
        d: 1.2,
        s: 0.2,
        r: 0.3,
        gain: 0.3,
        ..PATCH
    };
    ch[CH_BELL].patch = rec(bell, samples::gm("FM Electric Piano"), 64.0);
    mix(&mut ch[CH_BELL], 0.3, r.range(-0.4, 0.4), 0.4, 0.35, 0.2);
    // (the pads and leads forward, the bass and kick back, as synthwave's
    // records have them: their middle a third of the whole, against our
    // first balance's tenth under a heavy low end)
    mix(&mut ch[CH_KICK], 0.6, 0.0, 0.0, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.4, 0.0, 0.15, 0.0, 0.0);
    ch[CH_SNARE].rev2 = 0.9;
    mix(&mut ch[CH_HAT], 1.0, 0.2, 0.1, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.4, -0.15, 0.3, 0.0, 0.0);
    mix(&mut ch[CH_CYM], 0.45, -0.2, 0.3, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.42, 0.0, 0.05, 0.0, 0.25);
    mix(&mut ch[CH_PAD], 0.55, 0.0, 0.45, 0.0, 0.5);
    mix(&mut ch[CH_ARP], 0.42, r.range(-0.3, 0.3), 0.3, 0.4, 0.2);
    mix(&mut ch[CH_LEAD], 0.34, 0.0, 0.35, 0.3, 0.0);
    // the polysynth's chorus on the pad, the lead, the arpeggio and the
    // glass: the width synthwave's records have (their side a fifth of
    // the whole, against a mono-ish 4% without it)
    ch[CH_PAD].chorus = 0.9;
    ch[CH_LEAD].chorus = 0.55;
    ch[CH_ARP].chorus = 0.6;
    ch[CH_BELL].chorus = 0.5;
    s.rev.fb = r.range(0.85, 0.9);
    s.rev.damp = 0.3;
    s.rev_wet = 0.3;
    s.dly.fb = r.range(0.35, 0.5);
    s.dly.lpk = 0.35;
    s.dly_rev = 0.25;
    s.r2mode = R2_GATE;
    s.rev2.fb = 0.9;
    s.rev2.damp = 0.15;
    s.r2gain = 1.3;
    s.gate_hold = (r.range(0.2, 0.3) * SR) as u32;
    s.sc_rel = (-1.0 / (0.15 * SR)).exp();
    s.fx.crackle = 0.0;
    s.fx.wind_to = 0.0;
    s.m.gain = 1.3;
    s.m.target = 0.2;
}

fn sounds_lofi(r: &mut Rng, s: &mut Synth) {
    let ch = &mut s.ch;
    // the drums recorded: a kit in a room (the channels' low-passes make it dusty)
    let boom = vec![kick(r, (110.0, 140.0), (48.0, 56.0), (0.35, 0.5), 0.05, 0.8)];
    ch[CH_KICK].drums = rec_kit_db(boom, &[(samples::drum("Room", 36), 7.9)]);
    let snare = DrumPatch {
        tone: 0.5,
        f0: 210.0,
        f1: 180.0,
        pdec: 0.012,
        tdec: 0.1,
        tone2: 0.3,
        ratio2: 1.5,
        noise: 0.9,
        nmode: 1,
        ncut: r.range(1400.0, 2200.0),
        nres: 0.1,
        ndec: r.range(0.18, 0.25),
        drive: 0.5,
        gain: 0.8,
        ..DRUM
    };
    let rim = DrumPatch {
        tone: 0.6,
        f0: 1700.0,
        f1: 1700.0,
        tdec: 0.03,
        noise: 0.4,
        nmode: 1,
        ncut: 2200.0,
        nres: 0.3,
        ndec: 0.02,
        gain: 0.7,
        ..DRUM
    };
    let std = |k: u8| samples::drum("Standard", k);
    ch[CH_SNARE].drums = rec_kit_db(vec![snare, rim], &[(std(38), -0.8), (std(37), -0.8)]);
    let hats = {
        let c = DrumPatch {
            noise: 1.0,
            nmode: 1,
            ncut: r.range(6500.0, 8500.0),
            nres: 0.2,
            ndec: r.range(0.03, 0.05),
            gain: 0.7,
            ..DRUM
        };
        vec![c, DrumPatch { ndec: 0.2, ..c }]
    };
    ch[CH_HAT].drums = rec_kit_db(hats, &[(std(42), -5.1), (std(46), -5.1)]);
    ch[CH_PERC].drums = rec_percs(percs(r));
    // the keys: a Rhodes (recorded, its tremolo kept) or a felt piano
    ch[CH_KEYS].patch = if r.chance(0.7) {
        let rhodes = Patch {
            filter: false,
            fm: r.range(1.2, 2.0),
            ratio: 1.0,
            fm_dec: r.range(0.6, 1.2),
            fm2: r.range(0.4, 0.8),
            ratio2: r.pick(&[14.0, 13.0, 15.0]),
            fm2_dec: 0.05,
            a: 0.002,
            d: r.range(1.2, 2.0),
            s: r.range(0.3, 0.42),
            r: 0.35,
            trem: r.range(0.1, 0.25),
            vib_rate: r.range(3.0, 5.0),
            gain: 0.3,
            ..PATCH
        };
        rec_rhodes(rhodes, 62.0)
    } else {
        let felt = Patch {
            wave: Wave::Tri,
            wave2: Wave::Sine,
            mix2: 0.6,
            semi2: 12.0,
            cutoff: 1400.0,
            env_amt: 1.0,
            fdec: 0.5,
            keytrack: 0.5,
            a: 0.003,
            d: 1.5,
            s: 0.35,
            r: 0.3,
            gain: 0.32,
            ..PATCH
        };
        rec_felt(felt, 62.0)
    };
    // the bass: recorded, an electric bass played with the fingers
    let bass = Patch {
        wave: Wave::Tri,
        wave2: Wave::Saw,
        mix2: 0.25,
        sub: 0.4,
        cutoff: r.range(450.0, 700.0),
        res: 0.1,
        env_amt: 1.2,
        fdec: 0.15,
        keytrack: 0.3,
        a: 0.004,
        d: 0.8,
        s: 0.35,
        r: 0.08,
        drive: 0.6,
        gain: 0.8,
        ..PATCH
    };
    ch[CH_BASS].patch = rec(bass, samples::gm("Fingered Bass"), 40.0);
    ch[CH_BASS].mono = true;
    let vibes = Patch {
        filter: false,
        fm: 1.0,
        ratio: 4.0,
        fm_dec: 0.4,
        a: 0.002,
        d: 1.8,
        s: 0.0,
        r: 0.5,
        trem: 0.3,
        vib_rate: 5.0,
        gain: 0.3,
        ..PATCH
    };
    let flute = Patch {
        wave: Wave::Sine,
        wave2: Wave::Tri,
        mix2: 0.4,
        noise: 0.04,
        cutoff: 2500.0,
        keytrack: 0.3,
        a: 0.05,
        d: 0.5,
        s: 0.8,
        r: 0.2,
        vib: 0.15,
        vib_rate: 5.0,
        gain: 0.3,
        ..PATCH
    };
    // recorded: the vibraphone (its motor's tremolo kept) and the flute
    let (vibes, flute) = (rec_vibes(vibes, 70.0), rec(flute, flute_rec(), 74.0));
    // the second voice is whichever of vibes and flute the lead is not
    let (lead, second) = if r.chance(0.5) { (vibes, flute) } else { (flute, vibes) };
    ch[CH_LEAD].patch = lead;
    ch[CH_BELL].patch = second;
    mix(&mut ch[CH_BELL], 0.18, r.range(-0.3, 0.3), 0.3, 0.2, 0.1);
    ch[CH_LEAD].mono = false;
    let dusty = r.range(5000.0, 8000.0);
    mix(&mut ch[CH_KICK], 0.85, 0.0, 0.0, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.4, 0.05, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.75, -0.2, 0.05, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.55, 0.3, 0.1, 0.0, 0.0);
    for c in [CH_KICK, CH_SNARE, CH_HAT, CH_PERC] {
        ch[c].lp_base = dusty;
        ch[c].lp = dusty;
    }
    mix(&mut ch[CH_KEYS], 0.5, 0.0, 0.25, 0.1, 0.25);
    mix(&mut ch[CH_BASS], 0.45, 0.0, 0.0, 0.0, 0.15);
    mix(&mut ch[CH_LEAD], 0.2, r.range(-0.2, 0.2), 0.3, 0.2, 0.1);
    mix(&mut ch[CH_FX], 1.0, 0.0, 0.0, 0.0, 0.0);
    s.rev.fb = r.range(0.78, 0.84);
    s.rev.damp = 0.5;
    s.rev_wet = 0.25;
    s.dly.fb = 0.3;
    s.dly.lpk = 0.2;
    s.dly_rev = 0.2;
    s.r2mode = R2_OFF;
    s.sc_rel = (-1.0 / (0.18 * SR)).exp();
    s.fx.crackle = r.range(0.05, 0.1);
    s.fx.crackle_rate = r.range(6.0, 16.0);
    s.fx.hiss = r.range(0.002, 0.005);
    s.fx.wind_to = 0.0;
    s.m.set_lp(r.range(7000.0, 9500.0));
    // brighter below that: lo-fi's records keep about 3% of their energy
    // between 2 and 8 kHz (ours a tenth of that, all but muffled)
    s.m.set_tilt(0.0, 5.0);
    s.m.wow_to = r.range(0.0004, 0.0008) * SR;
    s.m.wrate = r.range(0.35, 0.7);
    s.m.gain = 1.4;
    s.m.target = 0.195;
}

fn sounds_polka(r: &mut Rng, s: &mut Synth, trumpet: bool) {
    let ch = &mut s.ch;
    // the drums recorded: a kit in a room
    let std = |k: u8| samples::drum("Standard", k);
    let thump = vec![kick(r, (100.0, 130.0), (52.0, 60.0), (0.25, 0.35), 0.08, 0.4)];
    ch[CH_KICK].drums = rec_kit_db(thump, &[(samples::drum("Room", 36), 4.8)]);
    let snare = DrumPatch {
        tone: 0.45,
        f0: 260.0,
        f1: 215.0,
        pdec: 0.01,
        tdec: 0.09,
        tone2: 0.3,
        ratio2: 1.5,
        noise: 0.9,
        nmode: 1,
        ncut: r.range(2500.0, 3500.0),
        nres: 0.15,
        ndec: r.range(0.12, 0.17),
        gain: 0.8,
        ..DRUM
    };
    let snares = vec![snare, DrumPatch { tone: 0.2, ndec: 0.07, gain: 0.6, ..snare }];
    ch[CH_SNARE].drums = rec_kit_db(snares, &[(std(38), -1.8), (std(38), -1.8)]);
    ch[CH_HAT].drums = rec_kit_db(hats(r, 8000.0, 0.035, 0.25, 0.2, 0.7), &[(std(42), -5.7), (std(46), -5.7)]);
    ch[CH_CYM].drums = rec_kit_db(crash(r), &[(std(49), 3.2)]);
    // the tuba: a soft saw with a sine under it, a brassy bloom in the filter (recorded, a tuba)
    let tuba = Patch {
        wave: Wave::Saw,
        wave2: Wave::Sine,
        mix2: 0.7,
        cutoff: r.range(350.0, 550.0),
        res: 0.15,
        env_amt: 1.4,
        fdec: 0.1,
        keytrack: 0.5,
        a: 0.015,
        d: 0.25,
        s: 0.6,
        r: 0.07,
        gain: 0.8,
        ..PATCH
    };
    ch[CH_BASS].patch = rec(tuba, tuba_rec(), 40.0);
    ch[CH_BASS].mono = true;
    // the pah: the accordion's chord reeds (recorded, an accordion's, one reed)
    let pah = Patch {
        wave: Wave::Square,
        pw: 0.42,
        unison: 2,
        detune: r.range(6.0, 12.0),
        width: 0.4,
        wave2: Wave::Saw,
        mix2: 0.35,
        cutoff: r.range(1800.0, 2600.0),
        res: 0.2,
        env_amt: 0.8,
        fdec: 0.08,
        keytrack: 0.4,
        a: 0.006,
        d: 0.2,
        s: 0.4,
        r: 0.05,
        gain: 0.3,
        ..PATCH
    };
    ch[CH_KEYS].patch = rec(pah, samples::gm("Accordion"), 62.0);
    // the accordion, musette: three reeds (one in tune, one sharp, one flat),
    // reedy (a narrowish pulse and a saw), sometimes an octave reed above
    // (recorded, an Italian accordion's musette)
    let lead = Patch {
        wave: Wave::Square,
        pw: r.range(0.35, 0.45),
        unison: 3,
        detune: r.range(12.0, 22.0),
        width: 0.5,
        wave2: Wave::Saw,
        mix2: 0.3,
        semi2: if r.chance(0.4) { 12.0 } else { 0.0 },
        cutoff: r.range(2600.0, 3600.0),
        res: 0.25,
        keytrack: 0.5,
        a: 0.025,
        d: 0.4,
        s: 0.9,
        r: 0.08,
        gain: 0.32,
        ..PATCH
    };
    ch[CH_LEAD].patch = rec(lead, samples::gm("Italian Accordion"), 74.0);
    ch[CH_LEAD].mono = false;
    // a clarinet (a square: odd harmonics, a breath of noise) or a trumpet
    // (saws with a brassy filter bloom); graces slide into the note (each
    // recorded)
    ch[CH_ARP].patch = if trumpet {
        let p = Patch {
            wave: Wave::Saw,
            unison: 2,
            detune: 4.0,
            width: 0.1,
            cutoff: r.range(1200.0, 1600.0),
            res: 0.15,
            env_amt: 1.6,
            fdec: 0.09,
            keytrack: 0.6,
            a: 0.015,
            d: 0.4,
            s: 0.8,
            r: 0.07,
            vib: 0.1,
            vib_rate: 5.5,
            glide: 0.015,
            gain: 0.3,
            ..PATCH
        };
        rec(p, trumpet_rec(), 70.0)
    } else {
        let p = Patch {
            wave: Wave::Square,
            pw: 0.5,
            cutoff: r.range(1800.0, 2600.0),
            res: 0.1,
            env_amt: 0.5,
            fdec: 0.1,
            keytrack: 0.6,
            noise: 0.012,
            a: 0.02,
            d: 0.3,
            s: 0.85,
            r: 0.06,
            vib: 0.08,
            vib_rate: 5.2,
            glide: 0.015,
            gain: 0.3,
            ..PATCH
        };
        rec(p, clarinet_rec(), 70.0)
    };
    ch[CH_ARP].mono = true;
    mix(&mut ch[CH_KICK], 0.7, 0.0, 0.05, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.45, 0.1, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.5, 0.2, 0.05, 0.0, 0.0);
    mix(&mut ch[CH_CYM], 0.4, -0.2, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.5, 0.0, 0.08, 0.0, 0.0);
    mix(&mut ch[CH_KEYS], 0.45, -0.1, 0.15, 0.0, 0.0);
    mix(&mut ch[CH_LEAD], 0.45, 0.1, 0.25, 0.05, 0.0);
    mix(&mut ch[CH_ARP], 0.4, -0.25, 0.25, 0.05, 0.0);
    // the bellows: a slow swell on the accordion's reeds
    let (depth, rate) = (r.range(0.08, 0.15), r.range(0.3, 0.6));
    for c in [CH_LEAD, CH_KEYS] {
        ch[c].swell = depth;
        ch[c].swell_rate = rate;
    }
    s.rev.fb = r.range(0.78, 0.84);
    s.rev.damp = 0.45;
    s.rev_wet = 0.2;
    s.dly.fb = 0.2;
    s.dly.lpk = 0.3;
    s.dly_rev = 0.2;
    s.r2mode = R2_OFF;
    s.fx.crackle = 0.0;
    s.fx.wind_to = 0.0;
    s.m.gain = 1.3;
    s.m.target = 0.2;
}

// -- mariachi

/// Mariachi's styles, one a piece: the son jalisciense (6/8 against 3/4, the
/// sesquialtera), the huapango (6/8, its strum syncopated, its tunes leaping
/// to long high notes), the ranchera valseada (3/4), the ranchera polkeada
/// (2/4) and the slow bolero ranchero (4/4).
const MARIACHI_SON: u8 = 0;
const MARIACHI_HUAPANGO: u8 = 1;
const MARIACHI_VALS: u8 = 2;
const MARIACHI_POLKA: u8 = 3;
const MARIACHI_BOLERO: u8 = 4;
/// Harmonic minor (its row in `MODES`): a minor piece's V7 has its leading tone.
const MARIACHI_MINOR: usize = 6;
/// Who leads a section: the violins, the trumpets, the two trading two-bar
/// phrases, or everyone (the trumpets, the violins an octave above them).
const MARIACHI_VIOLINS: u8 = 0;
const MARIACHI_TRUMPETS: u8 = 1;
const MARIACHI_TRADE: u8 = 2;
const MARIACHI_TUTTI: u8 = 3;
/// The vihuela's and guitar's strokes: down (low string to high), up (the
/// top strings, high to low), a chop (muted at once: the mánico's
/// percussive stroke), a rasgueo (a fan of three strokes in a 16th).
const MARIACHI_DOWN: u8 = 0;
const MARIACHI_UP: u8 = 1;
const MARIACHI_CHOP: u8 = 2;
const MARIACHI_RASGUEO: u8 = 3;
/// Ornaments, in a `PNote`'s grace (small values are grace notes, as in a
/// polka): a trill, a turn, a falsete (the huapango's break up to a high note).
const MARIACHI_TRILL: i8 = 20;
const MARIACHI_TURN: i8 = 21;
const MARIACHI_FALSETE: i8 = 22;
/// A tune's range, semitones about its tonic.
const MARIACHI_LO: i32 = -3;
const MARIACHI_HI: i32 = 14;
/// The guitarrón's lowest root (C2).
const MARIACHI_BASS_LO: i32 = 36;

/// Eight-bar plans (a chord a bar; A+B, two): verses (A); choruses (B), away
/// from home at first; the contrasting part (C: a major piece's to the
/// subdominant or the relative minor, a minor piece's to the relative
/// major), back on the dominant; and four-bar fanfares, to the dominant. A
/// minor piece's V7 has its leading tone (harmonic minor); I7 is V7/IV.
const MARIACHI_MAJ_A: &[&str] = &[
    "I I V7 V7 V7 V7 I I",
    "I I IV IV V7 V7 I I",
    "I IV V7 I I IV V7 I",
    "I I7 IV IV V7 V7 I I",
    "I V7 V7 I I V7 V7 I",
    "I I V7/V V7/V V7 V7 I I",
    "I vi ii V7 I vi V7 I",
    "I IV I V7 I IV I+V7 I",
];
const MARIACHI_MAJ_B: &[&str] = &[
    "IV IV I I V7 V7 I I",
    "I7 IV V7 I I7 IV V7 I",
    "IV I V7 I IV I V7 I",
    "V7 V7 I I V7 V7 I I",
    "vi vi V7/V V7 IV I V7 I",
    "I7 I7 IV IV V7/V V7/V V7 I",
    "IV IV I vi ii V7 I I",
];
const MARIACHI_MAJ_C: &[&str] = &[
    "vi vi V7/vi V7/vi V7/vi V7/vi vi V7",
    "I7 I7 IV IV iv iv I V7",
    "IV IV I I V7/V V7/V V7 V7",
    "vi V7/vi vi vi IV I V7/V V7",
    "I7 IV iv I vi V7/V V7 V7",
];
const MARIACHI_MIN_A: &[&str] = &[
    "i i V7 V7 V7 V7 i i",
    "i iv V7 i i iv V7 i",
    "i i iv iv V7 V7 i i",
    "i V7 i V7 iv i V7 i",
    "i I7 iv iv V7 V7 i i",
];
const MARIACHI_MIN_B: &[&str] =
    &["iv iv i i V7 V7 i i", "I7 iv V7 i I7 iv V7 i", "bVI bVI V7 V7 iv i V7 i", "iv V7 i bVI iv i V7 i"];
const MARIACHI_MIN_C: &[&str] = &[
    "bIII bIII bVII7 bVII7 bIII bIII V7 V7",
    "bVII7 bVII7 bIII bIII iv iv V7 V7",
    "bIII bVII7 bIII bVI iv i V7 V7",
    "iv iv bIII bIII bVI bVI V7 V7",
];
const MARIACHI_FANFARE: &[&str] = &["I I V7 V7", "I IV V7 V7", "I V7 I V7", "IV V7 I V7", "I I IV+V7 V7"];
const MARIACHI_FANFARE_MIN: &[&str] = &["i i V7 V7", "i iv V7 V7", "iv V7 i V7", "i i iv+V7 V7"];

/// A mariachi strain: its chords (two a bar), its tune and the other
/// section's answers (pitches in semitones about the tune's tonic).
#[derive(Clone)]
struct MariachiStrain {
    chords: Vec<Harm>,
    mel: Vec<PNote>,
    ans: Vec<PNote>,
}

/// A section of a mariachi piece: its strain, which time through, the
/// strain's bar it starts on, who leads, which of the instrument pairs.
#[derive(Clone, Copy, Default)]
struct MariachiSection {
    strain: usize,
    rep: u32,
    first: u32,
    role: u8,
    dress: usize,
}

/// The mariachi piece in play.
#[derive(Clone, Default)]
struct Mariachi {
    /// 16ths a bar and a beat, the meter's name, the style
    bar_steps: u32,
    beat_steps: u32,
    meter: &'static str,
    style: u8,
    /// which bars of each four turn to 3/4 against the 6/8 (bit k: bar k)
    hemi: u8,
    /// verses (A), choruses (B), the contrasting part (C), the fanfare
    strains: Vec<MariachiStrain>,
    map: Vec<MariachiSection>,
    /// this time through: the tune (varied) and answers, who leads, the
    /// harmony under the tune (chord-scale steps below: 2 a third, 5 a
    /// sixth; 0 none), whether the vihuela plays its second mánico
    mel: Vec<PNote>,
    ans: Vec<PNote>,
    role: u8,
    harm: usize,
    alt: bool,
    /// the tune's tonic (MIDI), the trumpets' octave (0 or -12), whether the
    /// piece ends on two stabs (else on a held chord)
    tonic: i32,
    tr_oct: i32,
    button: bool,
    /// the bar's chords (for the stats), the second violins' held notes
    mask: [u16; 2],
    sus_v: Vec<i32>,
    /// as a mix's drummer: whether this section's 6/8 bars alternate with 3/4
    dhemi: bool,
    /// the bars the fanfare plays alone before the band comes in
    call: u32,
}

/// A mánico: a style's strokes in a bar (16th, stroke, strength), the
/// vihuela's (two ways) or the guitar's; the son's (and a huapango's
/// cadence) in 6/8, or in 3/4 against it.
fn mariachi_manico(style: u8, hemi: bool, guitar: bool, alt: bool) -> &'static [(u8, u8, f32)] {
    const D: u8 = MARIACHI_DOWN;
    const U: u8 = MARIACHI_UP;
    const C: u8 = MARIACHI_CHOP;
    let six = matches!(style, MARIACHI_SON | MARIACHI_HUAPANGO);
    match (style, six && hemi, guitar, alt) {
        (_, true, false, false) => &[(0, D, 1.0), (2, U, 0.5), (4, D, 0.9), (6, C, 0.6), (8, D, 0.9), (10, U, 0.5)],
        (_, true, false, true) => &[(0, D, 1.0), (2, C, 0.55), (4, D, 0.92), (6, C, 0.55), (8, D, 0.92), (10, C, 0.55)],
        (_, true, true, _) => &[(0, D, 0.9), (4, D, 0.8), (8, D, 0.8)],
        (MARIACHI_SON, _, false, false) => {
            &[(0, D, 1.0), (2, U, 0.5), (4, D, 0.72), (6, D, 0.95), (8, C, 0.62), (10, U, 0.5)]
        }
        (MARIACHI_SON, _, false, true) => {
            &[(0, D, 1.0), (2, C, 0.6), (4, U, 0.5), (6, D, 0.95), (8, C, 0.6), (10, U, 0.5)]
        }
        (MARIACHI_SON, _, true, _) => &[(0, D, 0.9), (4, U, 0.45), (6, D, 0.85), (10, U, 0.45)],
        (MARIACHI_HUAPANGO, _, false, false) => &[
            (0, D, 1.0),
            (1, U, 0.4),
            (2, C, 0.55),
            (4, D, 0.9),
            (5, U, 0.4),
            (6, C, 0.55),
            (8, D, 0.9),
            (9, U, 0.4),
            (10, C, 0.55),
        ],
        (MARIACHI_HUAPANGO, _, false, true) => &[
            (0, D, 1.0),
            (2, U, 0.45),
            (3, D, 0.6),
            (4, C, 0.6),
            (6, D, 0.95),
            (8, U, 0.45),
            (9, D, 0.6),
            (10, C, 0.6),
        ],
        (MARIACHI_HUAPANGO, _, true, _) => &[(0, D, 0.85), (3, U, 0.4), (6, D, 0.8), (9, U, 0.4)],
        (MARIACHI_VALS, _, false, false) => &[(0, C, 0.35), (4, D, 0.85), (6, U, 0.45), (8, D, 0.8), (10, U, 0.45)],
        (MARIACHI_VALS, _, false, true) => &[(4, D, 0.85), (6, U, 0.4), (8, D, 0.8), (10, C, 0.5), (11, U, 0.35)],
        (MARIACHI_VALS, _, true, _) => &[(4, D, 0.7), (8, D, 0.65)],
        (MARIACHI_POLKA, _, false, false) => {
            &[(0, C, 0.35), (2, D, 0.85), (3, U, 0.4), (4, C, 0.35), (6, D, 0.85), (7, U, 0.4)]
        }
        (MARIACHI_POLKA, _, false, true) => &[(2, D, 0.85), (3, U, 0.45), (6, D, 0.85), (7, U, 0.45)],
        (MARIACHI_POLKA, _, true, _) => &[(2, D, 0.7), (6, D, 0.7)],
        // the bolero's: down and up on the eighths, now and then (and the
        // guitar always) a 16th's pickup into the second and fourth beats
        (_, _, false, false) => &[
            (0, D, 0.45),
            (2, U, 0.36),
            (4, D, 0.6),
            (6, U, 0.42),
            (8, C, 0.42),
            (10, U, 0.4),
            (12, D, 0.6),
            (14, U, 0.42),
        ],
        (_, _, false, true) => &[
            (0, D, 0.45),
            (2, U, 0.36),
            (3, U, 0.3),
            (4, D, 0.6),
            (6, U, 0.42),
            (8, C, 0.42),
            (10, U, 0.38),
            (11, U, 0.3),
            (12, D, 0.6),
            (14, U, 0.42),
        ],
        _ => &[
            (0, D, 0.7),
            (3, U, 0.4),
            (4, D, 0.6),
            (6, U, 0.5),
            (8, D, 0.65),
            (11, U, 0.4),
            (12, D, 0.6),
            (14, U, 0.5),
        ],
    }
}

/// Rhythms a bar of tune is made of ((16th, length) lists): by style and
/// meter (`three`: a bar of three quarters, a valseada's or the son's 3/4
/// against its 6/8); a cadence's (its last note the landing); a fanfare's
/// (tattoos of repeated notes, dotted figures).
fn mariachi_rhythms(style: u8, bs: u16, three: bool, cadence: bool, fanfare: bool) -> &'static [&'static [(u16, u16)]] {
    match (bs, three, cadence, fanfare) {
        (8, _, true, _) => &[&[(0, 1), (1, 1), (2, 6)], &[(0, 2), (2, 6)], &[(0, 4), (4, 4)]],
        (8, _, _, true) => &[
            &[(0, 1), (1, 1), (2, 2), (4, 1), (5, 1), (6, 2)],
            &[(0, 3), (3, 1), (4, 4)],
            &[(0, 1), (1, 1), (2, 2), (4, 4)],
        ],
        (8, _, _, _) => &[
            &[(0, 2), (2, 2), (4, 2), (6, 2)],
            &[(0, 4), (4, 2), (6, 2)],
            &[(0, 3), (3, 1), (4, 4)],
            &[(0, 2), (2, 2), (4, 4)],
        ],
        (16, _, true, true) => &[&[(0, 1), (1, 1), (2, 2), (4, 12)], &[(0, 3), (3, 1), (4, 12)]],
        (16, _, true, _) => &[&[(0, 4), (4, 4), (8, 8)], &[(0, 2), (2, 2), (4, 12)], &[(0, 16)], &[(0, 6), (6, 10)]],
        (16, _, _, true) => &[
            &[(0, 1), (1, 1), (2, 2), (4, 4), (8, 1), (9, 1), (10, 2), (12, 4)],
            &[(0, 3), (3, 1), (4, 4), (8, 8)],
            &[(0, 2), (2, 1), (3, 1), (4, 4), (8, 2), (10, 2), (12, 4)],
        ],
        (16, _, _, _) => &[
            &[(0, 6), (6, 2), (8, 8)],
            &[(0, 3), (3, 3), (6, 2), (8, 8)],
            &[(0, 4), (4, 4), (8, 4), (12, 4)],
            &[(0, 2), (2, 4), (6, 2), (8, 6), (14, 2)],
            &[(0, 8), (8, 4), (12, 4)],
            &[(0, 4), (4, 2), (6, 2), (8, 8)],
            &[(2, 2), (4, 4), (8, 2), (10, 6)],
        ],
        (_, true, true, _) => &[&[(0, 4), (4, 8)], &[(0, 2), (2, 2), (4, 8)], &[(0, 12)]],
        (_, false, true, _) if style == MARIACHI_HUAPANGO => {
            &[&[(0, 2), (2, 2), (4, 8)], &[(0, 12)], &[(0, 4), (4, 8)]]
        }
        (_, false, true, _) => &[&[(0, 2), (2, 2), (4, 2), (6, 6)], &[(0, 4), (4, 2), (6, 6)], &[(0, 6), (6, 6)]],
        (_, true, _, true) => &[
            &[(0, 1), (1, 1), (2, 2), (4, 4), (8, 4)],
            &[(0, 3), (3, 1), (4, 4), (8, 4)],
            &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 4)],
        ],
        (_, false, _, true) => &[
            &[(0, 1), (1, 1), (2, 2), (4, 2), (6, 2), (8, 4)],
            &[(0, 2), (2, 2), (4, 2), (6, 6)],
            &[(0, 1), (1, 1), (2, 1), (3, 1), (4, 2), (6, 2), (8, 2), (10, 2)],
            &[(0, 4), (4, 2), (6, 4), (10, 2)],
        ],
        (_, true, _, _) if style == MARIACHI_VALS => &[
            &[(0, 8), (8, 4)],
            &[(0, 4), (4, 4), (8, 4)],
            &[(0, 6), (6, 2), (8, 4)],
            &[(0, 4), (4, 2), (6, 2), (8, 4)],
            &[(0, 2), (2, 2), (4, 4), (8, 4)],
            &[(0, 4), (4, 8)],
        ],
        (_, true, _, _) => &[
            &[(0, 4), (4, 4), (8, 4)],
            &[(0, 2), (2, 2), (4, 4), (8, 4)],
            &[(0, 4), (4, 2), (6, 2), (8, 4)],
            &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 4)],
            &[(0, 4), (4, 4), (8, 2), (10, 2)],
        ],
        _ if style == MARIACHI_HUAPANGO => &[
            &[(0, 2), (2, 2), (4, 8)],
            &[(0, 2), (2, 4), (6, 2), (8, 4)],
            &[(0, 4), (4, 2), (6, 6)],
            &[(0, 6), (6, 6)],
            &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 2), (10, 2)],
            &[(0, 2), (2, 4), (6, 6)],
        ],
        _ => &[
            &[(0, 2), (2, 2), (4, 2), (6, 2), (8, 2), (10, 2)],
            &[(0, 4), (4, 2), (6, 4), (10, 2)],
            &[(0, 2), (2, 2), (4, 2), (6, 4), (10, 2)],
            &[(0, 4), (4, 2), (6, 2), (8, 2), (10, 2)],
            &[(0, 3), (3, 1), (4, 2), (6, 3), (9, 1), (10, 2)],
            &[(0, 6), (6, 2), (8, 2), (10, 2)],
        ],
    }
}

/// A bar of tune in rhythm `tpl` over the chords (`chord_at` a 16th), from
/// near `prev`: its first note, and those on a beat (`beat` 16ths) or long,
/// on a chord tone (the next one along, mostly); the rest stepping through
/// the chord-scale (now and then skipping to a chord tone, or repeating),
/// turning at the range's edges. A fanfare's on chord tones alone, repeated
/// or climbing. A cadence's last note on the chord tone nearest `land`.
/// With `leaps` (a huapango's) a long note after a short one now and then
/// jumps a sixth or more, to come down after.
fn mariachi_figure(
    r: &mut Rng,
    tpl: &[(u16, u16)],
    chord_at: &dyn Fn(u16) -> Harm,
    mode: usize,
    prev: i32,
    dir: &mut i32,
    beat: u16,
    fanfare: bool,
    land: Option<i32>,
    leaps: bool,
) -> Vec<PNote> {
    let (lo, hi) = (MARIACHI_LO, MARIACHI_HI);
    let mut p = prev;
    let mut v = Vec::with_capacity(tpl.len());
    for (k, &(st, len)) in tpl.iter().enumerate() {
        let h = chord_at(st);
        let ct = in_range(&h.pcs(), lo, hi);
        let strong = st % beat == 0 || len >= beat;
        let along =
            |v: &[i32], from: i32, by: i32| v[(nearest(v, from) as i32 + by).clamp(0, v.len() as i32 - 1) as usize];
        p = match land {
            Some(goal) if k + 1 == tpl.len() => ct[nearest(&ct, goal)],
            _ if fanfare => {
                if k > 0 && r.chance(0.4) {
                    ct[nearest(&ct, p)]
                } else {
                    along(&ct, p, *dir)
                }
            }
            _ if k == 0 => ct[nearest(&ct, p + 2 * *dir)],
            _ if strong => match r.weighted(&[0.6, 0.15, 0.12, 0.13]) {
                0 => along(&ct, p, *dir),
                1 => along(&ct, p, -*dir),
                2 => along(&ct, p, 2 * *dir),
                _ => ct[nearest(&ct, p)],
            },
            _ => match r.weighted(&[0.6, 0.25, 0.15]) {
                0 => along(&in_range(&chord_scale(mode, h), lo, hi), p, *dir),
                1 => along(&ct, p, *dir),
                _ => p,
            },
        };
        let short_before = k > 0 && tpl[k - 1].1 < len;
        if leaps && len >= 4 && short_before && land.is_none_or(|_| k + 1 < tpl.len()) && r.chance(0.65) {
            let from = v.last().map_or(p, |n: &PNote| n.pitch);
            if let Some(&q) = ct.iter().find(|&&q| q >= from + 7) {
                p = q;
                *dir = -1;
            }
        }
        if p >= hi - 2 {
            *dir = -1;
        } else if p <= lo + 2 {
            *dir = 1;
        } else if strong && r.chance(0.2) {
            *dir = -*dir;
        }
        let vel = if st == 0 {
            0.92
        } else if st % beat == 0 {
            0.84
        } else {
            0.76
        } + r.range(-0.04, 0.04);
        v.push(PNote { step: st, len, pitch: p, vel, grace: 0 });
    }
    v
}

/// A strain's tune: four-bar phrases, the first two bars a motif that comes
/// back fitted to the chords in bars 5 and 6, bar 4 resting (a half
/// cadence), bar 8 home; a sixteen-bar strain's first eight close on the
/// dominant and come again with a new ending; the son's bars in 3/4 where
/// its mánico turns (`hemi`). Where the tune holds a long note the other
/// section answers (scale runs or arpeggios, below it). A fanfare: chord
/// tones in tattoos and dotted figures, its second phrase echoing the first,
/// closing on the dominant, the answers in 16th runs. A chorus (`high`)
/// starts higher.
fn mariachi_tune(
    r: &mut Rng,
    style: u8,
    hemi: u8,
    chords: &[Harm],
    bs: u16,
    beat: u16,
    mode: usize,
    fanfare: bool,
    high: bool,
    varied: bool,
) -> (Vec<PNote>, Vec<PNote>) {
    let bars = chords.len() / 2;
    let chord_at = |bar: usize, st: u16| chords[bar * 2 + (st as usize * 2 / bs as usize).min(1)];
    let mut out: Vec<Vec<PNote>> = Vec::with_capacity(bars);
    let mut prev: i32 = if high { r.pick(&[9, 11, 12]) } else { r.pick(&[0, 4, 7, 7]) };
    let mut dir = 1;
    for bar in 0..bars {
        let pos = bar % 8;
        let hb = (hemi >> (bar % 4)) & 1 == 1;
        let three = hb || (bs == 12 && beat == 4);
        let last = bar + 1 == bars;
        let cad = last || (!fanfare && (pos == 3 || pos == 7));
        let back = if !fanfare && bar >= 8 && bar + 2 < bars && r.chance(0.85) {
            Some(bar - 8)
        } else if bar >= 4 && (fanfare || pos == 4 || pos == 5) && !last && r.chance(0.8) {
            Some(bar - 4)
        } else {
            None
        };
        let notes = match back {
            Some(src) => phrasing::refit(
                &out[src],
                |n| (chord_at(src, n.step), chord_at(bar, n.step)),
                mode,
                MARIACHI_LO,
                MARIACHI_HI,
                varied,
            ),
            None => {
                let tpl = r.pick(mariachi_rhythms(style, bs, three, cad, fanfare));
                // home at the end (a fanfare's end, and a part's on the
                // dominant, the nearest of its tones), else a fifth or a third
                let home = chord_at(bar, bs - 1).root == 0;
                let land = cad.then(|| {
                    let target: [i32; 3] = if last && home { [0, 12, 4] } else { [7, 4, 2] };
                    let want: Vec<i32> =
                        target.iter().map(|&x| x + 12 * ((prev - x) as f32 / 12.0).round() as i32).collect();
                    want[nearest(&want, prev)].clamp(MARIACHI_LO, MARIACHI_HI)
                });
                let eb = if three { 4 } else { beat };
                let leaps = style == MARIACHI_HUAPANGO && !fanfare;
                mariachi_figure(r, tpl, &|st| chord_at(bar, st), mode, prev, &mut dir, eb, fanfare, land, leaps)
            }
        };
        prev = notes.last().map_or(prev, |n| n.pitch);
        out.push(notes);
    }
    let mut mel = Vec::new();
    let mut ans = Vec::new();
    for (bar, notes) in out.iter().enumerate() {
        let st0 = bs * bar as u16;
        mel.extend(notes.iter().map(|n| PNote { step: n.step + st0, ..*n }));
        let Some(l) = notes.last() else { continue };
        let cad = bar % 8 == 3 || bar % 8 == 7 || bar + 1 == bars;
        if l.step > bs / 2 || l.len < 4 || !r.chance(if cad { 0.8 } else { 0.4 }) {
            continue;
        }
        let h = chord_at(bar, bs - 1);
        let run = fanfare || (bs == 16 && r.chance(0.4));
        let q = if run { 1 } else { 2 };
        let start = l.step + 2;
        let v = if run || r.bit_chance() {
            in_range(&chord_scale(mode, h), MARIACHI_LO - 7, MARIACHI_HI - 5)
        } else {
            in_range(&h.pcs(), MARIACHI_LO - 7, MARIACHI_HI - 5)
        };
        let j = nearest(&v, l.pitch - 5) as isize;
        let n = ((bs - start) / q).min(8);
        // up or down, whichever has room; turning back at the range's edge
        let (top, room) = (v.len() as isize - 1, n as isize - 1);
        let up = if j + room > top {
            false
        } else if j - room < 0 {
            true
        } else {
            r.bit_chance()
        };
        for k in 0..n as isize {
            let mut i = j + if up { k } else { -k };
            if i > top {
                i = 2 * top - i;
            } else if i < 0 {
                i = -i;
            }
            let pitch = v[i.clamp(0, top) as usize];
            ans.push(PNote {
                step: st0 + start + k as u16 * q,
                len: q,
                pitch,
                vel: 0.72 + r.range(-0.04, 0.04),
                grace: 0,
            });
        }
    }
    (mel, ans)
}

/// Ornaments on a tune's long notes, each with chance `p`: trills and turns,
/// grace notes; in a huapango a leap up to a long note breaks into falsete.
fn mariachi_ornaments(r: &mut Rng, mel: &mut [PNote], style: u8, p: f32) {
    let mut prev: Option<i32> = None;
    for n in mel.iter_mut() {
        if n.grace == 0 && n.len >= 4 {
            if style == MARIACHI_HUAPANGO && prev.is_some_and(|q| n.pitch - q >= 5) && r.chance(0.85) {
                n.grace = MARIACHI_FALSETE;
            } else if r.chance(p) {
                n.grace = r.pick(&[MARIACHI_TRILL, MARIACHI_TRILL, MARIACHI_TURN, -1, 2]);
            }
        }
        prev = Some(n.pitch);
    }
}

/// The tone `steps` chord-scale steps below `p` (2: a third, 5: a sixth) over `h`.
fn mariachi_below(mode: usize, h: Harm, p: i32, steps: usize) -> i32 {
    let sc = in_range(&chord_scale(mode, h), p - 14, p + 1);
    sc[nearest(&sc, p).saturating_sub(steps)]
}

// the instruments

fn mariachi_violins(r: &mut Rng) -> Patch {
    // a section: three saws a little apart, a bright body (the vowel e), the
    // bow's hiss, a wide quick vibrato
    Patch {
        unison: 3,
        detune: r.range(10.0, 16.0),
        width: 0.5,
        vowel: 2,
        noise: 0.015,
        cutoff: r.range(4500.0, 5500.0),
        keytrack: 0.3,
        a: 0.04,
        d: 0.3,
        s: 0.9,
        r: 0.18,
        vib: r.range(0.22, 0.3),
        vib_rate: r.range(5.8, 6.6),
        glide: 0.03,
        gain: 0.45,
        ..PATCH
    }
}

fn mariachi_violins_sweet(r: &mut Rng) -> Patch {
    Patch {
        detune: r.range(7.0, 11.0),
        vowel: 1,
        noise: 0.01,
        cutoff: r.range(3000.0, 3800.0),
        a: 0.06,
        vib: r.range(0.18, 0.24),
        vib_rate: r.range(5.4, 6.0),
        ..mariachi_violins(r)
    }
}

fn mariachi_viola(r: &mut Rng) -> Patch {
    Patch {
        unison: 2,
        detune: r.range(6.0, 9.0),
        vowel: 4,
        cutoff: r.range(2400.0, 3000.0),
        a: 0.06,
        vib: 0.16,
        vib_rate: 5.5,
        gain: 0.5,
        ..mariachi_violins(r)
    }
}

fn mariachi_violins_long(r: &mut Rng) -> Patch {
    Patch { a: r.range(0.25, 0.4), d: 1.0, r: 0.6, ..mariachi_violins_sweet(r) }
}

fn mariachi_trumpet(r: &mut Rng) -> Patch {
    // bright and open, a brassy bloom in the filter, a strong vibrato
    Patch {
        unison: 2,
        detune: r.range(4.0, 7.0),
        width: 0.15,
        cutoff: r.range(2200.0, 2800.0),
        res: 0.2,
        env_amt: 1.5,
        fdec: 0.12,
        keytrack: 0.6,
        a: 0.012,
        d: 0.35,
        s: 0.85,
        r: 0.08,
        vib: r.range(0.16, 0.24),
        vib_rate: r.range(5.8, 6.6),
        glide: 0.012,
        drive: 0.35,
        gain: 0.28,
        ..PATCH
    }
}

fn mariachi_flugel(r: &mut Rng) -> Patch {
    // a darker, rounder trumpet (a flugelhorn's)
    Patch {
        wave2: Wave::Sine,
        mix2: 0.3,
        cutoff: r.range(900.0, 1200.0),
        res: 0.1,
        env_amt: 1.2,
        fdec: 0.15,
        vib: r.range(0.1, 0.15),
        drive: 0.0,
        gain: 0.32,
        ..mariachi_trumpet(r)
    }
}

fn mariachi_vihuela(r: &mut Rng) -> Patch {
    // small and high, its strings short and bright, strummed hard
    Patch {
        ks: r.range(0.35, 0.55),
        ks_tone: r.range(0.86, 0.94),
        cutoff: 7000.0,
        keytrack: 0.0,
        drive: r.range(0.2, 0.45),
        a: 0.001,
        d: 2.0,
        s: 1.0,
        r: 0.05,
        gain: 0.5,
        ..PATCH
    }
}

fn mariachi_jarana(r: &mut Rng) -> Patch {
    Patch {
        filter: false,
        ks: r.range(0.6, 0.9),
        ks_tone: 0.8,
        drive: 0.1,
        a: 0.001,
        d: 2.0,
        s: 1.0,
        r: 0.06,
        gain: 0.5,
        ..PATCH
    }
}

fn mariachi_guitar(r: &mut Rng) -> Patch {
    // a Spanish guitar's nylon strings, damped quickly for the chops
    Patch {
        ks: r.range(1.4, 2.0),
        ks_tone: r.range(0.48, 0.58),
        cutoff: 4000.0,
        keytrack: 0.3,
        a: 0.001,
        d: 3.0,
        s: 1.0,
        r: 0.08,
        gain: 0.5,
        ..PATCH
    }
}

fn mariachi_requinto(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(1.0, 1.4), ks_tone: 0.78, a: 0.001, d: 3.0, s: 1.0, r: 0.1, gain: 0.48, ..PATCH }
}

fn mariachi_guitarron(r: &mut Rng) -> Patch {
    // the deep acoustic bass: a string plucked hard and ringing, its snap a
    // brief opening of the filter, then dark (the filter following the
    // note: its body the fundamental and the first few harmonics), a little
    // grit
    Patch {
        ks: r.range(4.0, 5.0),
        ks_tone: r.range(0.3, 0.36),
        cutoff: r.range(600.0, 720.0),
        env_amt: 2.8,
        fdec: 0.035,
        keytrack: 1.0,
        drive: 0.12,
        a: 0.001,
        d: 2.0,
        s: 1.0,
        r: 0.12,
        gain: 0.85,
        ..PATCH
    }
}

fn mariachi_guitarron_round(r: &mut Rng) -> Patch {
    Patch { ks_tone: 0.3, cutoff: r.range(420.0, 500.0), env_amt: 1.0, drive: 0.0, ..mariachi_guitarron(r) }
}

fn mariachi_upright(r: &mut Rng) -> Patch {
    // an upright bass as dark as the guitarrón
    Patch { cutoff: 520.0, keytrack: 1.0, ..bass_upright_synth(r) }
}

fn mariachi_arpa(r: &mut Rng) -> Patch {
    Patch { filter: false, ks: r.range(2.5, 3.5), ks_tone: 0.7, a: 0.001, d: 4.0, s: 1.0, r: 0.8, gain: 0.5, ..PATCH }
}

// the recorded instruments: each role's synthesiser patch made first (so a
// seed's music is the same with the samples or without), then a recording
// in its place when the samples are in, at a gain that sounds it as loud

/// `p` played by the recording `id` (when there is one) at `gain`: its
/// attack (a slow one still holds the strums' chords), its release (a pluck
/// still stops where it did), its glide and bend kept; its vibrato, filter
/// and drive not (the recordings have their own).
fn mariachi_sampled(p: Patch, id: Option<u16>, gain: f32) -> Patch {
    match id {
        Some(samp) => Patch { samp, gain, a: p.a, r: p.r, glide: p.glide, bend: p.bend, ..SAMPLED },
        None => p,
    }
}

/// `mariachi_sampled`, with the vibrato `p` asks for that the recording
/// lacks (`own`: see `add_vib`).
fn mariachi_vib(p: Patch, id: Option<u16>, gain: f32, own: f32) -> Patch {
    add_vib(mariachi_sampled(p, id, gain), &p, own)
}

/// A kit's kinds played by recordings (an id and a gain for each; None,
/// or a kind past the list, keeps its synthesised hit).
fn mariachi_kit_sampled(kit: Vec<DrumPatch>, recs: &[(Option<u16>, f32)]) -> Vec<DrumPatch> {
    let rec = |k: usize, d: DrumPatch| match recs.get(k) {
        Some(&(Some(samp), gain)) => DrumPatch { samp, gain, ..DRUM },
        _ => d,
    };
    kit.into_iter().enumerate().map(|(k, d)| rec(k, d)).collect()
}

/// The first violins: a section (spiccato on short notes, held with vibrato).
fn mariachi_rec_violins(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_violins(r), samples::multi("violins", "auto"), 0.38, OWN_VIOLINS)
}

/// The section held through every note (sweeter, slower to speak).
fn mariachi_rec_violins_sweet(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_violins_sweet(r), samples::multi("violins", "sus"), 0.31, OWN_VIOLINS)
}

/// The second violins: fewer players (a solo violin's recording).
fn mariachi_rec_violins2(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_violins(r), samples::multi("violin", "auto"), 0.3, OWN_VIOLIN)
}

fn mariachi_rec_violins_long(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_violins_long(r), samples::multi("violin", "sus"), 0.14, OWN_VIOLIN)
}

/// The violas: the SoundFont's violin, another player.
fn mariachi_rec_viola(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_viola(r), samples::gm("Violin"), 0.17, OWN_GM_VIOLIN)
}

fn mariachi_rec_fiddle(r: &mut Rng) -> Patch {
    mariachi_vib(fiddle_synth(r), samples::gm("Fiddle"), 0.15, OWN_GM_VIOLIN)
}

fn mariachi_rec_strings(r: &mut Rng) -> Patch {
    mariachi_sampled(pad_strings_synth(r), samples::gm("Strings Slow"), 0.015)
}

/// The trumpets: staccato on short notes, held with vibrato.
fn mariachi_rec_trumpet(r: &mut Rng) -> Patch {
    mariachi_vib(mariachi_trumpet(r), samples::multi("trumpet", "auto"), 0.245, OWN_TRUMPET)
}

/// The flugelhorns' place: a trumpet held straight, no vibrato.
fn mariachi_rec_flugel(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_flugel(r), samples::multi("trumpet", "sus"), 0.42)
}

/// Other trumpets: the SoundFont's.
fn mariachi_rec_trumpets(r: &mut Rng) -> Patch {
    mariachi_vib(trumpet_synth(r), samples::gm("Trumpet"), 0.2, OWN_GM_TRUMPET)
}

fn mariachi_rec_muted(r: &mut Rng) -> Patch {
    mariachi_sampled(muted_trumpet_synth(r), samples::gm("Harmon Mute Trumpet"), 0.39)
}

/// The vihuela: a steel-strung guitar's recording (the brighter of the
/// two) in its high voicing.
fn mariachi_rec_vihuela(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_vihuela(r), samples::gm("Steel String Guitar"), 0.14)
}

/// The jarana: nylon strings.
fn mariachi_rec_jarana(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_jarana(r), samples::gm("Nylon String Guitar"), 0.084)
}

fn mariachi_rec_cittern(r: &mut Rng) -> Patch {
    mariachi_sampled(cittern_synth(r), samples::gm("Steel String Guitar"), 0.084)
}

/// The guitar, the requinto (and the lute's place): nylon strings.
fn mariachi_rec_guitar(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_guitar(r), samples::gm("Nylon String Guitar"), 0.11)
}

fn mariachi_rec_nylon(r: &mut Rng) -> Patch {
    mariachi_sampled(nylon_synth(r), samples::gm("Nylon String Guitar"), 0.117)
}

fn mariachi_rec_requinto(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_requinto(r), samples::gm("Nylon String Guitar"), 0.1)
}

fn mariachi_rec_lute(r: &mut Rng) -> Patch {
    mariachi_sampled(lute_synth(r), samples::gm("Nylon String Guitar"), 0.12)
}

/// The guitarrón: an acoustic bass's recording (the octave doubling and
/// the snap of the playing are the composition's).
fn mariachi_rec_guitarron(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_guitarron(r), samples::gm("Acoustic Bass"), 0.072)
}

fn mariachi_rec_guitarron_round(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_guitarron_round(r), samples::gm("Acoustic Bass"), 0.074)
}

fn mariachi_rec_upright(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_upright(r), samples::gm("Acoustic Bass"), 0.05)
}

/// The harp: the SoundFont's (even from note to note, its plucks clear);
/// or a concert harp's recording.
fn mariachi_rec_arpa(r: &mut Rng) -> Patch {
    mariachi_sampled(mariachi_arpa(r), samples::gm("Harp"), 0.18)
}

fn mariachi_rec_harp(r: &mut Rng) -> Patch {
    mariachi_sampled(harp_synth(r), samples::multi("harp", "pluck"), 0.07)
}

/// The tarima under the dancers' feet: [a heel stomp, a toe tap].
fn mariachi_kit_tarima(r: &mut Rng) -> Vec<DrumPatch> {
    let stomp = DrumPatch {
        tone: 1.0,
        f0: r.range(150.0, 180.0),
        f1: r.range(85.0, 100.0),
        pdec: 0.012,
        tdec: 0.12,
        noise: 0.7,
        nmode: 0,
        ncut: r.range(900.0, 1300.0),
        nres: 0.2,
        ndec: 0.05,
        click: 0.3,
        gain: 0.85,
        ..DRUM
    };
    let tap = DrumPatch {
        tone: 0.6,
        f0: 420.0,
        f1: 360.0,
        tdec: 0.04,
        noise: 0.6,
        nmode: 1,
        ncut: 2200.0,
        nres: 0.3,
        ndec: 0.025,
        click: 0.2,
        gain: 0.5,
        ..stomp
    };
    // recorded: a wooden box's (a cajón's) deeper thump for the heel, its
    // slap for the toe (the tarima is a box under the dancers)
    // (as loud as the synthesiser's over whole pieces: K-weighted, the
    // channel alone, 10 seeds)
    let recs = [(samples::multi("cajon", "hit2"), 1.18), (samples::multi("cajon", "hit1"), 0.74)];
    mariachi_kit_sampled(vec![stomp, tap], &recs)
}

/// A cajón, played with the heel and the hand: [the low slap, the high one].
fn mariachi_kit_cajon(r: &mut Rng) -> Vec<DrumPatch> {
    let low = DrumPatch {
        tone: 1.0,
        f0: r.range(130.0, 150.0),
        f1: r.range(70.0, 80.0),
        pdec: 0.015,
        tdec: 0.18,
        noise: 0.4,
        nmode: 1,
        ncut: 1500.0,
        nres: 0.2,
        ndec: 0.06,
        gain: 0.8,
        ..DRUM
    };
    let high = DrumPatch {
        tone: 0.4,
        f0: 300.0,
        f1: 260.0,
        tdec: 0.05,
        noise: 0.8,
        ncut: 3000.0,
        ndec: 0.05,
        gain: 0.5,
        ..low
    };
    let recs = [(samples::multi("cajon", "hit3"), 1.24), (samples::multi("cajon", "hit1"), 0.78)];
    mariachi_kit_sampled(vec![low, high], &recs)
}

/// Palmas, many hands: [a clap, a softer one].
fn mariachi_kit_palmas(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(1100.0, 1500.0),
        nres: 0.25,
        ndec: 0.09,
        claps: 3,
        gain: 0.8,
        ..DRUM
    };
    let recs = [(samples::multi("claps", "group"), 0.305), (samples::multi("claps", "group"), 0.19)];
    mariachi_kit_sampled(vec![c, DrumPatch { claps: 2, ndec: 0.05, gain: 0.5, ..c }], &recs)
}

/// Hand claps, a few hands: [a clap, a softer one].
fn mariachi_kit_claps(r: &mut Rng) -> Vec<DrumPatch> {
    let recs = [(samples::multi("claps", "solo"), 0.695), (samples::multi("claps", "solo"), 0.435)];
    mariachi_kit_sampled(kit_hand_clap_synth(r), &recs)
}

/// Maracas: [a short shake, a long one].
fn mariachi_kit_maracas(r: &mut Rng) -> Vec<DrumPatch> {
    let c = DrumPatch {
        noise: 1.0,
        nmode: 2,
        ncut: r.range(4500.0, 6000.0),
        nres: 0.1,
        ndec: 0.05,
        natt: 0.012,
        gain: 0.55,
        ..DRUM
    };
    let recs = [(samples::multi("shaker", "small"), 0.27), (samples::multi("shaker", "large"), 0.27)];
    mariachi_kit_sampled(vec![c, DrumPatch { ndec: 0.16, natt: 0.03, ..c }], &recs)
}

/// A shaker: [a shake down, a roll].
fn mariachi_kit_shaker(r: &mut Rng) -> Vec<DrumPatch> {
    let recs = [(samples::multi("shaker", "small_down"), 0.42), (samples::multi("shaker", "small_roll"), 0.42)];
    mariachi_kit_sampled(kit_shaker_synth(r), &recs)
}

/// Percussion: [a clave, a cajón low, mid and high, the guiro's scrape].
fn mariachi_kit_guiro(r: &mut Rng) -> Vec<DrumPatch> {
    let f = r.range(2300.0, 2700.0);
    let clave = DrumPatch { tone: 0.9, f0: f, f1: f, tdec: 0.05, gain: 0.55, ..DRUM };
    let cajon = |f: f32| DrumPatch {
        tone: 1.0,
        f0: f * 1.3,
        f1: f,
        pdec: 0.015,
        tdec: 0.12,
        noise: 0.35,
        nmode: 1,
        ncut: 1800.0,
        ndec: 0.04,
        gain: 0.7,
        ..DRUM
    };
    let guiro = DrumPatch {
        noise: 1.0,
        nmode: 1,
        ncut: r.range(2800.0, 3600.0),
        nres: 0.45,
        ndec: 0.03,
        claps: 8,
        gain: 0.5,
        ..DRUM
    };
    let recs = [
        (samples::drum("Standard", 75), 0.55),
        (samples::multi("cajon", "hit3"), 0.56),
        (samples::multi("cajon", "hit2"), 0.56),
        (samples::multi("cajon", "hit1"), 0.56),
        (samples::multi("guiro", "short"), 0.4),
    ];
    mariachi_kit_sampled(vec![clave, cajon(110.0), cajon(160.0), cajon(240.0), guiro], &recs)
}

/// Percussion: [a clave, congas low, mid and high, a shaker].
fn mariachi_kit_congas(r: &mut Rng) -> Vec<DrumPatch> {
    let recs = [
        (samples::drum("Standard", 75), 0.55),
        (samples::drum("Standard", 64), 0.7),
        (samples::drum("Standard", 63), 0.7),
        (samples::drum("Standard", 62), 0.7),
        (samples::multi("shaker", "small"), 0.5),
    ];
    mariachi_kit_sampled(kit_perc_hand_synth(r), &recs)
}

// the palettes: a mariachi piece's own, by part (recorded where the
// samples have the instrument or a near one; the flute and the salterio
// synthesised)
const P_MARIACHI_VIOLIN: &[(&str, Make)] = &[
    ("violin section", mariachi_rec_violins),
    ("sweet violins", mariachi_rec_violins_sweet),
    ("fiddle", mariachi_rec_fiddle),
    ("flute", flute),
];
const P_MARIACHI_VIOLIN2: &[(&str, Make)] = &[
    ("violin section", mariachi_rec_violins2),
    ("sweet violins", mariachi_rec_violins_sweet),
    ("violas", mariachi_rec_viola),
    ("string ensemble", mariachi_rec_strings),
];
const P_MARIACHI_TRUMPET: &[(&str, Make)] = &[
    ("mariachi trumpets", mariachi_rec_trumpet),
    ("flugelhorns", mariachi_rec_flugel),
    ("trumpets", mariachi_rec_trumpets),
    ("muted trumpets", mariachi_rec_muted),
];
const P_MARIACHI_VIHUELA: &[(&str, Make)] =
    &[("vihuela", mariachi_rec_vihuela), ("jarana", mariachi_rec_jarana), ("cittern", mariachi_rec_cittern)];
const P_MARIACHI_GUITAR: &[(&str, Make)] = &[
    ("Spanish guitar", mariachi_rec_guitar),
    ("nylon guitar", mariachi_rec_nylon),
    ("requinto", mariachi_rec_requinto),
    ("lute", mariachi_rec_lute),
];
const P_MARIACHI_BASS: &[(&str, Make)] = &[
    ("guitarrón", mariachi_rec_guitarron),
    ("round guitarrón", mariachi_rec_guitarron_round),
    ("upright bass", mariachi_rec_upright),
];
const P_MARIACHI_HARP: &[(&str, Make)] = &[
    ("arpa", mariachi_rec_arpa),
    ("harp", mariachi_rec_harp),
    ("salterio", psaltery),
    ("requinto", mariachi_rec_requinto),
];
// lent to another genre's parts, in a mix
const P_MARIACHI_LEAD: &[(&str, Make)] = &[
    ("violin section", mariachi_rec_violins),
    ("mariachi trumpet", mariachi_rec_trumpet),
    ("sweet violins", mariachi_rec_violins_sweet),
    ("flugelhorn", mariachi_rec_flugel),
];
const P_MARIACHI_SECOND: &[(&str, Make)] = &[
    ("arpa", mariachi_rec_arpa),
    ("mariachi trumpet", mariachi_rec_trumpet),
    ("salterio", psaltery),
    ("requinto", mariachi_rec_requinto),
];
const P_MARIACHI_STRUM: &[(&str, Make)] = &[
    ("vihuela", mariachi_rec_vihuela),
    ("jarana", mariachi_rec_jarana),
    ("Spanish guitar", mariachi_rec_guitar),
    ("requinto", mariachi_rec_requinto),
];
const P_MARIACHI_SUSTAIN: &[(&str, Make)] = &[
    ("violins, held", mariachi_rec_violins_long),
    ("sweet violins", mariachi_rec_violins_sweet),
    ("violas", mariachi_rec_viola),
    ("string ensemble", mariachi_rec_strings),
];
const K_MARIACHI_KICK: &[(&str, MakeKit)] = &[("tarima", mariachi_kit_tarima), ("cajón", mariachi_kit_cajon)];
const K_MARIACHI_SNARE: &[(&str, MakeKit)] = &[("palmas", mariachi_kit_palmas), ("hand claps", mariachi_kit_claps)];
const K_MARIACHI_HAT: &[(&str, MakeKit)] = &[("maracas", mariachi_kit_maracas), ("shaker", mariachi_kit_shaker)];
const K_MARIACHI_PERC: &[(&str, MakeKit)] =
    &[("guiro, clave, cajón", mariachi_kit_guiro), ("clave, congas", mariachi_kit_congas)];

/// Mariachi's band's recordings against their synthesiser's twins (as
/// `POLKA_REC_TRIMS`, on the evened bank; the originals' gains set the
/// channels, the band's picks levelled to them): the CC0 ones, the flute
/// and the salterio; the trumpets that follow the trumpets' original; the
/// string ensemble, which the levelling's 14 dB limit leaves too quiet.
const MARIACHI_REC_TRIMS: &[(usize, &str, f32)] = &[
    (CH_LEAD, "violins:sus", -2.2),
    (CH_LEAD, "flute:auto", -2.2),
    (CH_DRONE, "violins:sus", 2.0),
    (CH_DRONE, "Strings Slow", 18.2),
    (CH_ARP, "trumpet:sus", 2.9),
    (CH_ARP, "Trumpet", 2.4),
    (CH_ARP, "Harmon Mute Trumpet", -1.8),
    (CH_BELL, "harp:pluck", 5.0),
    (CH_BELL, "psaltery:pluck", 2.8),
];

fn band_mariachi(r: &mut Rng, s: &Synth) -> Band {
    let mut b = Band::default();
    b.tone(r, s, CH_LEAD, P_MARIACHI_VIOLIN, 76.0);
    b.tone(r, s, CH_DRONE, P_MARIACHI_VIOLIN2, 70.0);
    b.tone(r, s, CH_ARP, P_MARIACHI_TRUMPET, 70.0);
    b.tone(r, s, CH_KEYS, P_MARIACHI_VIHUELA, 64.0);
    b.tone(r, s, CH_PAD, P_MARIACHI_GUITAR, 55.0);
    b.tone(r, s, CH_BASS, P_MARIACHI_BASS, 40.0);
    b.tone(r, s, CH_BELL, P_MARIACHI_HARP, 67.0);
    b.kit(r, s, CH_KICK, K_MARIACHI_KICK);
    b.kit(r, s, CH_SNARE, K_MARIACHI_SNARE);
    b.kit(r, s, CH_HAT, K_MARIACHI_HAT);
    b.kit(r, s, CH_PERC, K_MARIACHI_PERC);
    // the flute's and the salterio's recordings (the others' have their gains)
    band_trim(&mut b, s, MARIACHI_REC_TRIMS, &[]);
    b
}

/// Mariachi's sounds: the violins (the first mono, sliding into their
/// ornaments; the second under them), the trumpets, the vihuela and guitar,
/// the guitarrón, the harp; the tarima, palmas, maracas and guiro; a room
/// with some air (a plaza's), a little echo on the trumpets. Spread as the
/// band stands: the first violins to one side, the trumpets to the other,
/// the second violins between the trumpets and the middle; the vihuela and
/// guitar a little either side, the guitarrón in the middle, loud (the
/// records' low end), the harp by the violins. Each a recording when the
/// samples are in (the tarima's synthesised).
fn sounds_mariachi(r: &mut Rng, s: &mut Synth) {
    let ch = &mut s.ch;
    ch[CH_LEAD].patch = mariachi_rec_violins(r);
    ch[CH_LEAD].mono = true;
    ch[CH_DRONE].patch = mariachi_rec_violins2(r);
    ch[CH_DRONE].mono = false;
    ch[CH_ARP].patch = mariachi_rec_trumpet(r);
    ch[CH_ARP].mono = false;
    ch[CH_KEYS].patch = mariachi_rec_vihuela(r);
    ch[CH_PAD].patch = mariachi_rec_guitar(r);
    ch[CH_BASS].patch = mariachi_rec_guitarron(r);
    ch[CH_BASS].mono = false;
    ch[CH_BELL].patch = mariachi_rec_arpa(r);
    ch[CH_KICK].drums = mariachi_kit_tarima(r);
    ch[CH_SNARE].drums = mariachi_kit_palmas(r);
    ch[CH_HAT].drums = mariachi_kit_maracas(r);
    ch[CH_PERC].drums = mariachi_kit_guiro(r);
    mix(&mut ch[CH_LEAD], 0.93, 0.6, 0.25, 0.04, 0.0);
    mix(&mut ch[CH_DRONE], 0.15, -0.3, 0.28, 0.0, 0.0);
    mix(&mut ch[CH_ARP], 0.63, -0.6, 0.25, 0.06, 0.0);
    mix(&mut ch[CH_KEYS], 0.3, 0.3, 0.12, 0.0, 0.0);
    mix(&mut ch[CH_PAD], 0.21, -0.3, 0.12, 0.0, 0.0);
    mix(&mut ch[CH_BASS], 0.9, 0.0, 0.05, 0.0, 0.0);
    mix(&mut ch[CH_BELL], 0.34, 0.3, 0.25, 0.0, 0.0);
    mix(&mut ch[CH_KICK], 0.55, 0.0, 0.12, 0.0, 0.0);
    mix(&mut ch[CH_SNARE], 0.35, 0.1, 0.2, 0.0, 0.0);
    mix(&mut ch[CH_HAT], 0.3, 0.3, 0.1, 0.0, 0.0);
    mix(&mut ch[CH_PERC], 0.35, -0.3, 0.12, 0.0, 0.0);
    // the recorded violins and trumpets (a hall's stereo) narrowed to
    // where they stand
    for (c, w) in [(CH_LEAD, 0.2), (CH_DRONE, 0.4), (CH_ARP, 0.5)] {
        ch[c].width = if ch[c].patch.samp != 0 { w } else { 1.0 };
    }
    s.rev.fb = r.range(0.78, 0.83);
    s.rev.damp = 0.45;
    s.rev_wet = 0.2;
    s.dly.fb = 0.15;
    s.dly.lpk = 0.3;
    s.dly_rev = 0.15;
    s.r2mode = R2_OFF;
    s.fx.crackle = 0.0;
    s.fx.wind_to = 0.0;
    s.fx.rain_to = 0.0;
    s.m.gain = 1.9;
    s.m.target = 0.23;
}

// ---------------------------------------------------------------- how it is made

/// What plays the instruments: the synthesiser alone, the recordings (as
/// the genres place them, when they are installed), or the network's
/// instruments (where there is one for a recording; else the recording).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Voices {
    Synth,
    #[default]
    Recorded,
    Net,
}

impl Voices {
    pub const ALL: [Voices; 3] = [Voices::Synth, Voices::Recorded, Voices::Net];

    pub fn name(self) -> &'static str {
        match self {
            Voices::Synth => "synth",
            Voices::Recorded => "recorded",
            Voices::Net => "network",
        }
    }

    pub fn parse(s: &str) -> Option<Voices> {
        let s = s.to_ascii_lowercase();
        Voices::ALL.into_iter().find(|v| v.name() == s || (s == "net" && *v == Voices::Net))
    }

    /// The one after it, round again (I).
    pub fn next(self) -> Voices {
        Voices::ALL[(self as usize + 1) % Voices::ALL.len()]
    }
}

/// How the music is made, besides its genre and seed: each genre's settings
/// as written or as the optimiser tuned them (`tuned`), its tunes by the
/// rules or by the network (`net_tunes`), what plays its instruments, and
/// whether its songs are written with more variety (`varied`: more beats,
/// chords, players and ways to draw on in each genre, tunes that change as
/// they come round, parts that sit out; see music/varied.rs).
/// The default is the music as written (a seed's music as it always was).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Opts {
    pub tuned: bool,
    pub net_tunes: bool,
    pub voices: Voices,
    pub varied: bool,
}

impl Opts {
    /// As one number (for an atomic, and the browser), and back: `tuned`,
    /// `net_tunes`, the voices in two bits, `varied`.
    pub fn code(self) -> u32 {
        self.tuned as u32 | (self.net_tunes as u32) << 1 | (self.voices as u32) << 2 | (self.varied as u32) << 4
    }

    pub fn from_code(c: u32) -> Opts {
        Opts {
            tuned: c & 1 != 0,
            net_tunes: c & 2 != 0,
            voices: Voices::ALL[((c >> 2 & 3) as usize).min(Voices::ALL.len() - 1)],
            varied: c & 16 != 0,
        }
    }

    /// The flags that ask for them (none for the default), as `--export`'s
    /// tag gives the command again.
    pub fn flags(self) -> String {
        let mut s = String::new();
        if self.tuned {
            s += " --tuned";
        }
        if self.net_tunes {
            s += " --net-tunes";
        }
        if self.voices != Voices::Recorded {
            s += &format!(" --voices {}", self.voices.name());
        }
        if !self.varied {
            s += " --variety less";
        }
        s
    }

    /// Whether an engine made so hides the recordings (the synthesiser
    /// alone), and whether the network's instruments play in their place.
    fn synth(self) -> bool {
        self.voices == Voices::Synth
    }

    fn nets(self) -> bool {
        self.voices == Voices::Net
    }
}

// ---------------------------------------------------------------- a song's id

/// A song, as what makes it again: the music (a `mix_id`), the seed it
/// began with, which run of it (0 the first; each skip or genre change
/// starts the next, an engine seeded `run_seed`), which song of that run
/// (from 1), the length asked of it (0: its own) and how it is made.
/// Written `lo-fi.2817.0.3`, then `.180s` and the settings that are not as
/// the music first came (`o` optimised, `t` the network's tunes, `s` the
/// synthesiser's instruments, `n` the network's, `v` written with more
/// variety: an id without it is a song of before there was any, and plays
/// as it did), and `~` when the length was changed earlier in the run or as
/// it played: its notes may then come out otherwise.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SongId {
    pub music: usize,
    pub seed: u64,
    pub run: u64,
    pub song: usize,
    pub length: f64,
    pub opts: Opts,
    pub exact: bool,
}

/// The highest number a song has in its run (two weeks of them).
const MOST_SONGS: usize = 10_000;

/// The seed of the `run`th engine of music begun from `seed`.
fn run_seed(seed: u64, run: u64) -> u64 {
    seed.wrapping_add(run.wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

impl SongId {
    /// The same song, however long and however made.
    fn same(&self, o: &SongId) -> bool {
        (self.music, self.seed, self.run, self.song) == (o.music, o.seed, o.run, o.song)
    }

    /// As `Display` writes it (any case). None if it is not one.
    pub fn parse(s: &str) -> Option<SongId> {
        let s = s.trim();
        let (s, exact) = s.strip_suffix('~').map_or((s, true), |s| (s, false));
        let mut f = s.split('.');
        let music = canon(find(f.next()?)?);
        let seed = f.next()?.parse().ok()?;
        let run = f.next()?.parse().ok()?;
        // (a song is made from those before it in its run: one that would take
        // minutes to get to is no song's anyone has heard)
        let song = f.next()?.parse().ok().filter(|&n| (1..=MOST_SONGS).contains(&n))?;
        let mut id = SongId { music, seed, run, song, length: 0.0, opts: Opts::default(), exact };
        for x in f {
            if let Some(l) = x.strip_suffix(['s', 'S']).filter(|l| l.starts_with(|c: char| c.is_ascii_digit())) {
                id.length = l.parse().ok().filter(|v: &f64| *v > 0.0 && *v <= crate::MAX_LENGTH)?;
                continue;
            }
            for c in x.chars() {
                match c.to_ascii_lowercase() {
                    'o' => id.opts.tuned = true,
                    't' => id.opts.net_tunes = true,
                    's' => id.opts.voices = Voices::Synth,
                    'n' => id.opts.voices = Voices::Net,
                    'v' => id.opts.varied = true,
                    _ => return None,
                }
            }
        }
        Some(id)
    }
}

impl std::fmt::Display for SongId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}.{}", name(self.music).to_lowercase(), self.seed, self.run, self.song)?;
        if self.length > 0.0 {
            // (lengths are whole seconds: `set_length`)
            write!(f, ".{}s", self.length.round())?;
        }
        let o = self.opts;
        let set: String = [
            (o.tuned, 'o'),
            (o.net_tunes, 't'),
            (o.voices == Voices::Synth, 's'),
            (o.voices == Voices::Net, 'n'),
            (o.varied, 'v'),
        ]
        .iter()
        .filter(|x| x.0)
        .map(|x| x.1)
        .collect();
        if !set.is_empty() {
            write!(f, ".{set}")?;
        }
        if !self.exact {
            write!(f, "~")?;
        }
        Ok(())
    }
}

/// The optimiser's settings for the genre `writer` (`tuned::TUNED`; on the
/// desktop `MUSICBOX_TUNING`, a file of genre, knob and value lines, in
/// their place, as tools/tune tries them).
fn tuning(writer: usize) -> Option<[f32; tuned::NKNOBS]> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static FILE: std::sync::OnceLock<Option<Vec<Option<[f32; tuned::NKNOBS]>>>> = std::sync::OnceLock::new();
        let file = FILE.get_or_init(|| {
            let text = std::fs::read_to_string(std::env::var_os("MUSICBOX_TUNING")?).ok()?;
            let mut v: Vec<Option<[f32; tuned::NKNOBS]>> = vec![None; GENRES.len()];
            for line in text.lines() {
                let f: Vec<&str> = line.split('\t').collect();
                let (Some(g), Some(k), Some(x)) = (
                    f.first().and_then(|g| find(g.trim()).filter(|&id| id < NG)),
                    f.get(1).and_then(|k| tuned::KNOBS.iter().position(|n| n.0 == k.trim())),
                    f.get(2).and_then(|x| x.trim().parse::<f32>().ok()),
                ) else {
                    continue;
                };
                let t = v[g].get_or_insert(tuned::KNOBS.map(|k| k.3));
                t[k] = x.clamp(tuned::KNOBS[k].1, tuned::KNOBS[k].2);
            }
            Some(v)
        });
        if let Some(v) = file {
            return v.get(writer).copied().flatten();
        }
    }
    tuned::TUNED.get(writer).copied().flatten()
}

/// Whether the optimiser has settings for the music `id`'s writer.
pub fn has_tuning(id: usize) -> bool {
    tuning(parts(id).0).is_some()
}

/// Whether a network writes tunes for the music `id`'s writer.
pub fn has_net_tunes(id: usize) -> bool {
    parts(id).0 == CELTIC && crate::tunes::has_celtic()
}

// ---------------------------------------------------------------- the engine

/// A genre's music: the composer writing a bar at a time, the synthesiser playing it.
#[derive(Clone)]
struct Engine {
    genre: usize,
    /// the seed it was made with, and how
    seed: u64,
    opts: Opts,
    syn: Synth,
    song: Song,
    ev: Vec<(u64, Ev)>,
    evi: usize,
    t: u64,
    /// where the next bar starts, in samples
    pos: f64,
    /// the bar playing: start and length
    cur: (f64, f64),
    /// switched away from: it writes and plays nothing more, its sounds
    /// ringing out under the crossfade (two beats never run together)
    done: bool,
    /// the engine as it was when the piece playing began (its first bar
    /// made), to play the piece again from
    snap: Option<Box<Engine>>,
    /// which run of its music it is (its seed `run_seed` of the music's),
    /// and whether the length asked has stayed as it was when it began
    run: u64,
    steady: bool,
}

impl Engine {
    #[cfg(test)]
    fn new(genre: usize, seed: u64) -> Engine {
        Engine::with(genre, seed, Opts::default())
    }

    /// The music `genre` from `seed`, made as `opts` asks.
    fn with(genre: usize, seed: u64, opts: Opts) -> Engine {
        let genre = canon(genre);
        samples::hidden(opts.synth(), opts.nets(), || {
            let mut syn = Synth::new(genre);
            if opts.tuned
                && let Some(t) = tuning(parts(genre).0)
            {
                syn.tune(&t);
            }
            let song = Song::with(genre, seed, &mut syn, opts);
            Engine {
                genre,
                seed,
                opts,
                syn,
                song,
                ev: Vec::with_capacity(1024),
                evi: 0,
                t: 0,
                pos: 0.0,
                cur: (0.0, 1.0),
                done: false,
                snap: None,
                run: 0,
                steady: true,
            }
        })
    }

    /// The song `id` at its start (as `remake` gets there: the songs before
    /// it in its run composed, not played).
    fn at(id: &SongId) -> Engine {
        let mut e = Engine::with(id.music, run_seed(id.seed, id.run), id.opts);
        e.run = id.run;
        e.song.length = id.length;
        e.compose_to(id.song)
    }

    /// The song `id` at its start, the songs before it in its run played
    /// (silently) to get there, as when it first played: `--export`'s.
    fn played_to(id: &SongId) -> Engine {
        let mut m = Mix::with(id.music, run_seed(id.seed, id.run), id.opts);
        m.cur.run = id.run;
        m.length = id.length;
        let mut buf = vec![0.0f32; 2 * CHUNK];
        while !m.cur.snap.as_ref().is_some_and(|s| s.song.log.len() >= id.song.max(1)) {
            m.render(&mut buf);
        }
        *m.cur.snap.take().expect("a snapshot")
    }

    /// The song playing, as its id gives it.
    fn id(&self) -> SongId {
        SongId {
            music: self.genre,
            seed: self.seed.wrapping_sub(self.run.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            run: self.run,
            // (a snapshot keeps none of its own)
            song: self.snap.as_ref().map_or(self.song.log.len(), |s| s.song.log.len()).max(1),
            length: self.song.length,
            opts: self.opts,
            exact: self.steady,
        }
    }

    /// Fills `out` (interleaved stereo).
    fn render(&mut self, out: &mut [f32]) {
        samples::hidden(self.opts.synth(), self.opts.nets(), || self.render_in(out));
    }

    fn render_in(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        let mut done = 0;
        while done < frames {
            if self.done {
                let o = &mut out[2 * done..];
                for c in o.chunks_mut(2 * BLOCK) {
                    self.syn.render(c);
                }
                self.t += (frames - done) as u64;
                return;
            }
            let next_bar = self.pos.ceil() as u64;
            if self.t >= next_bar {
                let start = self.pos;
                let len = self.song.bar(&mut self.syn, start, &mut self.ev);
                self.syn.step = (len / self.song.bar_steps() as f64) as f32;
                self.ev[self.evi..].sort_by_key(|e| e.0);
                self.cur = (start, len);
                self.pos += len;
                if self.song.piece_t0 == start {
                    // a piece begun: kept, to play again
                    self.snap = None;
                    self.snap = Some(Box::new(self.clone()));
                }
                continue;
            }
            while self.evi < self.ev.len() && self.ev[self.evi].0 <= self.t {
                let e = self.ev[self.evi].1;
                self.syn.fire(e);
                self.evi += 1;
            }
            if self.evi >= 1024 {
                self.ev.drain(..self.evi);
                self.evi = 0;
            }
            let mut n = (frames - done).min(BLOCK).min((next_bar - self.t) as usize);
            if let Some(&(at, _)) = self.ev.get(self.evi) {
                n = n.min((at - self.t) as usize);
            }
            self.syn.render(&mut out[2 * done..2 * (done + n)]);
            self.t += n as u64;
            done += n;
        }
    }

    /// The piece playing, from its start again (itself ready to be played
    /// again): None before it has begun.
    fn replay(&self) -> Option<Engine> {
        let snap = self.snap.as_ref()?;
        let mut e = (**snap).clone();
        e.snap = Some(snap.clone());
        Some(e)
    }

    /// The piece playing made again, from its start, as `opts` asks: the
    /// same genre and seed, the pieces before it composed (not played) to
    /// get there, as long as asked now. Before it has begun, the first.
    fn remake(&self, opts: Opts) -> Engine {
        let piece = self.snap.as_ref().map_or(1, |s| s.song.log.len());
        let mut e = Engine::with(self.genre, self.seed, opts);
        e.run = self.run;
        e.song.length = self.song.length;
        e.compose_to(piece)
    }

    /// A new engine on to the start of its `piece`th piece, those before it
    /// composed (not played).
    fn compose_to(mut self, piece: usize) -> Engine {
        let e = &mut self;
        samples::hidden(e.opts.synth(), e.opts.nets(), || {
            loop {
                let start = e.pos;
                e.ev.clear();
                let len = e.song.bar(&mut e.syn, start, &mut e.ev);
                e.cur = (start, len);
                e.pos += len;
                if e.song.piece_t0 == start && e.song.log.len() >= piece {
                    break;
                }
            }
        });
        // where `render` would keep it: the piece's first bar made, nothing played
        e.ev.sort_by_key(|x| x.0);
        e.evi = 0;
        e.t = e.cur.0.ceil() as u64;
        e.snap = Some(Box::new(e.clone()));
        self
    }

    /// The piece playing from `secs` into it (the start of the bar then;
    /// its last bar at most): the bars before composed again from its start,
    /// not played, and nothing of before ringing on. None before it has begun.
    fn seek(&self, secs: f64) -> Option<Engine> {
        let snap = self.snap.as_ref()?;
        let mut e = (**snap).clone();
        e.snap = Some(snap.clone());
        let to = e.song.piece_t0 + secs.max(0.0) * SR as f64;
        let opts = e.opts;
        samples::hidden(opts.synth(), opts.nets(), || {
            // (the piece's first bar is made: its events wait in `ev`)
            while e.pos <= to && !e.song.piece_over() {
                let start = e.pos;
                e.ev.clear();
                e.evi = 0;
                let len = e.song.bar(&mut e.syn, start, &mut e.ev);
                e.cur = (start, len);
                e.pos += len;
            }
        });
        e.ev.sort_by_key(|x| x.0);
        e.ev.retain(|x| x.0 >= e.cur.0.ceil() as u64);
        e.evi = 0;
        e.t = e.cur.0.ceil() as u64;
        e.syn.hush();
        Some(e)
    }

    /// Where a genre switch can start: the next bar line, or the next beat
    /// when the bar line is more than 2.5 s away.
    fn switch_point(&self) -> u64 {
        let (start, len) = self.cur;
        let t = self.t as f64;
        let end = start + len;
        if end - t <= 2.5 * SR as f64 {
            return end.ceil() as u64;
        }
        let beat = len * self.song.beat_steps() as f64 / self.song.bar_steps() as f64;
        (start + ((t - start) / beat).ceil() * beat).ceil() as u64
    }
}

/// The music as heard: one engine, or two crossfading after a genre switch.
struct Mix {
    cur: Engine,
    next: Option<Engine>,
    /// how far the crossfade to `next` is, and how long it takes
    fade: u32,
    fade_len: u32,
    at: Option<u64>,
    seed: u64,
    switches: u64,
    want: usize,
    /// skips asked for (counted from outside, like `want`), and the count
    /// already honoured: each new count starts a new piece of the same genre
    skip: u64,
    skipped: u64,
    tmp: Vec<f32>,
    /// pieces begun by the engines switched away from
    begun: u64,
    /// replays asked for (counted from outside, like `skip`), and the count
    /// honoured: each new count plays the piece playing again from its start
    replay: u64,
    replayed: u64,
    /// playing, else stopped (silence, the engines held where they are), and
    /// the gain on its way to either
    run: bool,
    gain: f32,
    /// the length asked of each piece (seconds; 0: its own)
    length: f64,
    /// exports asked for (counted from outside), and those handed over
    export: u64,
    exported: u64,
    /// how the music is to be made (set from outside): when it changes, the
    /// piece playing is made again from its start, the new way
    opts: Opts,
    /// the recordings `opts` asks for are on their way (a page fetching
    /// them): the synthesiser plays till they are in
    standing: bool,
    /// they have come (or were let go, others on their way): the piece
    /// playing goes over at a bar line, where it is rather than from its start
    placed: bool,
    /// the bar last weighed for that (its start), and whether it may end in it
    weighed: (f64, bool),
    /// whether `at` is that bar line (no more, once more than that is asked)
    over: bool,
    /// the piece playing made the way it is to go over to, and which it is
    /// (its run, its place in it, its length, how it is made): made once
    remade: Option<((u64, usize, u64, Opts), Engine)>,
    /// a song, or a point in the one playing, to go to at once (set from
    /// outside)
    go: Option<Go>,
    /// the listener's reverb and echo (set from outside)
    effects: Effects,
    /// the songs played, oldest first, the latest `SNAPS` with the engine as
    /// each began (to play it again as it was), and which is playing
    hist: Vec<(SongId, Option<Box<Engine>>)>,
    pos: usize,
}

/// Where to go: a song, or seconds into the one playing.
#[derive(Clone, Copy, Debug)]
pub enum Go {
    Song(SongId),
    Seek(f64),
}

/// Songs back the history keeps as they began (a megabyte or two each),
/// and songs it keeps at all.
const SNAPS: usize = 12;
const HISTORY: usize = 200;
/// How long the crossfade to a point in the same song takes (samples).
const SEEK_FADE: u32 = 2400;

impl Mix {
    #[cfg(test)]
    fn new(genre: usize, seed: u64) -> Mix {
        Mix::with(genre, seed, Opts::default())
    }

    fn with(genre: usize, seed: u64, opts: Opts) -> Mix {
        let cur = Engine::with(genre, seed, opts);
        let want = cur.genre;
        Mix {
            cur,
            next: None,
            fade: 0,
            fade_len: FADE,
            at: None,
            seed,
            switches: 0,
            want,
            skip: 0,
            skipped: 0,
            tmp: vec![0.0; 2 * BLOCK],
            begun: 0,
            replay: 0,
            replayed: 0,
            run: true,
            gain: 1.0,
            length: 0.0,
            export: 0,
            exported: 0,
            opts,
            standing: false,
            placed: false,
            weighed: (-1.0, false),
            over: false,
            remade: None,
            go: None,
            effects: Effects::default(),
            hist: Vec::new(),
            pos: 0,
        }
    }

    /// When an export was asked for: the piece playing (the one coming in,
    /// in a crossfade) as it began.
    fn exported(&mut self) -> Option<Box<Engine>> {
        if self.export == self.exported {
            return None;
        }
        self.exported = self.export;
        let mut e = self.next.as_ref().unwrap_or(&self.cur).snap.clone()?;
        e.syn.set_effects(self.effects);
        Some(e)
    }

    /// Whether a genre switch, a skip, a replay or another way of making
    /// it waits.
    fn asked(&self) -> bool {
        canon(self.want) != self.cur.genre
            || self.skip != self.skipped
            || self.replay != self.replayed
            || self.made() != self.cur.opts
    }

    /// How the music is made now: as asked, or on the synthesiser while its
    /// recordings are on their way.
    fn made(&self) -> Opts {
        if self.standing { Opts { voices: Voices::Synth, ..self.opts } } else { self.opts }
    }

    /// Its recordings on their way, or in: either way the piece playing goes
    /// on in its place.
    fn stand_in(&mut self, on: bool) {
        self.placed |= self.standing != on;
        self.weighed.0 = -1.0;
        self.standing = on;
    }

    /// `opts`, or the way asked for that they stand in for (till the piece
    /// has gone over).
    fn asked_opts(&self, opts: Opts) -> Opts {
        let stands = (self.standing || self.placed) && opts == Opts { voices: Voices::Synth, ..self.opts };
        if stands { self.opts } else { opts }
    }

    /// `id` as it was asked for (a piece played while its recordings were
    /// on their way is that piece still).
    fn asked_id(&self, id: SongId) -> SongId {
        SongId { opts: self.asked_opts(id.opts), ..id }
    }

    /// Whether all that waits is the piece playing going over to its
    /// recordings.
    fn only_placed(&self) -> bool {
        let made = self.made();
        self.placed
            && canon(self.want) == self.cur.genre
            && self.skip == self.skipped
            && self.replay == self.replayed
            && Opts { voices: self.cur.opts.voices, ..made } == self.cur.opts
    }

    /// Whether the piece playing can go over to its recordings at its next
    /// bar line: where the two have the same chords, or a section begins (in
    /// some genres what a piece is played on has its say in its chords, and
    /// a section is where others may come). Asked once a bar.
    fn may_go_over(&mut self) -> bool {
        let bar = self.cur.cur.0;
        if self.weighed.0 != bar {
            let s = &self.cur.song;
            let ends = s.plan.get(s.sec).is_none_or(|x| s.sec_bar >= x.bars);
            let there = (self.cur.pos - s.piece_t0) / SR as f64 + 0.01;
            // (the bar to come, as each has it)
            // (after its last bar comes another piece: that one, from its second)
            let may = !s.piece_over()
                && (ends || {
                    let chords = |e: Option<Engine>| e.map(|e| e.song.bar_chords());
                    chords(self.cur.seek(there)) == chords(self.remade().seek(there))
                });
            self.weighed = (bar, may);
        }
        self.weighed.1
    }

    /// The piece playing made again as it is to be made now (`Engine::remake`,
    /// which composes every piece before it: kept from bar to bar).
    fn remade(&mut self) -> &Engine {
        let piece = self.cur.snap.as_ref().map_or(1, |s| s.song.log.len());
        let of = (self.cur.run, piece, self.cur.song.length.to_bits(), self.made());
        if self.remade.as_ref().is_none_or(|(was, _)| *was != of) {
            self.remade = Some((of, self.cur.remake(of.3)));
        }
        &self.remade.as_ref().expect("made").1
    }

    /// What was asked for, to switch to: the piece playing again from its
    /// start (when a replay is all that was asked; made again when it is to
    /// be made another way), else a new engine.
    fn incoming(&mut self) -> Engine {
        let again = canon(self.want) == self.cur.genre && self.skip == self.skipped;
        let place = std::mem::take(&mut self.placed) && self.replay == self.replayed;
        // presses before now are this piece's; one during the crossfade
        // skips (or replays) the piece coming in
        self.skipped = self.skip;
        self.replayed = self.replay;
        if again {
            let made = self.made();
            if made != self.cur.opts {
                self.remade();
                let e = self.remade.take().expect("made").1;
                if place && (Opts { voices: self.cur.opts.voices, ..made }) == self.cur.opts {
                    // the bar it is at (a little into it: the two count the
                    // same bars, to a rounding)
                    let at = (self.cur.t as f64 - self.cur.song.piece_t0) / SR as f64;
                    if let Some(there) = e.seek(at + 0.01) {
                        return there;
                    }
                }
                return e;
            }
            if let Some(e) = self.cur.replay() {
                return e;
            }
        }
        self.switches += 1;
        let seed = self.seed.wrapping_add(self.switches.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        self.begun += self.cur.song.log.len() as u64;
        let mut e = Engine::with(self.want, seed, self.made());
        e.run = self.switches;
        e.song.length = self.length;
        e
    }

    /// Goes where `g` asks, at once, crossfading: to a song (as the history
    /// kept it, else made from its id), or to a point in the one playing.
    fn go_now(&mut self, g: Go) {
        // a crossfade under way: its end
        if let Some(nx) = self.next.take() {
            self.cur = nx;
        }
        // nothing played yet (a player starting on a song): no crossfade
        let fresh = self.cur.t == 0 && self.begun == 0;
        let (e, fade) = match g {
            Go::Seek(secs) => match self.cur.seek(secs) {
                Some(e) => (e, SEEK_FADE),
                None => return,
            },
            Go::Song(id) => {
                // what it asks, as if asked from outside, so nothing more follows
                self.want = id.music;
                self.opts = id.opts;
                self.length = id.length;
                // the music's later runs (a skip from it) as they were
                self.seed = id.seed;
                self.switches = id.run;
                if !fresh {
                    self.begun += self.cur.song.log.len() as u64;
                }
                let kept = self.hist.iter().rev().find_map(|(h, snap)| {
                    snap.as_ref()
                        .filter(|e| h.same(&id) && e.opts == self.made() && h.opts == id.opts && h.length == id.length)
                });
                let e = match kept {
                    Some(snap) => {
                        let mut e = (**snap).clone();
                        e.snap = Some(snap.clone());
                        e
                    }
                    None => Engine::at(&SongId { opts: self.made(), ..id }),
                };
                (e, FADE)
            }
        };
        self.skipped = self.skip;
        self.replayed = self.replay;
        self.at = None;
        if fresh {
            self.cur = e;
            return;
        }
        self.next = Some(e);
        self.cur.done = true;
        self.fade = 0;
        self.fade_len = fade;
    }

    /// After a buffer: the song playing in the history, a new one at its end
    /// (any after the one playing forgotten), one gone back or forward to
    /// found there, the one playing made another way in its place.
    fn note_song(&mut self) {
        let e = self.next.as_ref().unwrap_or(&self.cur);
        let Some(snap) = e.snap.as_ref() else { return };
        let id = self.asked_id(e.id());
        let near = |k: Option<usize>, h: &[(SongId, Option<Box<Engine>>)]| {
            k.filter(|&k| h.get(k).is_some_and(|x| x.0.same(&id)))
        };
        let at = near(Some(self.pos), &self.hist)
            .or_else(|| near(Some(self.pos + 1), &self.hist))
            .or_else(|| near(self.pos.checked_sub(1), &self.hist));
        match at {
            Some(k) => {
                self.pos = k;
                // (the same song on its recordings, now that they are in)
                if self.hist[k].0 != id || self.hist[k].1.as_ref().is_some_and(|h| h.opts != snap.opts) {
                    self.hist[k] = (id, Some(snap.clone()));
                }
            }
            None => {
                self.hist.truncate(self.pos + 1);
                self.hist.push((id, Some(snap.clone())));
                if self.hist.len() > HISTORY {
                    self.hist.remove(0);
                }
                self.pos = self.hist.len() - 1;
                let n = self.hist.len();
                for h in &mut self.hist[..n.saturating_sub(SNAPS)] {
                    h.1 = None;
                }
            }
        }
    }

    fn render(&mut self, out: &mut [f32]) {
        let _ftz = Ftz::on();
        if let Some(g) = self.go.take() {
            self.go_now(g);
        }
        if self.gain <= 0.0 {
            // stopped, or starting again: what was asked meanwhile begins at
            // once, from its start (a crossfade under way, its end)
            if let Some(nx) = self.next.take() {
                self.cur = nx;
            }
            if self.asked() {
                self.cur = self.incoming();
            }
            self.at = None;
            if !self.run {
                out.fill(0.0);
                self.note_song();
                return;
            }
        }
        for e in std::iter::once(&mut self.cur).chain(self.next.as_mut()) {
            if e.song.length != self.length {
                // (a length given before its first bar is the one it began with)
                if e.pos > 0.0 {
                    e.steady = false;
                }
                e.song.length = self.length;
                // (what was weighed was the piece as long as it was)
                self.weighed.0 = -1.0;
                if std::mem::take(&mut self.over) {
                    self.at = None;
                }
            }
        }
        let frames = out.len() / 2;
        let mut done = 0;
        while done < frames {
            let mut n = (frames - done).min(BLOCK);
            if self.next.is_none() {
                if !self.asked() {
                    self.at = None;
                    self.placed = false;
                    self.remade = None;
                } else {
                    // (more asked since: at its own moment, not that bar line)
                    if self.over && !self.only_placed() {
                        (self.at, self.over) = (None, false);
                    }
                    let at = match self.at {
                        Some(a) => a,
                        // on a block's start (here, at a block's start, a
                        // whole number of them on), so that the new engine's
                        // blocks are as they are made from its id
                        // (going over to its recordings: a bar's own start)
                        None if self.only_placed() => {
                            let next = self.cur.pos.ceil() as u64;
                            if self.may_go_over() {
                                (self.at, self.over) = (Some(next), true);
                            }
                            next.max(self.cur.t + 1)
                        }
                        None => {
                            let to = self.cur.switch_point().saturating_sub(self.cur.t);
                            *self.at.insert(self.cur.t + to.div_ceil(BLOCK as u64) * BLOCK as u64)
                        }
                    };
                    if self.cur.t >= at {
                        let placed = self.only_placed();
                        self.next = Some(self.incoming());
                        self.cur.done = true;
                        self.fade = 0;
                        self.fade_len = if placed { SEEK_FADE } else { FADE };
                        (self.at, self.over) = (None, false);
                    } else {
                        n = n.min((at - self.cur.t) as usize);
                    }
                }
            }
            let o = &mut out[2 * done..2 * (done + n)];
            self.cur.syn.set_effects(self.effects);
            self.cur.render(o);
            if let Some(nx) = &mut self.next {
                let t = &mut self.tmp[..2 * n];
                nx.syn.set_effects(self.effects);
                nx.render(t);
                for k in 0..n {
                    // smoothstep weights that sum to one: no louder than either side
                    let x = ((self.fade + k as u32) as f32 / self.fade_len as f32).min(1.0);
                    let g = x * x * (3.0 - 2.0 * x);
                    o[2 * k] = o[2 * k] * (1.0 - g) + t[2 * k] * g;
                    o[2 * k + 1] = o[2 * k + 1] * (1.0 - g) + t[2 * k + 1] * g;
                }
                self.fade += n as u32;
                if self.fade >= self.fade_len {
                    self.cur = self.next.take().expect("next");
                }
            }
            done += n;
        }
        // stopping or starting: 30 ms to silence, or from it
        if !self.run || self.gain < 1.0 {
            let step = 1.0 / (0.03 * SR);
            for f in out.chunks_exact_mut(2) {
                self.gain = if self.run { (self.gain + step).min(1.0) } else { (self.gain - step).max(0.0) };
                f[0] *= self.gain;
                f[1] *= self.gain;
            }
        }
        self.note_song();
    }
}

impl Mix {
    /// What is playing, for the displays: the music coming in while a switch crossfades.
    fn now(&self) -> Now {
        let e = self.next.as_ref().unwrap_or(&self.cur);
        let s = &e.song;
        let (bpm, root, mode, meter) = s.log.last().copied().unwrap_or((s.bpm, s.root, s.mode, ""));
        let sec = s.plan.get(s.sec).copied();
        let tuned = parts(e.genre).0 != INDONESIAN;
        let sid = e.snap.is_some().then(|| self.asked_id(e.id()));
        let here = self.hist.get(self.pos).filter(|h| sid.is_some_and(|i| h.0.same(&i)));
        Now {
            id: e.genre,
            piece: self.begun + s.log.len() as u64,
            bpm,
            key: if tuned { KEY_NAMES[root.rem_euclid(12) as usize] } else { "" },
            mode: if tuned { MODE_NAMES.get(mode).copied().unwrap_or("") } else { "" },
            meter,
            section: sec.map_or("", |x| SECTION_NAMES.get(x.kind as usize).copied().unwrap_or("")),
            bar: s.sec_bar,
            bars: sec.map_or(0, |x| x.bars),
            stopped: !self.run,
            elapsed: ((e.t as f64 - s.piece_t0) / SR as f64).max(0.0),
            length: self.length,
            planned: s.plan.iter().map(|x| x.bars as f64).sum::<f64>() * s.bar_steps() as f64 * s.step_len()
                / SR as f64,
            plan: crate::tap::Plan::of(
                s.plan.iter().map(|x| (x.kind, x.bars.min(999) as u16, (x.energy * 255.0) as u8)),
            ),
            opts: self.asked_opts(e.opts),
            sid,
            back: here.and(self.pos.checked_sub(1)).and_then(|k| self.hist.get(k)).map(|h| h.0),
            fwd: here.and_then(|_| self.hist.get(self.pos + 1)).map(|h| h.0),
        }
    }
}

/// The tonics, modes and sections by name.
const KEY_NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const MODE_NAMES: [&str; 7] = ["ionian", "dorian", "phrygian", "lydian", "mixolydian", "aeolian", "harmonic minor"];
pub const SECTION_NAMES: [&str; 5] = ["intro", "build", "main", "breakdown", "outro"];

/// Flush-to-zero and denormals-are-zero while it lives (decaying envelopes
/// and feedback loops otherwise crawl through denormals, many times slower),
/// then the caller's floating-point mode back.
struct Ftz(#[allow(dead_code)] u32);

impl Ftz {
    fn on() -> Ftz {
        #[cfg(target_arch = "x86_64")]
        {
            let mut old: u32 = 0;
            // SAFETY: stmxcsr / ldmxcsr read and write 4 bytes at a valid
            // u32; FTZ and DAZ (bits 15 and 6) only change how denormals round
            unsafe {
                std::arch::asm!("stmxcsr [{}]", in(reg) &mut old as *mut u32, options(nostack, preserves_flags));
                let new = old | 0x8040;
                std::arch::asm!("ldmxcsr [{}]", in(reg) &new as *const u32, options(nostack, preserves_flags));
            }
            Ftz(old)
        }
        #[cfg(not(target_arch = "x86_64"))]
        Ftz(0)
    }
}

impl Drop for Ftz {
    fn drop(&mut self) {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: as above, restoring the value read then
        unsafe {
            std::arch::asm!("ldmxcsr [{}]", in(reg) &self.0 as *const u32, options(nostack, preserves_flags));
        }
    }
}

fn to_i16(x: f32) -> i16 {
    (x * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

// ---------------------------------------------------------------- the outside

/// Music playing through the speakers: made in the sound device's own
/// callback (SDL's real-time audio thread), or failing that on a thread of
/// its own writing to pacat.
pub struct Player {
    ctl: Arc<Controls>,
    /// what became of the last export (taken by `news`)
    news: Arc<Mutex<Option<String>>>,
    /// the exports under way (each finished before the player is gone)
    exports: Mutex<Vec<JoinHandle<()>>>,
    stop: Arc<AtomicBool>,
    /// frames made so far (the tests watch it)
    #[cfg_attr(not(test), allow(dead_code))]
    frames: Arc<AtomicU64>,
    child: Option<Child>,
    thread: Option<JoinHandle<()>>,
    /// the sound device and what its callback plays from
    device: Option<(crate::sdl::AudioOut, Box<Live>)>,
    /// what it plays, for the displays
    tap: Arc<Tap>,
}

/// What the app asks of the music, read before each buffer is made.
#[derive(Default)]
struct Controls {
    want: AtomicUsize,
    /// skips and replays asked for
    skip: AtomicU64,
    replay: AtomicU64,
    stopped: AtomicBool,
    /// seconds a piece (f64 bits; 0: as long as it was written)
    length: AtomicU64,
    /// exports asked for, and the piece to export, handed over
    export: AtomicU64,
    slot: Mutex<Option<Box<Engine>>>,
    /// how the music is made (`Opts::code`)
    opts: AtomicU32,
    /// a song or a point in it to go to
    go: Mutex<Option<Go>>,
    /// how loud it plays (per cent: `gain`)
    volume: AtomicU32,
    /// how much less than that, as it fades to stop by itself (per cent off)
    dimmed: AtomicU32,
    /// the listener's effects (`Effects::code`)
    effects: AtomicU64,
}

impl Controls {
    /// (`from`: a song to go to before anything plays; `volume` as `gain` takes it.)
    fn new(genre: usize, opts: Opts, from: Option<SongId>, volume: u32) -> Arc<Controls> {
        let c = Controls {
            want: AtomicUsize::new(genre),
            opts: AtomicU32::new(opts.code()),
            volume: AtomicU32::new(volume),
            effects: AtomicU64::new(Effects::default().code()),
            ..Default::default()
        };
        if let Some(id) = from {
            *c.go.lock().unwrap_or_else(|e| e.into_inner()) = Some(Go::Song(id));
            c.want.store(id.music, Ordering::Relaxed);
            c.length.store(id.length.to_bits(), Ordering::Relaxed);
            c.opts.store(id.opts.code(), Ordering::Relaxed);
        }
        Arc::new(c)
    }

    fn gain(&self) -> f32 {
        gain(self.volume.load(Ordering::Relaxed)) * (1.0 - self.dimmed.load(Ordering::Relaxed) as f32 / 100.0)
    }

    fn apply(&self, mix: &mut Mix) {
        mix.want = self.want.load(Ordering::Relaxed);
        mix.skip = self.skip.load(Ordering::Relaxed);
        mix.replay = self.replay.load(Ordering::Relaxed);
        mix.run = !self.stopped.load(Ordering::Relaxed);
        mix.length = f64::from_bits(self.length.load(Ordering::Relaxed));
        mix.export = self.export.load(Ordering::Relaxed);
        mix.opts = Opts::from_code(self.opts.load(Ordering::Relaxed));
        mix.effects = Effects::from_code(self.effects.load(Ordering::Relaxed));
        // (after the rest: a song gone to sets what it asks, which `go`
        // stored after this)
        if let Ok(mut g) = self.go.try_lock()
            && let Some(g) = g.take()
        {
            mix.go = Some(g);
            if let Go::Song(id) = g {
                (mix.want, mix.opts, mix.length) = (id.music, id.opts, id.length);
            }
        }
    }

    /// After a buffer: the piece to export, if one was asked for.
    fn hand_over(&self, mix: &mut Mix) {
        if let Some(e) = mix.exported() {
            *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        }
    }
}

/// The gain of a volume (per cent, 100 the most): cubic, as PulseAudio's
/// volumes are, so that each step sounds about as much louder.
pub fn gain(volume: u32) -> f32 {
    (volume.min(100) as f32 / 100.0).powi(3)
}

/// `buf` (interleaved stereo) with its gain going from
/// `from` to `to` across it (a change of volume with no click; at the same
/// gain, each sample times it).
fn at_gain(buf: &[f32], from: f32, to: f32) -> impl Iterator<Item = f32> + '_ {
    let n = (buf.len() / 2).max(1) as f32;
    buf.iter().enumerate().map(move |(i, &x)| {
        let g = if from == to { to } else { from + (to - from) * ((i / 2 + 1) as f32 / n) };
        x * g
    })
}

/// What the device's callback plays: the mix (its float buffer, and the
/// gain it was last played at), and what the app asks of it.
struct Live {
    mix: std::sync::Mutex<(Mix, Vec<f32>, Option<f32>)>,
    ctl: Arc<Controls>,
    frames: Arc<AtomicU64>,
    tap: Arc<Tap>,
}

/// SDL's callback: the next `len` bytes of 16-bit stereo, made now.
unsafe extern "C" fn fill(user: *mut std::ffi::c_void, stream: *mut u8, len: std::ffi::c_int) {
    // SAFETY: `user` is the Live the Player keeps boxed until the device is
    // closed; SDL hands a buffer of `len` bytes, aligned for its samples
    let (live, out) = unsafe {
        (&*(user as *const Live), std::slice::from_raw_parts_mut(stream as *mut f32, len.max(0) as usize / 4))
    };
    let mut g = live.mix.lock().unwrap_or_else(|e| e.into_inner());
    let (mix, buf, was) = &mut *g;
    buf.resize(out.len(), 0.0);
    live.ctl.apply(mix);
    mix.render(buf);
    live.ctl.hand_over(mix);
    let to = live.ctl.gain();
    for (o, x) in out.iter_mut().zip(at_gain(buf, was.unwrap_or(to), to)) {
        *o = x.clamp(-1.0, 1.0);
    }
    *was = Some(to);
    // (the displays show the music as made, whatever the volume)
    live.tap.push(buf, || mix.now());
    live.frames.fetch_add(out.len() as u64 / 2, Ordering::Relaxed);
}

impl Player {
    /// Starts playing the music `genre` (an id: `mix_id`), seeded: through the
    /// sound device, else pacat. Error if neither plays.
    /// (`from`: the song to begin on, from its start, instead; `volume`: how
    /// loud, as `gain` takes it.)
    pub fn start(genre: usize, seed: u64, opts: Opts, from: Option<SongId>, volume: u32) -> Result<Player, String> {
        let p = Player::device(genre, seed, opts, from, volume).or_else(|e| {
            eprintln!("musicbox: music through pacat ({e})");
            Player::spawn(
                &["pacat", "--raw", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=200"],
                genre,
                seed,
                opts,
                from,
                volume,
            )
        })?;
        Ok(p)
    }

    /// Plays through SDL's default output, made in its callback (4096 frames,
    /// 85 ms, at a time). With PulseAudio's (PipeWire's) server SDL runs the
    /// callback on a real-time thread (round robin, priority 20 here).
    fn device(genre: usize, seed: u64, opts: Opts, from: Option<SongId>, volume: u32) -> Result<Player, String> {
        let genre = canon(genre);
        let ctl = Controls::new(genre, opts, from, volume);
        let frames = Arc::new(AtomicU64::new(0));
        // the callback's buffer ahead of the one playing, about
        let tap = Arc::new(Tap::new(RATE, 2 * 4096));
        let live = Box::new(Live {
            mix: std::sync::Mutex::new((Mix::with(genre, seed, opts), Vec::new(), None)),
            ctl: ctl.clone(),
            frames: frames.clone(),
            tap: tap.clone(),
        });
        // SAFETY: the Live is boxed (it never moves) and dropped only after the device
        let out =
            unsafe { crate::sdl::AudioOut::open(RATE, 4096, fill, &*live as *const Live as *mut std::ffi::c_void)? };
        eprintln!("musicbox: music through {}", out.driver());
        Ok(Player {
            ctl,
            exports: Mutex::default(),
            news: Arc::default(),
            stop: Arc::new(AtomicBool::new(false)),
            frames,
            child: None,
            thread: None,
            device: Some((out, live)),
            tap,
        })
    }

    /// The same, writing to `cmd`'s stdin.
    fn spawn(
        cmd: &[&str],
        genre: usize,
        seed: u64,
        opts: Opts,
        from: Option<SongId>,
        volume: u32,
    ) -> Result<Player, String> {
        let mut child = Command::new(cmd[0])
            .args(&cmd[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", cmd[0]))?;
        let mut pipe = child.stdin.take().expect("piped stdin");
        let genre = canon(genre);
        let ctl = Controls::new(genre, opts, from, volume);
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        // pacat's 200 ms, and the chunk being written
        let tap = Arc::new(Tap::new(RATE, RATE as u64 / 5 + CHUNK as u64));
        let (c, st, fr, tp) = (ctl.clone(), stop.clone(), frames.clone(), tap.clone());
        let thread = std::thread::Builder::new().name("music".into()).spawn(move || {
            let mut mix = Mix::with(genre, seed, opts);
            let mut f = vec![0.0f32; 2 * CHUNK];
            let mut bytes = vec![0u8; 4 * CHUNK];
            let mut was = c.gain();
            // blocking writes pace the generator to the sound server
            while !st.load(Ordering::Relaxed) {
                c.apply(&mut mix);
                mix.render(&mut f);
                c.hand_over(&mut mix);
                let to = c.gain();
                for (o, x) in bytes.chunks_exact_mut(2).zip(at_gain(&f, was, to)) {
                    o.copy_from_slice(&to_i16(x).to_le_bytes());
                }
                was = to;
                if pipe.write_all(&bytes).is_err() {
                    break;
                }
                tp.push(&f, || mix.now());
                fr.fetch_add(CHUNK as u64, Ordering::Relaxed);
            }
        });
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("music thread: {e}"));
            }
        };
        let mut p = Player {
            ctl,
            exports: Mutex::default(),
            news: Arc::default(),
            stop,
            frames,
            child: Some(child),
            thread: Some(thread),
            device: None,
            tap,
        };
        // a sound server that is not there shows as the player exiting at once
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(300) {
            if let Some(c) = p.child.as_mut()
                && let Ok(Some(st)) = c.try_wait()
            {
                return Err(format!("{} exited ({st}): no PulseAudio / PipeWire server to play to", cmd[0]));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(p)
    }

    /// Switches the music (to an id: `mix_id`), at the next bar line, or beat
    /// when bars are long, with a crossfade.
    pub fn set_genre(&self, genre: usize) {
        self.ctl.want.store(canon(genre), Ordering::Relaxed);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn genre(&self) -> usize {
        self.ctl.want.load(Ordering::Relaxed)
    }

    /// Skips to a new piece of the same music, as a genre switch does: at the
    /// next bar line, or beat when bars are long, with a crossfade.
    pub fn skip(&self) {
        self.ctl.skip.fetch_add(1, Ordering::Relaxed);
    }

    /// Plays the piece playing again from its start, as a skip goes to a new
    /// one (at once, when stopped).
    pub fn replay(&self) {
        self.ctl.replay.fetch_add(1, Ordering::Relaxed);
    }

    /// Stops (30 ms to silence, the music held where it is) or plays on.
    /// What is asked while stopped begins at once when it plays again.
    pub fn set_playing(&self, on: bool) {
        self.ctl.stopped.store(!on, Ordering::Relaxed);
    }

    pub fn playing(&self) -> bool {
        !self.ctl.stopped.load(Ordering::Relaxed)
    }

    /// How long each piece is to be (seconds; 0: as long as it was written),
    /// the piece playing too: it turns to its outro, or back to a main
    /// section, at its next chance.
    pub fn set_length(&self, secs: f64) {
        self.ctl.length.store(secs.max(0.0).round().to_bits(), Ordering::Relaxed);
    }

    /// How loud it plays (per cent, as `gain` takes it), from the next
    /// buffer, eased in across it.
    pub fn set_dim(&self, dim: u32) {
        self.ctl.dimmed.store(100 - dim.min(100), Ordering::Relaxed);
    }

    /// Whether a song is still being exported.
    pub fn exporting(&self) -> bool {
        self.exports.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|t| !t.is_finished())
    }

    pub fn set_volume(&self, volume: u32) {
        self.ctl.volume.store(volume.min(100), Ordering::Relaxed);
    }

    /// The listener's reverb and echo, from the next buffer: the music
    /// made the same, heard in another room (and so exported).
    pub fn set_effects(&self, e: Effects) {
        self.ctl.effects.store(e.code(), Ordering::Relaxed);
    }

    /// Plays the song `id` from its start at once (crossfading), as the
    /// history kept it if it was played lately, else made from its id; the
    /// music, length and settings it asks become those asked.
    pub fn go(&self, id: SongId) {
        *self.ctl.go.lock().unwrap_or_else(|e| e.into_inner()) = Some(Go::Song(id));
        self.ctl.want.store(id.music, Ordering::Relaxed);
        self.ctl.length.store(id.length.to_bits(), Ordering::Relaxed);
        self.ctl.opts.store(id.opts.code(), Ordering::Relaxed);
    }

    /// Plays on from `secs` into the song playing (the start of the bar then), at once.
    pub fn seek(&self, secs: f64) {
        *self.ctl.go.lock().unwrap_or_else(|e| e.into_inner()) = Some(Go::Seek(secs));
    }

    /// How the music is to be made: the piece playing made again from its
    /// start the new way (at the next bar line, with a crossfade; at once
    /// when stopped), and every piece after it.
    pub fn set_opts(&self, opts: Opts) {
        self.ctl.opts.store(opts.code(), Ordering::Relaxed);
    }

    /// Saves the piece playing, from its start to its end, as an MP3 in
    /// `dir`, made on a thread of its own (faster than it plays): what
    /// became of it comes from `news`.
    pub fn export(&self, dir: PathBuf) {
        self.ctl.export.fetch_add(1, Ordering::Relaxed);
        let (ctl, news) = (self.ctl.clone(), self.news.clone());
        let say = move |s: String| *news.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        let made = std::thread::Builder::new().name("export".into()).spawn(move || {
            // the piece as it began, handed over after the next buffer
            let t0 = Instant::now();
            let mut e = loop {
                if let Some(e) = ctl.slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    break e;
                }
                if t0.elapsed() > Duration::from_secs(3) {
                    return say("export: the player did not answer".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let length = f64::from_bits(ctl.length.load(Ordering::Relaxed));
            // (another length asked as it played: that song from its start, and
            // an id that says it may differ)
            if e.song.length != length {
                (e.song.length, e.steady) = (length, false);
            }
            let file = song_file(&e.id());
            say(format!("exporting {file}"));
            let path = dir.join(&file);
            let r = std::fs::create_dir_all(&dir)
                .map_err(|err| format!("{}: {err}", dir.display()))
                .and_then(|_| export_piece(*e, length, &path.to_string_lossy()));
            say(match r {
                Ok(secs) => format!("saved {} ({})", path.display(), clock(secs)),
                Err(err) => format!("export failed: {err}"),
            });
        });
        let mut exports = self.exports.lock().unwrap_or_else(|e| e.into_inner());
        exports.retain(|t| !t.is_finished());
        exports.extend(made);
    }

    /// What became of the last export, once.
    pub fn news(&self) -> Option<String> {
        self.news.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// What it plays, and what is playing.
    pub fn tap(&self) -> Arc<Tap> {
        self.tap.clone()
    }
}

impl Drop for Player {
    /// Stops the generator, kills and reaps the player (its pipe closing ends a
    /// blocked write), then joins the thread.
    fn drop(&mut self) {
        // the device first (no callback runs after), then what it played from
        if let Some((out, live)) = self.device.take() {
            drop(out);
            drop(live);
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        for t in std::mem::take(&mut *self.exports.lock().unwrap_or_else(|e| e.into_inner())) {
            let _ = t.join();
        }
    }
}

/// How rendered music ends (`--ending`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ending {
    /// where the time runs out
    Cut,
    /// winding down to an ending of its own (`End`), its last bar
    /// `end_tail` before the end, its sounds ringing out (the last
    /// `END_FADE` faded); faded out over the last `FADE_OUT` where it cannot
    /// (too short a time for an outro)
    Natural,
    /// faded out over the last seconds
    Fade,
}

impl Ending {
    pub fn parse(s: &str) -> Option<Ending> {
        match s {
            "cut" => Some(Ending::Cut),
            "natural" => Some(Ending::Natural),
            "fade" => Some(Ending::Fade),
            _ => None,
        }
    }
}

/// What a natural ending leaves after its last bar for the sounds to ring
/// out (seconds): the writer's reverb and releases (measured: ambient's pads
/// and room still -40 dB 9 s on, lo-fi's under -60 dB after 6 s, techno's
/// and synthwave's after 0.5-1.6 s, the rest after 0.2-2.4 s).
fn end_tail(genre: usize) -> f64 {
    match parts(genre).0 {
        AMBIENT => 8.0,
        LOFI => 5.0,
        TECHNO | SYNTHWAVE => 2.5,
        // the gong ageng's ring
        INDONESIAN => 6.0,
        YOGA | ORCHESTRA | WORSHIP => 6.0,
        _ => 3.5,
    }
}

/// A natural ending's last seconds faded, whatever still rings.
const END_FADE: f64 = 1.5;

/// The music's fade-out where it is faded (seconds).
pub const FADE_OUT: f64 = 4.0;

/// Renders `secs` seconds of the music `genre` (an id) with `seed` to a
/// 16-bit stereo 48 kHz WAV (deterministic for a given genre and seed),
/// ending as `ending` says (but for a cut, 0.1 s of silence after: a video's
/// soundtrack not the shorter stream), faded in over `fade_in` seconds. Ok:
/// where a natural ending's last bar ended (seconds), None when it was faded
/// instead (or cut).
#[allow(clippy::too_many_arguments)]
pub fn render_wav(
    genre: usize,
    seed: u64,
    secs: f64,
    path: &str,
    ending: Ending,
    fade_in: f64,
    length: f64,
    opts: Opts,
) -> Result<Option<f64>, String> {
    let pad = if ending == Ending::Cut { 0.0 } else { 0.1 };
    let end = (secs.max(0.0) * RATE as f64).round() as usize;
    let frames = (end as f64 + pad * RATE as f64).round() as usize;
    let bytes = frames * 4;
    let mut data = Vec::with_capacity(44 + bytes);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes as u32).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&RATE.to_le_bytes());
    data.extend_from_slice(&(RATE * 4).to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&(bytes as u32).to_le_bytes());
    let mut mix = Mix::with(genre, seed, opts);
    mix.length = length;
    if ending == Ending::Natural {
        let tail = end_tail(genre);
        // (the last bar as late as a second before the end, or 2.5 s after the
        // mark, if that is nearer it)
        mix.cur.song.end_at((secs - tail).max(0.0) * RATE as f64, (tail - 1.0).clamp(0.5, 2.5) * RATE as f64);
    }
    let mut f = vec![0.0f32; 2 * CHUNK];
    let mut left = frames;
    let mut t = 0usize;
    while left > 0 {
        let n = left.min(CHUNK);
        mix.render(&mut f[..2 * n]);
        for (k, x) in f[..2 * n].iter().enumerate() {
            let g = if fade_in > 0.0 { smooth((t + k / 2) as f64 / (fade_in * RATE as f64)) } else { 1.0 };
            data.extend_from_slice(&to_i16(x * g).to_le_bytes());
        }
        t += n;
        left -= n;
    }
    // the ending: a natural one's last bar, else (or when it could not
    // finish) a fade over the last seconds; anything left at the end a 50 ms one
    let done = mix.cur.song.end.and_then(|e| e.done).map(|d| d / RATE as f64).filter(|&d| d < secs);
    let out = match (ending, done) {
        (Ending::Cut, _) => 0.0,
        (Ending::Natural, Some(d)) => END_FADE.min(secs - d).max(0.05),
        _ => FADE_OUT.min(secs),
    };
    if out > 0.0 {
        let n = (out * RATE as f64) as usize;
        for i in end.saturating_sub(n)..frames {
            let g = if i >= end { 0.0 } else { smooth((end - i) as f64 / n as f64) };
            for c in 0..2 {
                let o = 44 + 4 * i + 2 * c;
                let x = i16::from_le_bytes([data[o], data[o + 1]]) as f32 * g;
                data[o..o + 2].copy_from_slice(&(x.round() as i16).to_le_bytes());
            }
        }
    }
    std::fs::write(path, data).map_err(|e| format!("{path}: {e}"))?;
    Ok(if ending == Ending::Natural { done } else { None })
}

/// The music made on demand, for a host that pulls it a buffer at a time
/// (the browser's worker, web/): what `Player` does with a sound device,
/// without one.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub struct Stream {
    mix: Mix,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
impl Stream {
    pub fn new(genre: usize, seed: u64, opts: Opts) -> Stream {
        Stream { mix: Mix::with(canon(genre), seed, opts) }
    }

    /// The next frames, interleaved stereo at 48 kHz.
    pub fn render(&mut self, out: &mut [f32]) {
        self.mix.render(out);
    }

    /// As `Player`'s.
    pub fn set_genre(&mut self, genre: usize) {
        self.mix.want = canon(genre);
    }

    pub fn skip(&mut self) {
        self.mix.skip += 1;
    }

    pub fn replay(&mut self) {
        self.mix.replay += 1;
    }

    pub fn set_playing(&mut self, on: bool) {
        self.mix.run = on;
        // stopped before anything is made: silent from the start (nothing of
        // the music it began with heard, nor kept)
        if !on && self.mix.cur.t == 0 && self.mix.begun == 0 {
            self.mix.gain = 0.0;
        }
    }

    pub fn set_length(&mut self, secs: f64) {
        self.mix.length = secs.max(0.0).round();
    }

    pub fn go(&mut self, id: SongId) {
        self.mix.go = Some(Go::Song(id));
        (self.mix.want, self.mix.opts, self.mix.length) = (id.music, id.opts, id.length);
    }

    pub fn seek(&mut self, secs: f64) {
        self.mix.go = Some(Go::Seek(secs));
    }

    pub fn set_opts(&mut self, opts: Opts) {
        self.mix.opts = opts;
        // (a song about to be gone to as well: this was asked after it)
        if let Some(Go::Song(id)) = &mut self.mix.go {
            id.opts = opts;
        }
    }

    /// The recordings the music asks for on their way: the synthesiser plays
    /// in their place till they are in (`false`), and the song playing then
    /// goes on where it is on them.
    pub fn stand_in(&mut self, on: bool) {
        self.mix.stand_in(on);
    }

    pub fn set_effects(&mut self, e: Effects) {
        self.mix.effects = e;
    }

    pub fn now(&self) -> Now {
        self.mix.now()
    }
}

/// The song `id` names, on its own, as `--export ID` makes it: a WAV
/// file's bytes, and what its MP3's tag says (made in `year`; the
/// browser's export, whose MP3 its page encodes).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn song_wav(id: &SongId, year: u64, effects: Effects) -> (Vec<u8>, mp3::Tags) {
    let mut e = Engine::played_to(id);
    e.syn.set_effects(effects);
    let tags = song_tags(&e, year);
    let pcm: Vec<i16> = render_piece(e, id.length).into_iter().map(to_i16).collect();
    (wav_bytes(&pcm), tags)
}

/// What the MP3 of the piece `e` is at the start of says of it (made in
/// `year`): its genre, its form, and its id, to make it again.
fn song_tags(e: &Engine, year: u64) -> mp3::Tags {
    let (genre, piece, id) = (e.genre, e.song.log.len(), e.id());
    let (bpm, root, mode, meter) = e.song.log.last().copied().unwrap_or((e.song.bpm, 0, 0, ""));
    let what = name(genre).to_lowercase();
    let key = if parts(genre).0 == INDONESIAN {
        String::new()
    } else {
        format!(", {} {}", KEY_NAMES[root.rem_euclid(12) as usize], MODE_NAMES.get(mode).copied().unwrap_or(""))
    };
    let again = format!("musicbox --export {id} OUT.mp3{}", e.syn.effects().flags());
    mp3::Tags {
        title: format!("{what}, song {piece} ({meter}, {bpm:.0} bpm{key})"),
        artist: "musicbox".into(),
        album: format!("musicbox: {what}"),
        year: year.to_string(),
        comment: format!("song {id}: {again}"),
    }
}

/// A song's file name: its id (as `--export` takes it).
fn song_file(id: &SongId) -> String {
    format!("{id}.mp3")
}

/// The piece `e` is at the start of (a snapshot: its first bar made) on its
/// own, in the length `length` asks (0: its own): from silence to its last
/// bar, then `end_tail` seconds to ring out, the last `END_FADE` of them
/// faded. Interleaved stereo.
fn render_piece(mut e: Engine, length: f64) -> Vec<f32> {
    e.syn.hush();
    e.song.length = length;
    let mut out = Vec::new();
    let mut buf = vec![0.0f32; 2 * CHUNK];
    // a bar at a time, so that the next piece's first is never begun (an
    // hour at most)
    while out.len() < 2 * 3600 * RATE as usize {
        let next_bar = e.pos.ceil() as u64;
        if e.t >= next_bar && e.song.piece_over() {
            break;
        }
        let n = if e.t >= next_bar { 1 } else { ((next_bar - e.t) as usize).min(CHUNK) };
        e.render(&mut buf[..2 * n]);
        out.extend_from_slice(&buf[..2 * n]);
    }
    e.done = true;
    let tail = (end_tail(e.genre) * SR as f64) as usize;
    let end = out.len() / 2 + tail;
    while out.len() / 2 < end {
        let n = (end - out.len() / 2).min(CHUNK);
        e.render(&mut buf[..2 * n]);
        out.extend_from_slice(&buf[..2 * n]);
    }
    let fade = (END_FADE * SR as f64) as usize;
    let frames = out.len() / 2;
    for i in frames.saturating_sub(fade)..frames {
        let g = smooth((frames - i) as f64 / fade as f64);
        out[2 * i] *= g;
        out[2 * i + 1] *= g;
    }
    out
}

/// 16-bit stereo at `RATE` as a WAV file's bytes.
fn wav_bytes(pcm: &[i16]) -> Vec<u8> {
    let bytes = pcm.len() * 2;
    let mut data = Vec::with_capacity(44 + bytes);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes as u32).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&RATE.to_le_bytes());
    data.extend_from_slice(&(RATE * 4).to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&(bytes as u32).to_le_bytes());
    for x in pcm {
        data.extend_from_slice(&x.to_le_bytes());
    }
    data
}

/// Renders the piece `e` begins (see `render_piece`) to `path`: an MP3,
/// tagged, or a WAV when the name ends in .wav. Ok: its length in seconds.
fn export_piece(e: Engine, length: f64, path: &str) -> Result<f64, String> {
    let year = 1970
        + std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 31_556_952);
    let tags = song_tags(&e, year);
    let pcm: Vec<i16> = render_piece(e, length).into_iter().map(to_i16).collect();
    let secs = pcm.len() as f64 / 2.0 / SR as f64;
    let bytes = if path.to_lowercase().ends_with(".wav") { wav_bytes(&pcm) } else { mp3::encode(&pcm, RATE, &tags)? };
    // (whole or not at all, and one there before kept till then)
    let part = format!("{path}.part");
    std::fs::write(&part, bytes).and_then(|_| std::fs::rename(&part, path)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("{path}: {e}")
    })?;
    Ok(secs)
}

/// `--export GENRE OUT.mp3`: the `song`th piece of the music `genre` with
/// `seed`, on its own, to an MP3 (or a WAV); or `--export ID OUT.mp3`, the
/// song with that id (its length and settings as it gives them). Made as
/// it first played: the songs before it in its run played to get there.
pub fn export_cli(args: &[String], seed: u64, song: usize, length: f64, opts: Opts, effects: Effects) {
    let id = args.first().and_then(|a| {
        SongId::parse(a).or_else(|| {
            find(a).map(|g| SongId { music: canon(g), seed, run: 0, song: song.max(1), length, opts, exact: true })
        })
    });
    let (Some(id), Some(path)) = (id, args.get(1)) else {
        eprintln!(
            "musicbox: --export GENRE OUT.mp3 or --export ID OUT.mp3, GENRE one of {} or two (polka+techno)",
            cli_names()
        );
        std::process::exit(2);
    };
    samples::load_now();
    let t0 = Instant::now();
    let mut snap = Engine::played_to(&id);
    snap.syn.set_effects(effects);
    let (bpm, root, mode, meter) = snap.song.log.last().copied().unwrap_or_default();
    match export_piece(snap, id.length, path) {
        Ok(secs) => println!(
            "{path}: {id}: {meter}, {bpm:.0} bpm, {} {}, {}, made in {:.1} s",
            KEY_NAMES[root.rem_euclid(12) as usize],
            MODE_NAMES.get(mode).copied().unwrap_or(""),
            clock(secs),
            t0.elapsed().as_secs_f64()
        ),
        Err(err) => {
            eprintln!("musicbox: {err}");
            std::process::exit(1);
        }
    }
}

/// Songs of each genre `--web-pack` plays, each as long as it was written,
/// to see which recordings it uses; and of each mix, for what it plays
/// that neither of its genres does (an instrument of the drummer's in a part
/// its own music never gives it).
const CENSUS_SONGS: usize = 60;
const CENSUS_MIX_SONGS: usize = 8;

/// The recordings picked in the first `songs` songs of `id` (a genre or a
/// mix) from `seed`.
fn census_of(id: usize, seed: u64, songs: usize) -> Vec<u16> {
    let mut buf = vec![0.0f32; 2 * CHUNK];
    samples::census(true);
    // (a third of them as songs first were, the rest written with more
    // variety, as the page plays them: `Opts::varied`)
    let plain = songs.div_ceil(3);
    for (n, varied) in [(plain, false), (songs - plain, true)] {
        let mut e = Engine::with(id, seed, Opts { varied, ..Opts::default() });
        while n > 0 && e.song.log.len() <= n {
            e.render(&mut buf);
        }
    }
    samples::census(false)
}

/// `--web-pack DIR`: the recordings for the browser (`Bank::web_pack`),
/// with the groups each genre and mix plays, from a census of its songs (on
/// as many threads as there are cores to run them).
pub fn web_pack_cli(dir: &str) {
    if !samples::load_now() {
        eprintln!("musicbox: --web-pack: no recordings to pack");
        std::process::exit(1);
    }
    let bank = samples::bank().expect("loaded");
    let t0 = Instant::now();
    let n = GENRES.len();
    let mut jobs: Vec<(String, usize, u64, usize)> =
        (0..n).map(|g| (name(g).to_lowercase(), g, 0x5EED + g as u64, CENSUS_SONGS)).collect();
    for g in 0..n {
        for d in (0..n).filter(|&d| d != g) {
            let id = mix_id(g, Some(d));
            let label = format!("{}+{}", name(g).to_lowercase(), name(d).to_lowercase());
            jobs.push((label, id, 0x5EED + id as u64, CENSUS_MIX_SONGS));
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let used = std::sync::Mutex::new(vec![(String::new(), Vec::new()); jobs.len()]);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len());
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((label, id, seed, songs)) = jobs.get(k) else { break };
                    let ids = census_of(*id, *seed, *songs);
                    if k < n {
                        eprintln!("{label}: {} instruments in {songs} songs", ids.len());
                    }
                    used.lock().unwrap_or_else(|e| e.into_inner())[k] = (label.clone(), ids);
                }
            });
        }
    });
    let used = used.into_inner().unwrap_or_else(|e| e.into_inner());
    eprintln!("musicbox: the census took {:.0} s on {threads} threads", t0.elapsed().as_secs_f64());
    let r = bank.web_pack(Path::new(dir), &used).and_then(|json| {
        let path = Path::new(dir).join("pack.json");
        std::fs::write(&path, json).map_err(|e| format!("{}: {e}", path.display()))?;
        samples::copy_licences(Path::new(dir)).map(|n| eprintln!("musicbox: {n} licence and source files copied"))
    });
    match r {
        Ok(()) => eprintln!("musicbox: packed into {dir} in {:.0} s", t0.elapsed().as_secs_f64()),
        Err(e) => {
            eprintln!("musicbox: --web-pack: {e}");
            std::process::exit(1);
        }
    }
}

/// A smoothstep from 0 (at 0) to 1 (at 1).
pub fn smooth(x: f64) -> f32 {
    let x = x.clamp(0.0, 1.0);
    (x * x * (3.0 - 2.0 * x)) as f32
}

/// The pieces (start in seconds, tempo, tonic, mode) the first `secs` of a
/// genre and seed hold: the composer run alone, without the sound.
fn pieces(genre: usize, seed: u64, secs: f64, length: f64, opts: Opts) -> Vec<(f64, f64, i32, usize, &'static str)> {
    samples::hidden(opts.synth(), opts.nets(), || {
        let mut e = Engine::with(genre, seed, opts);
        e.song.length = length;
        let mut ev = Vec::new();
        let mut starts = vec![0.0];
        while e.pos < secs * SR as f64 {
            let n = e.song.log.len();
            let at = e.pos;
            e.pos += e.song.bar(&mut e.syn, e.pos, &mut ev);
            if e.song.log.len() > n {
                starts.push(at / SR as f64);
            }
            ev.clear();
        }
        starts.iter().zip(&e.song.log).map(|(&t, &(bpm, k, m, meter))| (t, bpm, k, m, meter)).collect()
    })
}

/// What the composer wrote in a stretch of music, to compare versions by:
/// chord changes and distinct chords a minute, notes and drum hits a second,
/// and how alike bars 4 and 8 apart are (the mean Jaccard index of their
/// events, as (16th, instrument, pitch or drum); all events, then notes alone).
struct Stats {
    changes_per_min: f64,
    distinct_per_min: f64,
    notes_per_s: f64,
    hits_per_s: f64,
    sim: [f64; 4],
}

fn stats(genre: usize, seed: u64, secs: f64, length: f64, opts: Opts) -> Stats {
    samples::hidden(opts.synth(), opts.nets(), || {
        let mut e = Engine::with(genre, seed, opts);
        e.song.length = length;
        let mut ev = Vec::new();
        // per bar: piece, start (s), all events, notes alone
        let mut bars: Vec<(usize, f64, Vec<u32>, Vec<u32>)> = Vec::new();
        let mut chords: Vec<(f64, u16)> = Vec::new();
        let (mut notes, mut hits) = (0usize, 0usize);
        while e.pos < secs * SR as f64 {
            let t0 = e.pos;
            let len = e.song.bar(&mut e.syn, t0, &mut ev);
            let step = e.song.step_len();
            let (mut all, mut pitched) = (Vec::new(), Vec::new());
            for &(t, x) in &ev {
                let st = ((t as f64 - t0) / step).round().max(0.0) as u32;
                match x {
                    Ev::Note { ch, note, .. } => {
                        let k = st << 16 | (ch as u32) << 8 | note as u32;
                        all.push(k);
                        pitched.push(k);
                        notes += 1;
                    }
                    Ev::Hit { ch, kind, .. } => {
                        all.push(st << 16 | (ch as u32 + 100) << 8 | kind as u32);
                        hits += 1;
                    }
                    Ev::Riser { .. } => {}
                }
            }
            for v in [&mut all, &mut pitched] {
                v.sort_unstable();
                v.dedup();
            }
            for m in e.song.bar_chords() {
                chords.push((t0 / SR as f64, m));
            }
            bars.push((e.song.log.len(), t0 / SR as f64, all, pitched));
            e.pos += len;
            ev.clear();
        }
        let jaccard = |a: &[u32], b: &[u32]| {
            let common = a.iter().filter(|x| b.binary_search(x).is_ok()).count();
            common as f64 / (a.len() + b.len() - common).max(1) as f64
        };
        let sim = |lag: usize, notes_only: bool| {
            let v: Vec<f64> = (0..bars.len().saturating_sub(lag))
                .filter(|&i| bars[i].0 == bars[i + lag].0)
                .map(|i| if notes_only { (&bars[i].3, &bars[i + lag].3) } else { (&bars[i].2, &bars[i + lag].2) })
                .filter(|(a, b)| !a.is_empty() || !b.is_empty())
                .map(|(a, b)| jaccard(a, b))
                .collect();
            v.iter().sum::<f64>() / v.len().max(1) as f64
        };
        let minutes = secs / 60.0;
        let changes = chords.windows(2).filter(|w| w[0].1 != w[1].1).count();
        let full = (secs / 60.0).floor().max(1.0) as usize;
        let distinct: usize = (0..full)
            .map(|m| {
                let mut v: Vec<u16> = chords
                    .iter()
                    .filter(|c| c.0 >= m as f64 * 60.0 && c.0 < (m + 1) as f64 * 60.0)
                    .map(|c| c.1)
                    .collect();
                v.sort_unstable();
                v.dedup();
                v.len()
            })
            .sum();
        Stats {
            changes_per_min: changes as f64 / minutes,
            distinct_per_min: distinct as f64 / full as f64,
            notes_per_s: notes as f64 / secs,
            hits_per_s: hits as f64 / secs,
            sim: [sim(4, false), sim(8, false), sim(4, true), sim(8, true)],
        }
    })
}

/// `--musicwav GENRE SECONDS OUT.wav`: renders and says how long it took
/// (ending as `ending` says, faded in over `fade_in` seconds).
pub fn cli(args: &[String], seed: u64, ending: Ending, fade_in: f64, length: f64, opts: Opts) {
    let genre = args.first().and_then(|g| find(g));
    let secs = args.get(1).and_then(|s| s.parse::<f64>().ok());
    let (Some(genre), Some(secs), Some(path)) = (genre, secs, args.get(2)) else {
        eprintln!(
            "musicbox: --musicwav GENRE SECONDS OUT.wav, GENRE one of {} or two (POLKA+TECHNO: the first's music, the second's drums)",
            GENRES.join(", ")
        );
        std::process::exit(2);
    };
    // the recorded instruments before the first note: a seed's music the same every time
    samples::load_now();
    let t0 = Instant::now();
    let done = match render_wav(genre, seed, secs, path, ending, fade_in, length, opts) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("musicbox: {e}");
            std::process::exit(1);
        }
    };
    let took = t0.elapsed().as_secs_f64();
    match (ending, done) {
        (Ending::Natural, Some(d)) => println!("{path}: the music ends at {d:.1} s, ringing out to {secs:.1} s"),
        (Ending::Natural, None) => {
            println!("{path}: too short a time for an ending of its own: faded out over the last {FADE_OUT} s")
        }
        _ => {}
    }
    let pieces = pieces(genre, seed, secs, length, opts);
    let p: Vec<String> = pieces
        .iter()
        .map(|&(t, bpm, k, m, meter)| {
            format!("{t:.0} s: {bpm:.1} bpm {meter} {} {}", KEY_NAMES[k as usize % 12], MODE_NAMES[m])
        })
        .collect();
    println!(
        "{path}: {secs:.1} s of {} (seed {seed}) in {took:.2} s, {:.0}x real time; pieces: {}",
        name(genre),
        secs / took.max(1e-9),
        p.join(", ")
    );
    let st = stats(genre, seed, secs, length, opts);
    println!(
        "  composition: {:.1} chord changes and {:.1} distinct chords a minute, {:.1} notes and {:.1} drum hits a second; \
         bars 4 / 8 apart alike {:.2} / {:.2} (notes alone {:.2} / {:.2})",
        st.changes_per_min,
        st.distinct_per_min,
        st.notes_per_s,
        st.hits_per_s,
        st.sim[0],
        st.sim[1],
        st.sim[2],
        st.sim[3]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(genre: usize, seed: u64, secs: f32) -> Vec<f32> {
        let mut m = Mix::new(genre, seed);
        let mut v = vec![0.0; 2 * (secs * SR) as usize];
        m.render(&mut v);
        v
    }

    /// Every piece's plan ends on an outro (where an ending jumps to), every
    /// genre's and every mix's.
    /// Each piece's length (seconds) in the first `secs` of the music, the
    /// composer run alone, asked for `length`.
    fn piece_lengths(genre: usize, seed: u64, secs: f64, length: f64) -> Vec<f64> {
        let p = pieces(genre, seed, secs, length, Opts::default());
        p.windows(2).map(|w| w[1].0 - w[0].0).collect()
    }

    const SYNTH: Opts = Opts { tuned: false, net_tunes: false, voices: Voices::Synth, varied: false };

    /// The mix played on for `secs`.
    fn play(m: &mut Mix, secs: f64) {
        let mut buf = vec![0.0f32; 2 * CHUNK];
        for _ in 0..(secs * RATE as f64 / CHUNK as f64).ceil() as usize {
            m.render(&mut buf);
        }
    }

    /// The song playing, and its id.
    fn playing(m: &Mix) -> (Engine, SongId) {
        let e = m.next.as_ref().unwrap_or(&m.cur);
        ((**e.snap.as_ref().expect("begun")).clone(), e.id())
    }

    /// A song begun on the synthesiser goes over to its recordings where it
    /// is: the same song at the same time, in every genre, its bars and key
    /// those the recordings' own have.
    #[test]
    #[ignore = "installs the recorded instruments process-wide: run it alone"]
    fn recordings_that_come_take_a_song_over_in_place() {
        if !samples::load_now() {
            return;
        }
        for g in 0..GENRES.len() {
            for (seed, varied) in [(22, true), (21, false), (26, true)] {
                let opts = Opts { varied, ..Opts::default() };
                let mut m = Mix::with(g, seed, Opts { voices: Voices::Synth, ..opts });
                m.stand_in(true);
                m.opts = opts;
                play(&mut m, 9.0);
                let was = m.now();
                let id = was.sid.expect("begun");
                assert_eq!((id.opts, m.cur.opts.voices), (opts, Voices::Synth), "{}", name(g));
                assert_eq!(m.hist.len(), 1);
                m.stand_in(false);
                // (its next bar line, or its next section's first)
                let mut waited = 0.0;
                while m.cur.opts != opts {
                    let before = m.now().elapsed;
                    play(&mut m, 0.05);
                    waited += 0.05;
                    let gone = m.now().elapsed - before;
                    assert_eq!((m.now().sid, m.now().opts), (Some(id), opts), "{}", name(g));
                    assert!((0.0..0.2).contains(&gone), "{}: {gone} s in a moment", name(g));
                    assert!(waited < 60.0, "{}: never", name(g));
                }
                let now = m.now();
                assert_eq!(
                    (now.sid, now.piece, now.key, now.mode),
                    (Some(id), was.piece, was.key, was.mode),
                    "{}",
                    name(g)
                );
                assert!((now.bpm - was.bpm).abs() < 1e-6, "{}", name(g));
                assert_eq!((m.hist.len(), m.hist[0].0), (1, id));
                assert_eq!(m.hist[0].1.as_ref().expect("kept").opts, opts, "{}", name(g));
                // the same music: its section and its bar in it; and its
                // chords, or a section's start
                let voiced =
                    |v: Voices| Engine::at(&SongId { opts: Opts { voices: v, ..opts }, ..id }).seek(now.elapsed);
                let (a, b) = (voiced(Voices::Synth).expect("begun"), voiced(Voices::Recorded).expect("begun"));
                assert_eq!((a.song.sec, a.song.sec_bar), (b.song.sec, b.song.sec_bar), "{}", name(g));
                let first = m.cur.song.sec_bar <= 1;
                assert!(first || a.song.bar_chords() == b.song.bar_chords(), "{}", name(g));
                // where the song has its bars, made on its recordings
                let own = Engine::at(&id).seek(now.elapsed).expect("begun");
                let (at, len) = m.cur.cur;
                assert!(
                    (at - own.cur.0).abs() < 2.0 && (len - own.cur.1).abs() < 2.0,
                    "{}: {at} {:?}",
                    name(g),
                    own.cur
                );
            }
        }
    }

    /// A skip while a piece waits for the bar line it goes over at does not
    /// wait for it, and a new length has it weighed again; the piece made the
    /// other way is made once, not at every bar.
    #[test]
    fn what_is_asked_meanwhile_does_not_wait_to_go_over() {
        let waiting = |g: usize| {
            let mut m = Mix::with(g, 22, SYNTH);
            m.stand_in(true);
            m.opts = SYNTH;
            play(&mut m, 9.0);
            // (another way of making it, with no recordings to hand)
            (m.opts, m.placed, m.standing) = (Opts { voices: Voices::Net, ..SYNTH }, true, false);
            m.weighed.0 = -1.0;
            while !m.over {
                play(&mut m, 0.01);
                assert!(m.now().elapsed < 60.0, "never");
            }
            m
        };
        let mut m = waiting(CELTIC);
        let bar = m.at.expect("a bar line");
        m.skip += 1;
        m.render(&mut [0.0; 2 * BLOCK]);
        assert!(!m.over && (m.next.is_some() || m.at.is_some_and(|a| a < bar + BLOCK as u64)), "{:?} {bar}", m.at);
        let mut m = waiting(CELTIC);
        let made = m.remade.as_ref().map(|r| r.0);
        m.length = 90.0;
        m.render(&mut [0.0; 2 * BLOCK]);
        m.remade();
        assert_ne!(m.remade.as_ref().map(|r| r.0), made);
        assert_eq!(m.remade().song.length, 90.0);
    }

    /// A song to go to made another way before it is gone to: the way asked
    /// last (a page whose recordings will not load asks the two together).
    #[test]
    fn a_setting_after_a_song_is_the_settings_song() {
        let mut s = Stream::new(SKA, 5, SYNTH);
        s.go(SongId { music: POLKA, seed: 3, run: 0, song: 1, length: 0.0, opts: Opts::default(), exact: true });
        s.set_opts(SYNTH);
        s.render(&mut vec![0.0; 2 * CHUNK]);
        assert_eq!(s.now().sid.map(|i| (i.music, i.opts)), Some((POLKA, SYNTH)));
    }

    /// While its recordings are on their way, a song asked for, a skip or a
    /// setting changed is played at once on the synthesiser, under the ids
    /// they have on them; stopped, nothing sounds when they come.
    #[test]
    fn a_stand_in_does_as_asked() {
        let opts = Opts::default();
        let mut m = Mix::with(SKA, 5, Opts { voices: Voices::Synth, ..opts });
        m.stand_in(true);
        m.opts = opts;
        play(&mut m, 1.0);
        m.skip += 1;
        play(&mut m, 5.0);
        let id = m.now().sid.expect("begun");
        assert_eq!((id.run, id.opts), (1, opts));
        m.go = Some(Go::Song(SongId { music: POLKA, seed: 3, run: 0, song: 1, length: 0.0, opts, exact: true }));
        play(&mut m, 3.0);
        assert_eq!(m.now().sid.map(|i| (i.music, i.opts)), Some((POLKA, opts)));
        assert_eq!(m.cur.opts.voices, Voices::Synth);
        m.run = false;
        play(&mut m, 0.5);
        let at = m.now().elapsed;
        m.stand_in(false);
        let mut buf = vec![1.0; 2 * CHUNK];
        m.render(&mut buf);
        assert!(buf.iter().all(|&x| x == 0.0));
        assert_eq!(m.cur.opts, opts);
        let there = m.now().elapsed;
        assert!(there <= at + 0.02 && there > at - 3.0, "{there} for {at}");
    }

    #[test]
    fn a_song_id_reads_back_as_written() {
        for music in (0..IDS).filter(|&m| canon(m) == m) {
            for length in [0.0, 90.0, 3600.0] {
                for code in 0..12 {
                    for exact in [true, false] {
                        let opts = Opts::from_code(code);
                        let id =
                            SongId { music, seed: 4_000_000_000 + music as u64, run: 7, song: 3, length, opts, exact };
                        let s = id.to_string();
                        assert_eq!(SongId::parse(&s), Some(id), "{s}");
                        assert_eq!(SongId::parse(&s.to_uppercase()), Some(id), "{s}");
                    }
                }
            }
        }
        assert_eq!(SongId::parse("lo-fi.2817.0.3").map(|i| i.music), Some(3));
        assert_eq!(SongId::parse("polka+techno.1.2.1").map(|i| i.music), Some(mix_id(POLKA, Some(TECHNO))));
        for bad in ["", "ska", "ska.1.0", "ska.1.0.0", "nope.1.0.1", "ska.1.0.1.x", "ska.1.0.1.-5s", "ska.x.0.1"] {
            assert_eq!(SongId::parse(bad), None, "{bad}");
        }
    }

    /// A song made again from its id is the song as it played, to the byte:
    /// the first of the music, the next song of the same run, after a skip,
    /// after a genre change, and made another way (again from its start).
    /// The notes the song `id` is written as (when, on what, which and how
    /// long; not how loud nor the sound itself), as one number.
    fn written(id: &str) -> u64 {
        let id = SongId::parse(id).expect("an id");
        let mut e = Engine::at(&id);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |x: u64| {
            for b in x.to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        };
        let mut bars = 0;
        loop {
            e.ev.sort_by_key(|x| x.0);
            for (t, ev) in &e.ev {
                match *ev {
                    Ev::Hit { ch, kind, .. } => [*t, 1, ch as u64, kind as u64].map(&mut add),
                    Ev::Note { ch, note, len, .. } => {
                        [*t, 2, ch as u64, ((note * 100.0).round() as i64 as u64) << 20 | (len * 100.0).round() as u64]
                            .map(&mut add)
                    }
                    Ev::Riser { .. } => [*t, 3, 0, 0].map(&mut add),
                };
            }
            bars += 1;
            if e.song.piece_over() || bars > 400 {
                return h;
            }
            let start = e.pos;
            e.ev.clear();
            let (o, song, syn, ev) = (e.opts, &mut e.song, &mut e.syn, &mut e.ev);
            let len = samples::hidden(o.synth(), o.nets(), || song.bar(syn, start, ev));
            e.pos += len;
        }
    }

    /// The songs whose notes are pinned: each genre with less variety and
    /// with more, mixes, a run's second song, a length asked, the optimiser's
    /// settings and the network's tunes.
    fn pinned() -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for g in GENRES.iter().map(|g| g.to_lowercase()) {
            v.push(format!("{g}.7.0.1.s"));
            v.push(format!("{g}.7.0.1.sv"));
        }
        for id in
            ["celtic+ska.3.0.1", "rock+techno.3.0.1", "ambient+90s.3.0.1", "gamelan+rock.3.0.1", "praise+polka.3.0.1"]
        {
            v.push(format!("{id}.s"));
            v.push(format!("{id}.sv"));
        }
        for id in [
            "ska.11.1.2.s",
            "70s.11.0.2.s",
            "2010s.11.0.2.sv",
            "western.5.0.1.90s.s",
            "80s.5.0.1.90s.sv",
            "ska.5.0.1.os",
        ] {
            v.push(id.into());
        }
        v
    }

    #[test]
    #[ignore = "prints the notes' numbers, for the table of the test below"]
    fn print_the_pins() {
        for id in pinned() {
            println!("PIN {id} {:016x}", written(&id));
        }
    }

    /// An id makes the music it always did. A row that fails is a song someone
    /// kept, or sent, now playing something else: mend the composer, not the
    /// row. (New ones are added, `print_the_pins`; none is ever changed. Those
    /// without a v are as in the versions from before there was any.)
    #[test]
    fn ids_make_the_music_they_did() {
        let changed: Vec<&str> = PINS.iter().filter(|(id, h)| written(id) != *h).map(|x| x.0).collect();
        assert!(changed.is_empty(), "these play other notes now: {changed:?}");
        assert!(pinned().iter().all(|id| PINS.iter().any(|p| p.0 == id)), "a song with no row");
    }

    #[rustfmt::skip]
    const PINS: &[(&str, u64)] = &[
        ("ambient.7.0.1.s", 0x92e5d74ccef88f39),
        ("ambient.7.0.1.sv", 0xce9c534dc35accbc),
        ("techno.7.0.1.s", 0xed73a4d346a3d0f5),
        ("techno.7.0.1.sv", 0x984d07d73fd3febf),
        ("synthwave.7.0.1.s", 0x5a04a1c790bbaf40),
        ("synthwave.7.0.1.sv", 0x698e305dccee7f27),
        ("lo-fi.7.0.1.s", 0x19a0e2b5f16091eb),
        ("lo-fi.7.0.1.sv", 0x9134f0ec4d18a820),
        ("polka.7.0.1.s", 0xff1103b5d6a9ab45),
        ("polka.7.0.1.sv", 0xc9593ddf1e35f42d),
        ("tavern.7.0.1.s", 0x1fa4a5de77da1a5b),
        ("tavern.7.0.1.sv", 0x29c4def98962e1ba),
        ("ska.7.0.1.s", 0x476e360f015e06c0),
        ("ska.7.0.1.sv", 0x78a612d322627f72),
        ("mariachi.7.0.1.s", 0x6a73cb2d4f7782cc),
        ("mariachi.7.0.1.sv", 0xa76a922c5cb5159d),
        ("gamelan.7.0.1.s", 0x70f9f928c1acea3d),
        ("gamelan.7.0.1.sv", 0x5c7dcdbc3be082d9),
        ("starconflict.7.0.1.s", 0x7548a1bf0100f37a),
        ("starconflict.7.0.1.sv", 0x56e96bbb2f54fd2c),
        ("celtic.7.0.1.s", 0x44b34eef09a24058),
        ("celtic.7.0.1.sv", 0x54fe8f4be86478f0),
        ("western.7.0.1.s", 0x1c1e30c576f8a5c4),
        ("western.7.0.1.sv", 0x14eff962873b459b),
        ("classical.7.0.1.s", 0xa708e0dc666ff947),
        ("classical.7.0.1.sv", 0x41943be98b42ac7a),
        ("orchestra.7.0.1.s", 0xd75144acd11a7712),
        ("orchestra.7.0.1.sv", 0x23385c60ea7fe0c1),
        ("rock.7.0.1.s", 0xfbb0e0f5cccb4f4c),
        ("rock.7.0.1.sv", 0xdec068f9a372e5e6),
        ("60s.7.0.1.s", 0xd06c15e2c74c73c7),
        ("60s.7.0.1.sv", 0xdca7a58f830b73c5),
        ("70s.7.0.1.s", 0xb52d1206b4a7c86d),
        ("70s.7.0.1.sv", 0x322a7b2ba5c24a4d),
        ("80s.7.0.1.s", 0xe87d45826ce626cd),
        ("80s.7.0.1.sv", 0x1cfa9fc36ddec20f),
        ("90s.7.0.1.s", 0xf8c29def8a1f54a1),
        ("90s.7.0.1.sv", 0x46e813937636b626),
        ("2000s.7.0.1.s", 0x54aa5b850edbc727),
        ("2000s.7.0.1.sv", 0x66b40e74b0928346),
        ("2010s.7.0.1.s", 0x92557aaf4fa2ee01),
        ("2010s.7.0.1.sv", 0x5eaf1fe50003e660),
        ("2020s.7.0.1.s", 0x13ebd627f862defc),
        ("2020s.7.0.1.sv", 0xa18167ae2fefe749),
        ("kenyan.7.0.1.s", 0x4c33714f6abe4b95),
        ("kenyan.7.0.1.sv", 0x9f5af8b8782d08b3),
        ("yoga.7.0.1.s", 0x3c5563690fb56e40),
        ("yoga.7.0.1.sv", 0x8c016078ff0dd42e),
        ("elevator.7.0.1.s", 0x41515217686df292),
        ("elevator.7.0.1.sv", 0x9b0d156b1980d2c0),
        ("corporate.7.0.1.s", 0xb344b892c4dce2d9),
        ("corporate.7.0.1.sv", 0x5bbe2946213c0d99),
        ("worship.7.0.1.s", 0x217f19aeddc7cb23),
        ("worship.7.0.1.sv", 0x6fd1010f9d459ca7),
        ("praise.7.0.1.s", 0x5ab1fa7de8035701),
        ("praise.7.0.1.sv", 0x8308bd94dae298e2),
        ("celtic+ska.3.0.1.s", 0x1b7805e8265114c1),
        ("celtic+ska.3.0.1.sv", 0xe4a9daee8f58e792),
        ("rock+techno.3.0.1.s", 0xb50d00c7cbc25fed),
        ("rock+techno.3.0.1.sv", 0xc7697f3a723ae156),
        ("ambient+90s.3.0.1.s", 0x26cfdc9fbd711fef),
        ("ambient+90s.3.0.1.sv", 0x06d4c56be14a26a5),
        ("gamelan+rock.3.0.1.s", 0x817129409e5bd2e6),
        ("gamelan+rock.3.0.1.sv", 0x1a9698fdb4fd55f7),
        ("praise+polka.3.0.1.s", 0x9d83fd3f3fd03abf),
        ("praise+polka.3.0.1.sv", 0x62e98f3fcf885a71),
        ("ska.11.1.2.s", 0x6ec7681436b60f26),
        ("70s.11.0.2.s", 0x22f25a53a762b44d),
        ("2010s.11.0.2.sv", 0x3e48f43d64ca7cd3),
        ("western.5.0.1.90s.s", 0x3895958b520c3ef5),
        ("80s.5.0.1.90s.sv", 0x87873e6bd8bad5bb),
        ("ska.5.0.1.os", 0xbe0814aa25e75ff5),
    ];

    #[test]
    fn an_id_asks_for_nothing_endless() {
        assert!(SongId::parse("ska.1.0.10000").is_some());
        assert!(SongId::parse("ska.1.0.4000000000").is_none());
        assert!(SongId::parse("ska.1.0.1.3600s").is_some());
        assert!(SongId::parse("ska.1.0.1.99999999s").is_none());
    }

    #[test]
    fn a_song_comes_back_from_its_id() {
        let check = |m: &Mix| {
            let (live, id) = playing(m);
            assert!(id.exact, "{id}");
            let again = SongId::parse(&id.to_string()).expect("an id");
            let pcm = render_piece(live, id.length);
            assert!(render_piece(Engine::played_to(&again), again.length) == pcm, "{id} played to");
            if id.song == 1 {
                assert!(render_piece(Engine::at(&again), again.length) == pcm, "{id} composed");
            }
            id
        };
        let mut m = Mix::with(TECHNO, 42, SYNTH);
        m.length = 40.0;
        play(&mut m, 3.0);
        assert_eq!(check(&m).to_string(), "techno.42.0.1.40s.s");
        // the run's next song (the first ended at its length)
        play(&mut m, 75.0);
        assert_eq!(check(&m).song, 2);
        m.skip += 1;
        play(&mut m, 6.0);
        assert_eq!((check(&m).run, check(&m).song), (1, 1));
        play(&mut m, 75.0);
        assert_eq!((check(&m).run, check(&m).song), (1, 2));
        m.want = mix_id(CELTIC, Some(SKA));
        play(&mut m, 8.0);
        assert_eq!(check(&m).music, mix_id(CELTIC, Some(SKA)));
        m.opts = Opts { tuned: true, ..SYNTH };
        play(&mut m, 8.0);
        assert!(check(&m).opts.tuned);
        // a length changed as it plays: no longer exact
        m.length = 120.0;
        play(&mut m, 0.5);
        assert!(!playing(&m).1.exact);
    }

    /// How much one genre's songs differ, written as they were and with more
    /// variety: for each genre, over the first song of 40 seeds each way (48
    /// with `MUSICBOX_VARIETY_SONGS`), how many different bars its drums
    /// play, how many different progressions and sets of instruments its
    /// songs have, how far apart their tempos are, and how much of a song is
    /// a bar it has already played. Printed as a table (tab-separated):
    ///
    ///     cargo test --release variety_table -- --ignored --nocapture
    ///
    /// With the recordings installed an instrument is its recording, else
    /// its synthesiser patch's shape.
    #[test]
    #[ignore]
    fn variety_table() {
        samples::configure(None, false);
        let sampled = samples::load_now();
        let songs: u64 = std::env::var("MUSICBOX_VARIETY_SONGS").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        let voices = if sampled { Voices::Recorded } else { Voices::Synth };
        let measure = |g: usize, varied: bool| {
            let opts = Opts { varied, voices, ..Opts::default() };
            samples::hidden(opts.synth(), opts.nets(), || {
                let mut drums = std::collections::BTreeSet::new();
                let mut progs = std::collections::BTreeSet::new();
                let mut bands = std::collections::BTreeSet::new();
                let (mut bpms, mut repeats, mut bars_all, mut secs) = (Vec::new(), 0usize, 0usize, 0.0f64);
                for seed in 1..=songs {
                    let mut e = Engine::with(g, seed * 7919, opts);
                    let mut ev = Vec::new();
                    let mut seen: Vec<Vec<u32>> = Vec::new();
                    let mut band = std::collections::BTreeSet::new();
                    bpms.push(e.song.bpm);
                    for p in &e.song.progs {
                        progs.insert(p.iter().map(|h| format!("{h:?}")).collect::<Vec<_>>().join(" "));
                    }
                    let mut bars = 0;
                    while bars < 600 {
                        let t0 = e.pos;
                        let len = e.song.bar(&mut e.syn, t0, &mut ev);
                        if e.song.log.len() > 1 {
                            break;
                        }
                        let step = e.song.step_len();
                        let (mut all, mut hit) = (Vec::new(), Vec::new());
                        for &(t, x) in &ev {
                            let st = ((t as f64 - t0) / step).round().max(0.0) as u32;
                            match x {
                                Ev::Note { ch, note, .. } => {
                                    all.push(st << 16 | (ch as u32) << 8 | note as u32);
                                    let p = e.syn.ch[ch as usize].patch;
                                    let shape = (p.wave as u32) << 8 | (p.unison as u32) << 4 | (p.fm > 0.0) as u32;
                                    band.insert((ch, if p.samp > 0 { p.samp as u32 } else { 1 << 20 | shape }));
                                }
                                Ev::Hit { ch, kind, .. } => {
                                    let k = st << 16 | (ch as u32 + 100) << 8 | kind as u32;
                                    all.push(k);
                                    hit.push(k);
                                    if let Some(d) = e.syn.ch[ch as usize].drums.get(kind as usize) {
                                        band.insert((ch + 100, d.samp as u32));
                                    }
                                }
                                Ev::Riser { .. } => {}
                            }
                        }
                        for v in [&mut all, &mut hit] {
                            v.sort_unstable();
                            v.dedup();
                        }
                        if !hit.is_empty() {
                            drums.insert(hit);
                        }
                        if !all.is_empty() {
                            repeats += seen.contains(&all) as usize;
                            bars_all += 1;
                            seen.push(all);
                        }
                        e.pos += len;
                        secs += len / SR as f64;
                        ev.clear();
                        bars += 1;
                    }
                    bands.insert(band);
                }
                let mean = bpms.iter().sum::<f64>() / bpms.len() as f64;
                let sd = (bpms.iter().map(|b| (b - mean) * (b - mean)).sum::<f64>() / bpms.len() as f64).sqrt();
                (
                    drums.len(),
                    progs.len(),
                    bands.len(),
                    sd,
                    repeats as f64 / bars_all.max(1) as f64,
                    secs / songs as f64,
                )
            })
        };
        println!("genre\tdrum bars\t\tprogressions\t\tbands\t\ttempo sd\t\trepeated bars\t\tseconds a song");
        println!("\tless\tmore\tless\tmore\tless\tmore\tless\tmore\tless\tmore\tless\tmore");
        for g in 0..NG {
            let (a, b) = (measure(g, false), measure(g, true));
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{:.0}%\t{:.0}%\t{:.0}\t{:.0}",
                GENRES[g].to_lowercase(),
                a.0,
                b.0,
                a.1,
                b.1,
                a.2,
                b.2,
                a.3,
                b.3,
                100.0 * a.4,
                100.0 * b.4,
                a.5,
                b.5
            );
        }
    }

    /// Which recordings each genre's songs play, written as they were and
    /// with more variety (40 songs of each, heard as `--web-pack` hears
    /// them): what the variety adds to what a genre's page fetches. Needs
    /// the recordings installed; printed, a genre a line:
    ///
    ///     cargo test --release variety_recordings -- --ignored --nocapture
    #[test]
    #[ignore]
    fn variety_recordings() {
        samples::configure(None, false);
        if !samples::load_now() {
            println!("no recordings installed");
            return;
        }
        let bank = samples::bank().expect("loaded");
        let mut names: std::collections::HashMap<u16, String> = std::collections::HashMap::new();
        for p in samples::GM_PRESETS {
            if let Some(id) = bank.gm(p) {
                names.insert(id, p.to_string());
            }
        }
        for kit in samples::GM_KITS {
            for kit in [kit.to_string(), format!("{kit} (SoundFont)")] {
                for key in 0..128u8 {
                    if let Some(id) = bank.drum(&kit, key) {
                        names.entry(id).or_insert(format!("kit {kit}"));
                    }
                }
            }
        }
        let manifest = std::fs::read_to_string(samples::default_dir().join("manifest.tsv")).unwrap_or_default();
        for line in manifest.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.split('\t');
            if let (Some(inst), Some(art)) = (f.next(), f.next()) {
                for art in [art, "auto"] {
                    if let Some(id) = bank.multi(inst, art) {
                        names.insert(id, format!("{inst} (recorded)"));
                    }
                }
            }
        }
        let heard = |g: usize, varied: bool| {
            let mut buf = vec![0.0f32; 2 * CHUNK];
            samples::census(true);
            for run in 0..4u64 {
                let mut e = Engine::with(g, 0x5EED + g as u64 + 1000 * run, Opts { varied, ..Opts::default() });
                while e.song.log.len() <= 10 {
                    e.render(&mut buf);
                }
            }
            let mut v: Vec<String> =
                samples::census(false).iter().map(|id| names.get(id).cloned().unwrap_or(format!("#{id}"))).collect();
            v.sort();
            v.dedup();
            v
        };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let lines = std::sync::Mutex::new(vec![String::new(); NG]);
        std::thread::scope(|sc| {
            for _ in 0..7 {
                sc.spawn(|| {
                    loop {
                        let g = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if g >= NG {
                            break;
                        }
                        let (plain, more) = (heard(g, false), heard(g, true));
                        let added: Vec<&String> = more.iter().filter(|n| !plain.contains(n)).collect();
                        let gone = plain.iter().filter(|n| !more.contains(n)).count();
                        let line = format!(
                            "{}\t{} as they were, {} with more variety ({} of the first not heard); added: {}",
                            GENRES[g].to_lowercase(),
                            plain.len(),
                            more.len(),
                            gone,
                            if added.is_empty() { "none".to_string() } else { format!("{added:?}") }
                        );
                        lines.lock().unwrap_or_else(|e| e.into_inner())[g] = line;
                    }
                });
            }
        });
        for l in lines.into_inner().unwrap_or_else(|e| e.into_inner()) {
            println!("{l}");
        }
    }

    /// A song written with more variety says so in its id (a v among its
    /// letters), comes back from it byte for byte, and an id without the
    /// letter is as it was.
    #[test]
    fn a_varied_song_comes_back_from_its_id() {
        for (text, varied) in [
            ("rock.41.0.1.v", true),
            ("celtic+ska.2817.0.2.180s.tv", true),
            ("lo-fi.7.3.2.sv", true),
            ("rock.41.0.1", false),
            ("techno.42.0.1.40s.s", false),
            ("celtic+ska.2817.0.2.180s.t", false),
        ] {
            let id = SongId::parse(text).expect("an id");
            assert_eq!((id.opts.varied, id.to_string().as_str()), (varied, text));
        }
        assert!(SongId::parse("ROCK.41.0.1.V").expect("any case").opts.varied);
        let more = Opts { varied: true, ..SYNTH };
        for genre in [ROCK, EIGHTIES, mix_id(SKA, Some(SEVENTIES)), mix_id(CORPORATE, Some(TECHNO)), TECHNO, WESTERN] {
            let mut m = Mix::with(genre, 42, more);
            m.length = 30.0;
            play(&mut m, 3.0);
            for song in 1..=2 {
                let (live, id) = playing(&m);
                assert!(id.exact && id.opts.varied && id.to_string().ends_with('v'), "{id}");
                assert!(id.song >= song, "{id}");
                let again = SongId::parse(&id.to_string()).expect("an id");
                let pcm = render_piece(live, id.length);
                assert!(render_piece(Engine::played_to(&again), again.length) == pcm, "{id} played to");
                // and it is not the song the id without the letter names
                let plain = SongId { opts: SYNTH, ..again };
                if is_styled(parts(genre).0) {
                    assert!(render_piece(Engine::played_to(&plain), plain.length) != pcm, "{id} as {plain}");
                }
                play(&mut m, 60.0);
            }
        }
    }

    #[test]
    fn a_song_plays_on_from_the_point_sought() {
        let mut m = Mix::with(TECHNO, 9, SYNTH);
        play(&mut m, 5.0);
        let id = playing(&m).1;
        m.go = Some(Go::Seek(40.0));
        play(&mut m, 0.1);
        let n = m.now();
        // the start of the bar then (two seconds at most before it)
        assert!(n.elapsed > 37.0 && n.elapsed < 41.0, "{}", n.elapsed);
        assert_eq!(n.sid, Some(id));
        m.go = Some(Go::Seek(0.0));
        play(&mut m, 0.5);
        assert!(m.now().elapsed < 0.6, "{}", m.now().elapsed);
        // past the end: its last bar
        m.go = Some(Go::Seek(1e6));
        play(&mut m, 0.1);
        let n = m.now();
        assert!(n.elapsed > n.planned - 5.0 && n.elapsed < n.planned, "{} of {}", n.elapsed, n.planned);
        assert_eq!(n.sid, Some(id));
    }

    /// A mix asked for a song before it plays anything begins on it: its
    /// first sample the song's, no crossfade from the music it was made with.
    #[test]
    fn a_mix_begins_on_the_song_asked() {
        let id = SongId::parse("celtic.8.3.2.s").expect("an id");
        let mut m = Mix::with(TECHNO, 1, SYNTH);
        m.go = Some(Go::Song(id));
        let mut a = vec![0.0f32; 2 * CHUNK];
        m.render(&mut a);
        assert!(m.next.is_none());
        assert_eq!(m.now().sid, Some(id));
        assert_eq!((m.now().piece, m.now().back), (2, None));
        // (in a mix, as it renders: its blocks as the mix makes them)
        let mut o = Mix::with(id.music, 0, id.opts);
        o.cur = Engine::at(&id);
        let mut b = vec![0.0f32; 2 * CHUNK];
        o.render(&mut b);
        assert!(a == b);
    }

    #[test]
    fn back_and_forward_go_through_the_songs_played() {
        let mut m = Mix::with(POLKA, 3, SYNTH);
        let mut ids = Vec::new();
        for _ in 0..3 {
            play(&mut m, 4.0);
            ids.push(playing(&m).1);
            m.skip += 1;
        }
        play(&mut m, 4.0);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let d = playing(&m).1;
        let to = |m: &mut Mix, id: SongId| {
            m.go = Some(Go::Song(id));
            play(m, 2.0);
            let n = m.now();
            assert_eq!(n.sid, Some(id));
            (n.back, n.fwd)
        };
        assert_eq!(m.now().back, Some(c));
        assert_eq!(to(&mut m, c), (Some(b), Some(d)));
        assert_eq!(to(&mut m, b), (Some(a), Some(c)));
        assert_eq!(to(&mut m, a), (None, Some(b)));
        // as the history kept it: the song as it began
        let (kept, _) = playing(&m);
        assert!(render_piece(kept, 0.0) == render_piece(Engine::played_to(&a), 0.0));
        // a skip from it is the song that followed it
        m.skip += 1;
        play(&mut m, 4.0);
        assert_eq!((m.now().sid, m.now().back, m.now().fwd), (Some(b), Some(a), Some(c)));
        // another genre from it: a new song, those after forgotten
        to(&mut m, a);
        m.want = TECHNO;
        play(&mut m, 6.0);
        let n = m.now();
        assert_eq!((n.back, n.fwd), (Some(a), None));
        assert_eq!(n.sid.map(|i| (i.music, i.run)), Some((TECHNO, 1)));
    }

    #[test]
    #[ignore = "a survey: cargo test --release forms_survey -- --ignored --nocapture"]
    fn forms_survey() {
        for g in [CELTIC, TAVERN, POLKA, MARIACHI, SKA] {
            let mut forms: std::collections::BTreeMap<String, usize> = Default::default();
            let mut keys: std::collections::BTreeMap<String, usize> = Default::default();
            let mut bpm: Vec<f64> = Vec::new();
            for seed in 1..300 {
                for (_, b, k, m, meter) in pieces(g, seed, 400.0, 0.0, Opts::default()) {
                    *forms.entry(meter.to_string()).or_default() += 1;
                    *keys.entry(format!("{} {}", KEY_NAMES[k.rem_euclid(12) as usize], MODE_NAMES[m])).or_default() +=
                        1;
                    bpm.push(b);
                }
            }
            let n = bpm.len() as f64;
            let top = |m: &std::collections::BTreeMap<String, usize>| {
                let mut v: Vec<_> = m.iter().collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                v.iter()
                    .take(16)
                    .map(|(k, c)| format!("{k} {:.1}%", 100.0 * **c as f64 / n))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            bpm.sort_by(f64::total_cmp);
            println!(
                "{}: {} pieces; tempo {:.0}/{:.0}/{:.0}",
                GENRES[g],
                n,
                bpm[bpm.len() / 10],
                bpm[bpm.len() / 2],
                bpm[bpm.len() * 9 / 10]
            );
            println!("  forms: {}", top(&forms));
            println!("  keys: {}", top(&keys));
        }
    }

    #[test]
    #[ignore = "a survey: cargo test --release lengths_survey -- --ignored --nocapture"]
    fn lengths_survey() {
        for g in 0..NG {
            for len in [0.0, 45.0, 90.0, 180.0, 400.0] {
                let v: Vec<String> = piece_lengths(g, 7, 1500.0, len).iter().map(|d| format!("{d:.0}")).collect();
                println!("{:12} {len:4}: {}", GENRES[g], v.join(" "));
            }
        }
    }

    #[test]
    fn songs_keep_the_length_asked() {
        for g in 0..NG {
            for len in [90.0, 180.0, 400.0] {
                let v = piece_lengths(g, 7, 1300.0, len);
                assert!(v.len() >= 2, "{} {len}: {v:?}", GENRES[g]);
                for d in &v {
                    assert!((d - len).abs() <= 10.0, "{} asked {len} s: pieces of {v:?}", GENRES[g]);
                }
            }
            // shorter than a piece can be: its intro, four bars and its outro
            for d in piece_lengths(g, 7, 600.0, 30.0) {
                assert!(d < 75.0, "{} asked 30 s: a piece of {d}", GENRES[g]);
            }
        }
    }

    /// Renders `secs` of an engine, from where it is.
    fn run(e: &mut Engine, secs: f64) -> Vec<f32> {
        let mut out = vec![0.0f32; 2 * (secs * SR as f64) as usize];
        for c in out.chunks_mut(2 * CHUNK) {
            e.render(c);
        }
        out
    }

    #[test]
    fn a_replay_plays_the_piece_again() {
        for (g, seed) in [(TECHNO, 5), (CELTIC, 2), (mix_id(POLKA, Some(SKA)), 4)] {
            let mut e = Engine::new(g, seed);
            e.song.length = 45.0;
            // the stream from the start, a chunk at a time, into the second piece
            let mut heard = Vec::new();
            let mut buf = vec![0.0f32; 2 * CHUNK];
            let mut more = 600;
            while e.song.log.len() < 2 || more > 0 {
                more -= (e.song.log.len() >= 2) as i32;
                e.render(&mut buf);
                heard.extend_from_slice(&buf);
            }
            let snap = e.snap.as_ref().expect("a snapshot");
            assert_eq!(snap.song.log.len(), 2, "the second piece's");
            let at = 2 * snap.t as usize;
            let mut again = e.replay().expect("a replay");
            // in the chunks the stream was made in (the synth's smoothing
            // goes a block at a time: blocks split elsewhere round otherwise)
            let mut replayed = vec![0.0f32; 2 * (CHUNK - snap.t as usize % CHUNK)];
            again.render(&mut replayed);
            replayed.extend(run(&mut again, 10.0));
            assert!(replayed.iter().any(|x| x.abs() > 1e-3), "{}: sound", name(g));
            let diff = heard[at..at + replayed.len()].iter().zip(&replayed).position(|(a, b)| a != b);
            assert_eq!(diff, None, "{}: the piece as it was heard", name(g));
        }
    }

    #[test]
    fn a_piece_made_again_the_same_way_is_the_same_piece() {
        for (g, seed) in [(TECHNO, 5), (CELTIC, 2), (MARIACHI, 7), (INDONESIAN, 3), (mix_id(POLKA, Some(SKA)), 4)] {
            let mut e = Engine::new(g, seed);
            e.song.length = 30.0;
            let mut buf = vec![0.0f32; 2 * CHUNK];
            while e.snap.as_ref().is_none_or(|s| s.song.log.len() < 3) {
                e.render(&mut buf);
            }
            let snap = e.snap.as_ref().expect("a snapshot");
            let again = e.remake(Opts::default());
            let n = name(g);
            assert_eq!(again.song.log, snap.song.log, "{n}: the pieces");
            assert_eq!(again.song.rng.0, snap.song.rng.0, "{n}: the dice where they were");
            assert_eq!((again.t, again.pos, again.cur), (snap.t, snap.pos, snap.cur), "{n}: the clock");
            let first =
                |e: &Engine| e.ev[e.evi..].iter().filter(|x| x.0 >= e.cur.0.ceil() as u64).copied().collect::<Vec<_>>();
            assert_eq!(first(&again), first(snap), "{n}: the first bar");
        }
    }

    #[test]
    fn another_way_of_making_it_makes_the_piece_playing_again() {
        let mut m = Mix::new(CELTIC, 6);
        m.length = 30.0;
        let mut buf = vec![0.0f32; 2 * CHUNK];
        while m.cur.snap.as_ref().is_none_or(|s| s.song.log.len() < 2) {
            m.render(&mut buf);
        }
        let (piece, log) = (m.now().piece, m.cur.song.log.clone());
        let to = Opts { voices: Voices::Synth, ..Opts::default() };
        m.opts = to;
        let mut n = 0;
        while m.cur.opts != to {
            m.render(&mut buf);
            n += 1;
            assert!(n < 400, "made again within a bar or two");
        }
        assert_eq!(m.now().piece, piece, "the same piece, not the next");
        assert_eq!(m.cur.song.log, log);
        assert_eq!(m.now().opts, to);
        // and every piece after it made so
        m.skip += 1;
        while m.skip != m.skipped || m.next.is_some() {
            m.render(&mut buf);
        }
        assert_eq!(m.cur.opts, to);
    }

    /// How long making a piece again takes, the pieces before it composed
    /// to get there (it runs in the audio thread): `cargo test --release
    /// remake_survey -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn remake_survey() {
        for g in 0..GENRES.len() {
            let mut e = Engine::new(g, 9);
            let mut buf = vec![0.0f32; 2 * CHUNK];
            while e.snap.as_ref().is_none_or(|s| s.song.log.len() < 6) {
                e.render(&mut buf);
            }
            let t0 = Instant::now();
            let again = e.remake(Opts::default());
            let took = t0.elapsed().as_secs_f64() * 1e3;
            let t1 = Instant::now();
            let _first = Engine::new(g, 10);
            println!(
                "{:>13}: piece 6 at {:.0} s made again in {took:.1} ms (a new engine: {:.1} ms)",
                name(g),
                again.t as f64 / SR as f64,
                t1.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    #[test]
    fn opts_survive_their_code() {
        for tuned in [false, true] {
            for net_tunes in [false, true] {
                for voices in Voices::ALL {
                    let o = Opts { tuned, net_tunes, voices, varied: false };
                    assert_eq!(Opts::from_code(o.code()), o);
                }
            }
        }
        // (the apps' default: more variety)
        assert_eq!(Opts { varied: true, ..Opts::default() }.flags(), "");
        assert_eq!(Opts::default().flags(), " --variety less");
        for c in 0..32 {
            let o = Opts::from_code(c);
            assert_eq!(o.varied, c & 16 != 0);
            if c >> 2 & 3 < 3 {
                assert_eq!(o.code(), c);
            }
        }
        assert_eq!(Voices::parse("net"), Some(Voices::Net));
        assert_eq!(Voices::Net.next(), Voices::Synth);
    }

    #[test]
    fn stopping_holds_the_music_and_starting_goes_on() {
        let mut m = Mix::new(TECHNO, 3);
        let mut buf = vec![0.0f32; 2 * CHUNK];
        for _ in 0..40 {
            m.render(&mut buf);
        }
        m.run = false;
        // 30 ms to silence (two chunks of 21 ms), then nothing moves
        m.render(&mut buf);
        m.render(&mut buf);
        assert!(buf[2 * 500..].iter().all(|&x| x == 0.0), "silent 30 ms on");
        let t = m.cur.t;
        m.skip = 1;
        for _ in 0..20 {
            m.render(&mut buf);
            assert!(buf.iter().all(|&x| x == 0.0));
        }
        // the skip asked while stopped: the new piece in at once, at its start
        assert_eq!(m.skipped, 1);
        assert!(m.next.is_none());
        assert!(m.cur.t < t, "a new engine");
        m.run = true;
        let t = m.cur.t;
        for _ in 0..20 {
            m.render(&mut buf);
        }
        assert!(m.cur.t > t);
        assert!(buf.iter().any(|&x| x.abs() > 1e-3), "sound again");
    }

    #[test]
    fn an_exported_piece_stands_alone() {
        let mut e = Engine::new(SKA, 8);
        e.song.length = 50.0;
        while e.song.log.len() < 2 {
            run(&mut e, 1.0);
        }
        let snap = *e.snap.take().expect("a snapshot");
        let pcm = render_piece(snap, 50.0);
        let secs = pcm.len() as f64 / 2.0 / SR as f64;
        // the piece (about 50 s) and its ring-out
        assert!((secs - 50.0 - end_tail(SKA)).abs() < 8.0, "{secs} s");
        let peak = |a: usize, b: usize| pcm[2 * a..2 * b].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let rate = RATE as usize;
        assert!(peak(0, rate) > 0.01, "it starts at once");
        // (the last piece's ring-out hushed: nothing before the first notes but them)
        let n = pcm.len() / 2;
        assert!(peak(n - 200, n) < 1e-3, "faded to nothing at the end");
    }

    #[test]
    fn plans_end_on_an_outro() {
        for id in (0..IDS).filter(|&id| canon(id) == id) {
            for seed in 0..12u64 {
                let mut syn = Synth::new(id);
                let mut song = Song::new(id, seed, &mut syn);
                for piece in 0..3 {
                    let last = song.plan.last().expect("a plan");
                    assert_eq!(last.kind, OUTRO, "{} seed {seed} piece {piece}: ends on kind {}", name(id), last.kind);
                    song.new_piece(&mut syn);
                }
            }
        }
        // written with more variety too (its form's turns among them): an
        // intro first where the genre has one, a key for every section, and
        // each section a part of its own
        for id in (0..IDS).filter(|&id| canon(id) == id && (is_styled(parts(id).0) || parts(id).1.is_none())) {
            for seed in 0..12u64 {
                let mut syn = Synth::new(id);
                let mut song = Song::with(id, seed, &mut syn, Opts { varied: true, ..Opts::default() });
                for piece in 0..3 {
                    let what = format!("{} seed {seed} piece {piece}", name(id));
                    assert_eq!(song.plan.last().expect("a plan").kind, OUTRO, "{what}");
                    if is_styled(song.genre) {
                        assert!(song.plan.iter().all(|s| s.bars >= 4), "{what}");
                        assert_eq!(song.lifts.len(), song.plan.len(), "{what}");
                        assert_eq!(song.sy.parts.len(), song.plan.len(), "{what}");
                        assert_eq!(song.plan[0].kind, INTRO, "{what}");
                    }
                    song.new_piece(&mut syn);
                }
            }
        }
    }

    #[test]
    fn player_starts_and_drops_cleanly() {
        let p = Player::spawn(&["sh", "-c", "exec cat > /dev/null"], 1, 7, Opts::default(), None, 100).expect("player");
        std::thread::sleep(Duration::from_secs(1));
        p.set_genre(2);
        assert_eq!(p.genre(), 2);
        let pid = p.child.as_ref().expect("child").id();
        let frames = p.frames.clone();
        assert!(frames.load(Ordering::Relaxed) > RATE as u64 / 2, "it generated too little");
        let t0 = Instant::now();
        drop(p);
        assert!(t0.elapsed() < Duration::from_secs(2), "drop took {:?}", t0.elapsed());
        // the thread is gone (its clone of the counter with it), the child reaped
        assert_eq!(Arc::strong_count(&frames), 1, "the thread still runs");
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists(), "child {pid} not reaped");
    }

    #[test]
    fn the_listeners_effects_change_the_room_not_the_music() {
        let all = Effects([170, 30, 500, 0, 250, 90]);
        assert_eq!(Effects::from_code(all.code()), all);
        assert_eq!(Effects::from_halves(all.halves().0, all.halves().1), all);
        assert_eq!(Effects::from_code(u64::MAX), Effects([EFFECT_MAX; NFX]));
        assert_eq!(
            (Effects::default().flags(), Effects([0, 150, 100, 300, 100, 100]).flags()),
            (String::new(), " --reverb 0 --echo 150 --width 300".into())
        );
        let heard = |turned: Option<Effects>, then: Effects| {
            let mut e = Engine::new(SKA, 11);
            if let Some(t) = turned {
                e.syn.set_effects(t);
            }
            e.syn.set_effects(then);
            let mut out = vec![0.0f32; 2 * 48000 * 8];
            e.render(&mut out);
            out
        };
        let plain = heard(None, Effects::default());
        // turned up and back: as it was, to the bit
        assert_eq!(plain, heard(Some(Effects([EFFECT_MAX; NFX])), Effects::default()));
        // each turned off and to its most, and all at their most: another
        // sound, under the ceiling, about as loud (the width, bass and treble
        // as loud as they come, once their gain settles in the first
        // seconds; the reverb, echo and chorus add)
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let one = |k: usize, v: u32| {
            let mut fx = Effects::default();
            fx.0[k] = v;
            fx
        };
        let turned = (0..NFX).flat_map(|k| [one(k, 0), one(k, EFFECT_MAX)]).chain([Effects([EFFECT_MAX; NFX])]);
        for fx in turned {
            let o = heard(None, fx);
            // (ska has no chorus of its own to take away)
            if fx == one(FX_CHORUS, 0) {
                assert!(o == plain);
                continue;
            }
            assert!(o != plain, "{fx:?}");
            assert!(o.iter().all(|v| v.is_finite() && v.abs() <= 0.944), "{fx:?}");
            let r = rms(&o) / rms(&plain);
            assert!((0.5..2.2).contains(&r), "{fx:?}: {r}");
        }
    }

    #[test]
    fn the_volume_eases_from_one_gain_to_the_next() {
        assert_eq!((gain(100), gain(0), gain(50), gain(150)), (1.0, 0.0, 0.125, 1.0));
        let buf: Vec<f32> = (0..2 * 1000).map(|i| ((i / 2) as f32 * 0.01).sin() * 0.5).collect();
        // at full volume, the samples as they were
        assert!(at_gain(&buf, 1.0, 1.0).zip(&buf).all(|(a, &x)| a == x));
        // a change: from the old gain to the new by the last frame, a step
        // of a thousandth of it a frame (no click)
        let out: Vec<i16> = at_gain(&buf, 1.0, 0.125).map(to_i16).collect();
        assert_eq!(out[out.len() - 1], to_i16(buf[buf.len() - 1] * 0.125));
        let steps: Vec<f32> =
            out.iter().zip(&buf).filter(|(_, x)| x.abs() > 0.4).map(|(&o, &x)| o as f32 / 32767.0 / x).collect();
        assert!(steps.windows(2).all(|w| w[1] <= w[0] + 0.002), "the gain only falls");
    }

    #[test]
    fn the_player_plays_at_its_volume() {
        let dir = std::env::temp_dir().join(format!("musicbox-volume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let heard = |volume: u32, change: Option<u32>| -> Vec<i16> {
            let path = dir.join(format!("{volume}.raw"));
            let cmd = format!("exec cat > {}", path.display());
            let p = Player::spawn(&["sh", "-c", &cmd], 1, 7, Opts::default(), None, volume).expect("player");
            std::thread::sleep(Duration::from_millis(600));
            if let Some(v) = change {
                p.set_volume(v);
                std::thread::sleep(Duration::from_millis(600));
            }
            drop(p);
            let b = std::fs::read(&path).expect("what it played");
            b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
        };
        let loud = |s: &[i16]| s.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / s.len().max(1) as f64;
        let silent = heard(0, None);
        assert!(silent.len() > RATE as usize / 2 && silent.iter().all(|&x| x == 0), "at 0, silence");
        let (full, quiet) = (heard(100, None), heard(50, None));
        let n = full.len().min(quiet.len());
        assert!(loud(&full[..n]) > 0.0);
        // the same music, an eighth as loud (to the sample, near enough)
        let r = (loud(&quiet[..n]) / loud(&full[..n])).sqrt();
        assert!((r - 0.125).abs() < 0.002, "{r}");
        // turned down while it plays: silence after
        let down = heard(100, Some(0));
        assert!(loud(&down[..down.len() / 4]) > 0.0 && down[down.len() - 2 * CHUNK..].iter().all(|&x| x == 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn player_fails_when_the_server_is_not_there() {
        assert!(Player::spawn(&["sh", "-c", "exit 1"], 0, 1, Opts::default(), None, 100).is_err());
        assert!(Player::spawn(&["/nonexistent/pacat"], 0, 1, Opts::default(), None, 100).is_err());
    }

    #[test]
    fn chord_pools_parse() {
        let tav = [TAV_ION, TAV_MIX, TAV_DOR, TAV_AEO].concat();
        for pool in [AMB_MAJ, AMB_MIN, TECH_MIN, SW_MAJ, SW_MIN, LOFI_MAJ, LOFI_MIN].into_iter().chain(tav) {
            for plan in pool {
                assert_eq!(plan.split_whitespace().count(), 8, "{plan}");
                for tok in plan.split_whitespace().flat_map(|t| t.split('+')) {
                    assert!(parse_harm(tok).is_some(), "{tok} in {plan}");
                }
            }
        }
        for pool in [POLKA_A, POLKA_B, POLKA_MINOR] {
            for plan in pool {
                assert_eq!(plan.split_whitespace().count(), 8, "{plan}");
                for tok in plan.split_whitespace() {
                    assert!(parse_harm(tok).is_some(), "{tok} in {plan}");
                }
            }
        }
        let mariachi = [MARIACHI_MAJ_A, MARIACHI_MAJ_B, MARIACHI_MAJ_C, MARIACHI_MIN_A, MARIACHI_MIN_B, MARIACHI_MIN_C];
        for (pool, bars) in mariachi.iter().map(|p| (p, 8)).chain([(&MARIACHI_FANFARE, 4), (&MARIACHI_FANFARE_MIN, 4)])
        {
            for plan in pool.iter() {
                assert_eq!(plan.split_whitespace().count(), bars, "{plan}");
                for tok in plan.split_whitespace().flat_map(|t| t.split('+')) {
                    assert!(parse_harm(tok).is_some(), "{tok} in {plan}");
                }
            }
        }
        assert_eq!(parse_harm("V7/V"), Some(Harm { root: 2, q: Q_DOM7, inv: 0 }));
        assert_eq!(parse_harm("bVImaj7^1"), Some(Harm { root: 8, q: Q_MAJ7, inv: 1 }));
        assert_eq!(parse_harm("ii7"), Some(Harm { root: 2, q: Q_MIN7, inv: 0 }));
        assert!(parse_harm("X7").is_none() && parse_harm("I^5").is_none());
    }

    #[test]
    fn deterministic_per_seed() {
        assert_eq!(render(3, 5, 2.0), render(3, 5, 2.0));
        assert_ne!(render(3, 5, 2.0), render(3, 6, 2.0));
        assert_eq!(render(POLKA, 5, 2.0), render(POLKA, 5, 2.0));
        assert_eq!(render(TAVERN, 5, 2.0), render(TAVERN, 5, 2.0));
        assert_eq!(render(SKA, 5, 2.0), render(SKA, 5, 2.0));
        assert_ne!(render(SKA, 5, 2.0), render(SKA, 6, 2.0));
        assert_eq!(render(MARIACHI, 5, 2.0), render(MARIACHI, 5, 2.0));
    }

    #[test]
    fn genres_found_by_name() {
        assert_eq!(find("lofi"), Some(LOFI));
        assert_eq!(find("Lo-Fi"), Some(LOFI));
        assert_eq!(find("polka+techno"), Some(mix_id(POLKA, Some(TECHNO))));
        assert_eq!(find("techno polka"), Some(mix_id(TECHNO, Some(POLKA))));
        assert_eq!(find("lofi-tavern"), Some(mix_id(LOFI, Some(TAVERN))));
        assert_eq!(find("3"), Some(LOFI));
        assert_eq!(find("disco"), None);
        assert_eq!(find("polka+polka"), None);
        assert_eq!(name(mix_id(TAVERN, Some(LOFI))), "TAVERN+LO-FI");
        assert_eq!(mix_id(POLKA, Some(POLKA)), POLKA);
        for id in 0..IDS {
            assert_eq!(canon(id), mix_id(parts(id).0, parts(id).1));
            assert_ne!(parts(id).1, Some(parts(id).0));
        }
    }

    /// Every mix's bars: the drummer's beat in the writer's meter, every hit
    /// inside its bar, drums in every full section, the effects channel open;
    /// techno's kick on the one, polka+techno's clap on the second beat; the
    /// tavern writer's frame drum (its second stroke) gone under another
    /// drummer but for the piece's last bar (under a drummer whose own kick
    /// has a second stroke, mariachi's toe taps, the kendang's dhah, the
    /// bodhrán's top, it cannot be told apart).
    #[test]
    fn mixes_drum_in_the_writers_meter() {
        for p in 0..NG {
            for g in (0..NG).filter(|&g| g != p) {
                let id = mix_id(p, Some(g));
                for seed in [1u64, 2] {
                    let mut e = Engine::new(id, seed);
                    assert!(e.syn.ch[CH_FX].gain > 0.0, "{}: the riser's and the crackle's channel is shut", name(id));
                    let mut ev: Vec<(u64, Ev)> = Vec::new();
                    let (mut mains, mut claps) = (0, 0);
                    while e.pos < 300.0 * SR as f64 {
                        let t0 = e.pos;
                        let len = e.song.bar(&mut e.syn, t0, &mut ev);
                        e.pos += len;
                        let sec = e.song.plan[e.song.sec];
                        let ending = sec.kind == OUTRO && e.song.sec_bar == sec.bars;
                        let bs = e.song.bar_steps();
                        let step = len / bs as f64;
                        let (mut hits, mut one) = (0, false);
                        for &(t, x) in &ev {
                            if let Ev::Hit { ch, kind, .. } = x {
                                let at = (t as f64 - t0) / step;
                                assert!(
                                    (-0.01..bs as f64).contains(&at),
                                    "{} seed {seed}: a hit at {at} of {bs}",
                                    name(id)
                                );
                                assert!(
                                    ending
                                        || !(p == TAVERN
                                            && !matches!(g, TAVERN | MARIACHI | INDONESIAN | CELTIC)
                                            && ch as usize == CH_KICK
                                            && kind == 1),
                                    "{}: the writer's frame drum",
                                    name(id)
                                );
                                hits += 1;
                                one |= ch as usize == CH_KICK && at.abs() < 0.01;
                                if ch as usize == CH_SNARE
                                    && kind == 0
                                    && p == POLKA
                                    && g == TECHNO
                                    && (at - 4.0).abs() < 0.01
                                {
                                    claps += 1;
                                }
                            }
                        }
                        if sec.kind == MAIN {
                            mains += 1;
                            assert!(hits > 0, "{} seed {seed}: no drums", name(id));
                            assert!(g != TECHNO || one, "{} seed {seed}: no kick on the one", name(id));
                        }
                        ev.clear();
                    }
                    assert!(mains > 20, "{} seed {seed}: {mains} main bars", name(id));
                    assert!(
                        p != POLKA || g != TECHNO || claps > mains / 2,
                        "{} seed {seed}: {claps} claps in {mains} bars",
                        name(id)
                    );
                }
            }
        }
    }

    /// Genres and mixes flipped every 3-7 s for four minutes, from a few
    /// seeds: the engines built for switches (with derived seeds) never
    /// panic, never produce a non-finite sample or one over the ceiling,
    /// never go silent for half a second (a mix's sparse beat can rest for
    /// a tenth between hits).
    #[test]
    #[ignore = "renders 16 minutes of audio: cargo test --release music -- --ignored"]
    fn genre_switching_stress() {
        switching_stress();
    }

    /// The same with the recorded instruments (when tools/get-samples.sh has
    /// fetched them), which it installs for the whole test process: run it
    /// alone (`--ignored genre_switching_stress_sampled`).
    #[test]
    #[ignore = "installs the recorded instruments process-wide: run it alone"]
    fn genre_switching_stress_sampled() {
        if !crate::samples::load_now() {
            eprintln!("no recorded instruments installed: skipped");
            return;
        }
        switching_stress();
    }

    /// 16 minutes of a genre switch every 3-7 s, among every id: no sample
    /// out of range, no silence of half a second.
    fn switching_stress() {
        for base in 1..=4u64 {
            let mut m = Mix::new(base as usize, base);
            let mut r = Rng::new(base * 77);
            let mut buf = vec![0.0f32; 2 * 4800];
            let mut next = r.range(3.0, 7.0);
            let mut quiet = 0;
            for k in 1..=2400 {
                m.render(&mut buf);
                assert!(buf.iter().all(|x| x.is_finite() && x.abs() <= 0.945), "seed {base}, {} s", k / 10);
                let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
                quiet = if rms > 1e-3 { 0 } else { quiet + 1 };
                let (song, sec) = (&m.cur.song, m.cur.song.plan[m.cur.song.sec]);
                assert!(
                    k < 10 || quiet < 5,
                    "seed {base}: silent at {} s ({}, section {} kind {} bar {} mask {:b})",
                    k / 10,
                    name(m.cur.genre),
                    song.sec,
                    sec.kind,
                    song.sec_bar,
                    sec.mask
                );
                let t = k as f32 / 10.0;
                if t > next {
                    m.want = r.below(IDS);
                    next = t + r.range(3.0, 7.0);
                }
            }
        }
    }

    /// The composer alone through half an hour of many seeds (dozens of
    /// pieces each; overflow checks on in this profile), and the first 20 s
    /// of each as sound.
    #[test]
    #[ignore = "a sweep: cargo test --release music -- --ignored"]
    fn composer_sweep() {
        for genre in (0..IDS).filter(|&id| canon(id) == id) {
            for seed in 0..if genre < NG { 50 } else { 8u64 } {
                let mut e = Engine::new(genre, seed);
                let mut ev = Vec::new();
                while e.pos < 1800.0 * SR as f64 {
                    e.pos += e.song.bar(&mut e.syn, e.pos, &mut ev);
                    ev.clear();
                }
                assert!(e.song.log.len() >= 5, "genre {genre} seed {seed}: {} pieces", e.song.log.len());
                let v = render(genre, seed, 20.0);
                assert!(v.iter().all(|x| x.is_finite() && x.abs() <= 0.945), "genre {genre} seed {seed}");
            }
        }
    }

    #[test]
    fn genre_switch_crossfades_without_a_gap() {
        let mut m = Mix::new(TECHNO, 3);
        let mut a = vec![0.0; 2 * 6 * RATE as usize];
        m.render(&mut a);
        m.want = SYNTHWAVE;
        let mut b = vec![0.0; 2 * 8 * RATE as usize];
        m.render(&mut b);
        assert_eq!(m.cur.genre, SYNTHWAVE);
        assert!(m.next.is_none());
        // never silent for 100 ms, never over the ceiling
        for w in b.chunks(2 * 4800) {
            let rms = (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt();
            assert!(rms > 1e-3, "a gap at the switch");
            assert!(w.iter().all(|x| x.is_finite() && x.abs() < 0.95));
        }
    }

    #[test]
    fn skip_starts_a_new_piece_once() {
        let mut m = Mix::new(POLKA, 3);
        let mut a = vec![0.0; 2 * 6 * RATE as usize];
        m.render(&mut a);
        // two presses before the bar line: one new piece
        m.skip = 2;
        let mut b = vec![0.0; 2 * 8 * RATE as usize];
        m.render(&mut b);
        assert_eq!((m.switches, m.skipped, m.cur.genre), (1, 2, POLKA));
        assert!(m.next.is_none());
        // a new engine: its clock started at the switch
        assert!(m.cur.t < 8 * RATE as u64);
        for w in b.chunks(2 * 4800) {
            let rms = (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt();
            assert!(rms > 1e-3, "a gap at the skip");
            assert!(w.iter().all(|x| x.is_finite() && x.abs() < 0.95));
        }
        m.render(&mut b);
        assert_eq!(m.switches, 1);
    }

    #[test]
    fn ska_pools_parse() {
        let strains = [
            SKA_MAJ_A,
            SKA_MAJ_B,
            SKA_MIX_A,
            SKA_MIX_B,
            SKA_MIN_A,
            SKA_MIN_B,
            SKA_TW_MIN_A,
            SKA_TW_MIN_B,
            SKA_TW_MIN_C,
            SKA_TW_MAJ_A,
            SKA_TW_MAJ_B,
            SKA_TW_MAJ_C,
        ];
        let vamps = [SKA_VAMP_MAJ, SKA_VAMP_MIX, SKA_VAMP_MIN, SKA_TW_VAMP_MIN, SKA_TW_VAMP_MAJ];
        for (pools, bars) in [(&strains[..], 8), (&vamps[..], 4)] {
            for plan in pools.iter().flat_map(|p| p.iter()) {
                assert_eq!(plan.split_whitespace().count(), bars, "{plan}");
                for tok in plan.split_whitespace().flat_map(|t| t.split('+')) {
                    assert!(parse_harm(tok).is_some(), "{tok} in {plan}");
                }
            }
        }
    }

    /// Ska alone over a few seeds draws all three styles, each in its tempo.
    #[test]
    fn ska_plays_its_three_styles() {
        let mut seen = [0; 3];
        for seed in 0..8u64 {
            let mut e = Engine::new(SKA, seed);
            let mut ev = Vec::new();
            while e.pos < 900.0 * SR as f64 {
                e.pos += e.song.bar(&mut e.syn, e.pos, &mut ev);
                ev.clear();
            }
            for &(bpm, _, _, meter) in &e.song.log {
                let (k, lo, hi) = match meter {
                    "4/4 first wave" => (0, 110.0, 130.0),
                    "4/4 2-tone" => (1, 132.0, 158.0),
                    "4/4 third wave" => (2, 135.0, 148.0),
                    _ => panic!("seed {seed}: a ska piece in {meter}"),
                };
                assert!((lo..=hi).contains(&bpm), "seed {seed}: {meter} at {bpm} bpm");
                seen[k] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n >= 3), "styles drawn: {seen:?}");
    }

    /// Ska alone, a few seeds, a few pieces each: every event (the horns'
    /// shuffled off-beats, scoops and falls, the drums' rolls) starts inside
    /// its bar (the engine fires a bar's events in order), every note a
    /// sensible pitch.
    #[test]
    fn ska_bars_hold_their_events() {
        for seed in 0..6u64 {
            let mut e = Engine::new(SKA, seed);
            let mut ev: Vec<(u64, Ev)> = Vec::new();
            while e.pos < 400.0 * SR as f64 {
                let t0 = e.pos;
                let len = e.song.bar(&mut e.syn, t0, &mut ev);
                e.pos += len;
                for &(t, x) in &ev {
                    let at = t as f64 - t0;
                    assert!((-1.0..len).contains(&at), "seed {seed}: an event {at} samples into a bar of {len}");
                    if let Ev::Note { note, .. } = x {
                        assert!((24.0..=100.0).contains(&note), "seed {seed}: note {note}");
                    }
                }
                ev.clear();
            }
            assert!(e.song.log.len() >= 3, "seed {seed}: {} pieces in 400 s", e.song.log.len());
        }
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    /// The sound device path, against SDL's disk driver (no sound): it makes
    /// music in the callback and closes cleanly.
    #[test]
    #[ignore]
    fn device_plays_to_disk() {
        let path = std::env::temp_dir().join(format!("musicbox-disk-{}.raw", std::process::id())).display().to_string();
        // SAFETY: set before SDL starts, on the test's own thread
        unsafe {
            std::env::set_var("SDL_AUDIODRIVER", "disk");
            std::env::set_var("SDL_DISKAUDIOFILE", &path);
        }
        let p = Player::device(1, 3, Opts::default(), None, 100).expect("device");
        std::thread::sleep(Duration::from_millis(1500));
        let frames = p.frames.load(Ordering::Relaxed);
        drop(p);
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&path);
        assert!(frames > RATE as u64, "made {frames} frames");
        assert!(bytes > 4 * RATE as u64, "wrote {bytes} bytes");
    }
}

/// Recorded instruments as the synthesiser plays them, from a bank of the
/// tests' own (never the installed one: tests run side by side).
#[cfg(test)]
mod sample_tests {
    use super::*;
    use crate::samples::testdata;

    /// `secs` of voice `v` (started), into a fresh buffer.
    fn run(v: &mut Voice, b: &Bank, secs: f32) -> Vec<[f32; 2]> {
        let mut out = vec![[0.0f32; 2]; (secs * SR) as usize];
        for c in out.chunks_mut(BLOCK) {
            v.render(1.0, c, Some(b));
        }
        out
    }

    fn rms(x: &[[f32; 2]]) -> f32 {
        (x.iter().map(|s| s[0] * s[0] + s[1] * s[1]).sum::<f32>() / (2 * x.len()) as f32).sqrt()
    }

    fn hz(note: f32) -> f64 {
        440.0 * ((note as f64 - 69.0) / 12.0).exp2()
    }

    #[test]
    fn sampled_notes_play_in_tune_and_release() {
        let d = testdata::synthetic("voice");
        let b = samples::load(&d).expect("load");
        let _ = std::fs::remove_dir_all(&d);
        let p = Patch { samp: b.multi("sine", "sus").unwrap(), gain: 1.0, ..SAMPLED };
        // at a root, transposed up and down from one, between roots
        for note in [69.0f32, 74.0, 66.0, 60.0, 78.5] {
            let mut v = VOICE;
            v.start(&p, note, 0.8, (2.0 * SR) as i64, false, 1, Some(&b), 0);
            assert!(v.sm.n > 0, "note {note}: not sampled");
            let out = run(&mut v, &b, 0.5);
            let l: Vec<f32> = out[4800..].iter().map(|x| x[0]).collect();
            let got = testdata::freq(&l);
            assert!((got / hz(note) - 1.0).abs() < 0.002, "note {note}: {got:.2} Hz, want {:.2}", hz(note));
            // the reference at velocity 0.8, scaled by CAL
            let want = 0.1 * 0.8 * samples::CAL;
            assert!((rms(&out[4800..]) / want - 1.0).abs() < 0.05, "note {note}: RMS {}", rms(&out[4800..]));
        }
        // a slide glides the pitch over the same sample, no new attack
        let mut v = VOICE;
        let p = Patch { glide: 0.02, ..p };
        v.start(&p, 69.0, 0.8, (2.0 * SR) as i64, false, 1, Some(&b), 0);
        run(&mut v, &b, 0.2);
        let z = v.sm;
        v.start(&p, 74.0, 0.8, (2.0 * SR) as i64, true, 1, Some(&b), 0);
        let out = run(&mut v, &b, 0.5);
        let l: Vec<f32> = out[12000..].iter().map(|x| x[0]).collect();
        assert!((testdata::freq(&l) / hz(74.0) - 1.0).abs() < 0.002, "slid to {:.2}", testdata::freq(&l));
        assert_eq!(v.sm.n, z.n);
        // a 0.3 s gate: the release (the instrument's own, 0.1 s to -60 dB),
        // then the voice is free
        let mut v = VOICE;
        let p = Patch { samp: b.multi("sine", "sus").unwrap(), gain: 1.0, ..SAMPLED };
        v.start(&p, 69.0, 0.8, (0.3 * SR) as i64, false, 1, Some(&b), 0);
        let out = run(&mut v, &b, 0.6);
        assert!(rms(&out[12000..14000]) > 0.3, "held");
        assert!(rms(&out[20000..]) < 1e-3 && !v.on, "released and free");
        // a sample that runs out with the gate open (the staccato's 0.2 s): it
        // fades and the voice ends
        let mut v = VOICE;
        let p = Patch { samp: b.multi("sine", "stac").unwrap(), ..SAMPLED };
        v.start(&p, 69.0, 0.8, (2.0 * SR) as i64, false, 1, Some(&b), 0);
        let out = run(&mut v, &b, 0.5);
        assert!(!v.on && out[9700..].iter().all(|x| x[0] == 0.0));
        // no bank, or an id it lacks: the synthesiser plays the patch
        let mut v = VOICE;
        v.start(&p, 69.0, 0.8, 4800, false, 1, None, 0);
        assert_eq!(v.sm.n, 0);
        v.start(&Patch { samp: 999, ..p }, 69.0, 0.8, 4800, false, 1, Some(&b), 0);
        assert_eq!(v.sm.n, 0);
    }

    /// A tone's pitch every 20 ms (autocorrelation near `f0`), in cents
    /// from its median.
    fn pitch_track(x: &[f32], f0: f64) -> Vec<f64> {
        let w = 2048;
        let t0 = SR as f64 / f0;
        let mut v = Vec::new();
        let mut i = 0;
        while i + w + (1.2 * t0) as usize + 2 < x.len() {
            let corr = |lag: usize| (0..w).map(|k| x[i + k] * x[i + k + lag]).sum::<f32>();
            let (lo, hi) = ((0.85 * t0) as usize, (1.15 * t0) as usize + 1);
            let best = (lo..=hi).max_by(|&a, &b| corr(a).total_cmp(&corr(b))).unwrap_or(lo);
            let (a, b, c) = (corr(best - 1) as f64, corr(best) as f64, corr(best + 1) as f64);
            let d = if a - 2.0 * b + c != 0.0 { 0.5 * (a - c) / (a - 2.0 * b + c) } else { 0.0 };
            v.push(1200.0 * (SR as f64 / (best as f64 + d) / f0).log2());
            i += (0.02 * SR) as usize;
        }
        let mut m = v.clone();
        m.sort_by(f64::total_cmp);
        let med = m.get(m.len() / 2).copied().unwrap_or(0.0);
        v.iter().map(|c| c - med).collect()
    }

    #[test]
    #[ignore = "a survey of the recordings: cargo test --release vibrato_survey -- --ignored --nocapture"]
    fn vibrato_survey() {
        let Ok(b) = samples::load(&samples::default_dir()) else { return eprintln!("no samples") };
        let cases: Vec<(&str, Option<u16>, f32)> = vec![
            ("violins auto", b.multi("violins", "auto"), 76.0),
            ("violins sus", b.multi("violins", "sus"), 76.0),
            ("violin auto", b.multi("violin", "auto"), 76.0),
            ("violin sus", b.multi("violin", "sus"), 76.0),
            ("gm Violin", b.gm("Violin"), 76.0),
            ("gm Fiddle", b.gm("Fiddle"), 76.0),
            ("trumpet auto", b.multi("trumpet", "auto"), 72.0),
            ("trumpet sus", b.multi("trumpet", "sus"), 72.0),
            ("gm Trumpet", b.gm("Trumpet"), 72.0),
            ("gm Muted Trumpet", b.gm("Muted Trumpet"), 72.0),
            ("gm Trombone", b.gm("Trombone"), 60.0),
            ("gm French Horns", b.gm("French Horns"), 62.0),
            ("gm Tuba", b.gm("Tuba"), 40.0),
            ("gm Clarinet", b.gm("Clarinet"), 70.0),
            ("gm Tenor Sax", b.gm("Tenor Sax"), 62.0),
            ("gm Alto Sax", b.gm("Alto Sax"), 68.0),
            ("gm Accordion", b.gm("Accordion"), 70.0),
            ("gm Harmonica", b.gm("Harmonica"), 70.0),
            ("gm Flute", b.gm("Flute"), 76.0),
            ("gm Strings", b.gm("Strings"), 64.0),
            ("gm Cello", b.gm("Cello"), 50.0),
        ];
        for (name, id, note) in cases {
            let Some(samp) = id else {
                println!("{name:20} (not in the bank)");
                continue;
            };
            let p = Patch { samp, gain: 1.0, ..SAMPLED };
            let mut v = VOICE;
            v.start(&p, note, 0.8, (3.5 * SR) as i64, false, 1, Some(&b), 0);
            let out = run(&mut v, &b, 3.2);
            let x: Vec<f32> = out.iter().map(|s| s[0] + s[1]).collect();
            let c = pitch_track(&x[(0.4 * SR) as usize..], hz(note));
            let sd = (c.iter().map(|v| v * v).sum::<f64>() / c.len().max(1) as f64).sqrt();
            let p2p = c.iter().cloned().fold(f64::MIN, f64::max) - c.iter().cloned().fold(f64::MAX, f64::min);
            // the modulation's rate: zero crossings of the track
            let zc =
                c.windows(2).filter(|w| w[0].signum() != w[1].signum()).count() as f64 / 2.0 / (c.len() as f64 * 0.02);
            let env: Vec<f32> = out.chunks((0.02 * SR) as usize).map(rms).collect();
            let e = &env[20..env.len() - 2];
            let em = e.iter().sum::<f32>() / e.len() as f32;
            let ed = (e.iter().map(|x| (x - em) * (x - em)).sum::<f32>() / e.len() as f32).sqrt() / em.max(1e-9);
            println!("{name:20} pitch sd {sd:5.1} cents, p2p {p2p:5.1}, ~{zc:4.1} Hz; level sd {:4.1}%", 100.0 * ed);
        }
    }

    #[test]
    fn sampled_drums_play_once_and_choke() {
        let d = testdata::dir("drums");
        let path = d.join(samples::SF2);
        std::fs::write(&path, testdata::tiny_sf2()).unwrap();
        let b = samples::load(&d).expect("load");
        let _ = std::fs::remove_dir_all(&d);
        let (closed, open) = (b.drum("Standard", 42).unwrap(), b.drum("Standard", 46).unwrap());
        let hats = vec![DrumPatch { samp: closed, ..DRUM }, DrumPatch { samp: open, ..DRUM }];
        let render = |c: &mut Channel, secs: f32| {
            let mut v = Vec::new();
            for _ in 0..(secs * SR) as usize / BLOCK {
                c.render(BLOCK, Some(&b));
                v.extend_from_slice(&c.buf);
            }
            v
        };
        // an open hat alone rings out, once through (0.47 s: key 46 from root 69)
        let mut c = Channel::new(0, 4);
        c.drums = hats.clone();
        c.hit(true, HAT_O, 0.8, 1, Some(&b));
        let out = render(&mut c, 0.4);
        assert!(rms(&out) > 0.05 && c.dv.iter().any(|d| d.on));
        let out = render(&mut c, 0.2);
        assert!(!c.dv.iter().any(|d| d.on) && out[4800..].iter().all(|x| x[0] == 0.0));
        // a closed hat on the hat channel chokes it; elsewhere, its
        // exclusive class does
        for hats_ch in [true, false] {
            let mut c = Channel::new(0, 4);
            c.drums = hats.clone();
            c.hit(hats_ch, HAT_O, 0.8, 1, Some(&b));
            render(&mut c, 0.05);
            c.hit(hats_ch, HAT_C, 0.8, 1, Some(&b));
            render(&mut c, 0.1);
            let open_on = c.dv.iter().filter(|d| d.on && d.sm.key == 46.0).count();
            assert_eq!(open_on, 0, "hat channel {hats_ch}: the open hat still rings");
        }
        // round robins cycle in order, each kind its own (a shaker's
        // strokes down, up), whatever else the channel plays between
        let d = testdata::held("rr");
        let b2 = samples::load(&d).expect("load");
        let _ = std::fs::remove_dir_all(&d);
        let mut c = Channel::new(0, 4);
        let shake = DrumPatch { samp: b2.multi("shake", "hit").unwrap(), ..DRUM };
        c.drums = vec![DrumPatch { samp: b2.multi("held", "sus").unwrap(), ..DRUM }, shake];
        let mut seen = Vec::new();
        for k in 0..7 {
            c.hit(false, (k % 2 == 0) as u8, 0.8, 1, Some(&b2));
            c.dv.iter_mut().for_each(|d| d.on = false);
            if k % 2 == 0 {
                // the zone the shaker played: its first frames' sign changes tell
                let mut v = vec![[0.0f32; 2]; 2400];
                let mut dr = DRUMV;
                dr.start(&shake, 1, 0.8, 1, Some(&b2), seen.len() as u32);
                dr.render(&mut v[..], Some(&b2));
                seen.push(v.windows(2).filter(|w| (w[0][0] > 0.0) != (w[1][0] > 0.0)).count());
            }
        }
        assert_eq!((c.rr[0], c.rr[1]), (3, 4));
        assert!(seen[0] < seen[1] && seen[1] < seen[2] && seen[3] == seen[0], "{seen:?}");
        // without the bank, the synthesiser's (silent here: no tone, no noise)
        let mut c = Channel::new(0, 4);
        c.drums = hats;
        c.hit(true, HAT_O, 0.8, 1, None);
        assert!(c.dv.iter().all(|d| d.sm.n == 0));
    }

    /// Where `samples::CAL` and `CAL_DRUM` come from: the synthesiser's plain
    /// saw against a sine at the samples' reference level; a dozen of its
    /// drums against MuseScore General's Standard kit's of the same kinds
    /// (RMS over the first second), when the SoundFont is there.
    #[test]
    fn calibration() {
        let d = testdata::synthetic("cal");
        let b = samples::load(&d).expect("load");
        let _ = std::fs::remove_dir_all(&d);
        let saw = loudness_in(&PATCH, 60.0, None);
        let sampled = loudness_in(&Patch { samp: b.multi("sine", "sus").unwrap(), ..SAMPLED }, 69.0, Some(&b));
        let cal = saw / (sampled / samples::CAL);
        eprintln!(
            "saw at gain 1, velocity 0.8: RMS {saw:.4}; the reference sampled: {:.4}; CAL {cal:.3}",
            sampled / samples::CAL
        );
        assert!((cal / samples::CAL - 1.0).abs() < 0.01, "CAL measures {cal}");
        let first_second = |p: &DrumPatch, bank: Option<&Bank>| {
            let mut dr = DRUMV;
            dr.start(p, 0, 0.8, 7, bank, 0);
            let mut buf = vec![[0.0f32; 2]; SR as usize];
            for c in buf.chunks_mut(BLOCK) {
                if dr.on {
                    dr.render(c, bank);
                }
            }
            20.0 * rms(&buf).log10()
        };
        // a recorded hit plays at the reference times CAL_DRUM at velocity 0.8
        let hit = first_second(&DrumPatch { samp: b.multi("hit", "one").unwrap(), ..DRUM }, Some(&b));
        let want = 20.0 * (0.08 * samples::CAL_DRUM).log10();
        assert!((hit - want).abs() < 0.2, "a sampled hit at {hit:.1} dBFS, not {want:.1}");
        // the synthesiser's drums against MuseScore General's Standard kit's
        let path = samples::default_dir().join(samples::SF2);
        let Ok(kit) = testdata::sf2_bank(&path, &[], &["Standard"]) else {
            eprintln!("no {}: the drums' calibration skipped", path.display());
            return;
        };
        let mut r = Rng::new(5);
        let pairs: Vec<(&str, DrumPatch, u8)> = vec![
            ("ska kick", ska_kit_kick(&mut r)[0], 36),
            ("909 kick", kit_kick_909_synth(&mut r)[0], 36),
            ("ska snare", ska_kit_snare(&mut r)[0], 38),
            ("punk snare", ska_kit_punk_snare(&mut r)[0], 38),
            ("hand clap", kit_hand_clap_synth(&mut r)[0], 39),
            ("closed hat", ska_kit_hats(&mut r)[0], 42),
            ("open hat", ska_kit_hats(&mut r)[1], 46),
            ("shaker", kit_shaker_synth(&mut r)[0], 82),
            ("ride", kit_ride_synth(&mut r)[0], 51),
            ("crash", crash(&mut r)[0], 49),
            ("tom", ska_kit_toms(&mut r)[1], 45),
            ("conga", kit_perc_hand_synth(&mut r)[1], 64),
        ];
        let mut sum = 0.0;
        for (name, p, key) in &pairs {
            let id = kit.drum("Standard", *key).expect("key");
            let (syn, smp) = (
                first_second(&DrumPatch { gain: 1.0, ..*p }, None),
                first_second(&DrumPatch { samp: id, ..DRUM }, Some(&kit)),
            );
            eprintln!("  {name:10} the synthesiser's {syn:6.1} dBFS, key {key}'s {smp:6.1}");
            sum += syn - smp;
        }
        let off = sum / pairs.len() as f32;
        let cal = samples::CAL_DRUM * 10f32.powf(off / 20.0);
        eprintln!("drums: the kit {off:+.1} dB from the synthesiser's on average: CAL_DRUM {cal:.2}");
        assert!(off.abs() < 0.3, "CAL_DRUM measures {cal}");
    }
}
