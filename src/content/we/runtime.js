// Ambiente mínimo para os scripts de cena. Troca dados com o Rust em JSON, uma vez por quadro.
'use strict';
class Vec {
    constructor(x = 0, y, z) {
        if (typeof x === 'object' && x) { this.x = x.x || 0; this.y = x.y || 0; this.z = x.z || 0; }
        else if (typeof x === 'string') { const p = x.split(/\s+/).map(Number); this.x = p[0] || 0; this.y = p[1] || 0; this.z = p[2] || 0; }
        else { this.x = x; this.y = y === undefined ? x : y; this.z = z === undefined ? (y === undefined ? x : 0) : z; }
    }
    _(o, f) { const v = typeof o === 'number' ? { x: o, y: o, z: o } : o; return new Vec(f(this.x, v.x), f(this.y, v.y), f(this.z, v.z === undefined ? 0 : v.z)); }
    add(o) { return this._(o, (a, b) => a + b); }
    subtract(o) { return this._(o, (a, b) => a - b); }
    multiply(o) { return this._(o, (a, b) => a * b); }
    divide(o) { return this._(o, (a, b) => a / b); }
    min(o) { return this._(o, Math.min); }
    max(o) { return this._(o, Math.max); }
    abs() { return new Vec(Math.abs(this.x), Math.abs(this.y), Math.abs(this.z)); }
    floor() { return new Vec(Math.floor(this.x), Math.floor(this.y), Math.floor(this.z)); }
    dot(o) { return this.x * o.x + this.y * o.y + this.z * (o.z || 0); }
    cross(o) { return new Vec(this.y * o.z - this.z * o.y, this.z * o.x - this.x * o.z, this.x * o.y - this.y * o.x); }
    mix(o, t) { return this._(o, (a, b) => a + (b - a) * t); }
    length() { return Math.hypot(this.x, this.y, this.z); }
    lengthSqr() { return this.dot(this); }
    normalize() { const l = this.length() || 1; return this.divide(l); }
    copy() { return new Vec(this.x, this.y, this.z); }
    equals(o) { return this.x === o.x && this.y === o.y && this.z === (o.z || 0); }
    toString() { return `${this.x} ${this.y} ${this.z}`; }
    get r() { return this.x; } set r(v) { this.x = v; }
    get g() { return this.y; } set g(v) { this.y = v; }
    get b() { return this.z; } set b(v) { this.z = v; }
}
globalThis.Vec2 = globalThis.Vec3 = globalThis.Vec4 = Vec;
const clamp = (v, a, b) => Math.min(Math.max(v, a), b);
const WEMath = {
    mix: (a, b, t) => a + (b - a) * t, clamp, deg2rad: Math.PI / 180, rad2deg: 180 / Math.PI,
    smoothStep: (a, b, v) => { const t = clamp((v - a) / (b - a), 0, 1); return t * t * (3 - 2 * t); },
};
const WEVector = {
    angleVector2: a => new Vec(Math.cos(a * Math.PI / 180), Math.sin(a * Math.PI / 180), 0),
    vectorAngle2: v => Math.atan2(v.y, v.x) * 180 / Math.PI,
};
const WEColor = {
    hsv2rgb(c) {
        const f = n => { const k = (n + c.x * 6) % 6; return c.z - c.z * c.y * Math.max(0, Math.min(k, 4 - k, 1)); };
        return new Vec(f(5), f(3), f(1));
    },
    rgb2hsv(c) {
        const v = Math.max(c.x, c.y, c.z), d = v - Math.min(c.x, c.y, c.z);
        const h = d === 0 ? 0 : v === c.x ? ((c.y - c.z) / d + 6) % 6 : v === c.y ? (c.z - c.x) / d + 2 : (c.x - c.y) / d + 4;
        return new Vec(h / 6, v ? d / v : 0, v);
    },
    normalizeColor: c => c.divide(255), expandColor: c => c.multiply(255),
};
globalThis.shared = {};
const store = new Map();
globalThis.localStorage = {
    LOCATION_GLOBAL: 'global', LOCATION_SCREEN: 'screen',
    get: k => store.get(k), set: (k, v) => { store.set(k, v); }, delete: k => store.delete(k), clear: () => store.clear(),
};
globalThis.console = { log() {}, error() {}, warn() {} };
globalThis.input = { cursorWorldPosition: new Vec(), cursorScreenPosition: new Vec(), cursorLeftDown: false };
const audio = [];
const timers = [];
const timer = (f, ms, every) => { const t = { f, at: engine.runtime + ms / 1000, every: every ? Math.max(ms, 1) / 1000 : 0 }; timers.push(t); return () => { t.at = Infinity; t.every = 0; }; };
globalThis.engine = {
    AUDIO_RESOLUTION_16: 16, AUDIO_RESOLUTION_32: 32, AUDIO_RESOLUTION_64: 64,
    frametime: 0, runtime: 0, timeOfDay: 0, userProperties: {}, canvasSize: new Vec(), screenResolution: new Vec(),
    setTimeout: (f, ms = 0) => timer(f, ms, false), setInterval: (f, ms = 0) => timer(f, ms, true),
    registerAudioBuffers(n = 64) {
        const z = () => new Float32Array(n), b = { left: z(), right: z(), average: z() };
        audio.push(b); return b;
    },
    registerAsset: f => ({ file: f }), openUserShortcut() {}, isDesktopDevice: () => true, isMobileDevice: () => false,
    isTabletDevice: () => false, isWallpaper: () => true, isScreensaver: () => false, isRunningInEditor: () => false,
    isPortrait: () => false, isLandscape: () => true,
};
globalThis.setTimeout = engine.setTimeout; globalThis.setInterval = engine.setInterval;
globalThis.MediaPlaybackEvent = { PLAYBACK_STOPPED: 0, PLAYBACK_PLAYING: 1, PLAYBACK_PAUSED: 2 };
globalThis.createScriptProperties = () => {
    const values = {};
    const add = o => { values[o.name] = o.value; return b; };
    const b = { finish: () => values };
    for (const k of ['Checkbox', 'Slider', 'Text', 'Combo', 'Color', 'File', 'Directory', 'Texture']) b['add' + k] = k === 'Combo'
        ? o => { values[o.name] = o.value !== undefined ? o.value : (o.options && o.options[0] ? o.options[0].value : undefined); return b; } : add;
    return b;
};

const VECTORS = ['origin', 'scale', 'angles', 'color', 'parallaxDepth'];
let changes = {};
const wrap = (key, v) => typeof v === 'string' && VECTORS.includes(key) ? new Vec(v) : v;
const finite = v => typeof v === 'number' && !Number.isFinite(v) ? 0 : v;
const plain = v => v instanceof Vec ? [finite(v.x), finite(v.y), finite(v.z)] : finite(v);
const same = (a, b) => a === b || (a instanceof Vec && b instanceof Vec && a.x === b.x && a.y === b.y && a.z === b.z);
let commands = [];
// Controle de uma animação de propriedade ou de textura; o Rust avança o tempo
class Anim {
    constructor(key, d = {}) {
        this.key = key; this.frameCount = d.frames || 1; this.fps = d.fps || 30; this.name = d.name || '';
        this.duration = this.frameCount / this.fps; this._rate = 1; this._on = !d.paused; this._at = engine.runtime; this._frame = 0;
    }
    _send(c) { commands.push({ anim: this.key, playing: this._on, rate: this._rate, ...c }); }
    _now() { return this._frame + (this._on ? (engine.runtime - this._at) * this.fps * this._rate : 0); }
    _mark(f) { this._frame = f; this._at = engine.runtime; }
    get rate() { return this._rate; }
    set rate(v) { if (v !== this._rate) { this._mark(this._now()); this._rate = v; this._send(); } }
    play() { if (this._now() >= this.frameCount) this._mark(0); else this._mark(this._now()); this._on = true; this._send({ frame: this._frame }); }
    pause() { this._mark(this._now()); this._on = false; this._send(); }
    stop() { this._mark(0); this._on = false; this._send({ frame: 0 }); }
    setFrame(f) { this._mark(f); this._send({ frame: f }); }
    getFrame() { return Math.floor(this._now() % this.frameCount); }
    isPlaying() { return this._on && this._now() < this.frameCount; }
    join() {}
}
const anims = new Map();
const animOf = key => { let a = anims.get(key); if (!a) anims.set(key, a = new Anim(key)); return a; };
const noAnim = () => new Anim('');
class Thing {
    constructor(prefix, d) {
        const data = {};
        Object.defineProperty(this, '__data', { value: data });
        Object.defineProperty(this, '__prefix', { value: prefix });
        for (const k in d) {
            data[k] = wrap(k, d[k]);
            if (k === 'id' || k === 'name' || k === 'parent') { this[k] = d[k]; continue; }
            // Vetores são copiados: scripts guardam e alteram o valor lido
            Object.defineProperty(this, k, {
                get: () => data[k] instanceof Vec ? data[k].copy() : data[k],
                set: v => { v = wrap(k, v); if (!same(v, data[k])) { data[k] = v instanceof Vec ? v.copy() : v; changes[prefix + '.' + k] = plain(v); } },
                enumerable: true,
            });
        }
    }
    getAnimation(name) {
        const p = this.__prefix;
        if (name !== undefined) for (const [k, a] of anims) if (a.name === name && k.startsWith(p + '.')) return a;
        return anims.get(currentKey) || [...anims].filter(([k]) => k.startsWith(p + '.')).map(([, a]) => a)[0] || noAnim();
    }
}
class Layer extends Thing {
    getParent() { return layers.get(this.parent); }
    setParent() {}
    getChildren() { return [...layers.values()].filter(l => l.parent === this.id); }
    getTextureAnimation() { return animOf('t' + this.id); }
    getAnimationLayer() { return noAnim(); }
    getAnimationLayerCount() { return 0; }
    getVideoTexture() { return noAnim(); }
    getEffect(n) { return this.effects && (typeof n === 'number' ? this.effects[n] : this.effects.find(e => e.name === n)); }
    getEffectCount() { return this.effects ? this.effects.length : 0; }
    getTransformMatrix() { return { m: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] }; }
    isObjectAttached() { return false; }
    play() { this.playing = true; commands.push({ sound: this.id, play: true }); }
    stop() { this.playing = false; commands.push({ sound: this.id, play: false }); }
    pause() { this.stop(); } isPlaying() { return !!this.playing; }
    emitParticles() {}
}
let nextId = 1e7, currentKey = '';
const order = [], byName = new Map();
const addLayer = l => { layers.set(l.id, l); things.set('o' + l.id, l); order.push(l); if (!byName.has(l.name)) byName.set(l.name, l); };
const layers = new Map();
const things = new Map();
globalThis.thisScene = {
    getLayer: n => typeof n === 'number' ? order[n] : byName.get(n),
    getLayerByID: id => layers.get(Number(id)), enumerateLayers: () => order.slice(), getLayerCount: () => order.length,
    getLayerIndex: l => order.indexOf(typeof l === 'string' ? byName.get(l) : l),
    sortLayer(l, i) {
        const at = order.indexOf(l); if (at < 0) return;
        order.splice(at, 1); order.splice(i, 0, l); commands.push({ sort: l.id, index: i });
    },
    destroyLayer(l) {
        if (typeof l === 'string') l = byName.get(l);
        const at = order.indexOf(l); if (at < 0) return false;
        order.splice(at, 1); layers.delete(l.id); things.delete('o' + l.id); commands.push({ destroy: l.id }); return true;
    },
    createLayer(c) {
        if (order.length > 4000) throw new Error('camadas demais');
        const id = nextId++;
        c = typeof c === 'string' ? (c.startsWith('particles/') ? { particle: c } : { image: c }) : { ...c };
        for (const k in c) if (c[k] instanceof Vec) c[k] = c[k].toString();
        const l = new Layer('o' + id, { name: '', parent: 0, visible: true, origin: '0 0 0', scale: '1 1 1', angles: '0 0 0', alpha: 1, color: '1 1 1', text: '', alignment: 'center', parallaxDepth: '1 1 0', pointsize: 32, brightness: 1, volume: 1, ...c, id });
        l.effects = [];
        addLayer(l); commands.push({ create: { ...c, id } });
        return l;
    },
    getInitialLayerConfig: l => l, clearcolor: new Vec(), camerafade: true, bloom: false,
    getCameraTransforms: () => ({ eye: new Vec(), center: new Vec(), up: new Vec(0, 1, 0), zoom: 1 }), setCameraTransforms() {},
};
const MODULES = { WEMath, WEVector, WEColor };
const scripts = [];
const EVENTS = ['update', 'init', 'applyUserProperties', 'cursorClick', 'cursorDown', 'cursorUp', 'cursorMove', 'cursorEnter', 'cursorLeave', 'resizeScreen', 'destroy', 'mediaPlaybackChanged', 'mediaPropertiesChanged', 'mediaThumbnailChanged', 'mediaTimelineChanged', 'mediaStatusChanged'];

globalThis.__setup = json => {
    const d = JSON.parse(json);
    Object.assign(engine.userProperties, d.props);
    engine.canvasSize = new Vec(d.canvas[0], d.canvas[1], 0);
    engine.screenResolution = engine.canvasSize.copy();
    for (const l of d.layers) {
        const o = new Layer('o' + l.id, l);
        o.effects = [];
        addLayer(o);
    }
    for (const a of d.anims || []) anims.set(a.key, new Anim(a.key, a));
    for (const e of d.effects) {
        const o = new Thing('e' + e.id, e);
        things.set('e' + e.id, o);
        const l = layers.get(e.layer); if (l) l.effects.push(o);
    }
};
globalThis.__add = json => {
    const d = JSON.parse(json);
    const src = d.source
        .replace(/^\s*import\s+\*\s+as\s+(\w+)\s+from\s+['"](\w+)['"];?/gm, 'const $1 = __modules["$2"] || {};')
        .replace(/^\s*import\s+(\{[^}]*\})\s+from\s+['"](\w+)['"];?/gm, 'const $1 = __modules["$2"] || {};')
        .replace(/^(\s*)export\s+(let|const|var)\s/gm, '$1var ').replace(/^(\s*)export\s+(?=(async\s+)?function|class)/gm, '$1');
    const ret = EVENTS.map(e => `${e}: typeof ${e} === 'function' ? ${e} : undefined`).join(',');
    const f = new Function('__modules', 'thisLayer', 'thisObject', `${src}\n;return {${ret}, props: typeof scriptProperties === 'object' ? scriptProperties : undefined};`);
    const layer = layers.get(d.layer), object = things.get(d.key.split('.')[0]) || layer;
    const m = f(MODULES, layer, object);
    if (m.props) Object.assign(m.props, d.properties);
    const field = d.key.slice(d.key.indexOf('.') + 1);
    const s = { m, key: d.key, field, value: wrap(field, d.value), layer };
    scripts.push(s);
    apply(s, call(s, m.init, s.value instanceof Vec ? s.value.copy() : s.value));
    if (m.applyUserProperties) call(s, m.applyUserProperties, engine.userProperties);
};
function call(s, f, a) {
    if (!f) return undefined;
    currentKey = s.key;
    try { return f(a); } catch (e) { s.errors = (s.errors || 0) + 1; if (s.errors === 1) { errors.push(`${s.key}: ${e}`); } if (s.errors > 60) s.m = {}; return undefined; }
}
let errors = [];
// Objeto a que o script pertence
const owner = s => s.owner || (s.owner = things.get(s.key.split('.')[0]));
function apply(s, v) {
    if (v === undefined || v === null || (typeof v === 'number' && Number.isNaN(v))) return;
    v = wrap(s.field, v);
    s.value = v instanceof Vec ? v.copy() : v;
    const t = owner(s);
    if (t && s.field in t) t[s.field] = v; else changes[s.key] = plain(v);
}
let down = false, hover = new Set();
globalThis.__frame = json => {
    const d = JSON.parse(json);
    engine.frametime = d.dt; engine.runtime = d.time; engine.timeOfDay = d.day;
    if (d.audio) for (const b of audio) {
        const n = b.left.length, k = 64 / n;
        for (let i = 0; i < n; i++) { let v = 0; for (let j = 0; j < k; j++) v = Math.max(v, d.audio[i * k + j]); b.left[i] = b.right[i] = b.average[i] = v; }
    }
    const moved = input.cursorWorldPosition.x !== d.mouse[0] || input.cursorWorldPosition.y !== d.mouse[1];
    input.cursorWorldPosition = new Vec(d.mouse[0], d.mouse[1], 0);
    input.cursorScreenPosition = input.cursorWorldPosition.copy(); input.cursorLeftDown = d.down;
    for (const t of timers) if (t.at <= d.time) { t.at = t.every ? d.time + t.every : Infinity; try { t.f(); } catch (e) { t.at = Infinity; } }
    if (timers.length > 64) timers.splice(0, timers.length, ...timers.filter(t => t.at !== Infinity));
    if (d.media) {
        const m = d.media, c = m.colors.map(x => new Vec(x[0], x[1], x[2]));
        const has = Boolean(m.art);
        for (const s of scripts) {
            call(s, s.m.mediaStatusChanged, { enabled: true });
            if (m.playback) call(s, s.m.mediaPlaybackChanged, { state: m.state });
            if (m.properties) call(s, s.m.mediaPropertiesChanged, { title: m.title, artist: m.artist, albumTitle: m.album, albumArtist: m.albumArtist, subTitle: '', genres: '', contentType: 'music' });
            if (m.thumbnail) call(s, s.m.mediaThumbnailChanged, { hasThumbnail: has, primaryColor: c[0], secondaryColor: c[1], tertiaryColor: c[2], textColor: c[3], highContrastColor: c[4] });
            if (m.timeline) call(s, s.m.mediaTimelineChanged, { position: m.position, duration: m.duration });
        }
    }
    const over = new Set(d.over);
    for (const s of scripts) {
        const on = s.layer && over.has(s.layer.id), was = s.layer && hover.has(s.layer.id);
        if (on || was || (down && !d.down)) {
        const ev = { worldPosition: input.cursorWorldPosition.copy(), screenPosition: input.cursorScreenPosition.copy(), localPosition: new Vec(), button: 0 };
        if (on && !was) call(s, s.m.cursorEnter, ev);
        if (!on && was) call(s, s.m.cursorLeave, ev);
        if (on && moved) call(s, s.m.cursorMove, ev);
        if (on && d.down && !down) call(s, s.m.cursorDown, ev);
        if (!d.down && down) { call(s, s.m.cursorUp, ev); if (on) call(s, s.m.cursorClick, ev); }
        }
        const t = owner(s);
        if (!s.m.update) continue;
        const cur = t && s.field in t ? t[s.field] : s.value;
        apply(s, call(s, s.m.update, cur));
    }
    down = d.down; hover = over;
    const out = JSON.stringify({ changes, errors, commands });
    changes = {}; errors = []; commands = [];
    return out;
};
globalThis.__props = json => {
    const p = JSON.parse(json);
    Object.assign(engine.userProperties, p);
    for (const s of scripts) call(s, s.m.applyUserProperties, p);
};
