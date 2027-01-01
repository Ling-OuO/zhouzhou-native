// 舟粥电台 · 叠层 v5「随身听」渲染 —— 参考 目玉焼き┆配信素材 utawaku_setlist 的 UX 结构（PROP-13）
// 对应：FR-06/07/08/10/11/15/16 · ADR-005/008
import { deriveTimers, fmt } from '/shared/reducer.mjs';
import { bindRequestFeedback } from './feedback.js';
let view = null, manifest = [], decoManifest = [], waveRaf = 0;
const editPage = new URLSearchParams(location.search).get('edit') === '1';
let svgTimer = 0, svgRevision = 0, svgPreload = null;
const $ = (id) => document.getElementById(id);
const setText = (id, t) => { const el = $(id); if (el && el.textContent !== t) el.textContent = t; };
const THEMES = ['sakura', 'lavender', 'mint', 'beige'];
const isEdit = () => editPage || document.body.classList.contains('edit');
const fam = (name) => '"' + (name || 'Microsoft YaHei') + '", "Microsoft YaHei", sans-serif';
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const ROW_STEP = 3600;
const ROW_MOVE = 620;
const ROW_HOLD = ROW_STEP - ROW_MOVE;
const rowLimit = (panel) => Math.max(3, Math.min(5, Math.trunc(Number(panel?.listCount) || 5)));
const queueElapsed = (state) => Math.max(0, Date.now() - state.startedAt);

function cancelSvgRefresh() {
  clearTimeout(svgTimer);
  svgRevision++;
  if (svgPreload) {
    svgPreload.onload = svgPreload.onerror = null;
    svgPreload.removeAttribute('src');
    svgPreload = null;
  }
}
function refreshCanonicalSvg() {
  cancelSvgRefresh();
  if (isEdit() || !view || !document.body.classList.contains('scene-svg-walkman')) return;
  const state = view.state;
  if (state.hidden || document.hidden) return;
  const layout = state.settings.layout || {};
  const live = !!state.startedAt && !state.endedAt;
  const revealing = state.reveal && Date.now() < state.reveal.at + Number(state.settings.revealSeconds ?? 3) * 1000;
  const animated = revealing || layout.ambient?.on || layout.panel?.decos?.star || (live && state.status === 'singing');
  const fps = Math.max(15, Math.min(60, Number(layout.renderFps) || 30));
  let interval = animated ? 1000 / fps : live ? 1000 : 0;
  if (live && layout.panel?.showList !== false && state.queue.length > rowLimit(layout.panel)) {
    // 与服务端的直播墙钟对齐。停留时只需更新时钟，移动时才追加动画帧。
    const phase = queueElapsed(state) % ROW_STEP;
    if (reducedMotion.matches && phase >= ROW_HOLD) {
      svgTimer = setTimeout(refreshCanonicalSvg, ROW_STEP - phase);
      return;
    }
    if (!reducedMotion.matches) {
      interval = phase < ROW_HOLD ? Math.min(interval, ROW_HOLD - phase) : 1000 / fps;
    }
  }
  const revision = svgRevision;
  const start = performance.now();
  const svg = $('walkman-svg');
  const preload = new Image();
  preload.decoding = 'async';
  svgPreload = preload;
  preload.onload = () => {
    if (revision !== svgRevision) return;
    svgPreload = null;
    svg.src = preload.src;
    if (!interval) return;
    svgTimer = setTimeout(refreshCanonicalSvg, Math.max(0, interval - (performance.now() - start)));
  };
  preload.onerror = () => {
    if (revision !== svgRevision) return;
    svgPreload = null;
    svgTimer = setTimeout(refreshCanonicalSvg, 500);
  };
  preload.src = '/render/walkman.svg?rev=' + revision;
}
function stopCanonicalSvg() {
  cancelSvgRefresh();
  const svg = $('walkman-svg');
  svg.onload = svg.onerror = null;
  svg.hidden = true;
  svg.removeAttribute('src');
  document.body.classList.remove('scene-svg-walkman');
}
async function loadFonts() { try { manifest = await (await fetch('/fonts/manifest')).json(); } catch { manifest = []; } const st = document.createElement('style'); st.textContent = manifest.map((f) => '@font-face{font-family:"' + f.family + '";src:url("/fonts/' + encodeURIComponent(f.file) + '") format("truetype");font-display:swap;}').join('\n'); document.head.appendChild(st); }
async function loadDeco() { try { decoManifest = await (await fetch('/deco/manifest')).json(); } catch { decoManifest = []; } }
(function setU() { const st = $('stage'); const apply = () => st.style.setProperty('--u', (st.getBoundingClientRect().width / 100) + 'px'); apply(); new ResizeObserver(apply).observe(st); window.addEventListener('resize', apply); })();
// 自动贴合偏移（URL bx/by/bw/bh，设计稿像素）
(function applyOffset() { return;   // v7：源按全画布渲染 + OBS 裁切（清晰且不重载），不再偏移
  const q = new URLSearchParams(location.search); const bx = +q.get('bx'), by = +q.get('by'), bw = +q.get('bw'); if (!(bx >= 0) || !(by >= 0) || !(bw > 0)) return; const st = $('stage'); const k = 100 / bw; st.style.width = (1080 * k) + 'vw'; st.style.height = (1920 * k) + 'vw'; st.style.left = (-bx * k) + 'vw'; st.style.top = (-by * k) + 'vw'; st.style.transform = 'none'; st.style.maxWidth = 'none'; })();
let boundsTimer = null;
function reportBounds() {
  clearTimeout(boundsTimer);
  // Canonical SVG already has a fixed 1080×1920 scene. The legacy DOM
  // bounds reporter must not inspect hidden HTML nodes or decorative PNGs and
  // write their bounds back into the layout on every refresh.
  if (isEdit() || document.body.classList.contains('scene-svg-walkman')) return;
  boundsTimer = setTimeout(async () => {
    try {
      if (isEdit() || document.body.classList.contains('scene-svg-walkman')) return;
      const stage = $('stage').getBoundingClientRect(); if (!stage.width) return;
      if (Math.abs(stage.width - 1080) > 60) return;
      const k = 1080 / stage.width; const r = (el) => { const b = el.getBoundingClientRect(); return { x: (b.left - stage.left) * k, y: (b.top - stage.top) * k, r: (b.right - stage.left) * k, b: (b.bottom - stage.top) * k }; };
      if (ambCfg.on) { const b = { x: 0, y: 0, w: 1080, h: 1920 }; if (!reportBounds.last || reportBounds.last.w !== 1920 && reportBounds.last.w !== 1080) { reportBounds.last = b; await fetch('/layout/bounds', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) }); } return; }
      const els = ['panel', 'rows', 'reveal'].map((id) => $(id)).filter((e) => e && !e.hidden && e.style.visibility !== 'hidden');
      for (const d of document.querySelectorAll('#deco img')) els.push(d);
      if (!els.length) return;
      const rs = els.map(r); const x = Math.min(...rs.map((q) => q.x)), y = Math.min(...rs.map((q) => q.y)), rr = Math.max(...rs.map((q) => q.r)), bb = Math.max(...rs.map((q) => q.b));
      const b = { x: Math.round(x), y: Math.round(y), w: Math.round(rr - x), h: Math.round(bb - y) }; const L = reportBounds.last;
      if (L && Math.abs(L.x - b.x) < 4 && Math.abs(L.y - b.y) < 4 && Math.abs(L.w - b.w) < 4 && Math.abs(L.h - b.h) < 4) return;
      reportBounds.last = b;
      await fetch('/layout/bounds', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) });
    } catch {}
  }, 1400);
}
window.addEventListener('resize', reportBounds); if (document.fonts) document.fonts.ready.then(reportBounds);
// 队列行位置：默认形态「随身听」移到卡片外独立药丸；其他形态保留原先在卡片内的布局（PROP-18）
function mountRows(form) {
  const rb = $('rows'), pn = $('panel'), hist = $('history');
  if (form === 'walkman') { if (rb.parentElement !== $('stage')) $('stage').insertBefore(rb, $('reveal')); }
  else if (rb.parentElement !== pn) pn.insertBefore(rb, hist);
}
function applyLayout() {
  const L = view.state.settings.layout || {}; const p = L.panel || {}; const el = $('panel');
  el.style.setProperty('--x', p.x ?? 5); el.style.setProperty('--y', p.y ?? 15); el.style.setProperty('--w', p.w ?? 52);
  el.style.setProperty('--glass', p.bgOpacity ?? 0.78); el.style.setProperty('--scale', p.scale ?? 1);
  el.style.setProperty('--songFont', fam(p.songFont)); el.style.setProperty('--timerFont', fam(p.timerFont));
  const theme = [...THEMES, 'custom'].includes(p.theme) ? p.theme : 'sakura'; for (const k of [...THEMES, 'custom']) el.classList.toggle('theme-' + k, k === theme);
  if (theme === 'custom' && p.custom) { const c = p.custom; const hex = (h) => { const m = String(h || '').replace('#', ''); const n = m.length === 3 ? m.split('').map((x) => x + x).join('') : m.padEnd(6, '0'); return [parseInt(n.slice(0, 2), 16), parseInt(n.slice(2, 4), 16), parseInt(n.slice(4, 6), 16)]; }; const rgb = hex(c.bg || '#faf2f7'); el.style.setProperty('--rgb', rgb.join(',')); el.style.setProperty('--ink', c.ink || '#6E5563'); el.style.setProperty('--sub', c.sub || '#A98C9A'); el.style.setProperty('--a1', c.acc || '#E8B4C4'); el.style.setProperty('--a2', c.acc2 || '#C7B5E3'); el.style.setProperty('--a3', c.acc3 || '#F2D3C2'); } else { for (const k of ['--rgb', '--ink', '--sub', '--a1', '--a2', '--a3']) el.style.removeProperty(k); }
  const FORMS = ['walkman', 'list', 'band', 'tall']; const form = FORMS.includes(p.form) ? p.form : 'walkman'; for (const k of FORMS) el.classList.toggle('form-' + k, k === form);
  // The walkman renderer has one canonical scene model. The browser adapter
  // only binds the server-provided geometry and never recomputes its layout.
  const scene = form === 'walkman' && view.render?.walkman?.style === 'walkman' ? view.render.walkman : null;
  el.classList.toggle('scene-model-walkman', !!scene);
  const stage = $('stage');
  const rectKeys = ['panel', 'status', 'art', 'meta', 'progress', 'controls', 'nav', 'brand'];
  const setScene = (name, rect) => {
    const r = rect || {};
    for (const key of ['x', 'y', 'w', 'h']) el.style.setProperty(`--scene-${name}-${key}`, Number(r[key] || 0));
  };
  if (scene) {
    for (const name of rectKeys) setScene(name, scene[name]);
    el.style.setProperty('--scene-font-em', Number(scene.font_em || 1.85));
    el.style.setProperty('--scene-inner-padding', Number(scene.inner_padding || 0));
    el.style.setProperty('--scene-rows-origin-y', Number(scene.rows_origin_y || 0));
    el.style.setProperty('--scene-row-height', Number(scene.row_height || 0));
    el.style.setProperty('--scene-row-gap', Number(scene.row_gap || 0));
    stage.style.setProperty('--scene-panel-x', Number(scene.panel?.x || 0));
    stage.style.setProperty('--scene-panel-y', Number(scene.panel?.y || 0));
    stage.style.setProperty('--scene-panel-w', Number(scene.panel?.w || 0));
    stage.style.setProperty('--scene-panel-h', Number(scene.panel?.h || 0));
    stage.style.setProperty('--scene-rows-origin-y', Number(scene.rows_origin_y || 0));
  } else {
    for (const name of rectKeys) for (const key of ['x', 'y', 'w', 'h']) el.style.removeProperty(`--scene-${name}-${key}`);
    for (const key of ['font-em', 'inner-padding', 'rows-origin-y', 'row-height', 'row-gap']) el.style.removeProperty(`--scene-${key}`);
    for (const key of ['x', 'y', 'w', 'h']) stage.style.removeProperty(`--scene-panel-${key}`);
    stage.style.removeProperty('--scene-rows-origin-y');
  }
  mountRows(form);
  const decos = p.decos || {}; el.classList.toggle('deco1', !!decos.ribbon); el.classList.toggle('deco2', !!decos.star); el.classList.toggle('deco3', !!decos.ticket); el.classList.toggle('deco4', !!decos.ring);
  el.classList.toggle('hoverable', p.hoverbar !== false);
  setText('rib-text', String(decos.ribbonText ?? '').trim() || 'LIVE');
  ambient(L.ambient || {});
  $('art').classList.toggle('wave', (p.artMode || 'disc') === 'wave');
  el.classList.toggle('noart', p.showArt === false);   // 大标题版（默认）
  syncRowsTheme(p, theme, fam);
  const di = $('discImg'); if (p.artImage) di.style.backgroundImage = 'url("/frames/' + p.artImage + '")'; else di.style.backgroundImage = '';
  setText('brand', p.brandText || '舟粥电台'); setText('hdr-lab', p.hdrText || 'NOW SINGING');
  $('sec-credit').hidden = p.showCredit === false; $('sec-next').hidden = p.showNext === false; $('rows').hidden = p.showList === false; $('history').hidden = !(p.showHistory === true); el.classList.toggle('show-history', p.showHistory === true); $('brand').hidden = p.showBrand === false;
  const d = $('deco'); const sig = JSON.stringify(L.deco || []);
  if (d.dataset.sig !== sig) { d.dataset.sig = sig; d.replaceChildren(...(L.deco || []).map((it) => { const img = document.createElement('img'); img.className = 'deco'; img.src = '/deco/' + it.img; img.dataset.img = it.img; img.style.setProperty('--x', it.x); img.style.setProperty('--y', it.y); img.style.setProperty('--size', it.size); img.style.setProperty('--rot', it.rot || 0); img.style.setProperty('--opacity', it.opacity ?? 1); return img; })); }
  for (const it of (L.deco || [])) { const img = d.querySelector('[data-img="' + it.img + '"]'); if (img) { img.style.setProperty('--x', it.x); img.style.setProperty('--y', it.y); img.style.setProperty('--size', it.size); img.style.setProperty('--rot', it.rot || 0); img.style.setProperty('--opacity', it.opacity ?? 1); } }
  const r = L.reveal || {}; const rv = $('reveal'); rv.style.setProperty('--x', r.x ?? 10); rv.style.setProperty('--y', r.y ?? 52); rv.style.setProperty('--w', r.w ?? 80); rv.style.setProperty('--font', fam(r.font)); rv.style.setProperty('--size', r.size ?? 8); rv.className = 'theme-' + theme;
}
let renderTimer = 0, flashTimer = 0;
function updateView(event) {
  if (isEdit()) return;
  view = JSON.parse(event.data);
  const state = view.state;
  const form = state.settings.layout?.panel?.form ?? 'walkman';
  document.body.classList.toggle('overlay-hidden', !!state.hidden);
  if (form === 'walkman' && view.render?.walkman?.style === 'walkman') {
    clearInterval(renderTimer);
    renderTimer = 0;
    clearTimeout(boundsTimer);
    clearTimeout(flashTimer);
    $('panel').classList.remove('flash');
    stopRows();
    wave(false);
    ambient({ on: false });
    document.body.classList.add('scene-svg-walkman');
    $('walkman-svg').hidden = false;
    refreshCanonicalSvg();
    return;
  }
  if (document.body.classList.contains('scene-svg-walkman')) {
    stopCanonicalSvg();
    reportBounds.last = null;
    render.lastTitle = render.lastItem = undefined;
    delete $('history').dataset.sig;
  }
  applyLayout();
  renderRows();
  reportBounds();
  render();
  if (!renderTimer) renderTimer = setInterval(render, 250);
}
function connect() {
  const events = new EventSource('/events');
  bindRequestFeedback(events);
  events.addEventListener('open', () => { reportBounds.last = null; });
  events.addEventListener('state', updateView);
  events.addEventListener('error', () => {
    if (events.readyState === EventSource.CLOSED) setTimeout(connect, 2000);
  });
}
if (!isEdit()) {
  connect();
  const refreshMotion = () => {
    if (document.body.classList.contains('scene-svg-walkman')) refreshCanonicalSvg();
    else if (view) renderRows();
  };
  document.addEventListener('visibilitychange', refreshMotion);
  reducedMotion.addEventListener('change', refreshMotion);
}
const PLAY = { play: '<svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>', pause: '<svg viewBox="0 0 24 24"><path d="M6 5h4v14H6zM14 5h4v14h-4z"/></svg>' };
function render() {
  if (!view || isEdit()) return;   // 编辑模式显示示例内容（editor.js sample()），不渲染实时状态
  if (document.body.classList.contains('scene-svg-walkman')) return;
  const s = view.state, now = Date.now(), t = deriveTimers(s, now), st = s.settings || {}, p = st.layout?.panel || {}, texts = st.statusTexts || {}; const cur = s.current;
  document.body.classList.toggle('overlay-hidden', !!s.hidden);
  const panel = $('panel'); panel.classList.toggle('singing', s.status === 'singing');
  // 状态行
  setText('clock', fmt.clock(t.wallMs));
  let label = texts[s.status] ?? s.status;
  if (!s.startedAt) label = texts.prestream ?? '未开播'; else if (s.endedAt) label = texts.ended ?? '已结束'; else if (s.status === 'idle' && !s.queue.length) label = texts.empty ?? '当前无歌曲排队';
  setText('status-text', label); setText('qcount', (s.startedAt && !s.endedAt) ? String(s.queue.length) : '0');
  const cnt = $('cnt'); if (cnt) cnt.innerHTML = '<b>' + s.x + '</b>/' + s.N;
  placeRows();
  const revealing = !!s.reveal && (now - s.reveal.at) < Number(st.revealSeconds ?? 3) * 1000 && (now - s.reveal.at) >= 0;
  const title = !cur ? (texts.empty || '等待点歌') : (cur.kind === 'blindbox' && !cur.songId ? '盲盒 · ' + cur.value : (cur.title || '—'));
  const tw = $('titleWrap'); const te = $('current');
  if (te.textContent !== title) { te.textContent = title; const m = $('meta'); m.classList.remove('swap'); void m.offsetWidth; m.classList.add('swap'); }
  // 切歌闪光（条目变化时）
  const itemId = cur ? cur.itemId : null;
  if (render.lastItem !== undefined && render.lastItem !== itemId) {
    clearTimeout(flashTimer);
    panel.classList.remove('flash');
    void panel.offsetWidth;
    panel.classList.add('flash');
    flashTimer = setTimeout(() => panel.classList.remove('flash'), 1300);
  }
  render.lastItem = itemId;
  if (render.lastTitle !== title) { render.lastTitle = title; requestAnimationFrame(() => { const avail = tw.clientWidth; let scale = 1; if (te.scrollWidth > avail + 2 && panel.classList.contains('form-walkman')) { scale = Math.max(0.62, Math.min(1, avail / te.scrollWidth)); } te.style.setProperty('--title-scale', scale.toFixed(3)); const over = te.scrollWidth * scale > avail + 2 && !panel.classList.contains('form-tall'); tw.classList.toggle('scroll', over); if (over) { tw.style.setProperty('--mq-dist', (te.scrollWidth * scale - avail) + 'px'); tw.style.setProperty('--mq-time', Math.max(4, (te.scrollWidth * scale - avail) / 30) + 's'); } }); }
  // 进度细线：已唱 / 本场总数
  const pb2 = $('prog'); if (pb2) pb2.firstElementChild.style.width = (s.N ? Math.min(100, s.x / s.N * 100) : 0) + '%';
  // 歌手 / credit
  const cr = cur && cur.credit; const parts = [];
  if (cur && cur.nick && cur.source !== 'manual') parts.push(cur.nick + ' 点');
  if (cr) { const c = []; if (cr.artist) c.push('原唱 ' + cr.artist); if (cr.lyricist) c.push('作词 ' + cr.lyricist); if (cr.composer) c.push('作曲 ' + cr.composer); if (c.length) parts.push(c.join(' · ')); }
  setText('sec-credit', parts.join(' ｜ '));
  const ci = s.queue.findIndex((q) => cur && q.itemId === cur.itemId); const nx = s.queue[ci + 1] || (ci < 0 ? s.queue[0] : null);
  setText('next-text', nx && nx !== cur ? ((nx.kind === 'blindbox' && !nx.songId ? '盲盒 · ' + nx.value : nx.title) + (nx.nick && nx.source !== 'manual' ? ' · ' + nx.nick : '')) : '');
  // 进度：本首 / 预估（barSec）
  const barSec = Number(p.barSec || 240) * 1000; const f = s.status === 'singing' || (s.status === 'break' && s.break.resumeTo === 'singing') ? Math.min(1, t.songMs / barSec) : 0;
  $('fill').style.width = (f * 100) + '%'; $('knob').style.left = (f * 100) + '%';
  setText('t-song', fmt.mmss(t.songMs)); setText('t-est', s.status === 'break' ? '休息 ' + fmt.mmss(t.breakMs) : fmt.mmss(barSec));
  $('playBtn').innerHTML = s.status === 'singing' ? PLAY.pause : PLAY.play;
  setText('no', 'No.' + s.x);
  // 历史（最新在上，彩条轮换）
  const maxRows = Number(p.listCount || 5); const items = s.sung.slice(-maxRows).reverse();
  const hist = $('history'); const sig = items.map((x) => x.title).join('|') + '#' + s.sung.length;
  if (hist.dataset.sig !== sig) { const grew = Number(hist.dataset.count || 0) < s.sung.length; hist.dataset.sig = sig; hist.dataset.count = String(s.sung.length);
    const colors = ['var(--a1)', 'var(--a2)', 'var(--a3)'];
    hist.replaceChildren(...items.map((x, i) => { const li = document.createElement('li'); const n = s.sung.length - i; if (grew && i === 0) li.className = 'enter'; li.innerHTML = '<span class="bar" style="--c:' + colors[n % 3] + '"></span><span class="n num">' + n + '</span><span class="txt"><span class="t"></span><span class="a"></span></span>'; li.querySelector('.t').textContent = x.title; li.querySelector('.a').textContent = (x.nick && x.source !== 'manual' ? x.nick + ' 点' : ''); return li; })); }
  const live = !!s.startedAt && !s.endedAt;
  const pb = $('pending-badge'); pb.hidden = !live || !s.pending.length; if (s.pending.length) setText('pending-count', String(s.pending.length));
  renderReveal(s, now);
  wave(s.status === 'singing' && (p.artMode || 'disc') === 'wave');
}
// 波形：唱歌中才动画
let waveOn = false, waveT = 0;
function wave(on) { if (on === waveOn) return; waveOn = on; cancelAnimationFrame(waveRaf); if (on) tick(); else { const c = $('wave'); const g = c.getContext('2d'); g.clearRect(0, 0, c.width, c.height); } }
function tick() { if (!waveOn || document.hidden) { waveRaf = 0; return; } const c = $('wave'); const g = c.getContext('2d'); const k = Math.min(2, Math.max(1, window.devicePixelRatio || 1)); const w = c.width = Math.round(c.clientWidth * k), h = c.height = Math.round(c.clientHeight * k); g.clearRect(0, 0, w, h); waveT += 0.035;
  const n = 30, bw = w / (n * 1.9); g.fillStyle = 'rgba(255,255,255,.9)';
  for (let i = 0; i < n; i++) { const a = (Math.sin(waveT * 2 + i * .45) * .5 + .5) * .55 + (Math.sin(waveT * 3.3 + i * .9 + 1) * .5 + .5) * .45; const env = Math.sin((i + .5) / n * Math.PI); const hh = h * .22 * a * (.4 + env); const x = i * bw * 1.9 + bw * .45; g.beginPath(); g.roundRect(x, h / 2 - hh, bw, hh * 2, bw / 2); g.fill(); }
  g.fillStyle = 'rgba(255,255,255,.5)'; g.fillRect(w * .1, h / 2 - 1, w * .8, 2);
  waveRaf = requestAnimationFrame(tick); }
// 队列行（独立药丸）：主题/字体跟随面板；top = 面板底 + 间距
function syncRowsTheme(p, theme, famFn) {
  const rb = $('rows'); rb.style.setProperty('--x', p.x ?? 5); rb.style.setProperty('--w', p.w ?? 52);
  rb.classList.remove('theme-sakura', 'theme-lavender', 'theme-mint', 'theme-beige', 'theme-custom'); rb.classList.add('theme-' + theme);
  rb.style.setProperty('--glass', p.bgOpacity ?? 0.78); rb.style.setProperty('--scale', p.scale ?? 1); rb.style.setProperty('--listRows', String(rowLimit(p)));
  if (theme === 'custom' && p.custom) { const c = p.custom; const hex = (h) => { const m = String(h || '').replace('#', ''); const n = m.length === 3 ? m.split('').map((x) => x + x).join('') : m.padEnd(6, '0'); return [parseInt(n.slice(0, 2), 16), parseInt(n.slice(2, 4), 16), parseInt(n.slice(4, 6), 16)]; }; rb.style.setProperty('--rgb', hex(c.bg || '#faf2f7').join(',')); rb.style.setProperty('--ink', c.ink || '#5E4653'); rb.style.setProperty('--sub', c.sub || '#8A6B7A'); rb.style.setProperty('--a1', c.acc || '#E8B4C4'); } else { for (const k of ['--rgb', '--ink', '--sub', '--a1']) rb.style.removeProperty(k); }
  rb.style.fontFamily = famFn(p.songFont); rb.hidden = p.showList === false;
}
function placeRows() {
  const rb = $('rows'), pn = $('panel'), sr = $('stage').getBoundingClientRect();
  if (rb.parentElement !== $('stage')) { rb.style.visibility = ''; rb.style.removeProperty('--y'); rb.style.fontSize = ''; return; }   // list/tall 仍在卡片内
  if (pn.classList.contains('scene-model-walkman')) {
    rb.style.visibility = rb.hidden ? 'hidden' : '';
    rb.style.fontSize = `calc(var(--u) * ${Number(view?.render?.walkman?.font_em || 1.85)})`;
    return;
  }
  const pr = pn.getBoundingClientRect();
  if (!sr.width || rb.hidden) { rb.style.visibility = 'hidden'; return; }
  rb.style.visibility = '';   // 队列为空也保持可见：CSS min-height 预留列表最大范围，approve 时 bounds 不变，不再触发 OBS transform
  rb.style.setProperty('--y', ((pr.bottom - sr.top) / sr.height * 100 + 0.8).toFixed(2));
  rb.style.fontSize = getComputedStyle(pn).fontSize;
}
if (document.fonts) document.fonts.ready.then(() => setTimeout(placeRows, 50));
// 只保留可见行和一行过渡缓冲。状态推送更新文字，移动过程中只改轨道和边缘透明度。
let rowTimer = 0, rowFrame = 0;
function stopRows() {
  clearTimeout(rowTimer);
  cancelAnimationFrame(rowFrame);
  rowTimer = rowFrame = 0;
}
function bindRow(parent, slot, item, index) {
  let row = parent.children[slot];
  if (!row) {
    row = document.createElement('li');
    row.className = index === 0 ? 'rw cur' : 'rw';
    row.innerHTML = '<span class="n num"></span><span class="t"></span><span class="a"></span>';
    parent.appendChild(row);
  }
  row.dataset.id = item.itemId;
  const title = item.kind === 'blindbox' && !item.songId ? '盲盒 · ' + item.value : item.title || item.value || '—';
  const nick = item.nick && item.source !== 'manual' ? item.nick : '';
  const { status, break: pause } = view.state;
  const singing = status === 'singing' || (status === 'break' && pause?.resumeTo === 'singing');
  const rank = singing && index === 0 ? '▶' : String(singing ? index : index + 1);
  const labels = [rank, title, nick];
  labels.forEach((label, i) => {
    if (row.children[i].textContent !== label) row.children[i].textContent = label;
  });
}
function renderRows() {
  stopRows();
  const state = view.state;
  const panel = state.settings.layout?.panel || {};
  const rows = $('rows');
  const live = !!state.startedAt && !state.endedAt;
  const items = live && panel.showList !== false && panel.form !== 'band' ? state.queue : [];
  const limit = rowLimit(panel);
  const overflow = items.length - limit;
  const fixed = overflow > 0 ? 2 : items.length;
  let viewport = rows.querySelector('.queue-window');
  if (viewport && overflow <= 0) viewport.remove();
  while (rows.children.length > fixed && !rows.lastElementChild.classList.contains('queue-window')) {
    rows.lastElementChild.remove();
  }
  for (let i = 0; i < fixed; i++) bindRow(rows, i, items[i], i);
  if (overflow <= 0) return;

  const slots = limit - fixed;
  if (!viewport) {
    viewport = document.createElement('li');
    viewport.className = 'queue-window';
    viewport.appendChild(document.createElement('ul'));
    rows.appendChild(viewport);
  }
  const track = viewport.firstElementChild;
  while (track.children.length > slots + 1) track.lastElementChild.remove();
  // 调大显示条数后，原来的缓冲行可能已进入中间位置。
  if (track.lastElementChild) track.lastElementChild.style.removeProperty('opacity');
  let first = -1;
  function advance() {
    const elapsed = queueElapsed(state);
    const phase = elapsed % ROW_STEP;
    const step = Math.floor(elapsed / ROW_STEP) % (overflow * 2);
    const forward = step < overflow;
    const offset = forward ? step : overflow * 2 - step - 1;
    if (first !== offset) {
      first = offset;
      for (let i = 0; i <= slots; i++) {
        const index = fixed + offset + i;
        bindRow(track, i, items[index], index);
      }
    }
    const moving = !reducedMotion.matches && phase >= ROW_HOLD;
    const t = moving ? (phase - ROW_HOLD) / ROW_MOVE : 0;
    const ease = t * t * t * (t * (6 * t - 15) + 10);
    const shift = forward ? ease : 1 - ease;
    track.style.transform = `translate3d(0, ${-100 * shift / slots}%, 0)`;
    track.firstElementChild.style.opacity = 1 - shift;
    track.lastElementChild.style.opacity = shift;
    if (state.hidden || document.hidden) return;
    if (moving) rowFrame = requestAnimationFrame(advance);
    else rowTimer = setTimeout(advance, (reducedMotion.matches ? ROW_STEP : ROW_HOLD) - phase);
  }
  advance();
}
function renderReveal(s, now) { const el = $('reveal'), r = s.reveal; const total = Number(s.settings?.revealSeconds ?? 3) * 1000; if (!r || (now - r.at) < 0 || (now - r.at) >= total) { el.hidden = true; return; } el.hidden = false; el.classList.toggle('fade-out', (now - r.at) > total - 400); const roll = $('reveal-roll'), text = $('reveal-text'); const micro = (s.settings?.revealMode ?? 'micro-roll') === 'micro-roll' && Array.isArray(r.roll) && r.roll.length > 1; if (micro && (now - r.at) < 1000) { const d = r.roll.slice(0, -1); roll.hidden = false; text.hidden = true; roll.textContent = '✦ ' + d[Math.floor((now - r.at) / 250) % d.length] + ' ✦'; } else { roll.hidden = true; text.hidden = false; setText('reveal-song', r.title); } }
// 悬停控制条 / 控制排：点击 → 动作（编辑模式与 OBS「交互」窗口可用）
document.addEventListener('click', (e) => { const b = e.target.closest('[data-act]'); if (!b || !document.body.classList.contains('edit')) return; fetch('/action', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name: b.dataset.act }) }).catch(() => {}); });
// ---- 氛围粒子（自绘：雪 / 樱花 / 爱心 / 星星）----
let ambRaf = 0, ambCfg = { on: false }, ambParts = [];
const ambCanvas = $('ambient'); const ag = ambCanvas.getContext('2d');
function ambient(cfg) { const on = !!cfg.on; const kind = cfg.kind || 'snow'; if (on === ambCfg.on && kind === (ambCfg.kind || 'snow') && Number(cfg.density || 40) === Number(ambCfg.density || 40) && Number(cfg.speed || 1) === Number(ambCfg.speed || 1)) return; ambCfg = { ...cfg, on, kind }; cancelAnimationFrame(ambRaf); ambRaf = 0; ag.setTransform(1, 0, 0, 1, 0, 0); ag.clearRect(0, 0, ambCanvas.width, ambCanvas.height); ambParts = []; if (on) { seed(); ambTick(); } }
function seed() { const k = Math.min(2, Math.max(1, window.devicePixelRatio || 1)); ambCanvas.width = Math.round(ambCanvas.clientWidth * k); ambCanvas.height = Math.round(ambCanvas.clientHeight * k); ag.setTransform(k / 2, 0, 0, k / 2, 0, 0); const w = ambCanvas.clientWidth * 2, h = ambCanvas.clientHeight * 2; const n = Math.round(Number(ambCfg.density || 40) * 1.4); for (let i = 0; i < n; i++) ambParts.push({ x: Math.random() * w, y: Math.random() * h, r: 4 + Math.random() * 10, vx: (Math.random() - .5) * .6, vy: .6 + Math.random() * 1.4, ph: Math.random() * 6.28, rot: Math.random() * 6.28, vr: (Math.random() - .5) * .03 }); }
window.__ambient = ambient;
function drawShape(g, kind, r, rot) { g.save(); g.rotate(rot); if (kind === 'snow') { g.beginPath(); g.arc(0, 0, r * .5, 0, 6.28); g.fillStyle = 'rgba(255,255,255,.85)'; g.fill(); } else if (kind === 'sakura') { g.beginPath(); g.ellipse(0, 0, r * .55, r * .35, 0, 0, 6.28); g.fillStyle = 'rgba(255,183,210,.9)'; g.fill(); g.beginPath(); g.ellipse(r * .2, 0, r * .25, r * .18, 0, 0, 6.28); g.fillStyle = 'rgba(255,140,180,.6)'; g.fill(); } else if (kind === 'heart') { const s = r * .06; g.beginPath(); g.moveTo(0, 3 * s); g.bezierCurveTo(-5 * s, -2 * s, -2 * s, -6 * s, 0, -2 * s); g.bezierCurveTo(2 * s, -6 * s, 5 * s, -2 * s, 0, 3 * s); g.fillStyle = 'rgba(255,120,170,.85)'; g.fill(); } else { g.beginPath(); for (let i = 0; i < 10; i++) { const a = -Math.PI / 2 + i * Math.PI / 5; const rr = i % 2 ? r * .22 : r * .55; g.lineTo(Math.cos(a) * rr, Math.sin(a) * rr); } g.closePath(); g.fillStyle = 'rgba(255,230,140,.9)'; g.fill(); } g.restore(); }
function ambTick() { if (!ambCfg.on || document.hidden) { ambRaf = 0; return; } const w = ambCanvas.clientWidth * 2, h = ambCanvas.clientHeight * 2; const sp = Number(ambCfg.speed || 1); ag.clearRect(0, 0, w, h); for (const p of ambParts) { p.y += p.vy * sp * 2; p.x += (p.vx + Math.sin(p.ph += .02) * .4) * sp; p.rot += p.vr; if (p.y > h + 20) { p.y = -20; p.x = Math.random() * w; } if (p.x > w + 20) p.x = -20; if (p.x < -20) p.x = w + 20; ag.save(); ag.translate(p.x, p.y); drawShape(ag, ambCfg.kind, p.r, p.rot); ag.restore(); } ambRaf = requestAnimationFrame(ambTick); }
document.addEventListener('visibilitychange', () => { if (!document.hidden) { if (ambCfg.on && !ambRaf) { seed(); ambTick(); } if (waveOn && !waveRaf) tick(); } });
loadFonts(); loadDeco();
