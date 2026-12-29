// The report viewer (report/mod.rs has the data model). Everything is drawn from the data: the
// page's bytes, its tokens (with the pretty print's soft whitespace), its regions and layers, and
// the source files.
//
// The window holds 1 to 3 panes side by side, each showing a document: the page (pretty or raw,
// coloured by syntax or by the heat, the bits the packer spends) or a project file. A selection is a set of page byte
// ranges, shared by every pane: each highlights its part of it and scrolls there. The links (page
// token -> a file's token, report/map.rs) carry it to the files and back; a pane set to follow the
// selection shows the file it leads to.
//
// The page view is a list of segments: the tokens, cut wherever a visible layer has an edge
// inside one. Each visible layer decorates the segments (classes, styles, replaced text, boxes
// after it) and adds lines to the tooltip. A new kind of layer is one entry in LAYER_KINDS.
'use strict';

const D = JSON.parse(document.getElementById('data').textContent);
const $ = (id) => document.getElementById(id);
const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// ---------------------------------------------------------------- bytes and characters

// The data's offsets are UTF-8 bytes; strings are UTF-16. b2c[byte] -> char index, c2b[char] ->
// byte offset.
function charMaps(str) {
  const bytes = new TextEncoder().encode(str).length;
  const b2c = new Uint32Array(bytes + 1), c2b = new Uint32Array(str.length + 1);
  let b = 0;
  for (let c = 0; c < str.length; ) {
    const cp = str.codePointAt(c);
    const n = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    const units = cp > 0xffff ? 2 : 1;
    for (let k = 0; k < n; k++) b2c[b + k] = c;
    for (let k = 0; k < units; k++) c2b[c + k] = b;
    b += n;
    c += units;
  }
  b2c[b] = str.length;
  c2b[str.length] = b;
  return [b2c, c2b];
}
const PAGE = D.page;
const [b2c, c2b] = charMaps(PAGE);
const BYTES = c2b[PAGE.length];
const text = (s, e) => PAGE.slice(b2c[s], b2c[e]);
// text <-> its UTF-8 bytes as a string of byte characters
const toBytes = (s) => Array.from(new TextEncoder().encode(s), (b) => String.fromCharCode(b)).join('');
const fromBytes = (b) => new TextDecoder().decode(Uint8Array.from(b, (c) => c.charCodeAt(0)));

const KINDS = D.kinds;
const TOKENS = [];
// each token is its length (they cover the page in order), kind, soft whitespace and region
for (let i = 0, at = 0; i < D.tokens.length; i += 4) {
  const [n, k, soft, r] = D.tokens.slice(i, i + 4);
  TOKENS.push({ s: at, e: at + n, kind: KINDS[k], soft, r });
  at += n;
}
const REGIONS = D.regions;
const regionDepth = (r) => (REGIONS[r].parent == null ? 0 : 1 + regionDepth(REGIONS[r].parent));

// The documents: the page, then the project files (tokens in byte offsets, as the page's), each
// with its links: { ps, pe } page bytes, { s, e } its own, exact. tokLinks[t]: the links on token t;
// linkToks[l]: the tokens link l covers (a parameters entry covers several).
const DOCS = [{ id: 'page', label: 'Page', role: `the uncompressed page (${D.title}_uncompressed.html)`, page: true }];
const FOLLOW = 'follow';
const PAGE_LINKS = new Map(); // page token start -> [{ doc, s, e, exact }]
for (const d of D.docs || []) {
  const [db2c] = charMaps(d.text);
  const tokens = [];
  for (let i = 0, at = 0; i < d.tokens.length; i += 2) { tokens.push({ s: at, e: at + d.tokens[i], kind: KINDS[d.tokens[i + 1]] }); at += d.tokens[i]; }
  const links = [];
  const raw = d.links || [];
  for (let i = 0; i < raw.length; i += 5) links.push({ ps: raw[i], pe: raw[i + 1], s: raw[i + 2], e: raw[i + 3], exact: raw[i + 4] === 1 });
  const tokLinks = tokens.map(() => []), linkToks = links.map(() => []);
  links.forEach((l, n) => {
    let lo = 0, hi = tokens.length;
    while (lo < hi) { const m = (lo + hi) >> 1; if (tokens[m].e <= l.s) lo = m + 1; else hi = m; }
    for (let t = lo; t < tokens.length && tokens[t].s < l.e; t++) {
      if (tokens[t].kind === 'ws' || tokens[t].kind === 'comment') continue;
      tokLinks[t].push(n);
      linkToks[n].push(t);
    }
  });
  // line starts (bytes), for "file:line"
  const lines = [0];
  for (let b = 0, c = 0; c < d.text.length; c++) { const cp = d.text.charCodeAt(c); b += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp >= 0xd800 && cp < 0xdc00 ? (c++, 4) : 3; if (cp === 10) lines.push(b); }
  const doc = Object.assign({}, d, { b2c: db2c, tokens, links, tokLinks, linkToks, lines });
  DOCS.push(doc);
  for (const l of links) {
    let list = PAGE_LINKS.get(l.ps);
    if (!list) PAGE_LINKS.set(l.ps, (list = []));
    list.push({ doc, s: l.s, e: l.e, exact: l.exact });
  }
}
const docById = (id) => DOCS.find((d) => d.id === id) || DOCS[0];
const lineOf = (d, b) => { let lo = 0, hi = d.lines.length; while (lo + 1 < hi) { const m = (lo + hi) >> 1; if (d.lines[m] <= b) lo = m; else hi = m; } return lo + 1; };
const isParams = (d) => /(^|, )(parameters|project file)(,|$)/.test(d.role || '');

// ---------------------------------------------------------------- UI state

// (v3: the defaults changed, so settings saved before don't hide them)
const STORE = 'manchego-report:v3:' + D.title;
const PANE = { doc: 'page', view: 'pretty', colour: 'syntax' };
// the side panel's default width, px
const SIDE = 300;
const pickable = (id) => id === FOLLOW || DOCS.some((d) => d.id === id);
const state = Object.assign(
  { count: 3, panes: [], wrap: true, hard: true, tint: false, font: 13, layers: {}, side: SIDE, widths: {} },
  (() => { try { return JSON.parse(localStorage.getItem(STORE)) || {}; } catch { return {}; } })()
);
// three panes always exist in the state; `count` of them are shown. The defaults: the page, the
// page raw and coloured by the heat, a pane that follows the selection into the files
for (let p = 0; p < 3; p++) {
  const dflt = [PANE, Object.assign({}, PANE, { view: 'raw', colour: 'heat' }), Object.assign({}, PANE, { doc: DOCS.length > 1 ? FOLLOW : 'page' })][p];
  state.panes[p] = Object.assign({}, dflt, state.panes[p] || {});
  if (!pickable(state.panes[p].doc)) state.panes[p].doc = 'page';
}
state.count = Math.max(1, Math.min(3, state.count | 0 || 3));
// the widths the splitters set: the side panel's in px, and per pane count the panes' shares
if (!(state.side > 0)) state.side = SIDE;
if (typeof state.widths !== 'object' || !state.widths) state.widths = {};
const save = () => { try { localStorage.setItem(STORE, JSON.stringify(state)); } catch {} };
// A narrow screen (a phone): one pane, whatever `count` says (kept for a wider screen), the side
// panel a drawer over the panes and the header's build numbers and buttons in it.
const MOBILE = matchMedia('(max-width: 760px)');
const COUNT = () => (MOBILE.matches ? 1 : state.count);
// per layer: { visible, ...the kind's own settings }
const layerState = (l) => (state.layers[l.id] ??= Object.assign({ visible: l.visible }, LAYER_KINDS[l.kind].defaults || {}));

// ---------------------------------------------------------------- layer kinds
//
// Each kind may define:
//   order               when it decorates relative to the other kinds (lower first; default 1):
//                       heat maps take the background first, spans then fall back to a bar
//   defaults            its settings (stored per layer with `visible`)
//   prepare(l)          once: index the layer's data
//   cuts(l, st)         byte offsets where segments must be cut while it is visible
//   whole(l, st, tok)   true: leave this token uncut (a replaced name)
//   begin(l, st)        before each render (a sweep over the segments starts)
//   decorate(l, st, seg, out)  in page order: out.cls (array), out.style (array of css
//                       declarations), out.text (replacement), out.after (html)
//   tip(l, st, seg)     html lines for the tooltip
//   controls(l, st, rerender)  html element for the layer's settings, or null
//   legend(l, st)       html under the description, or ''

// Spans that cover a segment, by a sweep in page order (the segments are cut at every edge, so a
// span that has begun and not ended covers the whole segment).
function sweeper(spans) {
  const order = spans.map((_, i) => i).sort((a, b) => spans[a][0] - spans[b][0]);
  let next = 0, active = [];
  return (seg) => {
    while (next < order.length && spans[order[next]][0] <= seg.s) active.push(order[next++]);
    active = active.filter((i) => spans[i][1] > seg.s);
    return active.filter((i) => spans[i][0] <= seg.s && spans[i][1] >= seg.e);
  };
}

const LAYER_KINDS = {
  // spans: [start, end, original, scope]
  names: {
    order: 2,
    defaults: { mode: 'short' },
    prepare(l) { l.at = new Map(l.spans.map((s, i) => [s[0], i])); },
    whole(l, st, tok) { return st.mode !== 'short' && l.at.has(tok.s); },
    decorate(l, st, seg, out) {
      const i = l.at.get(seg.s);
      if (i === undefined || l.spans[i][1] !== seg.e) return;
      const orig = l.spans[i][2];
      if (st.mode === 'orig') { out.text = orig; out.cls.push('nm-orig'); }
      if (st.mode === 'both') out.after += `<span class="nm-box">${esc(orig)}</span>`;
    },
    // the original name heads the tooltip: no row of its own
    name(l, seg) { return l.spans.find((s) => s[0] <= seg.s && s[1] >= seg.e)?.[2]; },
    controls(l, st, rerender) {
      return segmented([['short', 'Short'], ['both', 'Both'], ['orig', 'Original']], st.mode, (v) => { st.mode = v; rerender(); }, 'names');
    },
  },

  // spans: [start, end, label]; color: css colour
  spans: {
    // drawn as a tint behind the text or a bar under it (`visible` false: not drawn)
    defaults: { draw: 'hl' },
    prepare(l) { l.edges = [...new Set(l.spans.flatMap((s) => [s[0], s[1]]))]; },
    cuts(l) { return l.edges; },
    begin(l) { l.cover = sweeper(l.spans); },
    decorate(l, st, seg, out) {
      const c = l.cover(seg);
      if (!c.length) return;
      (seg.cover ??= {})[l.id] = c;
      const alpha = Math.min(0.22 + 0.14 * (c.length - 1), 0.75);
      // a tint, or a bar under the text: asked for, or where something drew the background already
      if (st.draw === 'line' || out.style.some((x) => x.startsWith('background'))) out.style.push(`box-shadow:inset 0 -3px 0 ${withAlpha(l.color, Math.min(alpha + 0.3, 1))}`);
      else out.style.push(`background-color:${withAlpha(l.color, alpha)}`);
      out.cls.push('seg-hl');
    },
    tip(l, st, seg) {
      // drawn: the spans the render found; not drawn (the tooltip shows every layer): those that
      // overlap the segment
      // (a span without a label says nothing here)
      const c = (seg.cover?.[l.id] ?? l.spans.flatMap((x, i) => (x[0] < seg.e && x[1] > seg.s ? [i] : []))).filter((i) => l.spans[i][2]);
      if (!c.length) return [];
      const items = c.slice(0, 12).map((i) => `<li>${esc(l.spans[i][2])}</li>`).join('');
      const more = c.length > 12 ? `<li class="t-muted">and ${c.length - 12} more</li>` : '';
      return [`<b>${esc(l.title)}</b> <span class="t-muted">(${c.length})</span><ul class="t-list">${items}${more}</ul>`];
    },
    // None, Highlight, Underline in place of the layer's checkbox
    toggle(l, st, rerender) {
      const value = st.visible ? (st.draw === 'line' ? 'line' : 'hl') : 'none';
      return segmented([['none', 'None'], ['hl', 'Highlight'], ['line', 'Underline']], value, (v) => {
        st.visible = v !== 'none';
        if (st.visible) st.draw = v;
        rerender();
      });
    },
    swatch(l) { return `<span class="swatch" style="background:${withAlpha(l.color, 0.6)}"></span> `; },
    // the description counts the spans (the copies, the words): the swatch goes in front of it
    legend(l) { return l.description ? '' : `<div class="desc">${this.swatch(l)}${l.spans.length} spans</div>`; },
  },

  // values: one per byte (null: none); unit; diverging
  bytes: {
    order: 0,
    prepare(l) {
      const v = l.values.filter((x) => x != null);
      l.min = Math.min(...v);
      l.max = Math.max(...v);
      if (l.diverging) { l.max = Math.max(Math.abs(l.min), Math.abs(l.max)); l.min = -l.max; }
      l.edges = [];
      for (let b = 1; b < l.values.length; b++) if (l.values[b] !== l.values[b - 1]) l.edges.push(b);
    },
    cuts(l) { return l.edges; },
    decorate(l, st, seg, out) {
      const v = l.values[seg.s];
      if (v == null) return;
      out.style.push(`background-color:${heat(l, v)}`);
    },
    tip(l, st, seg) {
      const v = l.values.slice(seg.s, seg.e).filter((x) => x != null);
      if (!v.length) return [];
      const sum = v.reduce((a, b) => a + b, 0);
      const f = (x) => (Math.abs(x) >= 100 ? x.toFixed(0) : x.toFixed(2));
      return [`<b>${esc(l.title)}</b> <span class="t-heat" style="background:${heat(l, sum / v.length, 0.85)}">${f(sum / v.length)}</span> ${esc(l.unit)}/byte${v.length > 1 ? ` <span class="t-muted">(${f(sum)} over ${v.length} bytes)</span>` : ''}`];
    },
    legend(l) {
      const stops = [0, 0.25, 0.5, 0.75, 1].map((t) => heat(l, l.min + t * (l.max - l.min))).join(',');
      return `<div class="ramp" style="background:linear-gradient(90deg,${stops})"></div>`
        + `<div class="ramp-l"><span>${l.min.toFixed(2)}</span><span>${esc(l.unit)}</span><span>${l.max.toFixed(2)}</span></div>`;
    },
  },

  // PPMd's prediction of each byte. found: the length of the context that had it; escaped: [byte,
  // the longest context's length, escapes, their bits] where that is longer; guesses: per byte
  // [byte, percent, ...], the longest context's likeliest
  contexts: {
    order: 0,
    prepare(l) {
      l.max = Math.max(...l.found);
      l.by = new Map(l.escaped.map((x) => [x[0], x]));
      l.edges = [];
      for (let b = 1; b < l.found.length; b++) if (l.found[b] !== l.found[b - 1]) l.edges.push(b);
    },
    cuts(l) { return l.edges; },
    // short contexts in the costly end's colour
    colour(l, n, solid) { return heat({ min: 0, max: l.max }, l.max - n, solid); },
    decorate(l, st, seg, out) {
      if (!out.style.some((x) => x.startsWith('background'))) out.style.push(`background-color:${this.colour(l, l.found[seg.s])}`);
    },
    tip(l, st, seg) {
      const rows = [];
      const code = (s, e) => esc(shownBytes(PAGE_BYTES.slice(s, e)));
      for (let b = seg.s; b < Math.min(seg.e, seg.s + 12); b++) {
        const found = l.found[b], [, tried] = l.by.get(b) || [0, found], g = l.guesses[b], own = PAGE_BYTES.charCodeAt(b);
        const guess = (k) => `<code>${esc(shownBytes(String.fromCharCode(g[k])))}</code> ${g[k + 1] || '<1'}%`;
        const others = [];
        for (let k = 0; k < g.length; k += 2) if (g[k] !== own) others.push(guess(k));
        const mine = g.indexOf(own) % 2 === 0 && g[0] === own;
        rows.push(`<tr><td><code>${code(b, b + 1)}</code></td><td>${HEAT ? `<span class="t-heat" style="background:${heat(HEAT, HEAT.values[b], 0.85)}">${HEAT.values[b].toFixed(2)}</span>` : ''}</td>`
          + `<td class="t-after"><code><i>${code(b - tried, b - found)}</i>${code(b - found, b)}</code></td>`
          + `<td>${mine ? `<b>guessed</b> ${g[1]}%` : `<span class="t-muted">guessed</span> ${others.join(', ')}`}</td></tr>`);
      }
      const more = seg.e - seg.s > 12 ? `<div class="t-muted">and ${seg.e - seg.s - 12} more bytes</div>` : '';
      return [`<table class="t-ctx"><tr><th>byte</th><th>bits</th><th>after</th><th>PPMd</th></tr>${rows.join('')}</table>${more}`];
    },
    // per context length: the page's bytes and what they cost
    legend(l) {
      const n = Array(l.max + 1).fill(0), bits = Array(l.max + 1).fill(0);
      l.found.forEach((f, b) => { n[f]++; bits[f] += HEAT?.values[b] || 0; });
      const most = Math.max(...n);
      return `<table class="ctx"><tr><th title="the bytes before it that gave it away">length</th><th></th><th>bytes</th><th title="what they take in the file">packed</th><th>bits/byte</th></tr>`
        + n.map((k, f) => (k ? `<tr><td>${f}</td><td><i style="width:${(100 * k / most).toFixed(1)}%;background:${this.colour(l, f, 0.85)}"></i></td><td>${k.toLocaleString()}</td><td>${(bits[f] / 8).toFixed(0)}</td><td>${(bits[f] / k).toFixed(2)}</td></tr>` : '')).join('') + '</table>';
    },
  },
};

function withAlpha(color, a) {
  const m = /^#([0-9a-f]{6})$/i.exec(color);
  if (!m) return color;
  const n = parseInt(m[1], 16);
  return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${a})`;
}

// A colour for a value: a dark-to-bright ramp (blue, teal, yellow, red), or blue-clear-red
// around zero for a diverging scale. `solid`: one opacity for every value (a number's label).
function heat(l, v, solid) {
  if (l.diverging) {
    const t = Math.max(-1, Math.min(1, v / (l.max || 1)));
    const a = (solid ?? Math.abs(t) * 0.7).toFixed(3);
    return t < 0 ? `rgba(80,140,255,${a})` : `rgba(255,90,70,${a})`;
  }
  const t = l.max > l.min ? Math.max(0, Math.min(1, (v - l.min) / (l.max - l.min))) : 0;
  const stops = [[40, 60, 160], [20, 150, 160], [230, 200, 40], [235, 60, 40]];
  const x = t * (stops.length - 1), i = Math.min(Math.floor(x), stops.length - 2), f = x - i;
  const c = stops[i].map((a, k) => Math.round(a + (stops[i + 1][k] - a) * f));
  return `rgba(${c[0]},${c[1]},${c[2]},${(solid ?? 0.15 + 0.55 * t).toFixed(3)})`;
}

// ---------------------------------------------------------------- layers

// The find box is a spans layer like any other, made as you type.
const FIND = { id: 'find', kind: 'spans', title: 'Find', description: '', visible: true, color: '#ffa657', spans: [], transient: true };
const LAYERS = [FIND, ...D.layers];
for (const l of LAYERS) LAYER_KINDS[l.kind]?.prepare?.(l);
const known = LAYERS.filter((l) => LAYER_KINDS[l.kind]);
// the heat map is a pane's colouring, not a layer to switch on
const HEAT = known.find((l) => l.id === 'heat');
// the page's bytes as a string of byte characters, and such bytes as they show: a line break and a
// space visibly, a character's bytes by their numbers when they aren't whole
const PAGE_BYTES = toBytes(PAGE);
const shownBytes = (b) => fromBytes(b).replace(/ /g, '␣').replace(/\n/g, '↵').replace(/\ufffd/g, '·');
const toggled = known.filter((l) => !l.transient && l !== HEAT);
const visibleLayers = (pane) =>
  known
    // the names are always on: their mode (short, both, original) says what they draw
    .filter((l) => (l === HEAT ? pane.colour === 'heat' : l.transient ? l.spans.length > 0 : l.kind === 'names' || layerState(l).visible))
    .sort((a, b) => (LAYER_KINDS[a.kind].order ?? 1) - (LAYER_KINDS[b.kind].order ?? 1));
const settings = (l) => (l.transient ? {} : layerState(l));

// ---------------------------------------------------------------- selection
//
// A selection is page byte ranges [[s, e], ...], sorted; `from` is the pane it was made in (it
// doesn't scroll). Each pane shows the part of it that its document has.

let SEL = { ranges: [], from: -1 };
const overlaps = (s, e) => {
  for (const [a, b] of SEL.ranges) if (a < e && s < b) return true;
  return false;
};
const overlap = (s, e) => SEL.ranges.reduce((n, [a, b]) => n + Math.max(0, Math.min(b, e) - Math.max(a, s)), 0);

// ranges sorted and merged
function merged(ranges) {
  const out = [];
  for (const [s, e] of ranges.filter(([s, e]) => e > s).sort((x, y) => x[0] - y[0])) {
    if (out.length && s <= out[out.length - 1][1]) out[out.length - 1][1] = Math.max(out[out.length - 1][1], e);
    else out.push([s, e]);
  }
  return out;
}

// The files the selection leads to, most selected bytes first (a value from parameters.yaml
// before the code it went into, on a tie): [{ doc, bytes }]
function reached() {
  if (!SEL.ranges.length) return [];
  return DOCS.filter((d) => !d.page)
    .map((doc) => ({ doc, bytes: doc.links.reduce((n, l) => n + overlap(l.ps, l.pe), 0) }))
    .filter((x) => x.bytes > 0)
    .sort((a, b) => b.bytes - a.bytes || isParams(b.doc) - isParams(a.doc));
}

function select(ranges, from, note) {
  SEL = { ranges: merged(ranges), from };
  // the following panes take the files the selection leads to that no other pane shows
  const shown = PANES.slice(0, COUNT());
  const taken = new Set(shown.filter((p) => p.st.doc !== FOLLOW || p.k === from).map((p) => p.doc.id));
  const lead = reached();
  for (const p of shown) {
    if (p.st.doc !== FOLLOW) continue;
    p.reach = lead;
    if (p.k === from) { taken.add(p.doc.id); p.bar(); continue; }
    const next = lead.find((x) => !taken.has(x.doc.id));
    if (next) taken.add(next.doc.id);
    if (next && next.doc.id !== p.followed) { p.followed = next.doc.id; p.bar(); p.render(); }
    else p.bar();
  }
  for (const p of PANES) p.mark();
  selBadge();
  selLater();
  const n = SEL.ranges.reduce((a, [s, e]) => a + e - s, 0);
  $('sel').textContent = note || (n ? `selected: ${n} page byte${n === 1 ? '' : 's'}${SEL.ranges.length > 1 ? ` in ${SEL.ranges.length} places` : ''} · ${MOBILE.matches ? 'tap to clear' : 'Esc clears'}` : '');
}

// ---------------------------------------------------------------- panes

const PANES = [];

class Pane {
  constructor(k) {
    this.k = k;
    this.el = document.createElement('section');
    this.el.className = 'pane';
    this.el.innerHTML = `<div class="pane-bar"><select class="doc" title="What this pane shows"></select><span class="pane-ctl"></span><span class="pane-role"></span></div><div class="pane-body"><div class="code"></div></div>`;
    this.body = this.el.querySelector('.pane-body');
    this.code = this.el.querySelector('.code');
    const pick = this.el.querySelector('.doc');
    const option = (d) => `<option value="${esc(d.id)}">${esc(d.label)}</option>`;
    pick.innerHTML = option(DOCS[0]) + (DOCS.length > 1 ? `<option value="${FOLLOW}">Source: follows the selection</option>` : '') + DOCS.slice(1).map(option).join('');
    pick.onchange = () => { this.st.doc = pick.value; this.bar(); save(); this.render(); };
    this.code.addEventListener('mousemove', (e) => this.tip(e));
    this.code.addEventListener('mouseleave', () => { tipEl.hidden = true; });
    this.code.addEventListener('mouseup', (e) => this.click(e));
    // a touch has no hover: a tap shows the tooltip too
    this.code.addEventListener('pointerup', (e) => { if (e.pointerType !== 'mouse') this.tip(e); });
    this.el.addEventListener('mousedown', () => { ACTIVE = this.k; });
  }
  get st() { return state.panes[this.k]; }
  get doc() { return this.st.doc === FOLLOW ? docById(this.followed || (DOCS[1] || DOCS[0]).id) : docById(this.st.doc); }

  // the pane's own controls: the page's layout and colouring
  bar() {
    this.el.querySelector('.doc').value = this.st.doc === FOLLOW ? FOLLOW : this.doc.id;
    const ctl = this.el.querySelector('.pane-ctl');
    ctl.innerHTML = '';
    if (this.doc.page) {
      ctl.appendChild(segmented([['pretty', 'Pretty'], ['raw', 'Raw']], this.st.view, (v) => { this.st.view = v; save(); this.render(); }, 'view'));
      const colours = [['syntax', 'Syntax'], ...(HEAT ? [['heat', 'Heat']] : []), ['plain', 'Plain']];
      ctl.appendChild(segmented(colours, this.st.colour, (v) => { this.st.colour = v; save(); this.render(); }, 'colour'));
    } else {
      const colours = [['syntax', 'Syntax'], ...(HEAT ? [['heat', 'Heat']] : []), ['plain', 'Plain']];
      const now = colours.some(([v]) => v === this.st.colour) ? this.st.colour : 'syntax';
      ctl.appendChild(segmented(colours, now, (v) => { this.st.colour = v; save(); this.render(); }, 'colour'));
    }
    const role = this.el.querySelector('.pane-role');
    if (this.st.doc === FOLLOW) {
      // the files the selection reaches: the one shown, and the others to switch to
      const others = (this.reach || []).filter((x) => x.doc !== this.doc);
      role.innerHTML = `<b>${esc(this.doc.label)}</b>` + others.map((x) => ` <button class="chip" data-doc="${esc(x.doc.id)}" title="${x.bytes} selected page bytes come from it">${esc(x.doc.label)}</button>`).join('');
      role.onclick = (e) => {
        const b = e.target.closest('[data-doc]');
        if (!b) return;
        this.followed = b.dataset.doc;
        this.bar();
        this.render();
      };
      role.title = 'Follows the selection: shows the file it comes from';
    } else {
      role.textContent = this.doc.role || '';
      role.title = '';
    }
  }

  render() {
    tipEl.hidden = true;
    if (this.doc.page) this.renderPage();
    else this.renderDoc();
    this.els = [...this.code.querySelectorAll('[data-i]')];
    this.mark(true);
  }

  renderPage() {
    const st = this.st, pretty = st.view === 'pretty';
    this.code.className = 'code' + (pretty ? (state.wrap ? ' wrap' : '') : ' raw') + (st.colour === 'syntax' ? ' syntax' : '') + (state.hard ? ' hardmark' : '') + (state.tint && st.colour !== 'heat' ? ' tint' : '');
    const layers = visibleLayers(st);
    for (const l of layers) LAYER_KINDS[l.kind].begin?.(l, settings(l));
    const cuts = [...new Set(layers.flatMap((l) => LAYER_KINDS[l.kind].cuts?.(l, settings(l)) || []))].sort((a, b) => a - b);
    const out = [];
    this.segs = [];
    let c = 0;
    // each region's first segment gets an anchor (the region list scrolls to it)
    const anchors = REGIONS.map((r, i) => [r.start, i]).sort((x, y) => x[0] - y[0]);
    let a = 0;
    // the pretty print's lines are blocks: the indent is their padding (a wrapped line hangs under
    // its start), and the region tint covers the line of the region it starts in
    const line = (indent, r) => `<div class="ln L-${REGIONS[r].lang}" style="--i:${indent}">`;
    if (pretty) out.push(line(0, 0));
    // after the page's own line break a new line starts too (at the same indent), so the text after
    // it doesn't hang like a wrapped line's rest
    let indent = 0, broke = false;
    for (let t = 0; t < TOKENS.length; t++) {
      const tok = TOKENS[t];
      if (pretty && tok.soft >= 0) { out.push('</div>' + line(tok.soft, tok.r)); indent = tok.soft; }
      else if (pretty && broke && tok.kind !== 'ws') out.push('</div>' + line(indent, tok.r));
      else if (pretty && tok.soft === -2) out.push('<span class="soft"> </span>');
      const own = text(tok.s, tok.e);
      broke = own.endsWith('\n') || (tok.kind === 'ws' && own.includes('\n'));
      // the segments of this token
      const whole = layers.some((l) => LAYER_KINDS[l.kind].whole?.(l, settings(l), tok));
      while (c < cuts.length && cuts[c] <= tok.s) c++;
      const edges = [tok.s];
      if (!whole) for (let k = c; k < cuts.length && cuts[k] < tok.e; k++) edges.push(cuts[k]);
      edges.push(tok.e);
      const lang = REGIONS[tok.r].lang;
      for (let k = 0; k + 1 < edges.length; k++) {
        const seg = { s: edges[k], e: edges[k + 1], t };
        const o = { cls: ['k-' + tok.kind, 'L-' + lang], style: [], text: null, after: '' };
        for (const l of layers) LAYER_KINDS[l.kind].decorate?.(l, settings(l), seg, o);
        const i = this.segs.push(seg) - 1;
        while (a < anchors.length && anchors[a][0] < seg.e) out.push(`<a data-region="${anchors[a++][1]}"></a>`);
        const style = o.style.length ? ` style="${o.style.join(';')}"` : '';
        const body = o.text != null ? esc(o.text) : show(text(seg.s, seg.e), tok.kind);
        out.push(`<span data-i="${i}" class="${o.cls.join(' ')}"${style}>${body}</span>${o.after}`);
      }
    }
    if (pretty) out.push('</div>');
    this.code.innerHTML = out.join('');
  }

  // a project file: numbered lines, each token a span (cut at line breaks). Coloured by the heat:
  // each token by the bits per byte of the page bytes it became, each line's cost (the bytes of
  // the stream its tokens' page bytes take) in a gutter, the tokens not in the page dimmed
  renderDoc() {
    const d = this.doc, hot = HEAT && this.st.colour === 'heat';
    this.code.className = 'code src' + (this.st.colour === 'syntax' ? ' syntax' : '') + (state.wrap ? ' wrap' : '') + (hot ? ' heat' : '');
    const h = hot ? docHeat(d) : null;
    const out = [];
    this.segs = [];
    let line = 1;
    const cost = h ? lineCosts(d, h) : null;
    const open = () => `<div class="sl"><span class="lno">${line}</span>${cost ? `<span class="lb">${cost[line] >= 0.05 ? cost[line].toFixed(1) : ''}</span>` : ''}<span class="lt">`;
    out.push(open());
    d.tokens.forEach((tok, t) => {
      const parts = d.text.slice(d.b2c[tok.s], d.b2c[tok.e]).split('\n');
      let style = '', cls = `k-${tok.kind}`;
      if (h && tok.kind !== 'ws' && tok.kind !== 'comment') {
        if (h.bytes[t] > 0) style = ` style="background-color:${heat(HEAT, h.bits[t] / h.bytes[t])}"`;
        else cls += ' gone';
      }
      parts.forEach((part, k) => {
        if (k > 0) { line++; out.push('</span></div>' + open()); }
        if (!part) return;
        const i = this.segs.push({ t, line }) - 1;
        out.push(`<span data-i="${i}" class="${cls}"${style}>${esc(part)}</span>`);
      });
    });
    out.push('</span></div>');
    this.code.innerHTML = out.join('');
  }

  // the selection's part in this pane: marked, and scrolled to unless this pane made it
  mark(quiet) {
    if (!this.els) return;
    let first = null;
    if (this.doc.page) {
      for (let i = 0; i < this.els.length; i++) {
        const seg = this.segs[i], on = SEL.ranges.length > 0 && overlaps(seg.s, seg.e);
        this.els[i].classList.toggle('sel', on);
        if (on && !first) first = this.els[i];
      }
    } else {
      // the tokens linked to selected page bytes (approximate links: a weaker mark), and the
      // tokens clicked here
      const d = this.doc, own = SEL.from === this.k && this.local ? this.local : null;
      for (let i = 0; i < this.els.length; i++) {
        const t = this.segs[i].t;
        let on = false, near = false;
        if (SEL.ranges.length) for (const n of d.tokLinks[t]) { const l = d.links[n]; if (overlaps(l.ps, l.pe)) { if (l.exact) on = true; else near = true; } }
        const mine = own != null && own.includes(t);
        this.els[i].classList.toggle('sel', on || (mine && !near));
        this.els[i].classList.toggle('sel-near', near && !on);
        if ((on || near || mine) && !first) first = this.els[i];
      }
    }
    if (first && !quiet && SEL.from !== this.k) first.scrollIntoView({ block: 'center', inline: 'nearest' });
    selLater();
  }

  click(e) {
    const sel = getSelection();
    const el = e.target.closest('[data-i]');
    if (this.doc.page) {
      // a drag selects the bytes it covers, a click the token
      if (sel && !sel.isCollapsed && this.code.contains(sel.anchorNode) && this.code.contains(sel.focusNode)) {
        const seg = (node) => this.segs[+(node.nodeType === 1 ? node : node.parentElement).closest('[data-i]')?.dataset.i];
        const a = seg(sel.anchorNode), b = seg(sel.focusNode);
        if (a && b) return select([[Math.min(a.s, b.s), Math.max(a.e, b.e)]], this.k);
      }
      if (!el) return;
      const tok = TOKENS[this.segs[+el.dataset.i].t];
      select([[tok.s, tok.e]], this.k);
    } else {
      // the page bytes the token (or the dragged tokens) became
      const d = this.doc;
      let toks = null;
      if (sel && !sel.isCollapsed && this.code.contains(sel.anchorNode) && this.code.contains(sel.focusNode)) {
        const seg = (node) => this.segs[+(node.nodeType === 1 ? node : node.parentElement).closest('[data-i]')?.dataset.i];
        const a = seg(sel.anchorNode), b = seg(sel.focusNode);
        if (a && b) toks = Array.from({ length: Math.abs(b.t - a.t) + 1 }, (_, k) => Math.min(a.t, b.t) + k);
      }
      if (!toks) {
        if (!el) return;
        toks = [this.segs[+el.dataset.i].t];
      }
      this.local = toks;
      const ranges = toks.flatMap((t) => d.tokLinks[t].map((n) => [d.links[n].ps, d.links[n].pe]));
      const what = toks.length === 1 ? `${d.label}:${this.segs[+el?.dataset.i]?.line ?? lineOf(d, d.tokens[toks[0]].s)}` : `${toks.length} tokens of ${d.label}`;
      select(ranges, this.k, ranges.length ? null : `${what}: not in the page (left out, folded away or not matched)`);
    }
  }

  tip(e) {
    const el = e.target.closest('[data-i]');
    if (!el) { tipEl.hidden = true; return; }
    const seg = this.segs[+el.dataset.i];
    let lines;
    if (this.doc.page) {
      const tok = TOKENS[seg.t];
      const reg = REGIONS[tok.r];
      // the head: the name in the source, and where it came from (else the region it is in)
      const names = known.find((l) => l.kind === 'names');
      const from = PAGE_LINKS.get(tok.s) || [];
      // what it was in the source: the original of a replaced name, else the source text it came from
      const name = (names && LAYER_KINDS.names.name(names, seg))
        ?? (from.length && tok.kind !== 'ws' ? from[0].doc.text.slice(from[0].doc.b2c[from[0].s], from[0].doc.b2c[from[0].e]).trim().slice(0, 40) : '');
      const where = from.length
        ? `${esc(from[0].doc.label)}:${lineOf(from[0].doc, from[0].s)}${from[0].exact ? '' : ' (approximate)'}${from.length > 1 ? ` +${from.length - 1}` : ''}`
        : `${esc(reg.label)} · ${esc(reg.lang)}`;
      lines = [`<div class="t-head">${name ? `<span class="t-kind">${esc(name)}</span>` : ''}<span class="t-where">${where}</span></div>`];
      // the heat first, then every other layer, whatever the pane draws: the drawn ones
      // first, then the rest
      const vis = visibleLayers(this.st);
      const rest = known.filter((l) => !vis.includes(l) && !(l.transient && !l.spans.length));
      const order = [...vis, ...rest].filter((l) => l !== HEAT);
      const cost = costLines(seg.e - seg.s, HEAT ? sumBits(seg.s, seg.e) : null);
      lines.push(`<div class="t-row t-cost">${cost.map((x) => `<div>${x}</div>`).join('')}</div>`);
      for (const l of order) for (const x of LAYER_KINDS[l.kind].tip?.(l, settings(l), seg) || []) lines.push(`<div class="t-row">${x}</div>`);
      // for a token Brotli didn't code as a dictionary word, whether the dictionary has it
      const dict = known.find((l) => l.id === 'dict');
      const coded = dict && dict.spans.some((x) => x[0] < seg.e && x[1] > seg.s);
      if (!coded && DICT && tok.kind !== 'ws') {
        const codes = dictTip(text(tok.s, tok.e));
        if (codes) lines.push(`<div class="t-row"><b>In the dictionary</b> <span class="t-muted">(not coded so here)</span><ul class="t-list">${codes}</ul></div>`);
      }
    } else {
      const d = this.doc, tok = d.tokens[seg.t];
      lines = [
        `<div class="t-head"><span class="t-kind">${esc(tok.kind)}</span><span class="t-where">${esc(d.label)}:${seg.line} · ${esc(d.lang)}</span></div>`,
        `<div class="t-text">${esc(d.text.slice(d.b2c[tok.s], d.b2c[tok.e]).slice(0, 200)) || '&nbsp;'}</div>`,
      ];
      const ls = d.tokLinks[seg.t].map((n) => d.links[n]);
      if (ls.length) {
        const bytes = ls.reduce((n, l) => n + l.pe - l.ps, 0);
        const bits = HEAT ? ls.reduce((n, l) => n + sumBits(l.ps, l.pe), 0) : null;
        const near = ls.every((l) => !l.exact) ? ' (approximate)' : '';
        const where = ` <span class="t-muted">in the page${ls.length > 1 ? `, in ${ls.length} places` : ''}${near}</span>`;
        lines.push(`<div class="t-row t-cost">${costLines(bytes, bits, where).map((x) => `<div>${x}</div>`).join('')}</div>`);
      } else if (d.tokLinks.length && tok.kind !== 'ws' && tok.kind !== 'comment') lines.push(`<div class="t-row t-muted">Not in the page</div>`);
    }
    showTip(lines.join(''), e.clientX, e.clientY);
  }
}

// The selection's cost: its page bytes, and with the heat the bits the packer spends on them.
function selStats() {
  const bytes = SEL.ranges.reduce((a, [s, e]) => a + e - s, 0);
  const bits = HEAT ? SEL.ranges.reduce((a, [s, e]) => a + sumBits(s, e), 0) : null;
  return { bytes, bits };
}

// The badge by the selection: its cost, under the last selected piece in view of the pane that
// made it (else of the first pane that shows some of it), kept in that pane as it scrolls.
const selBox = document.createElement('div');
selBox.className = 'tip selbox';
selBox.hidden = true;
document.body.append(selBox);
function selBadge() {
  const { bytes, bits } = selStats();
  if (!bytes) { selBox.innerHTML = ''; return; }
  const where = SEL.ranges.length > 1 ? ` <span class="t-muted">in ${SEL.ranges.length} places</span>` : '';
  selBox.innerHTML = costLines(bytes, bits, where).map((x) => `<div>${x}</div>`).join('');
}
// What some page bytes cost: html lines (bits null: no heat, the size alone)
function costLines(bytes, bits, where = '') {
  const size = `<b>${bytes}</b> uncompressed byte${bytes === 1 ? '' : 's'}${where}`;
  if (bits == null || !bytes) return [size];
  return [
    `<b>${(bits / 8).toFixed(1)}</b> bytes when compressed <span class="t-muted">(${bits.toFixed(0)} bits)</span>`,
    size,
    `<span class="t-heat" style="background:${heat(HEAT, bits / bytes, 0.85)}">${(bits / bytes).toFixed(2)}</span> bits/byte`,
  ];
}
function placeSelBox() {
  selBox.hidden = true;
  if (!selBox.innerHTML) return;
  const shown = PANES.slice(0, COUNT());
  for (const p of [shown[SEL.from], ...shown]) {
    if (!p?.els) continue;
    const body = p.body.getBoundingClientRect();
    let a = null;
    for (let i = p.els.length - 1; i >= 0 && !a; i--) {
      if (!p.els[i].classList.contains('sel')) continue;
      const r = p.els[i].getBoundingClientRect();
      if (r.width && r.bottom > body.top && r.top < body.bottom) a = r;
    }
    if (!a) continue;
    selBox.hidden = false;
    const w = selBox.offsetWidth, h = selBox.offsetHeight;
    // under the piece, else over it; inside the pane
    const top = a.bottom + 4 + h <= body.bottom ? a.bottom + 4 : Math.max(body.top, a.top - 4 - h);
    selBox.style.left = Math.max(body.left + 4, Math.min(a.left, body.right - w - 4)) + 'px';
    selBox.style.top = top + 'px';
    return;
  }
}
let selFrame = 0;
const selLater = () => { if (!selFrame) selFrame = requestAnimationFrame(() => { selFrame = 0; placeSelBox(); }); };
document.addEventListener('scroll', selLater, true);
addEventListener('resize', selLater);

let ACTIVE = 0;
const tipEl = $('tip');

// The tooltip at a point (the mouse): below and right of it, kept on the screen.
function showTip(html, x, y) {
  tipEl.innerHTML = html;
  tipEl.hidden = false;
  const pad = 14, w = tipEl.offsetWidth, h = tipEl.offsetHeight;
  tipEl.style.left = Math.max(8, Math.min(x + pad, innerWidth - w - 8)) + 'px';
  tipEl.style.top = Math.max(8, y + pad + h > innerHeight ? y - h - pad : y + pad) + 'px';
}

// The tooltip on an element of the side panel or the header (an (i), a header box): at once on
// hover, where the browser's own title tooltip waits; under the element on keyboard focus.
// html: a function, so the text can be made when it shows.
function hoverTip(el, html) {
  el.removeAttribute('title');
  el.addEventListener('mousemove', (e) => { e.stopPropagation(); showTip(html(), e.clientX, e.clientY); });
  el.addEventListener('mouseleave', () => { tipEl.hidden = true; });
  el.addEventListener('focus', () => { const r = el.getBoundingClientRect(); showTip(html(), r.left, r.bottom - 6); });
  el.addEventListener('blur', () => { tipEl.hidden = true; });
}

// the heat carried to a file: per token the page bits and bytes of its links (a link over several
// tokens shares them out)
const sumBits = (s, e) => { let n = 0; for (let b = s; b < e; b++) n += HEAT.values[b] || 0; return n; };
function docHeat(d) {
  if (d.heat) return d.heat;
  const bits = new Float64Array(d.tokens.length), bytes = new Float64Array(d.tokens.length);
  d.links.forEach((l, n) => {
    const toks = d.linkToks[n];
    if (!toks.length) return;
    const b = sumBits(l.ps, l.pe) / toks.length, y = (l.pe - l.ps) / toks.length;
    for (const t of toks) { bits[t] += b; bytes[t] += y; }
  });
  return (d.heat = { bits, bytes });
}
// per line (from 1): the stream bytes its tokens cost (a token counts on the line it starts on)
function lineCosts(d, h) {
  const cost = new Float64Array(d.lines.length + 2);
  d.tokens.forEach((tok, t) => { if (h.bits[t]) cost[lineOf(d, tok.s)] += h.bits[t] / 8; });
  return cost;
}

function layout() {
  const box = $('panes');
  while (PANES.length < 3) PANES.push(new Pane(PANES.length));
  box.replaceChildren(...PANES.slice(0, COUNT()).map((p) => p.el));
  box.append(...PANE_SPLITS.slice(0, COUNT() - 1));
  paneWidths();
  for (const p of PANES.slice(0, COUNT())) { p.bar(); p.render(); }
  ACTIVE = Math.min(ACTIVE, COUNT() - 1);
}

// ---------------------------------------------------------------- splitters

// Drag the bar between the side panel and the panes, or between two panes, to resize them; a
// double click gives back the default. The widths are saved with the rest of the view.
const MIN_SIDE = 160, MIN_PANE = 120;
// the default shares: equal, but with three panes the heat pane in the middle half as wide
// (2/5, 1/5, 2/5)
const DEFAULT_SHARES = { 1: [1], 2: [1, 1], 3: [2, 1, 2] };
const shares = () => {
  const w = state.widths[COUNT()];
  return Array.isArray(w) && w.length === COUNT() && w.every((x) => x > 0) ? w : DEFAULT_SHARES[COUNT()];
};
function sideWidth() {
  const w = Math.max(MIN_SIDE, Math.min(state.side, innerWidth - MIN_PANE - 40));
  document.querySelector('.app').style.setProperty('--side', w + 'px');
}
// the panes' columns from their shares, and each pane splitter on its pane's right edge
function paneWidths() {
  const box = $('panes');
  box.style.gridTemplateColumns = shares().map((x) => `minmax(0, ${x}fr)`).join(' ');
  PANE_SPLITS.slice(0, COUNT() - 1).forEach((s, k) => { s.style.left = PANES[k].el.offsetLeft + PANES[k].el.offsetWidth + 'px'; });
}
// a drag: pointer capture, the cursor everywhere, no text selected on the way
function dragging(el, start, move, end) {
  el.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    const ctx = start(e);
    document.body.classList.add('dragging');
    el.classList.add('on');
    const mv = (ev) => move(ctx, ev.clientX - e.clientX);
    const up = () => {
      el.removeEventListener('pointermove', mv);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
      document.body.classList.remove('dragging');
      el.classList.remove('on');
      end(ctx);
      save();
    };
    el.addEventListener('pointermove', mv);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
  });
}
const SIDE_SPLIT = Object.assign(document.createElement('div'), { className: 'split split-side', title: 'Drag to resize; double click for the default width' });
document.querySelector('.app').append(SIDE_SPLIT);
dragging(SIDE_SPLIT, () => document.querySelector('.side').offsetWidth,
  (w0, dx) => { state.side = Math.round(w0 + dx); sideWidth(); paneWidths(); },
  () => { state.side = Math.max(MIN_SIDE, Math.min(state.side, innerWidth - MIN_PANE - 40)); });
SIDE_SPLIT.ondblclick = () => { state.side = SIDE; sideWidth(); paneWidths(); save(); };
// between pane k and pane k + 1: the two share their width, the others keep theirs
const PANE_SPLITS = [0, 1].map((k) => {
  const s = Object.assign(document.createElement('div'), { className: 'split split-pane', title: 'Drag to resize; double click for the default widths' });
  dragging(s, () => PANES.slice(0, COUNT()).map((p) => p.el.offsetWidth), (px, dx) => {
    const pair = px[k] + px[k + 1];
    const a = Math.max(MIN_PANE, Math.min(pair - MIN_PANE, px[k] + dx));
    const w = px.slice();
    w[k] = a;
    w[k + 1] = pair - a;
    const total = w.reduce((x, y) => x + y, 0);
    state.widths[COUNT()] = w.map((x) => +(x / total * COUNT()).toFixed(4));
    paneWidths();
  }, () => {});
  s.ondblclick = () => { delete state.widths[COUNT()]; paneWidths(); save(); };
  return s;
});
addEventListener('resize', sideWidth);
// the pane splitters follow the panes, whatever resized them (the window, the side panel)
new ResizeObserver(() => PANE_SPLITS.slice(0, COUNT() - 1).forEach((s, k) => { s.style.left = PANES[k].el.offsetLeft + PANES[k].el.offsetWidth + 'px'; })).observe($('panes'));
sideWidth();

const renderAll = () => { save(); for (const p of PANES.slice(0, COUNT())) p.render(); };
// the page panes only (layers, find)
const renderPages = () => { save(); for (const p of PANES.slice(0, COUNT())) if (p.doc.page) p.render(); };

// A segment's text, with the page's own whitespace marked: whitespace tokens get a tint on every
// character, and a line break shows as ↵ (in any token) before the real one.
function show(s, kind) {
  let h = esc(s).replace(/\n/g, '<span class="nl">↵</span>\n').replace(/\t/g, '<span class="nl">→</span>\t');
  if (kind === 'ws') h = `<span class="hws">${h}</span>`;
  return h;
}

// ---------------------------------------------------------------- side panel

function segmented(options, value, onChange, name) {
  const box = document.createElement('div');
  box.className = 'seg';
  if (name) box.dataset.name = name;
  for (const [v, label] of options) {
    const b = document.createElement('button');
    b.textContent = label;
    b.dataset.v = v;
    b.className = v === value ? 'on' : '';
    b.onclick = () => { for (const x of box.children) x.classList.toggle('on', x === b); onChange(v); };
    box.appendChild(b);
  }
  return box;
}

// The header's boxes: each one or more numbers with their labels (a tone colours a number, an
// (i) explains its label), the box's note on hover.
function header() {
  $('title').textContent = D.title;
  // the bootstrap's command line (cmd running PowerShell) in the syntax colours: strings,
  // variables, [types], commands, -parameters, numbers, the members called
  const shellColours = (code) => code.replace(
    /('[^']*')|(\$\w+)|(\[[\w.]+\])|\b(cd|powershell|saps|gc|exit|tar)\b|(\s-\w+)|(\b\d+\b)|(\.\w+)|([^\w\s'])|(\w+|\s+)/g,
    (m, str, v, type, kw, param, num, member, punct) => {
      const k = str ? 'str' : v ? 'attr' : type ? 'type' : kw ? 'kw' : param ? 'dir' : num ? 'num' : punct ? 'punct' : 'id';
      if (member) return `<span class="k-punct">.</span><span class="k-builtin">${esc(m.slice(1))}</span>`;
      return `<span class="k-${k}">${esc(m)}</span>`;
    });
  // an info's text: its lines, those starting with '- ' as a list
  // (`x`: inline code)
  const inline = (t) => esc(t).replace(/`([^`]+)`/g, '<code>$1</code>');
  const infoText = (text) => text.split('\n').reduce((out, l) => {
    if (!l.startsWith('- ')) return out + `<div class="t-row">${inline(l)}</div>`;
    const item = `<li>${inline(l.slice(2))}</li>`;
    return out.endsWith('</ul>') ? out.slice(0, -5) + item + '</ul>' : out + `<ul class="t-points">${item}</ul>`;
  }, '');
  // after the bootstrap's command line: the compressed bytes, as faded bits under a label
  const tailBits = (tail) => {
    const bits = [...tail].slice(0, 64).map((c) => (c.charCodeAt(0) & 255).toString(2).padStart(8, '0')).join('');
    return `<span class="t-tail"><span class="t-bits">${bits}</span><span class="t-tail-l"><span>${esc(D.packer)} compressed data</span></span></span>`;
  };
  const box = $('stats');
  box.innerHTML = D.stats.map((s) => `<span class="stat">${s.items.map((it, k) =>
    (k ? '<span class="stat-sep"></span>' : '')
    + `<b${it.tone ? ` class="${esc(it.tone)}"` : ''}>${esc(it.value)}</b><span>${esc(it.label)}</span>`
    + (it.info ? '<span class="info" tabindex="0">i</span>' : '')).join('')}</span>`).join('');
  [...box.children].forEach((el, n) => {
    const s = D.stats[n];
    hoverTip(el, () => `<div class="t-row">${esc(s.note)}</div>`);
    const infos = s.items.filter((it) => it.info);
    el.querySelectorAll('.info').forEach((i, k) => {
      const f = infos[k].info;
      hoverTip(i, () => `<div class="t-head"><span class="t-kind">${esc(f.title)}</span></div>${infoText(f.text)}`
        + (f.code ? `<div class="t-text t-code syntax">${shellColours(f.code)}${f.tail ? tailBits(f.tail) : ''}</div>` : ''));
    });
  });
}

// the code's font size, px (the panes only, not the panel): a slider over these steps
const FONTS = [10, 11, 12, 13, 14, 15, 16, 18, 20];
function fontSize() {
  if (!FONTS.includes(state.font)) state.font = 13;
  document.documentElement.style.setProperty('--code-size', state.font + 'px');
  $('font').max = FONTS.length - 1;
  $('font').value = FONTS.indexOf(state.font);
  $('font-v').textContent = state.font + 'px';
}

function viewControls() {
  fontSize();
  $('font').oninput = () => { state.font = FONTS[+$('font').value]; fontSize(); save(); };
  $('count').replaceWith(Object.assign(segmented([['1', '1'], ['2', '2'], ['3', '3']], String(state.count), (v) => { state.count = +v; save(); layout(); }), { id: 'count' }));
  for (const k of ['wrap', 'hard', 'tint']) {
    $(k).checked = state[k];
    $(k).onchange = () => { state[k] = $(k).checked; renderAll(); };
  }
}

function layerPanel() {
  const box = $('layers');
  box.innerHTML = '';
  // (no title: an empty section goes)
  box.parentElement.hidden = !HEAT && !toggled.some((l) => l.kind !== 'names');
  if (HEAT) {
    const el = document.createElement('div');
    el.className = 'layer';
    el.innerHTML = `<div class="head">${esc(HEAT.title)}</div>` + LAYER_KINDS.bytes.legend(HEAT);
    box.appendChild(el);
  }
  // the names have a section of their own (above Find): only their mode
  const names = toggled.find((l) => l.kind === 'names');
  $('names-box').hidden = !names;
  if (names) $('names').replaceChildren(LAYER_KINDS.names.controls(names, layerState(names), renderPages));
  for (const l of toggled.filter((x) => x !== names)) {
    const st = layerState(l);
    const el = document.createElement('div');
    el.className = 'layer';
    const toggle = LAYER_KINDS[l.kind].toggle?.(l, st, renderPages);
    el.innerHTML = (toggle ? `<div class="head"><span class="title">${esc(l.title)}</span></div>`
      : `<label class="head"><input type="checkbox"${st.visible ? ' checked' : ''}> ${esc(l.title)}</label>`)
      + (l.description ? `<div class="desc">${LAYER_KINDS[l.kind].swatch?.(l) || ''}${esc(l.description)}</div>` : '')
      + (LAYER_KINDS[l.kind].legend?.(l, st) || '');
    if (toggle) el.querySelector('.head').appendChild(toggle);
    else el.querySelector('input').onchange = (e) => { st.visible = e.target.checked; renderPages(); };
    const ctl = LAYER_KINDS[l.kind].controls?.(l, st, renderPages);
    if (ctl) { const c = document.createElement('div'); c.className = 'ctl'; c.appendChild(ctl); el.appendChild(c); }
    box.appendChild(el);
  }
  const unknown = LAYERS.filter((l) => !LAYER_KINDS[l.kind]);
  if (unknown.length) box.insertAdjacentHTML('beforeend', `<p class="hint">Not drawn (unknown kind): ${unknown.map((l) => esc(l.title)).join(', ')}</p>`);
}

// the first shown page pane (or the active one): where the side panel scrolls to
const pagePane = () => {
  const shown = PANES.slice(0, COUNT());
  return shown[ACTIVE]?.doc.page ? shown[ACTIVE] : shown.find((p) => p.doc.page);
};

function regionPanel() {
  const box = $('regions');
  // each region's own bytes: its tokens, without the regions nested in it (the markup without the
  // script, the script without the shader code in its strings)
  const own = REGIONS.map(() => 0);
  for (const t of TOKENS) own[t.r] += t.e - t.s;
  box.innerHTML = REGIONS.map((r, i) => {
    const n = own[i], span = r.end - r.start;
    const title = n === span ? `${n} bytes` : `${n} bytes of its own; ${span} bytes with the regions inside it`;
    return `<div class="region depth${Math.min(regionDepth(i), 3)}" data-r="${i}" title="${title}">`
      + `<span class="lang">${esc(r.lang)}</span><span>${esc(r.label)}</span><span class="n">${n.toLocaleString()} B</span>`
      + `<span class="bar"><i style="width:${(100 * n / Math.max(BYTES, 1)).toFixed(1)}%"></i></span></div>`;
  }).join('');
  box.onclick = (e) => {
    const r = e.target.closest('[data-r]');
    const el = r && pagePane()?.code.querySelector(`[data-region="${r.dataset.r}"]`);
    el?.scrollIntoView({ block: 'start', inline: 'nearest', behavior: 'smooth' });
  };
  // the source files: a click shows one in the active pane
  $('files').innerHTML = DOCS.filter((d) => !d.page).map((d) => `<div class="file" data-doc="${esc(d.id)}" title="${esc(d.role)}"><span class="lang">${esc(d.lang)}</span><span>${esc(d.label)}</span><span class="role">${esc(d.role)}</span></div>`).join('') || '<p class="hint">None in this report.</p>';
  $('files').onclick = (e) => {
    const f = e.target.closest('[data-doc]');
    if (f) showDoc(f.dataset.doc);
  };
  if (D.notes.length) {
    $('notes-box').hidden = false;
    $('notes').innerHTML = D.notes.map((n) => `<li>${esc(n)}</li>`).join('');
  }
}

// Shows a file in the active pane, unless that shows the page and another doesn't; the pane.
function showDoc(id) {
  const shown = PANES.slice(0, COUNT());
  let p = shown[Math.min(ACTIVE, COUNT() - 1)];
  if (p.doc.page) p = shown.find((q) => !q.doc.page) || p;
  if (p.st.doc === FOLLOW) p.followed = id;
  else p.st.doc = id;
  p.bar();
  save();
  p.render();
  return p;
}

// The source lines by what they cost in the packed page (report/lines.rs: each token of the page counts
// on one line or on none), and under them the rest, down to the packed page's size. A click selects
// what a line became, in its file and in the page.
function linesPanel() {
  const L = D.lines;
  if (!L) { $('lines-box').hidden = true; return; }
  const ppmd = D.packer === 'PPMd', size = (bits) => (bits / 8).toFixed(1);
  const [fresh, had] = ppmd ? ['missed', 'guessed'] : ['literals', 'copied'];
  const groups = (list, n) => Array.from({ length: list.length / n }, (_, i) => list.slice(i * n, i * n + n));
  const lines = groups(L.lines, 5).map(([n, line, bits, news, bytes]) => {
    const doc = DOCS[n + 1];
    const text = doc.text.slice(doc.b2c[doc.lines[line - 1]], doc.b2c[doc.lines[line]] ?? doc.text.length).trim();
    return { doc, line, bits, news, bytes, text, at: `${doc.label}:${line}` };
  });
  const rest = groups(L.rest, 4).map(([region, bits, news, bytes]) => ({ region, bits, news, bytes, at: `no source line: ${REGIONS[region].label}` }));
  const most = lines[0]?.bits || 1;
  const row = (x, more = '') => `<div class="cost"><span class="at">${esc(x.at)}</span><span class="n">${size(x.bits)} B</span>${more}</div>`;
  const width = (bits) => `<i style="width:${(100 * bits / most).toFixed(1)}%"></i>`;
  $('lines').innerHTML = lines.map((x) => row(x, `<span class="src">${esc(x.text.slice(0, 120))}</span><span class="bar">${width(x.news)}${width(x.bits - x.news)}</span>`)).join('');
  const total = (list) => list.reduce((n, x) => n + x.bits, 0);
  const sum = (label, bits, cls = '') => `<div class="cost sum${cls}"><span class="at">${label}</span><span class="n">${size(bits)} B</span></div>`;
  $('lines-rest').innerHTML = sum(`${lines.length} source line${lines.length === 1 ? '' : 's'}`, total(lines)) + rest.map((x) => row(x)).join('')
    + sum(ppmd ? 'parameters and end' : 'headers and codes', L.packed * 8 - total(lines) - total(rest))
    + sum(ppmd ? 'the PPMd data' : 'the Brotli stream', L.packed * 8, ' all');
  hoverTip($('lines-info'), () => `<div class="t-head"><span class="t-kind">Costliest source lines</span></div>`
    + `<div class="t-row">What each line's code takes in the packed page. The bar's bright part is ${ppmd ? 'bytes PPMd didn’t guess' : 'literals, bytes Brotli spells out'}; the faded part is ${ppmd ? 'bytes it guessed right' : 'copies of earlier bytes and dictionary words'}.</div>`
    + `<div class="t-row">Each token of the page counts once, on the line it comes from; a value from parameters.yaml counts where the code uses it. What comes from no line is under the list, so all adds up to the packed page.</div>`);
  const tip = (x) => () => `<div class="t-head"><span class="t-kind">${esc(x.at)}</span></div>${x.text ? `<div class="t-text">${esc(x.text.slice(0, 400))}</div>` : ''}`
    + `<div class="t-row t-cost">${costLines(x.bytes, x.bits).map((c) => `<div>${c}</div>`).join('')}<div><b>${size(x.news)}</b> ${fresh}, <b>${size(x.bits - x.news)}</b> ${had}</div></div>`;
  [...$('lines').children].forEach((el, i) => {
    const { doc, line } = lines[i];
    hoverTip(el, tip(lines[i]));
    el.onclick = () => {
      select(doc.links.filter((l) => lineOf(doc, l.s) === line).map((l) => [l.ps, l.pe]), -1);
      if (!PANES.slice(0, COUNT()).some((p) => p.doc === doc)) showDoc(doc.id).mark();
    };
  });
  [...$('lines-rest').querySelectorAll('.cost:not(.sum)')].forEach((el, i) => {
    hoverTip(el, tip(rest[i]));
    el.onclick = () => select(TOKENS.filter((t) => t.r === rest[i].region && !PAGE_LINKS.has(t.s)).map((t) => [t.s, t.e]), -1);
  });
}

// Find: every match marked; Enter / Shift+Enter (or the arrows) go to the next or previous one,
// which becomes the selection, so every pane shows it and a following pane its source.
let findTimer = 0, findAt = -1;
function findCount() {
  const n = FIND.spans.length, q = $('find').value;
  $('find-count').textContent = !q ? '' : !n ? 'no matches' : findAt < 0 ? `${n} match${n === 1 ? '' : 'es'}` : `${findAt + 1} of ${n}`;
  $('find-prev').disabled = $('find-next').disabled = !n;
}
function findSearch() {
  clearTimeout(findTimer);
  findTimer = 0;
  const q = $('find').value;
  FIND.spans = [];
  if (q) for (let i = PAGE.indexOf(q); i >= 0 && FIND.spans.length < 5000; i = PAGE.indexOf(q, i + 1)) FIND.spans.push([c2b[i], c2b[i + q.length], JSON.stringify(q)]);
  FIND.title = 'Find';
  LAYER_KINDS.spans.prepare(FIND);
  findAt = -1;
  findCount();
  renderPages();
  pagePane()?.code.querySelector('.seg-hl')?.scrollIntoView({ block: 'center', inline: 'center' });
}
function findStep(d) {
  if (findTimer) findSearch(); // typed, not yet searched
  const n = FIND.spans.length;
  if (!n) return;
  findAt = findAt < 0 ? (d > 0 ? 0 : n - 1) : (findAt + d + n) % n;
  const [s, e] = FIND.spans[findAt];
  select([[s, e]], -1);
  findCount();
}
function findInput() {
  const input = $('find');
  input.oninput = () => {
    clearTimeout(findTimer);
    findTimer = setTimeout(() => { findTimer = 0; findSearch(); }, 120);
  };
  input.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); findStep(e.shiftKey ? -1 : 1); } };
  $('find-next').onclick = () => findStep(1);
  $('find-prev').onclick = () => findStep(-1);
}

// ---------------------------------------------------------------- Brotli's dictionary
//
// The words (13,504 of 4 to 24 bytes, each byte a character of the string) and the 121
// transforms [prefix, type, suffix]. A dictionary reference codes prefix + transform(word) +
// suffix: the search finds every word and transform that give the text, and the words that
// contain it.

const DICT = D.dictionary && (() => {
  const { words, bits, transforms } = D.dictionary;
  const len = [];
  for (let L = 4, off = 0, id = 0; L <= 24; L++) {
    const n = bits[L] ? 1 << bits[L] : 0;
    len[L] = { off, n, first: id };
    off += n * L;
    id += n;
  }
  return { words, len, transforms };
})();
const dictWord = (L, k) => DICT.words.substr(DICT.len[L].off + k * L, L);
// Brotli's upper casing of the character at `at`: [the word, the bytes it covers]
function upperAt(w, at) {
  const c = w.charCodeAt(at);
  const flip = (i, x) => (i < w.length ? w.slice(0, i) + String.fromCharCode(w.charCodeAt(i) ^ x) + w.slice(i + 1) : w);
  if (c < 0xc0) return [c >= 97 && c <= 122 ? flip(at, 32) : w, 1];
  if (c < 0xe0) return [flip(at + 1, 32), 2];
  return [flip(at + 2, 5), 3];
}
function transformWord(w, type) {
  if (type === 0) return w;
  if (type <= 9) return w.slice(0, Math.max(0, w.length - type));
  if (type >= 12) return w.slice(Math.min(w.length, type - 11));
  if (type === 10) return upperAt(w, 0)[0];
  for (let at = 0; at < w.length; ) { const [x, n] = upperAt(w, at); w = x; at += n; }
  return w;
}
const TRANSFORM_NAMES = (type) => (type === 0 ? '' : type <= 9 ? `omit last ${type}` : type === 10 ? 'first upper case' : type === 11 ? 'all upper case' : `omit first ${type - 11}`);

// Every (transform, word) that codes the bytes q.
function dictCodes(q) {
  const out = [];
  DICT.transforms.forEach(([pre, type, suf], t) => {
    if (q.length <= pre.length + suf.length || !q.startsWith(pre) || !q.endsWith(suf)) return;
    const m = q.slice(pre.length, q.length - suf.length);
    const L = m.length + (type >= 1 && type <= 9 ? type : type >= 12 ? type - 11 : 0);
    if (L < 4 || L > 24 || !DICT.len[L].n) return;
    for (let k = 0; k < DICT.len[L].n; k++) if (transformWord(dictWord(L, k), type) === m) out.push({ t, L, k });
  });
  return out;
}
// The words that contain the bytes q: [{ L, k }]
function dictContaining(q) {
  const out = [];
  for (let L = Math.max(4, q.length); L <= 24; L++) for (let k = 0; k < DICT.len[L].n; k++) if (dictWord(L, k).includes(q)) out.push({ L, k });
  return out;
}

// For a tooltip: up to three ways one reference could code the text (html), '' for none; cached.
const DICT_TIPS = new Map();
function dictTip(t) {
  if (DICT_TIPS.has(t)) return DICT_TIPS.get(t);
  const q = toBytes(t);
  let html = '';
  if (q.length >= 4 && q.length <= 48) {
    html = dictCodes(q).slice(0, 3).map(({ t: tr, L, k }) => `<li>#${DICT.len[L].first + k} ${esc(JSON.stringify(fromBytes(dictWord(L, k))))}, transform ${tr}</li>`).join('');
  }
  DICT_TIPS.set(t, html);
  return html;
}

// A page packed with PPMd has no dictionary to search. In its place: what follows a text in the page,
// which is all PPMd goes by.
function followPanel() {
  const input = $('dict'), out = $('dict-out');
  $('dict-title').textContent = 'What followed';
  input.placeholder = 'text: what comes after it in the page?';
  hoverTip($('dict-info'), () => `<div class="t-head"><span class="t-kind">What followed</span></div><div class="t-row">PPMd predicts each byte from what followed the same few bytes earlier in the page. Type some code: every byte that comes after it, how often, and what it costs there. One that always follows is nearly free; many different ones cost bits each time.</div>`);
  const show = () => {
    const q = toBytes(input.value);
    if (!q) { out.innerHTML = ''; return; }
    const next = new Map();
    let n = 0;
    for (let at = PAGE_BYTES.indexOf(q); at >= 0; at = PAGE_BYTES.indexOf(q, at + 1)) {
      const b = at + q.length;
      n++;
      if (b >= PAGE_BYTES.length) continue;
      const x = next.get(PAGE_BYTES[b]) || { n: 0, bits: 0 };
      x.n++;
      x.bits += HEAT.values[b];
      next.set(PAGE_BYTES[b], x);
    }
    const list = [...next].sort((a, b) => b[1].n - a[1].n || b[1].bits - a[1].bits);
    const bits = list.reduce((a, x) => a + x[1].bits, 0);
    out.innerHTML = `<div class="dict-h">${n ? `${n} time${n === 1 ? '' : 's'} in the page, then ${list.length === 1 ? 'always the same byte' : `${list.length} different bytes`}: ${(bits / 8).toFixed(1)} B in all` : 'Not in the page'}</div>`
      + (n ? '<ul class="dict-l">' + list.slice(0, 60).map(([c, x]) => `<li><a href="#" data-find="${esc(fromBytes(q + c))}" title="find it in the page">${esc(shownBytes(c))}</a> <span class="t-muted">${x.n}× · ${(x.bits / x.n).toFixed(2)} bits each</span></li>`).join('') + '</ul>' : '');
  };
  input.oninput = show;
}

function dictPanel() {
  $('dict-out').onclick = (e) => {
    const a = e.target.closest('[data-find]');
    if (!a) return;
    e.preventDefault();
    $('find').value = a.dataset.find;
    $('find').dispatchEvent(new Event('input'));
  };
  if (D.packer === 'PPMd' && HEAT) { followPanel(); return; }
  if (!DICT) { $('dict-box').hidden = true; return; }
  const input = $('dict'), out = $('dict-out');
  const shown = (b) => esc(JSON.stringify(fromBytes(b)));
  const item = (L, k, extra) => `<li><a href="#" data-find="${esc(fromBytes(dictWord(L, k)))}" title="find it in the page">${shown(dictWord(L, k))}</a> <span class="t-muted">#${DICT.len[L].first + k}${extra}</span></li>`;
  const about = `${DICT.len.reduce((n, x) => n + (x ? x.n : 0), 0).toLocaleString()} words of 4 to 24 bytes and ${DICT.transforms.length} transforms (a prefix and a suffix, upper case, bytes cut off). Type text: whether one dictionary reference can code it, and which words contain it.`;
  hoverTip($('dict-info'), () => `<div class="t-head"><span class="t-kind">Brotli's built-in dictionary</span></div><div class="t-row">${esc(about)}</div>`);
  const empty = '';
  out.innerHTML = empty;
  let timer = 0;
  input.oninput = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      const q = toBytes(input.value);
      if (!q) { out.innerHTML = empty; return; }
      const codes = dictCodes(q), within = dictContaining(q);
      const html = [];
      html.push(`<div class="dict-h">${codes.length ? `One reference codes it, ${codes.length} way${codes.length === 1 ? '' : 's'}` : 'No single reference codes it'}</div>`);
      if (codes.length) html.push('<ul class="dict-l">' + codes.slice(0, 40).map(({ t, L, k }) => {
        const [pre, type, suf] = DICT.transforms[t];
        const how = [pre && `${shown(pre)} +`, TRANSFORM_NAMES(type) && `(${TRANSFORM_NAMES(type)})`, suf && `+ ${shown(suf)}`].filter(Boolean).join(' ');
        return item(L, k, ` · transform ${t}${how ? ': ' + how : ''}`);
      }).join('') + '</ul>');
      html.push(`<div class="dict-h">${within.length.toLocaleString()} word${within.length === 1 ? '' : 's'} contain${within.length === 1 ? 's' : ''} it</div>`);
      if (within.length) html.push('<ul class="dict-l">' + within.slice(0, 60).map(({ L, k }) => item(L, k, '')).join('') + (within.length > 60 ? `<li class="t-muted">and ${within.length - 60} more</li>` : '') + '</ul>');
      out.innerHTML = html.join('');
    }, 150);
  };
}

// ---------------------------------------------------------------- the project

// What the report knows of how the page was built: the commit, the command, the coverage of the
// links; the files are the documents.
function projectPanel() {
  const P = D.project;
  const box = $('project');
  const rows = [];
  if (P) {
    if (P.commit) rows.push(`<div class="kv"><span>commit</span><code title="${esc(P.commit)}">${esc(P.commit.replace(/^([0-9a-f]{12})[0-9a-f]+/, '$1'))}</code></div>`);
    rows.push(`<div class="kv"><span>packer</span><code>${esc(P.packer)}</code></div>`);
    rows.push(`<div class="kv"><span>command</span><code class="cmd" title="Click to copy; run it in the exported folder">${esc(P.command)}</code></div>`);
  }
  box.innerHTML = rows.join('');
  box.onclick = async (e) => {
    const a = e.target.closest('[data-doc]');
    if (a) { e.preventDefault(); $('files').querySelector(`[data-doc="${a.dataset.doc}"]`)?.click(); return; }
    const c = e.target.closest('.cmd');
    if (c) { try { await navigator.clipboard.writeText(c.textContent); c.classList.add('done'); setTimeout(() => c.classList.remove('done'), 800); } catch {} }
  };
  $('export').hidden = DOCS.length < 2;
}

// A zip of files ({ name, data: Uint8Array }), stored (no compression): the format's minimum.
const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; t[n] = c >>> 0; }
  return t;
})();
const crc32 = (b) => { let c = 0xffffffff; for (let i = 0; i < b.length; i++) c = CRC[(c ^ b[i]) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
function zip(files) {
  const enc = new TextEncoder(), parts = [], dir = [];
  let at = 0;
  const head = (size) => { const b = new DataView(new ArrayBuffer(size)); return b; };
  for (const f of files) {
    const name = enc.encode(f.name), crc = crc32(f.data), n = f.data.length;
    const h = head(30);
    // signature, version 2.0, flags (UTF-8 names), stored, time 0, date 1980-01-01, crc, sizes, name
    [[0, 0x04034b50, 4], [4, 20, 2], [6, 0x0800, 2], [8, 0, 2], [10, 0, 2], [12, 33, 2], [14, crc, 4], [18, n, 4], [22, n, 4], [26, name.length, 2], [28, 0, 2]]
      .forEach(([o, v, w]) => (w === 4 ? h.setUint32(o, v, true) : h.setUint16(o, v, true)));
    const c = head(46);
    [[0, 0x02014b50, 4], [4, 20, 2], [6, 20, 2], [8, 0x0800, 2], [10, 0, 2], [12, 0, 2], [14, 33, 2], [16, crc, 4], [20, n, 4], [24, n, 4], [28, name.length, 2], [30, 0, 2], [32, 0, 2], [34, 0, 2], [36, 0, 2], [38, 0, 4], [42, at, 4]]
      .forEach(([o, v, w]) => (w === 4 ? c.setUint32(o, v, true) : c.setUint16(o, v, true)));
    parts.push(h, name, f.data);
    dir.push(c, name);
    at += 30 + name.length + n;
  }
  const size = dir.reduce((n, x) => n + x.byteLength, 0);
  const end = head(22);
  [[0, 0x06054b50, 4], [8, files.length, 2], [10, files.length, 2], [12, size, 4], [16, at, 4]].forEach(([o, v, w]) => (w === 4 ? end.setUint32(o, v, true) : end.setUint16(o, v, true)));
  return new Blob([...parts, ...dir, end], { type: 'application/zip' });
}

// Shortcuts: the keys, in a dialog (Esc or a click outside closes it).
const keysDialog = $('keys');
$('keys-open').onclick = () => keysDialog.showModal();
$('keys-close').onclick = () => keysDialog.close();
keysDialog.addEventListener('click', (e) => { if (e.target === keysDialog) keysDialog.close(); });

// Reset view: forget the saved settings and open again with the defaults.
$('reset').onclick = () => {
  try { localStorage.removeItem(STORE); } catch {}
  location.reload();
};

// Export project: the files in a folder named after the intro, and REBUILD.txt with the command.
$('export').onclick = () => {
  const enc = new TextEncoder(), P = D.project || {};
  const root = D.title.replace(/[^\w.-]+/g, '_') || 'project';
  const files = DOCS.filter((d) => !d.page).map((d) => ({ name: `${root}/${d.label}`, data: enc.encode(d.text) }));
  const note = [
    `${D.title}: the project files from its ${D.title}_report.html.`,
    '',
    `Rebuild (in this folder): ${P.command || 'manchego'}`,
    `Packer: ${P.packer || 'manchego'}${P.commit ? `, at commit ${P.commit}` : ''}`,
    P.commit && P.commit.endsWith('-dirty') ? 'The commit had changes not committed when it was built: the page may differ.' : '',
    '',
  ].join('\n');
  files.push({ name: `${root}/REBUILD.txt`, data: enc.encode(note) });
  const a = Object.assign(document.createElement('a'), { href: URL.createObjectURL(zip(files)), download: `${root}-project.zip` });
  document.body.appendChild(a);
  a.click();
  setTimeout(() => { URL.revokeObjectURL(a.href); a.remove(); }, 1000);
};

// The menu button: on a wide screen it shows or hides the side panel (saved with the view), on a
// narrow one it opens the side panel as a drawer, which a tap outside it, Esc or a pick in it
// (a region, a file, a source line) closes.
const app = document.querySelector('.app');
const drawer = (open) => { app.classList.toggle('drawer', open); $('menu').setAttribute('aria-expanded', String(open)); };
function sidePanel() {
  app.classList.toggle('noside', !!state.sideHidden && !MOBILE.matches);
  if (!MOBILE.matches) drawer(false);
  $('menu').setAttribute('aria-expanded', String(MOBILE.matches ? app.classList.contains('drawer') : !state.sideHidden));
}
$('menu').onclick = () => {
  if (MOBILE.matches) drawer(!app.classList.contains('drawer'));
  else { state.sideHidden = !state.sideHidden; save(); sidePanel(); paneWidths(); }
};
$('scrim').onclick = () => drawer(false);
// the selection's note clears it (a phone has no Esc)
const clearSelection = () => { for (const q of PANES) q.local = null; select([], -1); tipEl.hidden = true; };
$('sel').onclick = clearSelection;
document.querySelector('.side').addEventListener('click', (e) => {
  if (MOBILE.matches && e.target.closest('.region, .file, .cost:not(.sum)')) drawer(false);
});
// the header's numbers and buttons: in the header, or on a narrow screen at the top of the drawer
function placeBuild() {
  const box = $('build-box');
  box.hidden = !MOBILE.matches;
  if (MOBILE.matches) box.append($('stats'), document.querySelector('.actions'));
  else { $('sel').before($('stats')); $('sel').after(document.querySelector('.actions')); }
}
MOBILE.addEventListener('change', () => { placeBuild(); sidePanel(); layout(); });
// a tooltip doesn't stay behind when the code under it scrolls away (a phone has no mouseleave)
document.addEventListener('scroll', () => { tipEl.hidden = true; }, true);

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && app.classList.contains('drawer')) { drawer(false); return; }
  if (e.target.closest?.('input, select') || e.ctrlKey || e.metaKey || e.altKey) return;
  if (keysDialog.open) return;
  if (e.key === '?') { keysDialog.showModal(); return; }
  const p = PANES[Math.min(ACTIVE, COUNT() - 1)];
  if (e.key === 'p' && p.doc.page) { p.st.view = p.st.view === 'pretty' ? 'raw' : 'pretty'; p.bar(); save(); p.render(); }
  else if (e.key === 'h' && HEAT) { p.st.colour = p.st.colour === 'heat' ? 'syntax' : 'heat'; p.bar(); save(); p.render(); }
  else if (e.key === 'w') { state.wrap = !state.wrap; viewControls(); renderAll(); }
  else if (['1', '2', '3'].includes(e.key)) { state.count = +e.key; viewControls(); save(); layout(); }
  else if (e.key === 'Escape') clearSelection();
  else if (e.key === 'n') {
    const l = known.find((x) => x.kind === 'names');
    if (!l) return;
    const st = layerState(l), modes = ['short', 'both', 'orig'];
    st.mode = modes[(modes.indexOf(st.mode) + 1) % modes.length];
    layerPanel();
    renderPages();
  } else if (e.key === '/') { e.preventDefault(); $('find').focus(); }
  else if (e.key === 'm') $('menu').click();
});

header();
viewControls();
layerPanel();
regionPanel();
projectPanel();
findInput();
dictPanel();
linesPanel();
placeBuild();
sidePanel();
layout();
