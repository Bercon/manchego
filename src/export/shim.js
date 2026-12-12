// The export shim (src/export/mod.rs): put in front of the intro's page, it gives the intro a
// virtual clock that the exporter advances one frame at a time, and catches its audio.
// - time: performance.now, Date.now, an <audio>'s and an AudioContext's currentTime read the
//   clock; requestAnimationFrame only queues, and __mx.run() runs the queue once; setTimeout and
//   setInterval fire on the clock (__mx.run() fires the ones due)
// - the clock stands at 0 until the intro starts its audio (play() or a buffer source's start())
//   or the exporter starts it (__mx.begin()); frame k is at k / fps after that
// - audio: the WAV blob behind a playing <audio>, or the AudioBuffer a source starts, kept for
//   __mx.upload(); nothing is played
// - CSS animations are paused and set to the clock; Math.random is seeded
(() => {
    const C = __MX_CONFIG__;
    const S = (window.__mx = { t: 0, t0: 0, started: false, q: [], ids: 0, devices: [], audio: null, el: null, blobs: new Map(), errors: [], seen: new WeakMap() });
    const begin = (S.begin = () => {
        if (!S.started) {
            S.started = true;
            S.t0 = S.t;
        }
    });
    const since = () => (S.started ? S.t - S.t0 : 0);
    // the clocks' steps as measured on Windows (not cross-origin isolated): performance.now()
    // and the frame time in ms (Chrome 0.1, Firefox 1), an <audio>'s currentTime in s (Chrome
    // whole microseconds, moving between tasks; Firefox about every 40 ms)
    const P = { chrome: { now: 0.1, media: 1e-6 }, firefox: { now: 1, media: 0.04 } }[C.clock];
    // x rounded down (or up) to a multiple of q, as a browser's clocks are (exact: as it is); a
    // whole number of steps over 1 / q when that is whole, so 0.1 ms steps read 1066.6, not
    // 1066.6000000000001
    const step = (x, q, round) => {
        if (!P) return x;
        const n = round(x / q - Math.sign(round(0.5)) * 1e-9), inv = Math.round(1 / q);
        return Math.abs(1 / q - inv) < 1e-9 ? n / inv : n * q;
    };
    const floor = (x, q) => step(x, q, Math.floor);

    // a page is never at 0 ms (INCENDIUM reads performance.now() == 0 as "not started"): 1 s
    // in; Date.now() is in whole ms in every browser
    const ms = () => floor(1000 + S.t * 1000, P && P.now);
    performance.now = ms;
    const d0 = Date.now();
    Date.now = () => Math.floor(d0 + S.t * 1000);
    let seed = 1;
    Math.random = () => {
        seed = (seed + 0x6d2b79f5) | 0;
        let x = Math.imul(seed ^ (seed >>> 15), 1 | seed);
        x = (x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x;
        return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
    };
    window.requestAnimationFrame = cb => (S.q.push([++S.ids, cb]), S.ids);
    window.cancelAnimationFrame = id => (S.q = S.q.filter(x => x[0] != id));
    const realTimeout = setTimeout.bind(window);
    S.timers = [];
    const timer = (f, d, a, every) => {
        const s = Math.max(+d || 0, every ? 4 : 0) / 1000;
        S.timers.push({ id: ++S.ids, at: S.t + s, every: every ? s : 0, f, a });
        return S.ids;
    };
    window.setTimeout = (f, d, ...a) => timer(f, d, a, false);
    window.setInterval = (f, d, ...a) => timer(f, d, a, true);
    window.clearTimeout = window.clearInterval = id => (S.timers = S.timers.filter(x => x.id != id));
    // the timers due by the clock, in time order (an interval fires as often as it fell due)
    const fireTimers = () => {
        for (let n = 0; n < 100000; n++) {
            let best = null;
            for (const x of S.timers) if (x.at <= S.t + 1e-9 && (!best || x.at < best.at || (x.at == best.at && x.id < best.id))) best = x;
            if (!best) return;
            if (best.every) best.at += best.every;
            else S.timers = S.timers.filter(x => x !== best);
            try {
                typeof best.f == 'function' ? best.f(...best.a) : (0, eval)(String(best.f));
            } catch (e) {
                S.errors.push(String(e && e.stack || e));
            }
        }
    };

    const media = HTMLMediaElement.prototype;
    media.play = function () {
        S.el = this;
        begin();
        return Promise.resolve();
    };
    media.pause = function () {};
    Object.defineProperty(media, 'currentTime', { configurable: true, get() { return S.el === this ? floor(since(), P && P.media) : 0; }, set() {} });
    const objectUrl = URL.createObjectURL;
    URL.createObjectURL = o => {
        const u = objectUrl(o);
        if (o instanceof Blob) S.blobs.set(u, o);
        return u;
    };
    if (window.BaseAudioContext) {
        // an AudioContext's time moves in render blocks of 128 frames, and the page sees it as
        // the audio device takes them: in Chrome and Firefox on Windows 10 ms at a time, each
        // request rendered in whole blocks, so it moves 4, 4, 4, 3 blocks (10.67 or 8 ms at
        // 48 kHz, as measured: 3 to 1) per request
        Object.defineProperty(BaseAudioContext.prototype, 'currentTime', {
            configurable: true,
            get() {
                return step(floor(since(), 0.01), 128 / this.sampleRate, Math.ceil);
            },
        });
        AudioBufferSourceNode.prototype.start = function () {
            if (!S.audio && this.buffer) S.audio = this.buffer;
            begin();
        };
    }
    if (window.GPUAdapter) {
        const requestDevice = GPUAdapter.prototype.requestDevice;
        GPUAdapter.prototype.requestDevice = async function (...a) {
            const d = await requestDevice.apply(this, a);
            S.devices.push(d);
            return d;
        };
    }
    addEventListener('error', e => S.errors.push(String(e.message)));
    addEventListener('unhandledrejection', e => S.errors.push(String(e.reason)));

    // one round of the due timers and the queued frame callbacks at the clock; what is left to
    // run after it (frame callbacks and timers)
    S.run = async () => {
        fireTimers();
        const q = S.q;
        S.q = [];
        for (const [, cb] of q) {
            try {
                cb(ms());
            } catch (e) {
                S.errors.push(String(e && e.stack || e));
            }
        }
        for (const a of document.getAnimations()) {
            if (!S.seen.has(a)) S.seen.set(a, S.t);
            a.pause();
            a.currentTime = (S.t - S.seen.get(a)) * 1000;
        }
        await Promise.all(S.devices.map(d => d.queue.onSubmittedWorkDone()));
        return S.q.length + S.timers.length;
    };
    // before the start: a round, then a moment of real time (GPU work, promises) with the clock still
    S.preroll = async () => {
        await S.run();
        await new Promise(r => realTimeout(r, 4));
        return S.started;
    };
    S.frame = async k => {
        S.t = S.t0 + k / C.fps;
        return S.run();
    };
    S.takeErrors = () => S.errors.splice(0);

    // the audio as a WAV file, posted to url; its kind
    S.upload = async url => {
        let a = S.audio;
        if (!a && S.el && S.el.src) a = S.blobs.get(S.el.src) || (await (await fetch(S.el.src)).blob());
        if (!a) return 'none';
        const body = a instanceof Blob ? a : wav(a);
        await fetch(url, { method: 'POST', body });
        return a instanceof Blob ? 'audio element' : 'audio buffer';
    };
    // 32-bit float WAV of an AudioBuffer, channels interleaved
    const wav = b => {
        const ch = b.numberOfChannels, n = b.length, size = n * ch * 4;
        const v = new DataView(new ArrayBuffer(44 + size));
        const str = (o, s) => [...s].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
        str(0, 'RIFF'); v.setUint32(4, 36 + size, true); str(8, 'WAVEfmt ');
        v.setUint32(16, 16, true); v.setUint16(20, 3, true); v.setUint16(22, ch, true);
        v.setUint32(24, b.sampleRate, true); v.setUint32(28, b.sampleRate * ch * 4, true);
        v.setUint16(32, ch * 4, true); v.setUint16(34, 32, true); str(36, 'data'); v.setUint32(40, size, true);
        const data = [...Array(ch)].map((_, c) => b.getChannelData(c));
        for (let i = 0, o = 44; i < n; i++) for (let c = 0; c < ch; c++, o += 4) v.setFloat32(o, data[c][i], true);
        return new Blob([v.buffer], { type: 'audio/wav' });
    };
})();
