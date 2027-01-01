// 舟粥电台 · 叠层编辑 v5（随身听体系）—— 面板：主题色/透感/画面/进度/缩放/字体；装饰；揭晓层  · PROP-13
let layout = null, selDeco = -1, tab = 'panel', bundled = [], system = [], decoList = [], dirty = false;
const panel = document.createElement('div'); panel.id = 'editor'; document.body.appendChild(panel);
document.body.classList.add('edit');
const $ = (s) => panel.querySelector(s);
const fam = (n) => '"' + (n || 'Microsoft YaHei') + '", "Microsoft YaHei", sans-serif';
const THEMES = ['sakura', 'lavender', 'mint', 'beige']; const THEME_NAMES = { sakura: '樱花牛奶', lavender: '薰衣草', mint: '薄荷苏打', beige: '米色' };
const THEME_SW = { sakura: 'linear-gradient(145deg,#E8B4C4,#C7B5E3)', lavender: 'linear-gradient(145deg,#C4B5E8,#A9C9E6)', mint: 'linear-gradient(145deg,#A9D6CB,#C8D9A8)', beige: 'linear-gradient(145deg,#D9BFA8,#C9B9C9)' };
function stageRect() { return document.getElementById('stage').getBoundingClientRect(); }
let dragFrame = 0, dragEv = null;
function startDrag(e, el, onMove, onEnd) {
  e.preventDefault(); const sx = e.clientX, sy = e.clientY;
  try { el.setPointerCapture(e.pointerId); } catch {}
  document.body.classList.add('dragging');
  const mv = (ev) => { dragEv = ev; if (!dragFrame) dragFrame = requestAnimationFrame(() => { dragFrame = 0; const r = stageRect(); onMove(dragEv.clientX - sx, dragEv.clientY - sy, r.width, r.height); }); };
  const up = () => { el.removeEventListener('pointermove', mv); el.removeEventListener('pointerup', up); if (dragFrame) cancelAnimationFrame(dragFrame); dragFrame = 0; document.body.classList.remove('dragging'); dirty = true; markDirty(); if (onEnd) onEnd(); };
  el.addEventListener('pointermove', mv); el.addEventListener('pointerup', up);
}
function syncInputs() { const p = layout.panel, r = layout.reveal; const set = (id, v) => { const el = $(id); if (el && document.activeElement !== el) el.value = v; }; set('#p-x', p.x); set('#p-y', p.y); set('#r-x', r.x); set('#r-y', r.y); const it = layout.deco[selDeco]; if (it) { set('#d-size', it.size); set('#d-rot', it.rot || 0); } }
function markDirty() { const d = panel.querySelector('#e-dirty'); if (d) d.textContent = '● 未保存'; }
function selectDecoLight(i) { selDeco = i; document.querySelectorAll('.deco').forEach((el, k) => el.classList.toggle('sel', k === i)); const s = panel.querySelector('#d-sel'); if (s && i >= 0) s.value = String(i); }
// 队列行：与 overlay.js 相同（随身听 → 卡片外独立药丸；list/tall → 卡片内）
function positionRows() {
  const rb = document.getElementById('rows'), pn = document.getElementById('panel'), sr = document.getElementById('stage').getBoundingClientRect();
  if (rb.parentElement !== document.getElementById('stage')) { rb.style.visibility = ''; rb.style.removeProperty('--y'); rb.style.fontSize = ''; return; }
  const pr = pn.getBoundingClientRect();
  if (!sr.width || rb.hidden || !rb.children.length) { rb.style.visibility = 'hidden'; return; }
  rb.style.visibility = '';
  rb.style.setProperty('--y', ((pr.bottom - sr.top) / sr.height * 100 + 0.8).toFixed(2));
  rb.style.fontSize = getComputedStyle(pn).fontSize;
}
function applyRowsStyle(p, theme, form) {
  const el = document.getElementById('panel'), rb = document.getElementById('rows'), hist = document.getElementById('history'), stage = document.getElementById('stage');
  if (form === 'walkman') { if (rb.parentElement !== stage) stage.insertBefore(rb, document.getElementById('reveal')); }
  else if (rb.parentElement !== el) el.insertBefore(rb, hist);
  rb.hidden = p.showList === false;
  rb.style.setProperty('--x', p.x ?? 5); rb.style.setProperty('--w', p.w ?? 52); rb.style.setProperty('--glass', p.bgOpacity ?? 0.78); rb.style.setProperty('--scale', p.scale ?? 1);
  rb.classList.remove('theme-sakura', 'theme-lavender', 'theme-mint', 'theme-beige', 'theme-custom'); rb.classList.add('theme-' + theme);
  if (theme === 'custom' && p.custom) { const c = p.custom; const hex = (h) => { const m = String(h || '').replace('#', ''); const n = m.length === 3 ? m.split('').map((x) => x + x).join('') : m.padEnd(6, '0'); return [parseInt(n.slice(0, 2), 16), parseInt(n.slice(2, 4), 16), parseInt(n.slice(4, 6), 16)]; }; rb.style.setProperty('--rgb', hex(c.bg || '#faf2f7').join(',')); rb.style.setProperty('--ink', c.ink || '#5E4653'); rb.style.setProperty('--sub', c.sub || '#8A6B7A'); rb.style.setProperty('--a1', c.acc || '#E8B4C4'); } else { for (const k of ['--rgb', '--ink', '--sub', '--a1']) rb.style.removeProperty(k); }
  rb.style.fontFamily = fam(p.songFont);
}
// 编辑模式没有 overlay.js 的 250ms render → 需自行画静态示例波形，否则 #wave 是空白 canvas
let wavePreviewRaf = 0;
function drawWavePreview() {
  const c = document.getElementById('wave'); if (!c) return;
  if (wavePreviewRaf) { cancelAnimationFrame(wavePreviewRaf); wavePreviewRaf = 0; }
  const g = c.getContext('2d'); const w = c.width = c.clientWidth * 2, h = c.height = c.clientHeight * 2;
  g.clearRect(0, 0, w, h); if (!w || !h || (layout.panel.artMode || 'disc') !== 'wave') return;
  const t = performance.now() / 1000;   // 编辑预览也动：与 OBS 的正在唱波形一样的动感
  const n = 30, bw = w / (n * 1.9); g.fillStyle = 'rgba(255,255,255,.9)';
  for (let i = 0; i < n; i++) { const a = (Math.sin(i * .55 + t * 2.7) * .5 + .5) * .55 + (Math.sin(i * 1.15 + t * 4.1 + 1) * .5 + .5) * .45; const env = Math.sin((i + .5) / n * Math.PI); const hh = h * .22 * a * (.4 + env); const x = i * bw * 1.9 + bw * .45; g.beginPath(); g.roundRect(x, h / 2 - hh, bw, hh * 2, bw / 2); g.fill(); }
  g.fillStyle = 'rgba(255,255,255,.5)'; g.fillRect(w * .1, h / 2 - Math.max(1, h * .01), w * .8, Math.max(2, h * .02));
  wavePreviewRaf = requestAnimationFrame(drawWavePreview);   // 编辑模式下一帧继续画
}

function applyPanel() {
  const p = layout.panel, el = document.getElementById('panel');
  el.style.setProperty('--x', p.x); el.style.setProperty('--y', p.y); el.style.setProperty('--w', p.w);
  el.style.setProperty('--glass', p.bgOpacity ?? 0.62); el.style.setProperty('--scale', p.scale ?? 1);
  el.style.setProperty('--songFont', fam(p.songFont)); el.style.setProperty('--timerFont', fam(p.timerFont));
  const theme = [...THEMES, 'custom'].includes(p.theme) ? p.theme : 'sakura'; for (const k of [...THEMES, 'custom']) el.classList.toggle('theme-' + k, k === theme);
  if (theme === 'custom' && p.custom) { const c = p.custom; const hex = (h) => { const m = String(h || '').replace('#', ''); const n = m.length === 3 ? m.split('').map((x) => x + x).join('') : m.padEnd(6, '0'); return [parseInt(n.slice(0, 2), 16), parseInt(n.slice(2, 4), 16), parseInt(n.slice(4, 6), 16)]; }; el.style.setProperty('--rgb', hex(c.bg || '#faf2f7').join(',')); el.style.setProperty('--ink', c.ink || '#6E5563'); el.style.setProperty('--sub', c.sub || '#A98C9A'); el.style.setProperty('--a1', c.acc || '#E8B4C4'); el.style.setProperty('--a2', c.acc2 || '#C7B5E3'); el.style.setProperty('--a3', c.acc3 || '#F2D3C2'); } else { for (const k of ['--rgb', '--ink', '--sub', '--a1', '--a2', '--a3']) el.style.removeProperty(k); }
  const FORMS = ['walkman', 'list', 'band', 'tall']; const form = FORMS.includes(p.form) ? p.form : 'walkman'; for (const k of FORMS) el.classList.toggle('form-' + k, k === form);
  const decos = p.decos || {}; el.classList.toggle('deco1', !!decos.ribbon); el.classList.toggle('deco2', !!decos.star); el.classList.toggle('deco3', !!decos.ticket); el.classList.toggle('deco4', !!decos.ring); el.classList.toggle('hoverable', p.hoverbar !== false);
  document.getElementById('rib-text').textContent = String(decos.ribbonText ?? '').trim() || 'LIVE';
  document.getElementById('hdr-lab').textContent = p.hdrText || 'NOW SINGING';
  window.__ambient && window.__ambient(layout.ambient || {});
  document.getElementById('art').classList.toggle('wave', (p.artMode || 'disc') === 'wave');
  el.classList.toggle('noart', p.showArt === false);
  const di = document.getElementById('discImg'); di.style.backgroundImage = p.artImage ? 'url("/frames/' + p.artImage + '")' : '';
  document.getElementById('brand').textContent = p.brandText || '舟粥电台';
  document.getElementById('sec-credit').hidden = p.showCredit === false; document.getElementById('sec-next').hidden = p.showNext === false; document.getElementById('history').hidden = p.showHistory !== true; el.classList.toggle('show-history', p.showHistory === true); document.getElementById('brand').hidden = p.showBrand === false;
  const r = layout.reveal, rv = document.getElementById('reveal'); rv.style.setProperty('--x', r.x); rv.style.setProperty('--y', r.y); rv.style.setProperty('--w', r.w); rv.style.setProperty('--font', fam(r.font)); rv.style.setProperty('--size', r.size); rv.className = 'theme-' + theme;
  applyRowsStyle(p, theme, form);
  positionRows();
  drawWavePreview();
}
function renderDeco() { const d = document.getElementById('deco'); d.replaceChildren(...layout.deco.map((it, i) => { const img = document.createElement('img'); img.className = 'deco' + (i === selDeco ? ' sel' : ''); img.src = '/deco/' + it.img; img.dataset.i = i; img.style.setProperty('--x', it.x); img.style.setProperty('--y', it.y); img.style.setProperty('--size', it.size); img.style.setProperty('--rot', it.rot || 0); img.style.setProperty('--opacity', it.opacity ?? 1); img.addEventListener('pointerdown', (e) => { const x0 = it.x, y0 = it.y; startDrag(e, img, (dx, dy, W, H) => { it.x = +Math.min(100, Math.max(-20, x0 + dx / W * 100)).toFixed(1); it.y = +Math.min(100, Math.max(-20, y0 + dy / H * 100)).toFixed(1); img.style.setProperty('--x', it.x); img.style.setProperty('--y', it.y); }, () => { selectDecoLight(i); syncInputs(); }); }); return img; })); }
function fontOpts(cur) { return '<optgroup label="打包字体">' + bundled.map((f) => '<option' + (f.family === cur ? ' selected' : '') + '>' + f.family + '</option>').join('') + '</optgroup><optgroup label="电脑已装字体">' + system.map((f) => '<option' + (f === cur ? ' selected' : '') + '>' + f.replace(/</g, '&lt;') + '</option>').join('') + '</optgroup>'; }
const fontSel = (id, cur) => '<select id="' + id + '">' + fontOpts(cur) + '</select>';
function draw() {
  const p = layout.panel, r = layout.reveal;
  let h = '<h4>编辑布局</h4><div class="tabs"><span data-t="panel" class="' + (tab === 'panel' ? 'on' : '') + '">面板</span><span data-t="deco" class="' + (tab === 'deco' ? 'on' : '') + '">装饰</span><span data-t="reveal" class="' + (tab === 'reveal' ? 'on' : '') + '">揭晓层</span><span data-t="ambient" class="' + (tab === 'ambient' ? 'on' : '') + '">氛围</span></div>';
  h += '<div class="row"><button type="button" id="e-sample" class="ghost">示例数据：' + (document.body.classList.contains('sample-on') ? '开' : '关') + '</button></div>';
  if (tab === 'panel') {
    h += '<label>形态</label><div class="themes" style="grid-template-columns:repeat(4,1fr)">' + [['walkman', '随身听'], ['list', '今曲+一览'], ['band', '横带'], ['tall', '竖长']].map(([k, n]) => '<button type="button" data-form="' + k + '" class="' + ((p.form || 'walkman') === k ? 'on' : '') + '">' + n + '</button>').join('') + '</div>';
    h += '<p style="font-size:11px;color:#999;margin:0 0 8px">切换形态不会自动改大小：外框宽度改「形态宽 %」，内部字号/高度改「内部字号 %」。也可拖面板右下角 ↘ 整体缩放。</p>' + '<div class="row"><label>形态宽 %<input id="p-w" type="number" step="1" value="' + p.w + '"></label><label>内部字号 %<input id="p-scale" type="number" min="50" max="220" step="5" value="' + Math.round((p.scale ?? 1.3) * 100) + '"></label></div>';
    h += '<label>颜色</label><div class="themes">' + THEMES.map((k) => '<button type="button" data-theme="' + k + '" class="' + ((p.theme || 'sakura') === k ? 'on' : '') + '"><span class="sw" style="background:' + THEME_SW[k] + '"></span>' + THEME_NAMES[k] + '</button>').join('') + '<button type="button" data-theme="custom" class="' + ((p.theme || 'sakura') === 'custom' ? 'on' : '') + '"><span class="sw" style="background:conic-gradient(#E8B4C4,#C7B5E3,#F2D3C2,#E8B4C4)"></span>自定义</button></div>';
    if ((p.theme || 'sakura') === 'custom') { const c = p.custom || {}; h += '<div class="row">' + [['acc', '主色', c.acc || '#E8B4C4'], ['ink', '文字', c.ink || '#6E5563'], ['bg', '底色', c.bg || '#FAECF1']].map(([k, n, v]) => '<label>' + n + '<input type="color" data-custom="' + k + '" value="' + v + '" style="width:100%;height:28px;padding:0;border:1px solid #ddd;border-radius:6px;background:#fff"></label>').join('') + '</div>'; }
    h += '<label>面板装饰（可叠加）</label><div class="row">' + [['ribbon', '角落丝带'], ['star', '闪烁星'], ['ticket', '票券切口'], ['ring', '流光环']].map(([k, n]) => '<label style="display:flex;align-items:center;gap:3px;font-size:11px"><input type="checkbox" data-deco="' + k + '"' + ((p.decos || {})[k] ? ' checked' : '') + '> ' + n + '</label>').join('') + '</div>' + ((p.decos || {}).ribbon ? '<label>丝带文字<input id="p-ribtext" type="text" value="' + ((p.decos || {}).ribbonText || 'LIVE') + '"></label>' : '');
    h += '<div class="row"><label>标题小字<input id="p-hdrtext" type="text" value="' + (p.hdrText || 'NOW SINGING') + '"></label><label style="display:flex;align-items:center;gap:3px;font-size:11px"><input type="checkbox" id="p-hoverbar"' + (p.hoverbar !== false ? ' checked' : '') + '> 悬停控制条（OBS 交互窗口）</label></div>';
    h += '<div class="row"><label>面板透感<input id="p-glass" type="range" min="15" max="95" value="' + Math.round((p.bgOpacity ?? 0.62) * 100) + '"></label></div>';
    h += '<label>画面图形</label><div class="row"><select id="p-art"><option value="disc"' + ((p.artMode || 'disc') === 'disc' ? ' selected' : '') + '>唱片</option><option value="wave"' + (p.artMode === 'wave' ? ' selected' : '') + '>波形</option></select><span class="dthumb" id="dthumb" style="' + (p.artImage ? 'background-image:url(/frames/' + p.artImage + ')' : '') + '"></span><button type="button" id="p-art-pick" class="ghost">选图片</button>' + (p.artImage ? '<button type="button" id="p-art-clear" class="ghost">移除图片</button>' : '') + '</div><input type="file" id="p-art-file" accept="image/*" hidden>';
    h += '<div class="row"><label>进度条时长（秒，预估一首）<input id="p-barSec" type="number" min="30" max="900" step="10" value="' + (p.barSec || 240) + '"></label><label>下出曲数<input id="p-listCount" type="number" min="0" max="12" value="' + (p.listCount ?? 5) + '"></label></div>';
    h += '<label>品牌小字</label><input id="p-brand" type="text" value="' + (p.brandText || '舟粥电台') + '">';
    h += '<div class="row"><label>位置 X %<input id="p-x" type="number" step="0.5" value="' + p.x + '"></label><label>位置 Y %<input id="p-y" type="number" step="0.5" value="' + p.y + '"></label></div>';
    h += '<label>歌名字体</label>' + fontSel('p-songFont', p.songFont) + '<label>数字字体</label>' + fontSel('p-timerFont', p.timerFont);
    const flags = [['showArt', '唱片区（唱片 / 波形）'], ['showCredit', '歌手 / 点歌人'], ['showNext', '接下来'], ['showList', '队列行'], ['showHistory', '历史记录'], ['showBrand', '品牌小字']];
    h += '<hr><label>显示分区</label><div class="row">' + flags.map(([k, n]) => '<label style="display:flex;align-items:center;gap:3px;font-size:11px"><input type="checkbox" id="p-' + k + '"' + ((k === 'showHistory' ? p[k] === true : p[k] !== false) ? ' checked' : '') + '> ' + n + '</label>').join('') + '</div>';
    h += '<p style="font-size:11px;color:#999;margin:6px 0 0">「队列行」= 当前 + 接下来要唱；「历史记录」= 已唱完（最新在上）。两个都勾会同时显示两列；只留一个就取消另一个。</p>';
    h += '<p style="font-size:11px;color:#999;margin:6px 0 0">开「唱片区」时随身听会自动缩到 52% / 100%；关闭时回到 68% / 130%。</p>';
  } else if (tab === 'deco') {
    h += '<label>装饰插画（可商用）</label><div class="row"><select id="d-img">' + decoList.map((d) => '<option value="' + d.file + '">' + d.title + '</option>').join('') + '</select><button type="button" id="d-add" class="ghost">添加</button></div>';
    h += '<label>选中装饰件（画面上点选；Del 删除）</label><select id="d-sel">' + layout.deco.map((d, i) => '<option value="' + i + '"' + (i === selDeco ? ' selected' : '') + '>' + (i + 1) + '. ' + d.img + '</option>').join('') + '</select>';
    const it = layout.deco[selDeco];
    if (it) h += '<div class="row"><label>大小<input id="d-size" type="number" step="0.5" value="' + it.size + '"></label><label>旋转<input id="d-rot" type="number" step="5" value="' + (it.rot || 0) + '"></label><label>透明<input id="d-op" type="number" step="0.1" min="0" max="1" value="' + (it.opacity ?? 1) + '"></label></div><div class="row"><button type="button" id="d-del" class="ghost">删除此装饰</button></div>';
  } else if (tab === 'ambient') {
    const a = layout.ambient || {};
    h += '<label>全屏氛围粒子（自绘：雪 / 樱花 / 爱心 / 星星）</label><div class="row"><label style="display:flex;align-items:center;gap:4px"><input type="checkbox" id="a-on"' + (a.on ? ' checked' : '') + '> 开启</label><select id="a-kind">' + [['snow', '雪'], ['sakura', '樱花'], ['heart', '爱心'], ['star', '星星']].map(([k, n]) => '<option value="' + k + '"' + ((a.kind || 'snow') === k ? ' selected' : '') + '>' + n + '</option>').join('') + '</select></div>';
    h += '<div class="row"><label>数量<input id="a-density" type="number" min="5" max="200" value="' + (a.density || 40) + '"></label><label>速度<input id="a-speed" type="number" min="0.2" max="4" step="0.2" value="' + (a.speed || 1) + '"></label></div><p style="font-size:11px;color:#999;margin:6px 0 0">开启后叠层源会铺满整个画面（不再自动缩到面板范围）。</p>';
  } else {
    h += '<label>揭晓层 位置 X% / Y% / 宽%</label><div class="row"><input id="r-x" type="number" step="0.5" value="' + r.x + '"><input id="r-y" type="number" step="0.5" value="' + r.y + '"><input id="r-w" type="number" step="1" value="' + r.w + '"></div>';
    h += '<label>字体</label>' + fontSel('r-font', r.font) + '<div class="row"><label>大小<input id="r-size" type="number" step="0.2" value="' + r.size + '"></label></div>';
  }
  h += '<div class="actions"><button id="e-save">保存并同步到 OBS</button><button id="e-exit" class="ghost">退出</button><span class="dirty" id="e-dirty">' + (dirty ? '● 未保存' : '') + '</span></div>';
  const keepScroll = panel.scrollTop; panel.innerHTML = h; panel.scrollTop = keepScroll;
  panel.querySelectorAll('.tabs span').forEach((s) => s.onclick = () => { tab = s.dataset.t; document.getElementById('reveal').hidden = tab !== 'reveal' && !document.body.classList.contains('sample-on'); draw(); });
  const bind = (id, fn) => { const el = $(id); if (el) el.oninput = (e) => { fn(e.target); dirty = true; markDirty(); applyPanel(); }; };
  panel.querySelectorAll('[data-form]').forEach((b) => b.onclick = () => { p.form = b.dataset.form; panel.querySelectorAll('[data-form]').forEach((x) => x.classList.toggle('on', x === b)); dirty = true; markDirty(); applyPanel(); draw(); });
  panel.querySelectorAll('[data-theme]').forEach((b) => b.onclick = () => { p.theme = b.dataset.theme; if (p.theme === 'custom' && !p.custom) p.custom = { acc: '#E8B4C4', ink: '#6E5563', bg: '#FAECF1' }; panel.querySelectorAll('[data-theme]').forEach((x) => x.classList.toggle('on', x === b)); dirty = true; markDirty(); applyPanel(); draw(); });
  bind('#p-x', (t) => p.x = +t.value); bind('#p-y', (t) => p.y = +t.value); bind('#p-w', (t) => p.w = +t.value);
  bind('#p-glass', (t) => p.bgOpacity = +t.value / 100); bind('#p-scale', (t) => p.scale = +t.value / 100); bind('#p-barSec', (t) => p.barSec = +t.value || 240); bind('#p-listCount', (t) => p.listCount = Math.max(0, Math.min(12, +t.value || 0))); bind('#p-brand', (t) => p.brandText = t.value);
  panel.querySelectorAll('[data-custom]').forEach((i) => i.oninput = () => { p.custom = { ...(p.custom || {}), [i.dataset.custom]: i.value }; dirty = true; markDirty(); applyPanel(); });
  panel.querySelectorAll('[data-deco]').forEach((c) => c.onchange = () => { p.decos = { ...(p.decos || {}), [c.dataset.deco]: c.checked }; dirty = true; markDirty(); applyPanel(); draw(); });
  bind('#p-ribtext', (t) => { p.decos = { ...(p.decos || {}), ribbonText: t.value }; }); bind('#p-hdrtext', (t) => p.hdrText = t.value); bind('#p-hoverbar', (t) => p.hoverbar = t.checked);
  bind('#a-on', (t) => { layout.ambient = { ...(layout.ambient || {}), on: t.checked }; }); bind('#a-kind', (t) => { layout.ambient = { ...(layout.ambient || {}), kind: t.value }; }); bind('#a-density', (t) => { layout.ambient = { ...(layout.ambient || {}), density: +t.value }; }); bind('#a-speed', (t) => { layout.ambient = { ...(layout.ambient || {}), speed: +t.value }; });
  bind('#p-art', (t) => { p.artMode = t.value; }); bind('#p-songFont', (t) => p.songFont = t.value); bind('#p-timerFont', (t) => p.timerFont = t.value);
  bind('#p-showArt', (t) => {
    p.showArt = t.checked;
    if ((p.form || 'walkman') === 'walkman') {   // PROP-18 3B：唱片/大标题两套自动配套尺寸
      p.w = t.checked ? 52 : 68; p.scale = t.checked ? 1 : 1.3;
      const wi = $('#p-w'), si = $('#p-scale'); if (wi) wi.value = p.w; if (si) si.value = Math.round(p.scale * 100);
    }
  });
  for (const k of ['showCredit', 'showNext', 'showList', 'showHistory', 'showBrand']) bind('#p-' + k, (t) => p[k] = t.checked);
  bind('#r-x', (t) => r.x = +t.value); bind('#r-y', (t) => r.y = +t.value); bind('#r-w', (t) => r.w = +t.value); bind('#r-font', (t) => r.font = t.value); bind('#r-size', (t) => r.size = +t.value);
  const add = $('#d-add'); if (add) add.onclick = () => { layout.deco.push({ img: $('#d-img').value, x: 40, y: 60, size: 8, rot: 0, opacity: 1 }); selDeco = layout.deco.length - 1; dirty = true; renderDeco(); draw(); };
  const sel = $('#d-sel'); if (sel) sel.onchange = (t) => { selDeco = +t.value; renderDeco(); draw(); };
  const decoVar = (k) => (t) => { const it = layout.deco[selDeco]; if (!it) return; it[k] = +t.value; const img = document.querySelector('#deco img[data-i="' + selDeco + '"]'); if (img) img.style.setProperty('--' + k, it[k]); };
  bind('#d-size', decoVar('size')); bind('#d-rot', decoVar('rot')); bind('#d-op', decoVar('opacity'));
  const del = $('#d-del'); if (del) del.onclick = () => { layout.deco.splice(selDeco, 1); selDeco = -1; dirty = true; renderDeco(); draw(); };
  const pick = $('#p-art-pick'), file = $('#p-art-file'); if (pick) pick.onclick = () => file.click(); if (file) file.onchange = async () => { const f = file.files && file.files[0]; if (!f) return; const data = await new Promise((res) => { const fr = new FileReader(); fr.onload = () => res(fr.result); fr.readAsDataURL(f); }); const res = await (await fetch('/frames', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name: 'art_' + f.name, data }) })).json(); if (res.ok) { p.artImage = res.name; dirty = true; markDirty(); applyPanel(); draw(); } };
  const clr = $('#p-art-clear'); if (clr) clr.onclick = () => { delete p.artImage; dirty = true; applyPanel(); draw(); };
  const sb = $('#e-sample'); if (sb) sb.onclick = () => sample(!document.body.classList.contains('sample-on'));
  $('#e-save').onclick = async () => { const res = await fetch('/settings', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ layout }) }); panel.querySelector('h4').textContent = res.ok ? '✓ 已保存，OBS 已同步' : '保存失败'; dirty = false; const d = $('#e-dirty'); if (d) d.textContent = ''; };
  $('#e-exit').onclick = () => { dirty = false; history.replaceState(null, '', location.pathname); location.reload(); };
}
// 示例数据（仅编辑模式；开关打开才填，关掉刷新回真实状态）
function sample(on) {
  document.body.classList.toggle('sample-on', on);
  const sb = panel.querySelector('#e-sample'); if (sb) sb.textContent = '示例数据：' + (on ? '开' : '关');
  if (!on) { location.reload(); return; }
  const set = (id, t) => { const el = document.getElementById(id); if (el) el.textContent = t; };
  set('clock', '01:23:45'); set('status-text', '唱歌中'); set('qcount', '5'); set('no', 'No.7'); set('current', '夜空里的旋律'); set('sec-credit', '小明 点 ｜ 原唱 星空满满'); set('next-text', '水平线的另一边 · 港口'); set('t-song', '02:18'); set('t-est', '04:00'); document.getElementById('fill').style.width = '55%'; document.getElementById('knob').style.left = '55%'; document.getElementById('playBtn').innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 5h4v14H6zM14 5h4v14h-4z"/></svg>';
  document.getElementById('panel').classList.add('singing'); document.getElementById('sec-credit').hidden = layout.panel.showCredit === false; document.getElementById('sec-next').hidden = layout.panel.showNext === false; document.getElementById('history').hidden = layout.panel.showHistory !== true; document.getElementById('panel').classList.toggle('show-history', layout.panel.showHistory === true); document.getElementById('rows').hidden = layout.panel.showList === false; document.getElementById('pending-badge').hidden = false; set('pending-count', '2');
  const hist = document.getElementById('history'); const colors = ['var(--a1)', 'var(--a2)', 'var(--a3)']; hist.replaceChildren(...[6, 5, 4, 3, 2].map((n, i) => { const li = document.createElement('li'); li.innerHTML = '<span class="bar" style="--c:' + colors[n % 3] + '"></span><span class="n num">' + n + '</span><span class="txt"><span class="t">示例歌' + n + '</span><span class="a">观众' + n + ' 点</span></span>'; return li; }));
  document.getElementById('reveal-text').textContent = '抽到了《示例歌名》'; document.getElementById('reveal').hidden = false;
  const rows = document.getElementById('rows'); rows.replaceChildren(...[['▶', '夜空里的旋律', '小明'], ['1', '水平線のむこう', 'みなと'], ['2', '玻璃港湾', '小美'], ['3', '露露之歌', '莎拉']].map(([n, t, a]) => { const li = document.createElement('li'); li.className = 'rw' + (n === '▶' ? ' cur' : ''); li.innerHTML = '<span class="n num">' + n + '</span><span class="t"></span><span class="a"></span>'; li.querySelector('.t').textContent = t; li.querySelector('.a').textContent = a; return li; }));
  positionRows();
  drawWavePreview();
}
// 面板 / 揭晓层拖动
const panelEl = document.getElementById('panel');
panelEl.addEventListener('pointerdown', (e) => { if (e.target.closest('.controls')) return; e.preventDefault(); const p = layout.panel; const x0 = p.x, y0 = p.y; panelEl.classList.add('sel'); startDrag(e, panelEl, (dx, dy, W, H) => { p.x = +Math.min(95, Math.max(0, x0 + dx / W * 100)).toFixed(1); p.y = +Math.min(97, Math.max(0, y0 + dy / H * 100)).toFixed(1); panelEl.style.setProperty('--x', p.x); panelEl.style.setProperty('--y', p.y); positionRows(); }, () => { if (tab === 'panel') syncInputs(); }); });
// 右下角拖拽缩放：宽 % 与内部字号按同一倍率变化（1 次拖动保留用户原有比例）；不影响 OBS 非编辑页面
const resizeHandle = document.getElementById('resize-handle');
if (resizeHandle) resizeHandle.hidden = false;
if (resizeHandle) resizeHandle.addEventListener('pointerdown', (e) => {
  e.stopPropagation();   // 不要触发面板拖动
  const p = layout.panel; const r0 = panelEl.getBoundingClientRect();
  const w0 = Number(p.w), s0 = Number(p.scale ?? 1), H0 = Math.max(1, r0.height);
  resizeHandle.title = '拖动缩放：↔ ' + w0 + '% · 字号 ' + Math.round(s0 * 100) + '%';
  startDrag(e, resizeHandle, (dx, dy) => {
    const f = Math.max(.4, Math.min(1.9, 1 + .5 * (dx / Math.max(1, r0.width) + dy / H0)));
    p.w = Math.round(Math.min(95, Math.max(10, w0 * f)) * 10) / 10;
    p.scale = Math.round(Math.min(2.2, Math.max(.5, s0 * f)) * 100) / 100;
    applyPanel();
    const wi = $('#p-w'), si = $('#p-scale'); if (wi) wi.value = p.w; if (si) si.value = Math.round(p.scale * 100);
  });
});
document.getElementById('deco').addEventListener('pointerdown', (e) => { const img = e.target.closest('.deco'); if (!img) return; selectDecoLight(Number(img.dataset.i)); }, true);
const revealEl = document.getElementById('reveal'); revealEl.hidden = tab !== 'reveal'; revealEl.classList.add('sel');
revealEl.addEventListener('pointerdown', (e) => { e.preventDefault(); const r = layout.reveal; const x0 = r.x, y0 = r.y; startDrag(e, revealEl, (dx, dy, W, H) => { r.x = +Math.min(95, Math.max(0, x0 + dx / W * 100)).toFixed(1); r.y = +Math.min(97, Math.max(0, y0 + dy / H * 100)).toFixed(1); revealEl.style.setProperty('--x', r.x); revealEl.style.setProperty('--y', r.y); }, () => { if (tab === 'reveal') syncInputs(); }); });
window.addEventListener('keydown', (e) => { if ((e.key === 'Delete' || e.key === 'Backspace') && selDeco >= 0 && !/INPUT|SELECT|TEXTAREA/.test(document.activeElement?.tagName || '')) { e.preventDefault(); layout.deco.splice(selDeco, 1); selDeco = -1; dirty = true; markDirty(); renderDeco(); if (tab === 'deco') draw(); } });
window.addEventListener('beforeunload', (e) => { if (dirty) { e.preventDefault(); e.returnValue = ''; } });
(async () => {
  const [m, s, d, st] = await Promise.all([fetch('/fonts/manifest').then((r) => r.json()).catch(() => []), fetch('/fonts/system').then((r) => r.json()).catch(() => []), fetch('/deco/manifest').then((r) => r.json()).catch(() => []), fetch('/state').then((r) => r.json())]);
  bundled = m; system = s; decoList = d; layout = structuredClone(st.state.settings.layout);
  applyPanel(); renderDeco();
})().catch((e) => { console.error('editor boot failed', e); layout = layout || { panel: {}, deco: [], reveal: {} }; }).finally(() => { draw(); });
