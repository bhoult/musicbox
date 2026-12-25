# musicbox

*for when quantity takes priority over quality*

Made by Claude Opus 5.5, instigated by [Brandon Hoult](https://hoult.co).

Music made up as it plays, without end, in 28 genres and any pair of them. It plays from the command line, can open a window with a live equalizer and a genre selector, and runs in a browser, the same window in the page: laid out for a mouse at a desk, and for a finger on a phone.

**[Play it in your browser](https://bhoult.github.io/musicbox/)**, or on your phone: no install; it plays recordings of real instruments, fetched as each genre needs them, or a synthesiser with nothing to fetch.

[![The browser version, the desktop's window drawn in the page, in the green of celtic music, its instruments recorded; the song's id with COPY, LINK, PASTE, the favorite's star and FAVORITES, the song's bar, the equalizer, the transport, the length, the four settings, the genre selector under its MUSIC BY and DRUMS BY switch, the effects and the volume](docs/web.png)](https://bhoult.github.io/musicbox/)

As it comes, no AI model makes any of the sound or the music, and no song is sampled. The music comes from a composer that is ordinary code: for each genre, rules for its scales, chords, rhythms, song forms and who plays what, and a random number generator choosing among them. It is generated at random and without end by software that an AI wrote. A genre and a seed always give the same music.

Three settings, each off until chosen, bring in what was learned from real music ([below](#how-it-is-made)): six genres' mixes as an optimiser tuned them against real recordings, celtic tunes written by a small network that learned O'Neill's *Music of Ireland*, and 18 instruments played by small networks that learned their recordings.

It was extracted from fleece, a fractal flame animator, whose videos in [flock](https://experiments.galedra.org/flock/) it scored. The composer, synthesiser and sampler are fleece's code, since tuned against recordings of the real genres ([below](#checked-against-real-music)): polka, synthwave, tavern, lo-fi, starconflict, gamelan and mariachi now sound different from fleece's, as do mixes with any of them in either part; the other genres, and mixes of them alone, played on the synthesiser as songs were first written (`--voices synth --variety less`, the other two settings as they come), still write fleece's bytes for a given genre and seed. On the recordings they have moved since: notes kept alive on the recordings that hold a note on a loop of a few cycles, and a recorded drum kit and electric basses in place of the SoundFont's.

```
cargo build --release
target/release/musicbox                    # a random genre, from a random seed
target/release/musicbox celtic             # a genre by name (or number, 0-27)
target/release/musicbox polka+techno       # polka's music with techno's drums
target/release/musicbox western --gui      # with the window open
target/release/musicbox western --touch    # the window laid out for a finger, as on a phone
target/release/musicbox lo-fi --eq         # with an equalizer in the terminal
target/release/musicbox ska --length 3:00  # each song three minutes long
target/release/musicbox techno --volume 60 # quieter (0 to 100)
target/release/musicbox rock --reverb 160 --echo 140   # a bigger room, and an echo on the tunes
target/release/musicbox lo-fi --bass 200 --width 300   # twice the bass, wider than the speakers
target/release/musicbox --export celtic reel.mp3 --seed 7 --song 2   # one song, to an MP3
target/release/musicbox ska.2817.1.2       # a song by its id, and on from it
target/release/musicbox --export ska.2817.1.2 ska.mp3                # a song by its id, to an MP3
target/release/musicbox celtic --net-tunes --voices network    # tunes and instruments by networks
```

`tools/install.sh` builds it and installs it for your user: the program in `~/.local/bin`, its networks in `~/.local/share/musicbox/models`, and a launcher in the desktop's applications that opens it with its window (with no terminal, closing the window ends it). Run it again after each change; the recordings come from `tools/get-samples.sh`.

## The command line

The terminal shows what is playing and the keys, redrawn in place:

```
♪ musicbox  celtic with ska drums                         song celtic+ska.2817.0.2.180s
  song 2 · 4/4 reel · 131 bpm · C ionian · main, bar 3 of 8
  ━━━────────────────────────────────────────────────────────────────────── 0:07 / 3:00
  ‹ polka tavern ska mariachi gamelan starconflict celtic western classical orchestra rock 60s 70s 80s ›
  ←/→ genre  ↑/↓ drums  space next song  b back  , . 10 s back and on
  s stop  r replay  x export mp3  c copy its id  d v type or paste one  k keep it  q quit
  [ ] length 3:00  - + volume 100%  t type a length  e equalizer  g window
  7 8 reverb 100%  9 0 echo 100%  ; ' chorus 100%  (100%: as the genre has it)
  5 6 width 100%  1 2 bass 100%  3 4 treble 100%
  o tuning as written  m tunes rules  i instruments recorded  w variety more
```

The top line ends with the song's id ([below](#song-ids)), a ★ before it when the song is one of your [favorites](#copy-paste-and-favorites). The song line gives the piece's number, meter and form, tempo, key and mode, and its section and bar; the bar under it, how far through the song it is, how long it has played and how long it will be. Then the genre selector: the genre writing the music is lit, and the drummer is underlined. A terminal too narrow for all 28 shows a window of them about the genre playing, ‹ and › marking that there are more. In a terminal with 24-bit colour (`COLORTERM` says so) each genre has the colour it has in the window. The last line is how the music is made ([below](#how-it-is-made)), with a note where a choice does nothing for the genre playing (celtic alone has network tunes, for one).

| key | |
| --- | --- |
| Left / Right (also P / N) | previous / next genre |
| Up / Down (also J) | the drummer: each genre in turn (the one writing the music plays its own drums) |
| Space, Enter (also Y) | next song: a new piece of the same music (after going back, the song that came next) |
| B | back: the song playing from its start; in its first 3 s, the song before it |
| , / . (also < / >) | 10 s back or on in the song playing |
| S | stop, and start again where it stopped |
| R | replay: the song playing, from its start again |
| [ / ] | each song 15 s shorter or longer (from auto: about the song's own length; below 0:30, auto again) |
| - / + (also =) | the volume down or up, 5% a step ([below](#volume)) |
| 7 / 8, 9 / 0, ; / ' | less or more reverb, echo and chorus, 10% a step ([below](#effects)) |
| 5 / 6, 1 / 2, 3 / 4 | less or more stereo width, bass and treble, 10% a step |
| A | the window's effects, shown or put away |
| T | type a length: 3:30, 3.5m, 210s, or auto; Enter sets it, Esc cancels |
| C (also Ctrl-C in the window) | copy the song's id ([below](#copy-paste-and-favorites)) |
| V (also Ctrl-V in the window) | play the song whose id is copied (in the terminal: type or paste it, as D) |
| D | type a song's id (or paste it): Enter plays it, Esc cancels |
| U | a link that plays the song in a browser: onto the clipboard (a phone offers where to send it) |
| K | keep the song among the favorites, or let it go |
| X | export the song playing, from its start to its end, to an MP3 in ~/Music/musicbox |
| Z | stop by itself after 15, 30, 60 or 90 minutes, fading over the last 20 seconds; once more after 90, not at all |
| O | tuning: as written, or optimised |
| M | tunes: by the rules, or by the network |
| I | instruments: the synthesiser, the recordings, or the networks |
| W | variety: each genre's songs written with more to draw on, or as they first were ([below](#how-it-is-made)) |
| E | the equalizer in the terminal, on or off (`--eq` starts with it on) |
| G | open or close the window (`--gui` opens it at the start) |
| ? (also F1) | every key, in one list, in the window and on the page |
| Q, Esc, Ctrl-C | quit |

A change waits for the next bar line, or the next beat when bars are long, and then crossfades. Back, forward to a song, a song's id and a point in the song go at once. Run outside a terminal, musicbox prints one line for each new piece instead.

## The window

![The window: mariachi drummed by techno, on the synthesiser; the song's id with COPY, LINK, PASTE, the favorite's star and FAVORITES, the equalizer, the transport, the four settings, the genre selector under its switch, EFFECTS, SLEEP and the volume](docs/window.png)

`--gui` or G opens it. It has six parts:

- **What is playing:** the genres and the song's id (click it to copy it), with COPY, LINK, PASTE, a star (lit when the song is a favorite: click to keep it or let it go) and FAVORITES at the name's right ([below](#copy-paste-and-favorites)), and EXPORT MP3, then the terminal's song line, less the time, which the bar below shows; the section's bars are a row of pips, lit up to the one playing. A genre or drummer just chosen shows at the line's right until the next bar brings it in.
- **The transport and where in the song:** BACK, STOP / START and NEXT SONG (R replays the song, as BACK does after its first seconds), then a bar to click, or drag and let go, to go to a point in the song (at length AUTO it has the song's shape: a block for each section, as wide as it is long, taller the more goes on in it), between buttons 10 s back and on, and the time played of the song's length.
- **The equalizer:** what the speakers are playing, in LED bars from 35 Hz to 16 kHz with peak markers. Each bar is the loudest part of its band in an 85 ms window, tilted up 3 dB an octave so the highs show. Above the bars the notes just played rise and fade, like the holes in a music box's paper strip: the bars that stood out from those beside them, a row every 85 ms. Where the browser is asked for reduced motion, the page leaves the rising notes out and changes colour at once.
- **The songs' length**, after the settings below where there is room: AUTO (each song as long as it was written), a slider from 0:30 to 10:00 (drag it, click it, or turn the mouse wheel over it), and a field to type a length into (click it, or press T).
- **How it is made:** VARIETY (LESS, MORE), TUNING (AS WRITTEN, OPTIMISED), TUNES (RULES, NETWORK) and INSTRUMENTS (SYNTH, RECORDED, NETWORK), as W, O, M and I have them. A choice that does something for the genre playing is underlined in the accent colour.
- **The genre selector:** all 28 genres in one grid, under a switch for what a click on one sets: MUSIC BY (the genre that writes the music, lit in its own colour in the grid) or DRUMS BY (the genre on drums, lit amber). Click DRUMS BY, then any genre, and it drums for the music; the music's own genre there gives it its own drums back. Whichever is not being chosen is underlined in the grid. A right-click on a genre puts it on drums either way, and Up and Down step the drummer. Below are buttons for FULLSCREEN (F or F11), CLOSE (Esc), QUIT (Q), KEYS (? or F1), EFFECTS (A: underlined when one is turned) and SLEEP (Z), and the VOLUME: a slider from 0 to 100% (drag it, click it, or turn the mouse wheel over it).

EFFECTS opens the six [effects](#effects) over the top of the equalizer, a slider each with ALL 100% to put them back; FAVORITES opens the list of favorites in its place, a click on one playing it and its X, pressed twice, letting it go. Esc puts either away.

Each genre has its own colour (`src/look.rs`), at the left of its button. The window takes on the colour of the genre playing, turning to the next one's as its music comes in.

The keys work in the window too. The buttons leave them out: rest the mouse on anything and it says what it does and its keys, and ? lists them all. Closing the window leaves the music playing in the terminal. Without a terminal (a launcher, say), closing it quits.

The picture is drawn on the CPU and scaled up by a whole number, so its pixel font stays sharp at any size. It is never smaller than 480 by 300, which everything fits; a smaller window (or a narrow one) wraps the settings onto two lines.

### In a hand

![The page on a phone: celtic drummed by ska, the song's bar, the equalizer, the transport, the tabs and the grid of genres](docs/phone.png)

`--touch` opens the window laid out for a finger, as the page lays itself out on a phone or a tablet (and in any window too narrow for the desk's). Nothing in it needs a right button, a wheel or a keyboard:

- **What is playing**, at the top: the genre and its drummer, the song's line, a star that keeps the song among the favorites, and the song's bar to drag.
- **The equalizer**, where the screen has room for one (a phone held on its side shows it beside the selector).
- **BACK, STOP and NEXT**, a row of their own.
- **Five tabs**, and under them the one chosen:
  - MUSIC: the grid of genres; a tap has one write the music.
  - DRUMS: the same grid; a tap puts one on drums (the music's own genre: its own drums again).
  - SOUND: the volume and the six effects, a slider each, and ALL EFFECTS 100%.
  - SONG: the song's id (a tap copies it), COPY, SHARE, PASTE and KEEP, the FAVORITES, EXPORT MP3, and the songs' length (AUTO, 15 s shorter or longer, or the slider).
  - MORE: how the music is made, and FULLSCREEN where there is one.

Rows are a finger's height: the picture is scaled so that one of its pixels is one and a half to two of the screen's own (CSS) pixels, which makes a button 36 to 48 of them tall. A button acts when the finger lifts on it, so a finger that slides off does nothing; a finger held on anything for half a second is told what it does (and lifting then does nothing more), as a mouse resting on it is at a desk.

## Song length

A song is as long as the composer writes it (about two minutes, from one to five) until a length is asked for: `--length 3:00`, the slider, `[` and `]`, or a length typed. Then each song steers for it as it plays: at a section's start, or every second bar of a main section, it turns to its outro early when going on would run long, or back to a main section (the earliest whose sections up to the outro fit) when it would end short. So songs keep their intro, form and ending, and land within a few seconds of the mark (asked 1:30, 3:00 or 6:40, every genre's songs came within 6 s). The shortest a song can be is its intro, four bars of its first main section and its outro (30 s to a minute). A new length applies to the song playing at its next turn.

## Start, stop and replay

Stop fades out in 30 ms and holds the music where it is; start goes on from there. A genre, drummer or next song chosen while stopped begins at once, from its start, when it plays again. Replay plays the song playing again from its start, crossfading at the next bar line as a genre change does: the engine is kept as it was when each song began, so the replay is the same music, note for note.

## Volume

`-` and `+` (or `=`) turn it down and up, 5% a step, from 0 to 100%; the window and the page have a slider for it, and `--volume 60` starts at 60%. The scale is cubic, as PulseAudio's volumes are, so each step sounds about as much louder: 50% is an eighth of the full level (−18 dB). A change eases in over the next buffer (85 ms), with no click. It is how loud it plays and nothing more: the equalizer shows the music at its full level, and an export is at full level whatever the volume. The page remembers its volume in the browser; the desktop app starts at 100% (or `--volume`) each time.

## Effects

Six effects turn what you hear from 0 to 500%, each 10% a step: sliders in the window and the page (EFFECTS, or A), the keys below, and flags. 100% is the genre as it comes, the music to the bit as it was without them; 0 is none.

| effect | keys | flag | 0% | past 100% |
| --- | --- | --- | --- | --- |
| reverb | `7` `8` | `--reverb` | none | wetter, four times at 200%, its tail longer; at 500% a cathedral's |
| echo | `9` `0` | `--echo` | none | an echo of its own, three steps behind (a dotted eighth, in time with the song), repeating the lead, keys, arpeggio and bells, its repeats longer the more of it |
| chorus | `;` `'` | `--chorus` | none | the genre's own (an 80s polysynth's, a pad's) and copies of the keys, pads, guitars, tunes and a little of the bass, swung a little out of tune, wider the more of it |
| width | `5` `6` | `--width` | mono | the sides louder than the middle: wider than the speakers |
| bass | `1` `2` | `--bass` | none below about 150 Hz | twice as loud at 200%, five times at 500% |
| treble | `3` `4` | `--treble` | none above about 3.5 kHz (dull) | twice as loud at 200%, five times at 500% |

The genres' own reverbs are quiet (25 to 35 dB under the music in rock, ska and celtic, drier than most records), and some genres have far more than others, so past 200% the reverb is held to 6 dB over the music and the whole kept as loud as it was at 200%: ambient at 500% is a wash, and rock a hall. The width, bass and treble change the balance, not the loudness: the whole is kept as loud as it came in. The reverb and echo add a little; with all six at 500%, the four genres measured came out 1.4 to 1.9 times as loud as at 100%.

They change the room, not the music: a song's id stays the same, and an export (X, EXPORT MP3, `--export`) is made with them, its tag giving the flags that make it again. The page remembers them in the browser; the desktop app starts at 100% (or the flags) each time.

## Song ids

Every song has an id, shown at the top of the terminal, the window and the page: `ska.2817.1.2` is ska from seed 2817, the run of songs begun by its first skip or genre change (0 is the first run), and that run's second song. A length asked is added in seconds (`.180s`), and how it is made in letters: `v` written with more variety (as new songs are; an id without it is a song as songs were first written, and still plays as that song), `o` optimised, `t` network tunes, `s` the synthesiser's instruments, `n` the network's (`celtic.5.0.2.180s.tnv`). The id plays the song again, later or elsewhere: `musicbox ska.2817.1.2`, D and typing it (in the window or the page), or the page's address (`bhoult.github.io/musicbox/#ska.2817.1.2`, which follows the song playing). It sets the genre, the length and the settings it gives, and the music goes on from that song as it would have. The page takes a genre there too (`#celtic`, `#polka+techno`).

**How exactly.** The networks have fixed weights and their own seeded dice, so nothing in the music is left to chance: a song from its id has the same notes, form, instruments and settings, on the desktop and in the browser alike (in a few genres the chords depend on whether the recordings are there: without them the desktop's ids say `s`). A test (`ids_make_the_music_they_did`) holds 72 songs, across every genre, to the notes they have. The first song of a run comes back to the byte. A later one has the same notes, with small differences in the sound (which recording of a drum plays, the noise) when gone to from its id; an export from its id (`--export ID`, or the page's EXPORT MP3) plays the songs before it in its run to get there, and is the same to the byte as the song as it first played, in the same build. An id ending in `~` was made after the length changed earlier in its run, or while it played: the songs before it were steered to another length, so its notes may come out otherwise.

**Back and forward.** The songs played are kept in order, the last twelve as each began. B plays the song playing from its start, or, in its first 3 seconds, the one before it; after going back, the next song is the one that came next (as it played, with its length and settings), until another genre or song is chosen. These come back as they played, at once.

**A point in a song.** The window's and the page's bar, and , and . (10 s back and on), go to a point in the song playing: the bars before it are composed again from the song's start, not played, so the music goes on at once from the start of the bar then, with a short crossfade.

### Copy, paste and favorites

COPY (C, or a click on the id) puts the song's id on the clipboard; PASTE (V) plays the song whose id is there. What is pasted can be the id, a link to the page playing it (its address), or a command with it in (`musicbox ska.2817.1.2`). Ctrl-C and Ctrl-V do the same, in the window and the page, and Ctrl-V pastes into the field D opens (a browser may ask before PASTE reads the clipboard; Ctrl-V it never does). The terminal copies by asking the terminal (OSC 52, which most allow); to paste there, press D or V and paste. The star (K) keeps the song among the favorites, or lets it go; FAVORITES lists them, a click playing one. The desktop app keeps them in `~/.local/share/musicbox/favorites.txt`, an id a line with the genre after it (edit it as you like: the first word of a line is its id, and the rest is kept); the page keeps its own in the browser, the same lines.

## Saving a song

X (or the window's EXPORT MP3) saves the song playing, on its own, from its start to its end and a few seconds' ring-out, to `~/Music/musicbox/ID.mp3`, named by its id. It is rendered again from the song's start, faster than it plays (a three-minute song in two or three seconds), so the music goes on meanwhile. The MP3 is VBR at about 190 kbps, made by LAME's library (libmp3lame0 on Debian and Ubuntu), which musicbox loads only when it exports; its ID3 tag has the genre, the song's meter, tempo and key, its id, and the command that makes it again:

```
target/release/musicbox --export ID OUT.mp3
target/release/musicbox --export GENRE OUT.mp3 --seed SEED --song K [--length L] [--tuned] [--net-tunes] [--voices V] [--variety less]
```

`--export` renders a song by its id, or the Kth song (1 by default) of a genre and seed, alone; a name ending in .wav writes a WAV instead (no LAME needed).

## In the browser

[bhoult.github.io/musicbox](https://bhoult.github.io/musicbox/) is the desktop app compiled to WebAssembly (1.9 MB): its composer, its synthesiser and its window. The page draws the window with the window's own code (`src/gui.rs`), pixel for pixel as the desktop draws it, at the same whole scale for the page's size, and takes the same keys, clicks, wheel and panels. What the window's actions do is the desktop's code too (`src/app.rs`). The one difference is that a page has no window to close and no program to quit: CLOSE and QUIT are not there, and G and Q do nothing (Esc puts a panel away). A browser plays nothing until asked, so the first key, click or tap starts the music.

On a phone or a tablet (wherever a finger is the pointer) the page lays the window out [for a hand](#in-a-hand), upright or on its side, and can be put on the home screen to open without the browser's bars around it. `?touch` in the address asks for that layout anywhere, and `?desk` for the desk's on a phone. The media keys, and the controls a phone's lock screen shows, stop and start the music, go to the next song or back, and move within one. EXPORT MP3 (X) downloads an MP3 of the song playing, named by its id, with the desktop's tag. The page encodes it with LAME too, compiled to WebAssembly (`docs/app/mp3/`, 133 kB, fetched with the first export), at a constant 192 kb/s: that build writes no info frame, which a VBR file needs for players to tell its length. The engine runs in a Web Worker a few tenths of a second ahead of an AudioWorklet that plays it, so writing a bar or starting a song never stalls the sound; the window is a second copy of the module on the page's own thread, handing the worker what its actions ask, and the equalizer is drawn from what the worklet plays.

It plays recorded instruments, as the desktop does, and fetches those a genre plays when it is first played; a line over the equalizer shows how far along they are. The first song does not wait for them: if they are not in after a second and a half it begins on the synthesiser, and goes over to them where it is once they come, at the next bar line (in some songs of rock, the 60s, 80s, 90s, 2000s and praise the chords depend on the instruments: there, at the next section). A change of genre or drummer is heard as soon, the same way. If they will not load, the synthesiser plays on and they are tried again, after a few seconds and then less often. SYNTH (or I) plays the synthesiser alone, with nothing to fetch. They are the desktop's recordings at 48 kHz, in stereo where they were recorded in stereo and to the end of each note's ring, compressed to Opus at 128 kb/s, near enough to the desktop's that they are hard to tell apart: 11 to 99 MB a genre, and 196 MB for all 28, against the desktop's 1.3 GB. Decoded, a genre's take up to 660 MB of the browser's memory (ska's, the most).

A phone or a tablet (and a computer that says it is short of memory) cannot hold that, so it gets a lighter copy of the same recordings (`docs/samples/lite/`): one channel at 24 kHz, at 40 kb/s, 3 to 35 MB a genre to fetch and 67 MB in all, a quarter to a half of the memory. Each instrument's stream comes in parts of a minute and a half, decoded and handed to the engine a little at a time. The page holds 300 MB of them at most: past that, the recordings of genres no longer playing are let go before the next genre's are fetched (what was playing goes on on the synthesiser until they are in). On a phone's screen in headless Chrome, six genres played one after another stayed 300 to 390 MB over the idle page, where the full recordings came to 950 MB for ska alone. EXPORT MP3 there makes the song on a second engine with a copy of the recordings the page holds, and lets it go when the file is saved: for ska that came to 670 MB over the idle page while it ran, 320 MB for gamelan. `?lite` in the address asks for the lighter copy anywhere, and `?full` for the full ones on a phone. NETWORK instruments fetch their networks as well (4.2 MB), and network tunes fetch celtic's (0.8 MB). Each is fetched once, when it is first needed, and kept by the browser (`docs/sw.js`, a service worker): the next visit has them at once, and the page and the genres played before open with no network. A new version of the page is still had as soon as there is one; `?fresh` in the address lets everything kept go. The recordings are in this repository, in `docs/samples/`, with their sources and licences (`README.md`, `SOURCES.md`, `licenses/`).

```
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown --manifest-path web/Cargo.toml
cp web/target/wasm32-unknown-unknown/release/musicbox_web.wasm docs/app/musicbox.wasm
cp models/index.tsv models/*.mbn models/*.mbt docs/app/models/
tools/web-samples.sh docs/samples  # the recordings for the page (needs ffmpeg with libopus)
tools/stamp-page.sh                # after any change in docs/app or docs/samples
python3 -m http.server -d docs     # then http://localhost:8000
```

`tools/stamp-page.sh` writes a hash of the page's files, and one of the recordings, into the address `docs/index.html` loads `app/app.js` from, and the page asks for every file with them. GitHub Pages lets a browser keep a copy of each file for 10 minutes, so without the stamps a new `index.html` could run with the `app.js` from before, and its controls would not work.

`tools/web-samples.sh` runs `musicbox --web-pack`, which plays 60 songs of each genre and 8 of each mix, at their own length (a third of them as songs first were, the rest with more variety), to see which recordings each uses. It writes them out as one stereo stream for each instrument: its recordings made in mono first, both channels the same, then those made in stereo, each to where it falls silent (a recording that two instruments share is stored once), and again for the lighter copy, in one channel at half the rate, a long stream cut into parts between its recordings. A mix fetches its two genres' recordings and whatever more it was heard to play. Anything a song plays that was never heard plays on the synthesiser in the browser, as a part with no recording does on the desktop. It then compresses each stream to Opus, and copies the samples' sources and licences in with them. `web/lib.rs` builds src/music.rs, the window (src/gui.rs) and what they use unchanged, and exports plain functions over the module's memory (no crates, no bindings generator); `docs/app/` is the page's JavaScript.

## The genres

| genre | |
| --- | --- |
| ambient | slow pads and choirs, bells, celesta, kalimba and harp over a drone, with wind or rain drifting through |
| techno | a kick on every beat, claps, an acid bassline, a rumble under the kick and the sidechain pumping |
| synthwave | arpeggios and pads, a synth lead, and a drum machine with the kick on one and three |
| lo-fi | a boom-bap beat under electric piano and a lazy lead, with vinyl crackle and tape wow |
| polka | oom on the beat and pah off it, with tuba and accordion |
| tavern | medieval jigs, reels and dances on lute, fiddle, whistle, hurdy-gurdy and frame drum |
| ska | Jamaican first wave, faster and straighter 2-tone, or third-wave ska-punk with choruses of distorted power chords under four horns |
| mariachi | a son jalisciense, huapango, ranchera valseada or polkeada, or bolero ranchero: violins and trumpets trading the tune in thirds and sixths over vihuela, guitar, guitarrón and harp |
| gamelan | gamelan in tunings of its own, not the piano's: Javanese court gamelan or Balinese gong kebyar (INDONESIAN until 2026-11-01; old ids that say so still play) |
| starconflict | a space-opera film score in John Williams's manner, its themes the composer's own: a heroic march, a dark march or a battle |
| celtic | the Irish and Scottish session: sets of reels, jigs and hornpipes, a pipe set, or a slow air on the harp |
| western | a spaghetti-western score in Ennio Morricone's manner, its tunes the composer's own: the duel, the ride or the lament |
| classical | a piano sonata's allegro (an Alberti bass under a tune in periods), a string quartet's minuet, or a baroque trio sonata (harpsichord, a walking continuo, two violins in thirds) |
| orchestra | a Romantic symphony's movement (the violins' theme, the horns' counter-line, a brass chorale, harp and timpani), a Viennese waltz, or a strings' adagio |
| rock | riff-driven hard rock, an arena anthem with its tune on the lead guitar, or a 12/8 blues shuffle in twelve-bar choruses, with solos |
| 60s | Motown-style soul (the snare on every beat, a tambourine, a running bass, horns), surf (a tremolo guitar deep in the spring, floor toms), or beat music (a twelve-string's jangle, harmonica) |
| 70s | disco (four on the floor, octave bass, strings, the funk guitar's 16ths), funk (the one, ghosted snares, clavinet, horns), or soft rock |
| 80s | synth-pop (a LinnDrum, a gated snare, FM keys, a polysynth's chorus), the power ballad, or new wave |
| 90s | eurodance (the off-beat bass, piano stabs, builds), grunge (a quiet verse, a loud chorus), or the R&B slow jam |
| 2000s | pop-punk, the R&B of pizzicato stabs and 808s, or electro-pop |
| 2010s | big-room EDM (builds and drops), tropical house, trap-pop, or the folk stomp |
| 2020s | nu-disco, amapiano (the log drum, the shaker, jazz piano), or afrobeats |
| kenyan | benga (the bass running through the chord, interlocking guitars, the kayamba's shaker), Kenyan rumba, or the Luo nyatiti lyre with its ongeng'o ring and the orutu fiddle |
| yoga | a meditation (a tanpura, a bansuri's slow tune, singing bowls), a flow (hand drums like a tabla's, kalimba), or a kirtan (harmonium, tabla, manjira) |
| elevator | bossa nova, lounge swing (brushes, a walking bass, vibraphone), or smooth (Rhodes, alto sax) |
| corporate | uplifting (piano eighths, pizzicato, a glockenspiel's hook), tech (four on the floor, plucks), or acoustic (strummed guitar, claps, a whistled hook) |
| worship | the ballad that builds from piano and pad to the band (an electric guitar's dotted-eighth echoes), a 6/8 hymn, or the anthem |
| praise | gospel (the piano's pushed chords, organ, choir stabs, tambourine and claps), a 12/8 shuffle, or contemporary praise |

The names `indonesian`, `keltic`, `spaghetti-western`, `space-opera`, `orchestral`, `symphony`, `sixties` (and the other decades in words, or as `1960s`), `benga`, `meditation`, `muzak`, `easy listening`, `lounge` and `gospel` work too, and `60's` is `60s`.

The sixteen genres from classical on are each two to four styles, and one composer plays them (`src/music/styled.rs`): a style is a table in `src/music/styles.rs` of its meter, tempo, swing and modes, its chords, its form, its drums' lines, how its bass, chords, arpeggio, tune and second voice go, and its instruments. The tanpura, the singing bowl, the log drum and the 808 are the synthesiser's; every other instrument they play is a recording the first twelve use too.

The composer writes pieces of about two minutes (50 to 190 bpm). Each piece has its own key, mode, tempo, chord progressions, drum patterns, bassline, melody and a second voice answering it, laid out in sections with something changing every four bars. Within a piece the bass mutates at phrase ends, the melody comes back varied, and filters drift. The next piece usually moves to a neighbouring key. It never loops, though each genre keeps its style. Written with more variety, as new songs are ([below](#how-it-is-made)), a piece also draws its beat, its players, how its bass and chords go and the turns of its form, from more than its style first had.

**Mixes.** Two genres joined with `+` (or chosen with the drummer keys) make a mix. The first writes the music: its form, meter, chords and tunes. The second drums it: its beat fitted to the first's meter, its kits and effects, and a tempo 60% of the way to its own. Each part gets an instrument from each genre. Any of the 756 pairs plays.

## Recorded instruments

Every genre plays recordings of real instruments once `tools/get-samples.sh` has fetched them. Without them, a small synthesiser plays everything: band-limited oscillators, resonant filters, FM bells and electric piano, and synthesised drums.

```
tools/get-samples.sh                          # about 1.3 GB into ~/.local/share/musicbox/samples
target/release/musicbox --samples-list        # what loads
target/release/musicbox mariachi --no-samples # the synthesiser alone
```

The script needs git, curl, ffmpeg and python3. It also keeps about 3.5 GB of git clones and 2.7 GB of zips (and what it unpacks of them) in `~/.cache/musicbox/samples-src`, which can be deleted afterwards. Run again after an update, it adds what is new and rebuilds the bank from what it kept (under a minute here). If fleece's samples are already in `~/.local/share/fleece/samples` and musicbox's own directory doesn't exist, musicbox reads fleece's. `--samples DIR` reads any other directory.

The recordings come from four sources:
- MuseScore General 0.2: MIT; FluidR3 by Frank Wen, FluidR3Mono by Michael Cowgill, adapted by S. Christian Collins.
- Versilian Studios' VS Chamber Orchestra 2: Community Edition and Versilian Community Sample Library: CC0.
- Karoryfer Samples' Big Rusty Drums, Black And Blue Basses, Black And Green Guitars, Meatbass and Shinyguitar: CC0.
- FreePats' Spanish Classical Guitar and Electric Guitar FSBS (dist1): CC0.

The SoundFont plays most of the instruments, but its band instruments hold each note on a loop of a few cycles of the wave, which is what a sound chip does. So where a deeper recording could be had freely, it stands in for the SoundFont's wherever a genre asks for that instrument, at the level of what it stands in for (note by note for the guitars and the upright bass, layer by layer for the kit and the electric basses), so a genre keeps the balance it was set at:

| the SoundFont's | played by | what was taken |
| --- | --- | --- |
| acoustic kits (Standard, Room, Power, Jazz) | Big Rusty Drums | each hit's close microphones and overheads mixed as the kit's own program mixes them; a few dynamics, two takes |
| fingered and picked electric bass | Black And Blue Basses | every note, two dynamics, two takes; each note brought into tune (some were a quarter of a semitone out) |
| clean and funk electric guitar | Black And Green Guitars (a Gretsch hollowbody) | two dynamics, two takes, every other fret |
| palm-muted guitar | the same guitar, damped as it is played | four takes |
| upright bass | Meatbass (a 1958 double bass, plucked) | its two softer dynamics, two takes |
| steel-string guitar | Shinyguitar (an archtop, its microphone) | three dynamics |
| nylon-string guitar | Spanish Classical Guitar | 39 notes, one dynamic, one take |
| distorted and overdriven guitar | Electric Guitar FSBS dist1 (a Fender through an amplifier) | two dynamics, two takes |

Every one was brought into tune note by note (within 5 cents now, but for two of the damped guitar's short notes at 6 and 7). The taggers ([below](#checked-against-real-music)) read the guitars and the upright bass as a little less of a chip's on the whole, better in celtic, bossa, kenyan, mariachi and tavern, and worse in the 60s' beat music, ska and lounge; on the distorted guitar they split (less video-game music in rock, more chiptune in rock and pop-punk), so that one is a row of `GM_RECORDED` in `src/samples.rs` to take out if it does not please. They measure likeness to a label, not how good it sounds.

`SOURCES.md` and `licenses/` in the samples directory list everything taken. The bank takes about 1.3 GB of memory and loads before the first note (under a second here), so every piece plays on it.

## How it is made

Four settings change how the music is made. Each is in every interface: a key in the terminal and the window, a row of buttons in the window and the page, and a flag for playing, `--wav` and `--export`. Changing one plays the song playing again from its start, made the new way, so the two can be heard one after the other (the variety writes it again: another song). As they come, songs are written with more variety, tuned as written, their tunes the rules' and their instruments recorded.

| setting | choices | key | flag |
| --- | --- | --- | --- |
| variety | less, more | W | `--variety more\|less` |
| tuning | as written, optimised | O | `--tuned` |
| tunes | rules, network | M | `--net-tunes` |
| instruments | synth, recorded, network | I | `--voices synth\|recorded\|network` |

- **More variety:** what a song has to draw on besides its style's own, so that a genre's songs are less alike and a song changes more as it goes (`src/music/varied.rs`). This is the default. An id with `v` uses the current composer, so a favorite saved before the phrasing changes may sound different. An id without `v` uses the original rules. The next run of songs (NEXT SONG, another genre or drummer) uses the listener’s own variety setting again. For the sixteen genres from classical on, a piece draws:
  - its drums: the style's lines, or one of 34 pairs written for the styles, any plain line maybe another of its kind (a kick, a backbeat with ghost notes, hats to suit the tempo, a ride, a shaker); each fill one of four shapes; and on the odd bars of a section a turn of the beat (a kick more, a ghost on the snare, the hats resting, a kick left out);
  - who plays some of its parts (41 styles have other players for one to four of them, each brought to the level of the one it stands in for), and how its bass, chords, arpeggio and second voice go, from one or two other ways that suit the style;
  - its chords from longer lists (every list at least four rows; 112 were added), the three rows a dozen styles shared half as often;
  - its form's turns: a long first verse or a half second one, a longer intro, a build or a breath before the last choruses, those choruses a key up or opening without their drums, a part sitting out half a section;
  - and its tunes as they come round: a verse or chorus come again has a cell written anew or its close changed, a hook is no longer one bar eight times, and the last choruses may double the tune an octave up.

  **Phrasing.** For these genres and for synthwave, lo-fi, ambient and techno, the composer writes melodies from idiomatic rhythmic motifs with contour arches and stepwise cadence approaches, and fits each figure to its chords at once (`src/music/phrasing.rs`). Strong notes land on chord tones. The notes between them move through the scale, following the rise and fall of the motif. Long notes favor pitches shared by both chords at a change. A sung line leaves room for an answer before its next phrase, solos build in two-bar chord-aware phrases with breathing room, counter-lines and guide tones move smoothly by voice leading, and chord voicings glide across triads, sevenths and ninths. Accompaniment parts breathe over four- and eight-bar phrases with kick-locked or scalewise walking bass, cleanly damped guitar strums, palm-muted power-chord grooves, and a subtle drum pocket.

  **Sound and room.** In this mode, the engine also adds a two-pole 180 Hz high-pass, pre-delay, stereo early reflections and subtle comb modulation to the room reverb; gentle low-cut filters on non-bass channels; velocity-sensitive tone darkening and curved attacks; per-note analog micro-warmth and body-shaped plucked strings on the synthesiser; and subtle harmonic glue before the master limiter.

  The Celtic rules use the same approach on short notes, keeping the rhythm and the long notes where the tune settles. Across eight dance types the share of repeated pitches fell from 34% to 9% (`cargo test --release dance_figures -- --nocapture`). The guitar changes key with each tune in a set.

  Polka, tavern, ska and mariachi keep the shape of returning phrases as their chords change. Polka runs turn at the edge of the player's range, and the tuba walks into the next strain's opening note. Tavern cuts and rolls use the local scale. In a jig the answering instrument waits for all three eighths of the first beat.

  In first-wave ska the guitar, organ and piano follow the horns' and drums' shuffle. The lower horns leave room for changes in the lead on a repeat. Mariachi violins and trumpets build toward the third bar of a phrase, ease off for the answer and settle their long harmonies on chord tones.

  Gamelan uses the ensemble's own tuning. The Javanese parts lean into the fourth beat and vary the high bonang on repeats. Balinese players change their interlocking pattern on alternate cycles. Both ensembles end together and let the final gong ring.

  The western and space opera vary the return of a theme, and the duel and lament have a second progression. The strings follow changes of meter, including a short or long bar in the middle of a phrase. Techno has more chords by mode.

  Over 40 songs a genre, less against more (`cargo test --release variety_table -- --ignored --nocapture`):

  | genre | different drum bars | chord progressions | bands | bars a song repeats |
  | --- | --- | --- | --- | --- |
  | rock | 21 → 431 | 20 → 28 | 5 → 19 | 7% → 7% |
  | 60s | 35 → 639 | 20 → 25 | 10 → 33 | 8% → 2% |
  | 70s | 26 → 253 | 22 → 29 | 18 → 27 | 15% → 5% |
  | 80s | 25 → 233 | 19 → 27 | 27 → 33 | 7% → 6% |
  | 90s | 27 → 300 | 19 → 26 | 11 → 26 | 24% → 14% |
  | 2000s | 33 → 320 | 14 → 22 | 13 → 19 | 26% → 13% |
  | 2010s | 27 → 124 | 15 → 22 | 14 → 28 | 31% → 20% |
  | 2020s | 25 → 136 | 21 → 28 | 23 → 32 | 9% → 4% |
  | kenyan | 23 → 250 | 16 → 22 | 4 → 16 | 9% → 7% |
  | elevator | 19 → 122 | 10 → 11 | 13 → 28 | 5% → 3% |
  | corporate | 21 → 161 | 10 → 15 | 15 → 31 | 14% → 6% |
  | worship | 17 → 147 | 11 → 14 | 22 → 29 | 15% → 8% |
  | praise | 32 → 333 | 17 → 26 | 14 → 31 | 9% → 3% |
  | classical | none | 29 → 31 | 7 → 15 | 20% → 16% |
  | orchestra | 4 → 18 | 19 → 21 | 25 → 31 | 15% → 11% |
  | yoga | 3 → 4 | 16 → 20 | 19 → 27 | 22% → 11% |

  Both settings use the same tempo ranges and drum kits.
- **Optimised tuning:** each genre's mix as an optimiser set it, so that its songs sound more like the genre's real recordings to the taggers that checked them ([below](#checked-against-real-music)): each channel's level and stereo width, the low and high shelves, the reverb, the tempo (within 12%), the swing, and how late the hits come. The notes stay as written. Six genres have a setting: ambient, techno, lo-fi, ska, gamelan and starconflict. The other 22 play as written either way, and a mix takes the setting of its first genre. The taggers turned out to like a brighter, more melody-forward mix than the recordings have, so a setting was kept only where the songs' loudness and brightness, measured directly, stayed near the recordings'.
- **Network tunes:** celtic's reels, jigs, hornpipes, marches and airs written by a small network (a GRU, 0.8 MB) that learned 1,061 tunes from O'Neill's *Music of Ireland* (1903), as the O'Neill's Project transcribed them. The rest of the piece (its chords, form and instruments) is the rules' either way, so only the tunes change. The [network comparison](docs/neural.md) uses the original rules (LESS). Other genres keep their rules' tunes.
- **Network instruments:** 18 held-note instruments (violin, violins, violas, cellos, contrabass, trumpet, trombone, horn, tuba, tenor sax, flute, clarinet, oboe, bassoon, recorder, ocarina and harmonica, with trumpet both held and with vibrato) played by small networks in the manner of DDSP. 250 times a second, a network of 234 KB gives a note's loudness, how it is shared among 48 harmonics, its noise in 16 bands and its vibrato, and oscillators and filtered noise play that. Each learned from its own recordings and plays within half a dB of their level. Everything else plays from the recordings, so the networks need them installed. SYNTH is the synthesiser alone, as `--no-samples` has it.

The networks run on the CPU in musicbox's own code, in the window and the browser alike. They are in `models/`; `MUSICBOX_MODELS=DIR` reads them from another directory. How each was made, and what it measured: [docs/neural.md](docs/neural.md).

## To a file

```
target/release/musicbox --wav celtic 120 celtic.wav --seed 7
target/release/musicbox --wav western+celtic 90 ride.wav --ending natural --fade 3
```

`--wav GENRE SECONDS OUT.wav` renders 16-bit stereo at 48 kHz, faster than real time. It then prints the pieces it holds and some statistics about the composition. `--ending natural` winds the music down to an ending of its own; `fade` fades it over the last 4 s; `cut` (the default) stops where the time runs out. `--fade SECS` fades it in over half of SECS. The settings' flags (`--variety`, `--tuned`, `--net-tunes`, `--voices`) apply here too.

## Checked against real music

Each genre was measured against recordings of the real thing, and the clearest differences fixed. The method, the numbers before and after, and what changed are in [docs/validation.md](docs/validation.md); in short:

- **The references:** 228 recordings, 20 or so a genre (6 for mariachi), all public domain or Creative Commons, from the Internet Archive, Wikimedia Commons, the Free Music Archive and Musopen. For a Williams-style space opera and a Morricone-style western none are open, so those genres were measured against the nearest open music. `tools/validate/refs-manifest.csv` lists each with its source and licence.
- **The judges:** neural networks trained on millions of real recordings, used only to measure: Essentia's Discogs-EffNet (400 Discogs styles, and an embedding in which similar music lies close), its MTG-Jamendo instrument tagger, and Google's YAMNet (AudioSet's 521 sounds). None of them makes any of musicbox's sound; the optimised tuning ([above](#how-it-is-made)) is the one place their verdict steers it. Alongside them, signal measures: tempo, loudness, the spectrum's balance, stereo width, onsets.
- **What they found, and what changed:** polka's loud bass drum on every beat made the tagger hear chiptune and synth-pop (polka 0.02): played light under the tuba, as a polka band's drummer does, it reads as polka (0.18, its top style). Synthwave had its pads buried under the bass and kick, and was nearly mono: they came forward, with a polysynth's chorus. Gamelan was over three times as bright as real gamelan; tavern and synthwave too heavy below, lo-fi too muffled, the space opera too bright: each was rebalanced. Mariachi's recorded violins and trumpets had lost the wide vibrato the style has.
- **The sixteen genres from classical on, against records:** measured against a private collection of 115 pop and rock records (only analysed; nothing of them is in this repository). Every genre read to the taggers as chiptune and video-game music many times more than records do. In the styled genres the kick was most of the energy and the tune almost none, and the stereo near mono: each band style now has a balance measured a channel at a time (`tools/validate/balance.py`), the rhythm guitars double-tracked. The SoundFont's electric bass was most of the chip, and is played darker (or as an upright where the period has one), and its recordings that hold a note on a loop of a few cycles are kept alive. Then the SoundFont's acoustic kits and electric basses gave way to recordings (Karoryfer's, CC0), which took the chiptune reading of rock and the 2000s down to a third of what it was. The band genres still read as chip more than records do; docs/validation.md has the numbers.
- **Earlier, for the sixteen:** a gated synthesiser's snare and 808 hats made 80s read as chiptune, and so did benga's bass running in 16ths high up; flat eighths on the hats made rock read as electronic.

```
tools/validate/get-models.sh                 # the taggers (41 MB)
tools/validate/render.sh after               # 8 songs a genre
uv run tools/validate/critic.py ours.jsonl ~/.cache/musicbox/validate/ours/after
uv run tools/validate/report.py refs.jsonl ours.jsonl
uv run tools/validate/balance.py             # the band styles' balance, a channel at a time
```

## Files

| file | contents |
| --- | --- |
| `src/music.rs`, `src/music/` | the composer, the synthesiser and the player (fleece's); the later genres each in a file of their own; the styled genres' composer (`styled.rs`) and their styles (`styles.rs`); what a song written with more variety draws on (`varied.rs`) and how it fits a melody to the chords (`phrasing.rs`) |
| `src/samples.rs` | the sampler: SoundFont and multisample loading (fleece's) |
| `src/tap.rs` | what the player hands the displays: the last second of sound and what is playing |
| `src/spectrum.rs` | the equalizer's FFT and bars |
| `src/app.rs` | what the actions do, for the terminal, the window and the page alike, and what they show besides the music |
| `src/term.rs` | the command line's display and keys |
| `src/gui.rs`, `src/look.rs`, `src/font.rs` | the window, its colours and icons, and its 5x7 font (from FRAKTAL256) |
| `tools/look/shoot.mjs` | pictures of the window at every size, and how long it takes to draw, from the page's module in node |
| `src/sdl.rs` | the SDL2 calls: the sound device, the window and the clipboard; in the browser, the page's canvas in the window's place |
| `src/favorites.rs` | the favorites, and finding a song's id in what was pasted |
| `src/mp3.rs` | MP3s, by LAME's library, loaded when wanted |
| `src/net.rs` | the network instruments: the networks, and the oscillators and noise that play them |
| `src/tunes.rs` | the tunes network: the GRU and how it writes a part |
| `src/music/tuned.rs` | the optimiser's knobs, and each genre's settings |
| `models/` | the networks (`index.tsv` lists them); `docs/app/models/` is the page's copy |
| `src/time.rs` | the clock the displays read: std's, or in the browser the page's |
| `web/lib.rs`, `docs/index.html`, `docs/app/`, `docs/sw.js` | the browser version: the WebAssembly build (the engine for the worker, the window for the page), and the page, its worker and its audio worklet; `docs/app/mp3/`, its MP3 encoder |
| `docs/manifest.webmanifest`, `docs/icon-*.png`, `tools/page-icons.py` | the page on a phone's home screen: its name and icons, and what draws them |
| `tools/get-samples.sh`, `tools/samples_manifest.py` | fetch and prepare the recorded instruments |
| `tools/web-samples.sh` | the recorded instruments for the page, as Opus |
| `tools/stamp-page.sh` | puts a hash of the page's files on the addresses it loads them from |
| `tools/install.sh`, `tools/musicbox.svg` | installs it for the user, with a launcher and its icon |
| `docs/samples/` | what it made: the page's recordings, with their sources and licences |
| `tools/neural/` | the networks' training: `tunes.py` and `TUNES.md` (its sources and credits), `voices.py` |
| `tools/tune/` | the optimiser |
| `tools/validate/` | the measuring against real music: the taggers, the renders, the comparison, the references' list, the band styles' balance, and how alike a genre's songs are (`variety.py`) |
| `docs/validation.md` | what was measured, and what changed |
| `docs/neural.md` | the three settings learned from real music: how each was made, and what it measured |

## Requirements and licence

- Linux on x86-64 (glibc), and Rust 1.88 or newer (edition 2024). No crates.
- libSDL2, which plays the sound and opens the window. The build links `/usr/lib/x86_64-linux-gnu/libSDL2-2.0.so.0`; set `SDLLIB=/path/to/libSDL2-2.0.so.0` at build time if yours is elsewhere.
- Sound goes through SDL's default output, or `pacat` (PulseAudio or PipeWire) if SDL cannot open a device.
- MP3 export: LAME's library (`libmp3lame.so.0`), if it is there. Without it, export to .wav.
- The browser version: any current browser (WebAssembly and AudioWorklet). Making its recordings: ffmpeg with libopus.
- Only to train the networks or run the optimiser: Python and uv (PyTorch's CPU build; Essentia for the optimiser). Playing needs neither.

GPL v3 or later (see `LICENSE`). The page's MP3 encoder in `docs/app/mp3/` is LAME (LGPL 2 or later) and wasm-media-encoders' loader (MIT); its README gives their sources.
