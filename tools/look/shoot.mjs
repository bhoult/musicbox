// Pictures of the window, without a window: the page's module run in node, a
// song played on its synthesiser into the window's equalizer on a clock of
// this script's own, and the picture it draws written as a PNG at its scale.
// The same song at the same moment draws the same picture every time.
//
//     node tools/look/shoot.mjs MODULE.wasm OUTDIR [shot ...]   (all by default)
//     node tools/look/shoot.mjs MODULE.wasm --time              (how long a frame takes)
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { deflateSync, crc32 } from 'node:zlib';

const [wasm, out, ...only] = process.argv.slice(2);
const module = new WebAssembly.Module(readFileSync(wasm));

// each picture: the song, its moment (s), the screen (its pixels, and how
// many of them to one of the page's), a finger's or a mouse's, and what is done to it
const DESK = { w: 1280, h: 720, dpr: 1 };
const HAND = { w: 1170, h: 2100, dpr: 3, touch: true };
const SHOTS = {
  desk: { ...DESK, id: 'mariachi+techno.11.0.1.sv', at: 24 },
  ska: { ...DESK, id: 'ska.2817.0.1.sv', at: 31 },
  ambient: { ...DESK, id: 'ambient.5.0.1.sv', at: 40 },
  effects: { ...DESK, id: 'celtic.7.0.1.sv', at: 30, keys: 'a' },
  keys: { ...DESK, id: 'celtic.7.0.1.sv', at: 30, keys: '?' },
  tip: { ...DESK, id: 'rock.3.0.1.sv', at: 30, mouse: [330, 556] },
  stopped: { ...DESK, id: 'rock.3.0.1.sv', at: 30, stopped: true },
  large: { w: 1920, h: 1080, dpr: 1, id: 'gamelan.4.0.1.sv', at: 36 },
  favorites: { ...DESK, id: 'ska.2817.0.3.v', at: 20, click: [1064, 73] },
  short: { ...DESK, w: 1366, h: 590, id: 'rock.3.0.1.sv', at: 30 },
  loading: { ...DESK, id: 'lo-fi.6.0.1.sv', at: 5, stopped: true, loading: [5, 12] },
  drums: { ...DESK, id: '70s+polka.3.0.1.sv', at: 30, click: [500, 527] },
  fault: { ...DESK, id: 'rock.3.0.1.sv', at: 30, say: ['no song\'s id on the clipboard', 1] },
  note: { ...DESK, id: 'rock.3.0.1.sv', at: 30, say: ['copied rock.3.0.1.sv', 0] },
  handdrums: { ...HAND, id: 'western+polka.6.0.1.sv', at: 24, tab: 1 },
  start: { ...DESK, id: 'celtic.7.0.1.sv', at: 1, waiting: true },
  small: { w: 480, h: 300, dpr: 1, id: 'synthwave.9.0.1.sv', at: 30 },
  hand: { ...HAND, id: 'celtic+ska.2817.0.2.sv', at: 16 },
  handsound: { ...HAND, id: 'lo-fi.6.0.1.sv', at: 24, tab: 2 },
  handsong: { ...HAND, id: 'western.6.0.1.sv', at: 24, tab: 3 },
  handmore: { ...HAND, id: 'western.6.0.1.sv', at: 24, tab: 4 },
  side: { w: 2532, h: 1170, dpr: 3, touch: true, id: 'tavern.8.0.1.sv', at: 24 },
  tiny: { w: 208, h: 360, dpr: 1, touch: true, id: 'starconflict+synthwave.8.0.1.sv', at: 24 },
};

function text(x, p, n) {
  return new TextDecoder().decode(new Uint8Array(x.memory.buffer, p, n));
}
function withText(x, s, f) {
  const b = new TextEncoder().encode(s);
  const p = x.mb_alloc(b.length);
  new Uint8Array(x.memory.buffer, p, b.length).set(b);
  const r = f(p, b.length);
  x.mb_free(p, b.length);
  return r;
}

function open(shot) {
  let ms = 1000;
  const env = { now_ms: () => ms };
  const x = new WebAssembly.Instance(module, { env }).exports;
  const w = x.mb_new(0, 1, 0, 0);
  const id = JSON.parse(text(x, withText(x, shot.id, (p, n) => x.mb_song_id(w, p, n)), x.mb_text_len(w)));
  if (!id) throw new Error(`not an id: ${shot.id}`);
  withText(x, shot.id, (p, n) => x.mb_go(w, p, n));
  const fav = 'ska.2817.0.3.v\nceltic+ska.2817.0.2.180s.v\n';
  const u = withText(x, fav, (p, n) => x.mb_ui_new(id.primary, id.drums, Number(id.seed), 0, id.opts, 0, 80, 100 | 100 << 10 | 100 << 20, 100 | 100 << 10 | 100 << 20, p, n));
  x.mb_ui_device(shot.touch ? 1 : 0, 1);
  x.mb_ui_resize(shot.w, shot.h, shot.w / shot.dpr, shot.h / shot.dpr);
  x.mb_ui_nets(18, 1);
  if (!shot.waiting) x.mb_ui_started(u);
  const ring = new Float32Array(4096);
  const N = 800; // a frame at 60 a second
  const step = (draw) => {
    const p = x.mb_render(w, N);
    const s = new Float32Array(x.memory.buffer, p, 2 * N);
    ring.copyWithin(0, N);
    for (let i = 0; i < N; i++) ring[4096 - N + i] = 0.5 * (s[2 * i] + s[2 * i + 1]);
    ms += N / 48;
    if (!draw) return 0;
    if (shot.waiting) return x.mb_ui_frame(u);
    const q = x.mb_alloc(4 * 4096);
    new Float32Array(x.memory.buffer, q, 4096).set(ring);
    x.mb_ui_tap(u, q, 4096);
    x.mb_free(q, 4 * 4096);
    const np = x.mb_now(w);
    withText(x, text(x, np, x.mb_text_len(w)), (p, n) => x.mb_ui_now(u, p, n));
    const t = performance.now();
    x.mb_ui_frame(u);
    return performance.now() - t;
  };
  return { x, u, w, step, still: (m) => ((ms += m), x.mb_ui_frame(u)) };
}

function png(rgba, w, h, k) {
  const [W, H] = [w * k, h * k];
  const raw = Buffer.alloc(H * (1 + 3 * W));
  for (let y = 0; y < H; y++)
    for (let x = 0; x < W; x++) {
      const [s, d] = [4 * (((y / k) | 0) * w + ((x / k) | 0)), y * (1 + 3 * W) + 1 + 3 * x];
      raw[d] = rgba[s]; raw[d + 1] = rgba[s + 1]; raw[d + 2] = rgba[s + 2];
    }
  const chunk = (t, b) => {
    const c = Buffer.alloc(12 + b.length);
    c.writeUInt32BE(b.length, 0);
    c.write(t, 4, 'latin1');
    b.copy(c, 8);
    c.writeUInt32BE(crc32(c.subarray(4, 8 + b.length)), 8 + b.length);
    return c;
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(W, 0); head.writeUInt32BE(H, 4); head[8] = 8; head[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', head), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

if (out === '--time') {
  for (const name of ['desk', 'large', 'hand']) {
    const s = open(SHOTS[name]);
    for (let i = 0; i < 300; i++) s.step(true);
    const t = [];
    for (let i = 0; i < 900; i++) t.push(s.step(true));
    t.sort((a, b) => a - b);
    console.log(`${name}: a frame ${t[450].toFixed(3)} ms (median), ${t[855].toFixed(3)} ms (95th)`);
  }
} else {
  mkdirSync(out, { recursive: true });
  for (const [name, shot] of Object.entries(SHOTS)) {
    if (only.length && !only.includes(name)) continue;
    const s = open(shot);
    const frames = Math.round(shot.at * 60);
    for (let i = 0; i < frames; i++) s.step(i > frames - 240);
    const { x, u } = s;
    if (shot.tab !== undefined) {
      // (the tabs are above the first line drawn from edge to edge under them)
      const [w, h] = [x.mb_ui_width(), x.mb_ui_height()];
      const px = new Uint32Array(x.memory.buffer, x.mb_ui_picture(), w * h);
      const PANEL = 0xff211a14; // (the equalizer's)
      const line = (y) => px[y * w + 6] !== px[0] && px[y * w + 6] !== PANEL && px.subarray(y * w + 6, y * w + w - 6).every((c) => c === px[y * w + 6]);
      let y = Math.round(h / 4);
      while (y < h && !(line(y) && line(y + 1) && !line(y + 2))) y++;
      const css = shot.w / shot.dpr / w;
      const at = [Math.round((6 + ((shot.tab + 0.5) / 5) * (w - 12)) * css), Math.round((y - 10) * css)];
      x.mb_ui_finger(0, ...at);
      x.mb_ui_finger(1, ...at);
      s.step(true);
    }
    for (const k of shot.keys ?? '') x.mb_ui_key(k.charCodeAt(0), 0);
    if (shot.mouse) x.mb_ui_motion(...shot.mouse);
    if (shot.click) {
      x.mb_ui_button(1, ...shot.click, 1);
      x.mb_ui_button(0, ...shot.click, 1);
    }
    if (shot.say) withText(x, shot.say[0], (p, n) => x.mb_ui_say(u, shot.say[1], p, n));
    if (shot.loading) x.mb_ui_loading(u, ...shot.loading);
    if (shot.stopped) x.mb_set_playing(s.w, 0);
    for (let i = 0; i < (shot.stopped ? 180 : 45); i++) s.step(true);
    const [w, h] = [x.mb_ui_width(), x.mb_ui_height()];
    const k = Math.max(1, Math.min(2, Math.round(shot.w / w)));
    writeFileSync(`${out}/${name}.png`, png(new Uint8Array(x.memory.buffer, x.mb_ui_picture(), 4 * w * h), w, h, k));
    console.log(`${name}: ${w} x ${h}`);
  }
}
