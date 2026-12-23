// The speakers' end: plays the chunks the engine's worker makes, asking for
// more while less than AHEAD is queued, and tells the page what is playing
// as each chunk starts.

const AHEAD = 0.4 * 48000;
const FADE = 1 / 144;
const FALL = Math.exp(-1 / 48);

class Musicbox extends AudioWorkletProcessor {
  constructor() {
    super();
    this.queue = [];
    this.at = 0;
    this.queued = 0;
    this.asked = 0;
    this.src = null;
    // the last frame played, and how loud what comes is let through: an
    // underrun fades out from the one and what follows it fades in (3 ms),
    // so that neither clicks
    this.last = [0, 0];
    this.up = 1;
    this.port.onmessage = (e) => {
      this.src = e.data.port;
      this.src.onmessage = (ev) => {
        this.queue.push(ev.data);
        this.queued += ev.data.pcm.length / 2;
        this.asked = Math.max(0, this.asked - ev.data.pcm.length / 2);
      };
      this.ask();
    };
  }

  ask() {
    const want = AHEAD - this.queued - this.asked;
    if (this.src && want > 0) {
      this.src.postMessage({ need: want });
      this.asked += want;
    }
  }

  process(_inputs, outputs) {
    const [l, r] = outputs[0];
    let i = 0;
    while (i < l.length && this.queue.length) {
      const c = this.queue[0];
      if (this.at === 0) {
        this.port.postMessage({ now: c.now });
      }
      const n = Math.min(l.length - i, c.pcm.length / 2 - this.at);
      for (let k = 0; k < n; k++) {
        l[i + k] = c.pcm[2 * (this.at + k)];
        if (r) r[i + k] = c.pcm[2 * (this.at + k) + 1];
      }
      i += n;
      this.at += n;
      this.queued -= n;
      if (this.at * 2 >= c.pcm.length) {
        this.queue.shift();
        this.at = 0;
      }
    }
    for (let k = 0; k < i && this.up < 1; k++) {
      this.up = Math.min(1, this.up + FADE);
      l[k] *= this.up;
      if (r) r[k] *= this.up;
    }
    if (i) this.last = [l[i - 1], r ? r[i - 1] : 0];
    // (an underrun: down to silence till more comes)
    for (; i < l.length; i++) {
      this.last = this.last.map((x) => (Math.abs(x) < 1e-5 ? 0 : x * FALL));
      l[i] = this.last[0];
      if (r) r[i] = this.last[1];
      this.up = 0;
    }
    this.ask();
    return true;
  }
}

registerProcessor('musicbox', Musicbox);
