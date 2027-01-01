// 舟粥电台 · 控制台逻辑 v4
// 对应：FR-04/13/14/16 · ADR-003 · PROP-07（自动通过分档/高级条件、按键反馈、主次分明、改即生效）· 任务 T-P4-01

import { deriveTimers, fmt } from '/shared/reducer.mjs';
import { songTitleLimit, titleLength } from '/shared/song-title.mjs';
let view = null, health = null, themeMode = localStorage.getItem('bs-theme') || 'auto';
const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
// 图标：内联 SVG（PixelArt 用 currentColor，颜色跟随按钮）
const iconText = new Map();
async function svgText(name) { if (iconText.has(name)) return iconText.get(name); const t = await (await fetch('./icons/' + name + '.svg')).text(); iconText.set(name, t); return t; }
function setIcon(node, name) { const span = node.classList && node.classList.contains('ic') ? node : node.querySelector('.ic'); if (!span) return; span.dataset.icon = name; const t = iconText.get(name); if (t) span.innerHTML = t; else svgText(name).then((x) => { if (span.dataset.icon === name) span.innerHTML = x; }).catch(() => {}); }
async function fillIcons() { for (const s of document.querySelectorAll('.ic[data-icon]:empty')) { try { s.innerHTML = await svgText(s.dataset.icon); } catch {} } }
const icon = (name) => { const s = el('span', 'ic'); s.dataset.icon = name; svgText(name).then((x) => { if (s.dataset.icon === name) s.innerHTML = x; }).catch(() => {}); return s; };
const ACT = { F1: '开始 / 下一首', F2: '休息 / 继续', F3: '盲盒抽', F4: '撤销', F5: '跳过 / 重唱', F6: '通过', F7: '拒绝', addSong: '手动加歌', addBlindbox: '加入盲盒', moveItem: '调整顺序', removeItem: '移除', suspendItem: '挂起', resumeItem: '恢复排队', approve: '通过', reject: '拒绝', reset: '重置本场', restore: '恢复上一场', exportRecap: '导出复盘' };
const ERR = { 'not-live': '还没开始开播', 'already-drawn': '这个盲盒已经抽过了（想换：按 F5 跳过）', 'queue-empty': '队列为空', 'no-pending': '没有待确认', 'break': '休息中，先按 F2 继续', 'not-idle': '正在唱，先按 F1 唱完', 'not-blindbox': '当前不是盲盒', 'nothing-to-undo': '没有可撤销的操作', 'no-match': '曲库里没有匹配该标签的歌', 'exhausted': '该标签已全部抽过', 'empty': '内容为空', 'not-found': '找不到这首歌，可能已被移除或恢复', 'nothing-to-restore': '没有可恢复的上一场' };

ERR['title-too-long'] = '歌名最多 ' + songTitleLimit + ' 字，请缩短后再试';

function titleButton(raw, cls) {
  const title = String(raw || '').trim();
  if (!title) return el('span', cls, '—');
  const button = el('button', 'song-title ' + cls, title);
  button.type = 'button';
  button.title = '点击复制歌名《' + title + '》';
  button.setAttribute('aria-label', '复制歌名 ' + title);
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(title);
      toast('已复制歌名《' + title + '》', 'check');
    } catch {
      toast('歌名复制失败，请检查剪贴板权限', 'warning');
    }
  });
  return button;
}

function itemTitle(item) {
  // 旧场次的盲盒可能只有揭晓的歌名，value 始终是标签。
  return item.title?.trim() || (item.kind === 'blindbox' ? '' : item.value?.trim());
}

function queueTitle(item) {
  const title = itemTitle(item);
  if (!title && item.kind === 'blindbox') return el('span', 'val', '盲盒 · ' + item.value);
  return titleButton(title, 'val');
}

function setupTitleField(id) {
  const input = $(id);
  const count = el('span', 'title-count');
  count.id = id + '-count';
  input.setAttribute('aria-describedby', count.id);
  input.after(count);
  function update() {
    const length = titleLength(input.value);
    count.hidden = length === 0;
    count.textContent = length + '/' + songTitleLimit;
    count.classList.toggle('over-limit', length > songTitleLimit);
    input.setCustomValidity(length > songTitleLimit ? ERR['title-too-long'] : '');
  }
  input.addEventListener('input', update);
  update();
}

setupTitleField('add-song');
setupTitleField('lib-title');
setupTitleField('rename-title');
$('add-song').addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.isComposing && !e.repeat) {
    e.preventDefault();
    document.querySelector('[data-action="addSong"]').click();
  }
});

async function postJson(path, body) {
  try {
    const response = await fetch(path, {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body),
    });
    const result = await response.json();
    if (response.ok && result.ok) return result;
    const index = result.songIndex ? '第 ' + result.songIndex + ' 首的' : '';
    toast(index + (ERR[result.error] || result.error || '操作未生效'), 'warning');
  } catch {
    toast('请求失败，请检查本地服务连接', 'warning');
  }
  return { ok: false };
}

function postAction(name, args) {
  return postJson('/action', { name, args });
}

const renameForm = $('rename-form'), renameInput = $('rename-title');
let renameTarget = null;
function beginRename(item) {
  renameTarget = { itemId: item.itemId, sessionId: view.sessionId, title: itemTitle(item) };
  renameForm.hidden = false;
  renameInput.value = renameTarget.title;
  renameInput.dispatchEvent(new Event('input'));
  renameInput.focus();
  renameInput.select();
}
function cancelRename() {
  renameForm.hidden = true;
  renameTarget = null;
}
$('rename-cancel').addEventListener('click', cancelRename);
renameInput.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !e.isComposing) cancelRename();
});
renameForm.addEventListener('submit', async (e) => {
  e.preventDefault();
  const target = renameTarget, save = $('rename-save');
  const title = renameInput.value.trim();
  if (!target || save.disabled || !renameInput.reportValidity()) return;
  if (!title) return toast(ERR.empty, 'warning');
  if (title === target.title) return cancelRename();
  const item = view.state.queue.find(q => q.itemId === target.itemId);
  if (view.sessionId !== target.sessionId || !item || itemTitle(item) !== target.title) {
    return toast('队列已变更，请重新选择要改名的歌曲', 'warning');
  }
  save.disabled = true;
  const result = await postAction('renameItem', { itemId: target.itemId, title });
  save.disabled = false;
  if (result.ok) {
    target.title = title;
    if (renameTarget === target && renameInput.value.trim() === title) cancelRename();
    toast('已改名', 'check');
  }
});
let toastTimer = null;
function toast(msg, iconName = 'sparkles', ms = 2200) {
  const box = $('toast'); box.hidden = false; setIcon(box, iconName); $('toast-text').textContent = msg;
  box.style.animation = 'none'; void box.offsetWidth; box.style.animation = '';
  clearTimeout(toastTimer); toastTimer = setTimeout(() => (box.hidden = true), ms);
}
// 按键反馈：按钮闪一下 + 顶部提示（PROP-07）
function flash(name) {
  const b = document.querySelector('[data-action="' + name + '"]'); if (b) { b.classList.remove('flash'); void b.offsetWidth; b.classList.add('flash'); }
  const k = /^F\d$/.test(name) ? name + ' · ' : '';
  if (name in ACT) toast(k + ACT[name], name === 'F3' ? 'dice' : name === 'F2' ? 'coffee' : name === 'F6' ? 'check' : name === 'F7' ? 'cross' : 'sparkles', 1400);
}

// ---------- 主题：自动 / 浅色 / 深色 ----------
const THEME_ICON = { auto: 'sparkles', light: 'sun', dark: 'moon' }, THEME_NAME = { auto: '自动', light: '浅色', dark: '深色' };
function applyTheme() { document.documentElement.dataset.theme = themeMode === 'auto' ? '' : themeMode; setIcon($('theme-btn'), THEME_ICON[themeMode]); $('theme-btn').title = '主题：' + THEME_NAME[themeMode] + '（点击切换）'; }
// 工作台置顶：服务端用 SetWindowPos HWND_TOPMOST 作用于标题为「舟粥电台 · 控制台」的窗口
let pinned = localStorage.getItem('bs-pin') === '1';
function applyPin() { $('pin-btn').style.color = pinned ? 'var(--pink-d)' : ''; $('pin-btn').style.borderColor = pinned ? 'var(--pink)' : ''; $('pin-btn').title = pinned ? '已置顶（点击取消）' : '工作台置顶'; }
$('pin-btn').addEventListener('click', async () => { pinned = !pinned; localStorage.setItem('bs-pin', pinned ? '1' : '0'); applyPin(); try { const r = await (await fetch('/window/top', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on: pinned }) })).json(); toast(pinned ? '工作台已置顶' : '已取消置顶', 'star'); if (!r.windows) toast('没找到控制台窗口', 'warning'); } catch { toast('置顶失败', 'warning'); } });
setTimeout(() => { if (pinned) fetch('/window/top', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on: true }) }); }, 1500);
applyPin();
$('theme-btn').addEventListener('click', () => { themeMode = themeMode === 'auto' ? 'light' : themeMode === 'light' ? 'dark' : 'auto'; localStorage.setItem('bs-theme', themeMode); applyTheme(); const sys = matchMedia('(prefers-color-scheme: dark)').matches ? '深色' : '浅色'; toast(themeMode === 'auto' ? '主题：自动（跟随系统 · ' + sys + '）' : '主题：' + THEME_NAME[themeMode], themeMode === 'dark' ? 'moon' : 'sun'); });
applyTheme(); fillIcons();
// 按钮键帽按设置显示
function applyHotkeyLabels() { const hk = { ...(view?.state?.settings?.defaultHotkeys || {}), ...(view?.state?.settings?.hotkeys || {}) }; const m = { F1: 'startNext', F2: 'break', F3: 'draw', F4: 'undo', F5: 'resingOrSkip', F6: 'approve', F7: 'reject' }; for (const [act, key] of Object.entries(m)) { const b = document.querySelector('[data-action="' + act + '"] kbd'); if (b) b.textContent = hk[key] || act; } const h = document.getElementById('hide-overlay'); if (h) h.lastChild.textContent = '隐藏叠层 (' + (hk.toggleHidden || 'F9') + ')'; }
// 关闭/刷新时记住窗口大小（下次按原样打开）
window.addEventListener('pagehide', () => { try { const w = window.outerWidth, h = window.outerHeight; if (w >= 400 && w <= 1000 && h >= 400 && h <= 1100) navigator.sendBeacon('/window/size', JSON.stringify({ x: window.screenX, y: window.screenY, w, h })); } catch {} });

// ---------- SSE ----------
const es = new EventSource('/events');
es.addEventListener('state', (e) => { view = JSON.parse(e.data); setPill('hb-server', 'ok', '服务 ✓'); render(); });
es.addEventListener('action', (e) => { try { flash(JSON.parse(e.data).name); } catch {} });
es.onerror = () => setPill('hb-server', 'bad', '服务 ✗ 断线');
es.onopen = () => setPill('hb-server', 'ok', '服务 ✓');
function setPill(id, cls, text) { const p = $(id); p.className = 'pill ' + cls; p.querySelector('span').textContent = text; }

setInterval(async () => {
  try {
    health = await (await fetch('/health')).json();
    setPill('hb-hotkeys', health.lastActionAt ? 'ok' : 'wait', health.lastActionAt ? '热键 ✓ 最近 ' + new Date(health.lastActionAt).toLocaleTimeString() : '热键 · 还没按过');
    const hub = health.dyhub || {}; const last = Math.max(health.lastDanmakuAt?.userscript || 0, health.lastDanmakuAt?.dyhub || 0);
    if (!hub.reachable) setPill('hb-danmaku', 'bad', '弹幕源 ✗ DyHub 未运行');
    else if (hub.status !== 'live') setPill('hb-danmaku', 'wait', '弹幕源 · ' + (hub.status === 'not-connected' ? '未连接' : hub.status === 'closed' ? '房间未开播' : hub.status) + (hub.step === 'error' ? '（连接出错）' : ''));
    else if (last && Date.now() - last > 90000) setPill('hb-danmaku', 'ok', '弹幕源 ✓ 已连接 · 房间安静');
    else setPill('hb-danmaku', 'ok', '弹幕源 ✓ 正在接收');
  } catch {}
}, 5000);
setInterval(() => { if (view) renderTimers(); }, 250);

// ---------- 渲染 ----------
function durationMs(item) {
  if (!item || typeof item !== 'object') return null;
  const positive = (value) => {
    if (value == null || value === '') return null;
    const n = typeof value === 'number' ? value : Number(String(value).trim());
    return Number.isFinite(n) && n > 0 ? n : null;
  };
  for (const key of ['durationMs', 'duration_ms']) {
    const n = positive(item[key]);
    if (n != null) return Math.round(n);
  }
  for (const key of ['durationSec', 'duration_sec', 'durationSeconds', 'duration_seconds']) {
    const n = positive(item[key]);
    if (n != null) return Math.round(n * 1000);
  }
  for (const key of ['duration', 'durationText', 'duration_text', '时长']) {
    const value = item[key];
    if (value == null || value === '') continue;
    if (typeof value === 'number' || /^\s*\d+(?:\.\d+)?\s*$/.test(String(value))) {
      const n = positive(value);
      if (n != null) return Math.round(n * 1000);
      continue;
    }
    if (typeof value === 'string' && value.includes(':')) {
      const parts = value.trim().split(':').map((part) => Number(part.trim()));
      if (parts.length === 2 && parts.every(Number.isFinite) && parts[0] >= 0 && parts[1] >= 0 && parts[1] < 60) {
        const ms = Math.round((parts[0] * 60 + parts[1]) * 1000);
        if (ms > 0) return ms;
      }
      if (parts.length === 3 && parts.every(Number.isFinite) && parts[0] >= 0 && parts[1] >= 0 && parts[1] < 60 && parts[2] >= 0 && parts[2] < 60) {
        const ms = Math.round((parts[0] * 3600 + parts[1] * 60 + parts[2]) * 1000);
        if (ms > 0) return ms;
      }
    }
  }
  return null;
}
function formatDuration(ms) {
  if (!(ms > 0)) return '未知';
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600), m = Math.floor(total % 3600 / 60), s = total % 60;
  const mm = String(m).padStart(2, '0'), ss = String(s).padStart(2, '0');
  return h > 0 ? String(h).padStart(2, '0') + ':' + mm + ':' + ss : mm + ':' + ss;
}
function durationText(item) { return formatDuration(durationMs(item)); }
function isPausedSong(s) { return s.status === 'break' && s.break?.resumeTo === 'singing' && !!s.current; }
function playbackStatusText(s, pausedSong, texts) {
  if (s.status === 'singing') return '播放中';
  if (pausedSong) return '已暂停';
  if (s.status === 'break') return '休息中';
  if (s.endedAt) return '已结束';
  if (s.queue?.length) return '已入队';
  return texts.empty || '当前无歌曲排队';
}
const requestSwitch = $('toggle-requests');
let savingRequestSwitch = false;
function showRequestSwitch(accepting) {
  requestSwitch.dataset.accepting = String(accepting);
  requestSwitch.textContent = accepting ? '停止点歌' : '恢复点歌';
  requestSwitch.classList.toggle('primary', !accepting);
  requestSwitch.disabled = savingRequestSwitch;
}
requestSwitch.addEventListener('click', async () => {
  if (!view || savingRequestSwitch) return;
  const accepting = requestSwitch.dataset.accepting === 'false';
  savingRequestSwitch = true;
  requestSwitch.disabled = true;
  try {
    const response = await fetch('/settings', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ acceptRequests: accepting }),
    });
    if (!response.ok || (await response.json()).acceptRequests !== accepting) throw new Error();
    showRequestSwitch(accepting);
    toast(accepting ? '已恢复点歌' : '已停止点歌', 'check');
  } catch {
    toast('点歌状态保存失败，请重试', 'warning');
  } finally {
    savingRequestSwitch = false;
    requestSwitch.disabled = false;
  }
});
function render() {
  if (!view) return;
  const s = view.state, st = s.settings || {};
  showRequestSwitch(st.acceptRequests !== false);
  const banner = $('restore-banner');
  if (view.last) { banner.hidden = false; $('r-n').textContent = view.last.sung; $('r-total').textContent = fmt.hms(view.last.totalMs); } else banner.hidden = true;
  const texts = st.statusTexts || {};
  const pausedSong = isPausedSong(s);
  const sc = $('d-status'); sc.textContent = playbackStatusText(s, pausedSong, texts); sc.className = 'status-chip ' + (pausedSong ? 'paused' : s.status);
  const cur = s.current;
  const song = $('d-song');
  const signature = JSON.stringify([cur?.title, cur?.nick, cur?.kind, cur?.value, cur?.songId]);
  if (song.dataset.sig !== signature) {
    song.dataset.sig = signature;
    if (!cur) song.textContent = '—';
    else if (cur.kind === 'blindbox' && !itemTitle(cur)) song.textContent = '盲盒 · ' + cur.value + '（按 F3 抽）';
    else song.replaceChildren(titleButton(itemTitle(cur), 'current-title'), cur.nick ? ' · ' + cur.nick + ' 点' : '');
  }
  const cueEl = $('d-cue'); const cue = cur && cur.cue; cueEl.hidden = !cue; if (cue) cueEl.textContent = '备注：' + cue;
  // F5 / F2 图标随状态
  const f5 = $('btn-F5'); f5.querySelector('.lbl').textContent = s.status === 'singing' ? '重唱本首' : '跳过'; setIcon(f5, s.status === 'singing' ? 'repeat' : 'skip');
  const f2 = $('btn-F2'); f2.querySelector('.lbl').textContent = s.status === 'break' ? '继续唱' : '休息'; setIcon(f2, s.status === 'break' ? 'play' : 'coffee');
  $('btn-F1').querySelector('.lbl').textContent = s.status === 'idle' && !s.queue.length ? '开始' : s.status === 'singing' ? '下一首' : '开始';
  // 开播状态（PROP-11）
  const live = !!s.startedAt && !s.endedAt; const bs = $('btn-live-start'), be = $('btn-live-end');
  bs.querySelector('.lbl').textContent = s.endedAt ? '开始开播（新一场）' : live ? '直播中' : '开始开播'; bs.disabled = live; bs.classList.toggle('live', live);
  be.disabled = !live; if (!live && endArmed) { clearTimeout(endArmed); endArmed = null; be.classList.remove('armed'); be.querySelector('.lbl').textContent = '结束开播'; }
  $('d-timer').dataset.live = live ? '1' : s.endedAt ? 'end' : '0';
  if (!applyHotkeyLabels.done) { applyHotkeyLabels(); applyHotkeyLabels.done = true; }
  renderTimers();
  // 分页角标
  const cp = $('c-pending'), cq = $('c-queue'); cp.hidden = !s.pending.length; cq.hidden = !s.queue.length; cp.textContent = s.pending.length; cq.textContent = s.queue.length;
  // 待确认
  const pl = $('pending-list');
  const psig = JSON.stringify(s.pending.map(p => [p.requestId, p.kind, p.value, p.title, p.nick, p.badge?.level, p.dup, p.full]));
  if (pl.dataset.sig !== psig) { pl.dataset.sig = psig; pl.replaceChildren(...s.pending.map((p, i) => {
    const li = el('li', i === 0 ? 'first' : null);
    li.append(el('span', 'badge' + (p.badge ? '' : ' none'), p.badge ? '牌 ' + p.badge.level : '无牌'));
    if (p.dup) li.append(el('span', 'badge dup', '重复'));
    li.append(el('span', 'nick', p.nick), queueTitle(p));
    if (p.full) li.append(el('span', 'full', '队列已满'));
    const ok = el('button', 'rowbtn'); ok.title = '通过 (F6)'; ok.append(icon('check')); ok.addEventListener('click', () => postAction('approve', { requestId: p.requestId }));
    const no = el('button', 'rowbtn'); no.title = '拒绝 (F7)'; no.append(icon('cross')); no.addEventListener('click', () => postAction('reject', { requestId: p.requestId }));
    li.append(ok, no); return li; })); }
  $('pending-empty').hidden = s.pending.length > 0; $('approve-all').hidden = s.pending.length < 2;
  // 队列
  const suspended = s.suspended || [];
  const activeIndex = (s.status === 'singing' || pausedSong) && s.queue.length
    ? Math.max(0, s.queue.findIndex((q) => q.itemId === (cur && cur.itemId)))
    : -1;
  const stateOf = (q, i) => i === activeIndex ? (s.status === 'singing' ? 'playing' : 'paused') : 'queued';
  const STATE_TEXT = { playing: '播放中', paused: '已暂停', queued: '已入队' };
  const ql = $('queue-list');
  const qsig = JSON.stringify(s.queue.map((q, i) => [q.itemId, q.title, q.value, q.kind, q.nick, stateOf(q, i), durationText(q)]));
  if (ql.dataset.sig !== qsig) { ql.dataset.sig = qsig; ql.replaceChildren(...s.queue.map((q, i) => {
    const state = stateOf(q, i);
    const li = el('li', state === 'queued' ? null : state + ' current');
    const val = queueTitle(q);
    li.append(el('span', 'idx', String(i + 1)), val, el('span', 'src', (q.nick || '手动') + ' · ' + STATE_TEXT[state] + ' · ' + durationText(q)));
    const mk = (name, title, fn) => { const b = el('button', 'rowbtn'); b.title = title; b.append(icon(name)); b.addEventListener('click', fn); return b; };
    if (itemTitle(q)) li.append(mk('edit', '修改歌名', () => beginRename(q)));
    li.append(mk('arrow-up', '上移', () => postAction('moveItem', { itemId: q.itemId, toIndex: i - 1 })), mk('arrow-down', '下移', () => postAction('moveItem', { itemId: q.itemId, toIndex: i + 1 })), mk('sleep', '挂起（暂离）', () => postAction('suspendItem', { itemId: q.itemId })), mk('trash', '移除', () => postAction('removeItem', { itemId: q.itemId })));
    return li; })); }
  // 已挂起
  const sl = $('suspended-list');
  const susig = JSON.stringify(suspended.map(q => [q.itemId, q.title, q.value, q.kind, q.nick, durationText(q)]));
  if (sl.dataset.sig !== susig) { sl.dataset.sig = susig; sl.replaceChildren(...suspended.map((q) => {
    const li = el('li');
    const val = queueTitle(q);
    li.append(el('span', 'idx', '挂起'), val, el('span', 'src', (q.nick || '手动') + ' · ' + durationText(q)));
    const mk = (name, title, fn) => { const b = el('button', 'rowbtn'); b.title = title; b.append(icon(name)); b.addEventListener('click', fn); return b; };
    li.append(mk('play', '恢复排队（回到队尾）', () => postAction('resumeItem', { itemId: q.itemId })), mk('trash', '移除', () => postAction('removeItem', { itemId: q.itemId })));
    return li; })); }
  $('suspended-card').hidden = suspended.length === 0; $('suspended-count').textContent = suspended.length;
  $('queue-empty').hidden = s.queue.length > 0 || suspended.length > 0;
  const sd = $('sung-dock'), recent = s.sung.slice(-30).reverse();
  const ssig = JSON.stringify([s.sung.length, recent.map(x => [x.title, x.ms])]);
  if (sd.dataset.sig !== ssig) { sd.dataset.sig = ssig; sd.replaceChildren(...recent.map((x, i) => { const li = el('li'); li.append(el('span', 'idx', String(s.sung.length - i)), titleButton(x.title, 'val'), el('span', 'src', fmt.mmss(x.ms))); return li; })); }
  renderLibrary();
  renderSettings(st);
  // 观众点歌统计（PROP-09）
  const stats = {}; for (const x of [...s.sung, ...s.queue, ...suspended]) if (x.nick) { stats[x.nick] = stats[x.nick] || { ok: 0, pending: 0 }; stats[x.nick].ok++; } for (const p of s.pending) if (p.nick) { stats[p.nick] = stats[p.nick] || { ok: 0, pending: 0 }; stats[p.nick].pending++; }
  const fs = $('fan-stats'); const rows = Object.entries(stats).sort((a, b) => (b[1].ok + b[1].pending) - (a[1].ok + a[1].pending));
  const fsig = JSON.stringify(rows); if (fs && fs.dataset.sig !== fsig) { fs.dataset.sig = fsig; fs.replaceChildren(...(rows.length ? rows.map(([nick, v]) => { const r = el('div', 'field'); const l = el('div', 'lab'); l.append(el('b', null, nick)); r.append(l); const rt = el('span'); rt.append(el('span', 'badge', '已排 ' + v.ok)); if (v.pending) rt.append(el('span', 'badge dup', '待确认 ' + v.pending)); r.append(rt); return r; }) : [el('div', 'empty', '还没人点歌')])); }
  scheduleStatistics();
}
function renderTimers() {
  const s = view.state, t = deriveTimers(s);
  const tag = s.endedAt ? '已结束 ' : s.startedAt ? '开播 ' : '';
  const paused = isPausedSong(s);
  const duration = s.current ? ' / ' + durationText(s.current) : '';
  const current = s.status === 'break'
    ? '休息 ' + fmt.mmss(t.breakMs) + (paused ? ' · 本首 ' + fmt.mmss(t.songMs) + duration : '')
    : '本首 ' + fmt.mmss(t.songMs) + duration;
  $('d-timer').textContent = (tag ? tag + fmt.hms(t.wallMs) + ' · ' : '') + current + ' · 纯唱 ' + fmt.hms(t.totalMs);
}

// ---------- 统计页（GET /statistics；仅激活时加载，SSE 变更做 250ms 防抖） ----------
let statsTimer = null, statsBusy = false, statsAgain = false, statsLoadedAt = 0, statsErrorShown = false;
const statsActive = () => !!document.querySelector('.page[data-page="stats"].on');
const statText = (v) => String(Number.isFinite(Number(v)) ? Number(v) : 0);
function statsEmpty(box, text) { delete box.dataset.sig; box.replaceChildren(el('div', 'empty', text)); }
function statsStatus(text) { $('stats-updated').textContent = text; }
function renderStats(d) {
  if (!d || typeof d !== 'object' || !Array.isArray(d.weeklyHottest) || !Array.isArray(d.songs) || !Array.isArray(d.fans)) throw new Error('bad statistics payload');
  $('stats-weekly-requests').textContent = statText(d.weeklyRequests);
  $('stats-weekly-sung').textContent = statText(d.weeklySung);
  $('stats-total-requests').textContent = statText(d.totalRequests);
  $('stats-total-sung').textContent = statText(d.totalSung);
  $('stats-meta').textContent = (d.weekLabel ? '本周：' + d.weekLabel + ' · ' : '') + '统计 ' + statText(d.sessionCount) + ' 场';
  const generated = Number(d.generatedAt);
  statsStatus(d.generatedAt != null && Number.isFinite(generated) ? '更新于 ' + new Date(generated).toLocaleTimeString() : '');
  const rankRow = (i, name, badges, isSong) => {
    const li = el('li', 'rank-row' + (i < 3 ? ' top' : ''));
    const label = isSong ? titleButton(name, 'rank-name') : el('span', 'rank-name', name);
    if (!isSong) label.title = name;
    li.append(el('span', 'rank-no', String(i + 1)), label);
    const meta = el('span', 'rank-meta');
    meta.append(...badges.map(([cls, text]) => el('span', 'badge' + (cls ? ' ' + cls : ''), text)));
    li.append(meta); return li;
  };
  const renderList = (boxId, items, emptyText, fallback, nameOf, badgesOf) => {
    const box = $(boxId), valid = items.filter((x) => x && typeof x === 'object');
    if (!valid.length) { statsEmpty(box, emptyText); return; }
    const sig = JSON.stringify(valid);
    if (box.dataset.sig === sig) return;
    const ul = el('ul', 'rank-list'); const frag = document.createDocumentFragment();
    valid.forEach((x, i) => { const name = nameOf(x); frag.append(rankRow(i, name == null || name === '' ? fallback : String(name), badgesOf(x), boxId !== 'stats-fans' && !!name)); });
    ul.append(frag); box.replaceChildren(ul); box.dataset.sig = sig;
  };
  renderList('stats-weekly-hot', d.weeklyHottest, '本周还没有人点歌', '未命名歌曲', (x) => x.title, (x) => [
    ['', '本周被点 ' + statText(x.weeklyRequests) + ' 次'],
    ['none', '本周已唱 ' + statText(x.weeklySung) + ' 次'],
  ]);
  renderList('stats-songs', d.songs, '还没有点歌记录', '未命名歌曲', (x) => x.title, (x) => [
    ['', '共被点 ' + statText(x.requests) + ' 次'],
    ['none', '已唱 ' + statText(x.sung) + ' 次'],
    ['dup', '本周 ' + statText(x.weeklyRequests) + ' 次'],
  ]);
  renderList('stats-fans', d.fans, '还没有人点歌', '匿名观众', (x) => x.nick, (x) => [
    ['', '共点歌 ' + statText(x.requests) + ' 次'],
    ['none', '已唱 ' + statText(x.sung) + ' 次'],
    ['dup', '本周 ' + statText(x.weeklyRequests) + ' 次'],
  ]);
}
function statsFailed() {
  if (!statsLoadedAt) {
    statsStatus('加载失败');
    $('stats-meta').textContent = '统计加载失败，稍后自动重试';
    ['stats-weekly-hot', 'stats-songs', 'stats-fans'].forEach((id) => statsEmpty($(id), '暂时无法加载统计'));
  } else statsStatus('刷新失败 · 显示上次结果');
  if (!statsErrorShown) { statsErrorShown = true; toast('统计加载失败，稍后自动重试', 'warning'); }
}
async function loadStatistics() {
  if (statsBusy) { statsAgain = true; return; }
  if (!statsActive()) return;
  if (statsTimer) { clearTimeout(statsTimer); statsTimer = null; }
  statsBusy = true; statsAgain = false;
  const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
  const timeout = ctrl ? setTimeout(() => ctrl.abort(), 5000) : null;
  try {
    const r = await fetch('/statistics', ctrl ? { signal: ctrl.signal } : undefined);
    if (r.status === 404) {
      statsLoadedAt = 0;
      statsStatus('接口未就绪');
      $('stats-meta').textContent = '统计接口暂不可用';
      ['stats-weekly-hot', 'stats-songs', 'stats-fans'].forEach((id) => statsEmpty($(id), '当前服务版本不支持统计，更新后即可查看'));
      return;
    }
    if (!r.ok) throw new Error('HTTP ' + r.status);
    renderStats(await r.json()); statsLoadedAt = Date.now(); statsErrorShown = false;
  } catch { statsFailed(); }
  finally {
    if (timeout) clearTimeout(timeout);
    statsBusy = false;
    if (statsAgain && statsActive()) { statsAgain = false; scheduleStatistics(120); }
  }
}
function scheduleStatistics(delay = 250) {
  if (!statsActive()) return;
  if (statsBusy) { statsAgain = true; return; }
  if (statsTimer) return;
  statsTimer = setTimeout(() => { statsTimer = null; loadStatistics(); }, delay);
}
setInterval(() => { if (!document.hidden && statsActive() && !statsBusy) loadStatistics(); }, 8000);

// ---------- 曲库（行内改标签 / 删除） ----------
async function saveLibrary(body) {
  const result = await postJson('/library', body);
  if (result.ok) renderLibrary();
  return result;
}

async function renderLibrary() {
  if (renderLibrary.busy) { renderLibrary.again = true; return; }
  renderLibrary.busy = true;
  try {
    const lib = await (await fetch('/library')).json();
    const list = $('library-list');
    const sig = JSON.stringify(lib.songs.map(x => [x.id, x.title, x.tags, x.artist, x.cue]));
    renderLibrary.failed = false;
    if (list.dataset.sig === sig || list.querySelector('input')) return;
    list.replaceChildren(el('div', 'src', lib.songs.length + ' 首'), ...lib.songs.map((x) => {
      const row = el('div', 'row'); row.append(titleButton(x.title, 'title')); if (x.artist) row.append(el('span', 'src', x.artist));
      const tags = el('span', 'tags', x.tags.join(' / ') || '加标签…'); tags.title = '点击修改标签';
      tags.addEventListener('click', () => { if (tags.querySelector('input')) return; const inp = el('input'); inp.value = x.tags.join(', '); tags.replaceChildren(inp); inp.focus(); inp.select();
        inp.addEventListener('blur', async () => {
          let values = x.tags;
          if (inp.value !== x.tags.join(', ')) {
            values = inp.value.split(/[,，、]/g).map(v => v.trim()).filter(Boolean);
            inp.disabled = true;
            const result = await postJson('/library', { op: 'update', id: x.id, tags: values });
            if (!result.ok) values = x.tags;
          }
          tags.textContent = values.join(' / ') || '加标签…';
          renderLibrary();
        });
        inp.addEventListener('keydown', (e) => {
          if (e.isComposing) return;
          if (e.key === 'Escape') inp.value = x.tags.join(', ');
          if (e.key === 'Enter' || e.key === 'Escape') inp.blur();
        });
      });
      row.append(tags);
      const cueB = el('button', 'rowbtn'); cueB.title = x.cue ? '备注：' + x.cue : '加备注（调 / 起唱句）'; cueB.textContent = x.cue ? '♪' : '·'; cueB.style.fontWeight = '700';
      cueB.addEventListener('click', () => {
        const cue = prompt('备注（调 / 起唱句），留空清除：', x.cue || '');
        if (cue !== null) saveLibrary({ op: 'update', id: x.id, cue });
      });
      row.append(cueB);
      const del = el('button', 'rowbtn'); del.title = '删除'; del.append(icon('trash'));
      del.addEventListener('click', () => saveLibrary({ op: 'delete', id: x.id }));
      row.append(del); return row; }));
    list.dataset.sig = sig;
  } catch {
    if (!renderLibrary.failed) toast('曲库刷新失败，请稍后重试', 'warning');
    renderLibrary.failed = true;
  } finally {
    renderLibrary.busy = false;
    if (renderLibrary.again) {
      renderLibrary.again = false;
      renderLibrary();
    }
  }
}

// ---------- 设置：分组 · 开关/分段 · 改即生效 ----------
let saveTimer = null;
function saveSettings(patch, note) {
  clearTimeout(saveTimer); saveTimer = setTimeout(async () => {
    await fetch('/settings', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(patch) });
    const s = document.querySelector('.saved'); if (s) { s.classList.add('show'); setTimeout(() => s.classList.remove('show'), 1500); }
    if (note) toast(note, 'check');
  }, 250);
}
function renderSettings(st) {
  const f = $('settings-form'); if (f.dataset.built) { syncSettings(st); return; } f.dataset.built = '1';
  const group = (title, iconName, ...fields) => { const c = el('div', 'card group'); const h = el('h3'); h.append(icon(iconName), title); if (title === '弹幕') { const sv = el('span', 'saved', '已保存 ✓'); h.append(sv); } c.append(h, ...fields); return c; };
  const field = (lab, small, ctrl) => { const d = el('div', 'field'); const l = el('div', 'lab'); l.append(el('b', null, lab)); if (small) l.append(el('small', null, small)); d.append(l, ctrl); return d; };
  const sw = (key, val) => { const b = el('button', 'switch' + (val ? ' on' : '')); b.type = 'button'; b.dataset.sw = key; b.addEventListener('click', () => { b.classList.toggle('on'); const patch = {}; patch[key] = b.classList.contains('on'); saveSettings(patch); if (key === 'autoApproveEnabled') f.querySelectorAll('[data-seg=autoApproveLevel] button').forEach((x) => (x.disabled = !b.classList.contains('on'))); }); return b; };
  const seg = (key, val, opts) => { const s = el('div', 'seg'); s.dataset.seg = key; for (const [v, lab] of opts) { const b = el('button', String(val) === String(v) ? 'on' : '', lab); b.type = 'button'; b.dataset.v = v; if (key === 'autoApproveLevel' && st.autoApproveEnabled === false) b.disabled = true; b.addEventListener('click', () => { s.querySelectorAll('button').forEach((x) => x.classList.toggle('on', x === b)); const patch = {}; patch[key] = typeof v === 'number' ? v : v; saveSettings(patch); }); s.append(b); } return s; };
  const num = (key, val, step = '1') => { const i = el('input'); i.type = 'number'; i.step = step; i.value = val ?? ''; i.dataset.num = key; i.addEventListener('input', () => { const patch = {}; patch[key] = Number(i.value) || 0; saveSettings(patch); }); return i; };
  const txt = (key, val, oninput) => { const i = el('input'); i.type = 'text'; i.value = val ?? ''; i.dataset.txt = key; i.addEventListener('input', () => oninput(i)); return i; };
  const room = txt('roomId', st.anchor?.roomId || '', (i) => { const m = i.value.match(/\d{10,20}/); saveSettings({ anchor: { ...(st.anchor || {}), roomId: m ? m[0] : '', name: st.anchor?.name || '' } }, m ? '直播间已保存，弹幕源 1 分钟内重连' : null); });
  room.style.width = '170px';
  f.append(
    group('弹幕', 'sing',
      field('直播间 ID', '网页房间号或直播间链接，内部 ID 仅本场有效', room),
      field('自动通过', '灯牌够等级的观众直接入队', sw('autoApproveEnabled', st.autoApproveEnabled !== false)),
      field('灯牌档位', '达到该等级自动通过', seg('autoApproveLevel', st.autoApproveLevel ?? 5, [[1, '≥1'], [3, '≥3'], [5, '≥5'], [10, '≥10'], [15, '≥15']])),
      field('仅粉丝团可自动通过', '没有灯牌的观众一律进待确认', sw('autoApproveFanClubOnly', !!st.autoApproveFanClubOnly)),
      field('重复歌', '队列里已有同名歌时', seg('duplicatePolicy', st.duplicatePolicy || 'allow', [['allow', '允许'], ['reject', '拒绝'], ['notify', '标「重复」']])),
      field('每人同时排队', '同一观众在队列里的上限', seg('perUserQueueMax', st.perUserQueueMax ?? 0, [[0, '不限'], [1, '1 首'], [2, '2 首'], [3, '3 首']])),
      field('队列总上限', '满了之后新点歌进待确认', seg('queueMax', st.queueMax ?? 0, [[0, '不限'], [5, '5'], [10, '10'], [20, '20']]))),
    group('计时与揭晓', 'clock',
      field('揭晓秒数', '“抽到了《xx》”停留时长', num('revealSeconds', st.revealSeconds)),
      field('揭晓模式', '', seg('revealMode', st.revealMode || 'micro-roll', [['micro-roll', '滚动揭晓'], ['fade', '淡入']])),
      field('休息倒计时', '0 = 正计时；N = 倒计时 N 分钟', num('breakCountdownMinutes', st.breakCountdownMinutes)),
      field('可撤销步数', '', num('undoLevels', st.undoLevels))),
    group('艺术字文案', 'sparkles',
      (() => { const g = el('div'); g.style.display = 'grid'; g.style.gap = '6px'; for (const [k, lab] of [['idle', '待唱'], ['singing', '唱歌中'], ['break', '休息中'], ['empty', '无歌排队']]) { const i = txt(k, st.statusTexts?.[k] ?? '', (inp) => saveSettings({ statusTexts: { ...(st.statusTexts || {}), [k]: inp.value } })); g.append(field(lab, '', i)); } return g; })()),
    (() => { const g = el('div'); const hk = { ...(st.defaultHotkeys || {}), ...(st.hotkeys || {}) }; const names = [['startNext', '开始 / 下一首'], ['break', '休息 / 继续'], ['draw', '盲盒抽'], ['undo', '撤销'], ['resingOrSkip', '重唱 / 跳过'], ['approve', '通过'], ['reject', '拒绝'], ['toggleHidden', '隐藏叠层']]; for (const [k, n] of names) { const i = el('input'); i.type = 'text'; i.value = hk[k] || ''; i.dataset.hk = k; i.style.width = '90px'; i.placeholder = '如 F3 / ^F3'; g.append(field(n, 'F1–F12，可加 ^ ! # 修饰', i)); } const b = el('button', 'btn small primary', '应用并重启热键'); b.addEventListener('click', async () => { const patch = {}; for (const i of g.querySelectorAll('[data-hk]')) { const v = i.value.trim(); if (!/^[^\s]{1,12}$/.test(v)) { toast('按键名不合法：' + i.value, 'warning'); return; } patch[i.dataset.hk] = v; } await fetch('/settings', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ hotkeys: patch }) }); toast('热键已应用（AutoHotkey 已重启）', 'check'); setTimeout(() => location.reload(), 800); }); g.append(field('应用', '改完点这里；热键脚本会自动重启', b)); return group('热键', 'gear', g); })(),
    group('备份与恢复', 'export',
      (() => { const b = el('button', 'btn small', '导出备份（设置 + 曲库）'); b.addEventListener('click', async () => { const r = await (await fetch('/backup')).json(); const a = el('a'); a.href = URL.createObjectURL(new Blob([JSON.stringify(r, null, 2)], { type: 'application/json' })); a.download = '舟粥电台-备份-' + new Date().toISOString().slice(0, 10) + '.json'; a.click(); toast('已导出备份', 'check'); }); return field('备份', '换电脑 / 给别人时用；包含设置与曲库（不含登录信息）', b); })(),
      (() => { const i = el('input'); i.type = 'file'; i.accept = '.json'; i.style.width = '200px'; i.addEventListener('change', async () => { const f = i.files && i.files[0]; if (!f) return; const t = await f.text(); const r = await (await fetch('/backup', { method: 'POST', headers: { 'content-type': 'application/json' }, body: t })).json(); toast(r.ok ? '已恢复备份（曲库 ' + r.songs + ' 首），页面即将刷新' : '恢复失败：' + (r.error || ''), r.ok ? 'check' : 'warning'); if (r.ok) setTimeout(() => location.reload(), 1200); }); return field('恢复', '选择之前导出的备份文件', i); })()),
    group('叠层源（OBS）', 'frame',
      field('自动贴合组件范围', '保存布局后，OBS 里的「舟粥电台叠层」源自动缩到面板+装饰的范围，不再铺满画布、不压主播组件', sw('overlayFit', st.overlayFit !== false)),
      (() => { const b = el('button', 'btn small', '立即同步到 OBS'); b.addEventListener('click', async () => { const r = await (await fetch('/obs/sync-bounds', { method: 'POST' })).json(); toast(r.ok && r.fit !== null ? '已同步（OBS 需在运行）' : 'OBS 未运行或范围未知', r.ok ? 'check' : 'warning'); }); return field('手动同步', '改完布局一般会自动同步；没同步时点这里', b); })()),
    group('叠层字体', 'palette',
      (() => { const g = el('div'); const fonts = async () => { const [m, s] = await Promise.all([fetch('/fonts/manifest').then((r) => r.json()).catch(() => []), fetch('/fonts/system').then((r) => r.json()).catch(() => [])]); return { bundled: m.map((f) => f.family), system: s }; };
        fonts().then(({ bundled, system }) => { const P = st.layout?.panel || {}; for (const [k, lab] of [['songFont', '歌名字体'], ['timerFont', '计时刻字体'], ['listFont', '已唱列表字体']]) { const sel = el('select'); sel.style.width = '190px'; const og1 = el('optgroup'); og1.label = '打包字体（推荐）'; for (const f of bundled) { const o = el('option', null, f); o.value = f; if (P[k] === f) o.selected = true; og1.append(o); } const og2 = el('optgroup'); og2.label = '电脑已装字体'; for (const f of system) { const o = el('option', null, f); o.value = f; if (P[k] === f) o.selected = true; og2.append(o); } sel.append(og1, og2); sel.addEventListener('change', () => saveSettings({ layout: { ...(st.layout || {}), panel: { ...P, [k]: sel.value } } }, lab + '：' + sel.value)); g.append(field(lab, '打包字体已随附；电脑字体换机器可能没有', sel)); } const note = el('p', 'hint', '颜色、大小、位置在「布局」页的编辑模式里拖拽调整。'); note.style.margin = '6px 0 0'; g.append(note); });
        return g; })()),
    (() => { const c = el('div', 'card group'); const p = el('p', 'hint', '图标：Twemoji（CC-BY 4.0，Twitter/Mozilla）· 字体：站酷快乐体/小薇体/庆科黄油体、得意黑、霞鹜文楷、思源宋体/黑体（均可免费商用）'); p.style.margin = '0'; c.append(p); return c; })(),
  );
}
function syncSettings(st) { for (const b of document.querySelectorAll('[data-sw]')) b.classList.toggle('on', !!st[b.dataset.sw]); }

// 复制本场歌单
function buildSetlist(kind) {
  const s = view?.state; if (!s || !s.sung.length) return null;
  const start = s.startedAt; const stamp = (t) => { if (!start || !t) return ''; const ms = Math.max(0, t - start); const h = Math.floor(ms / 3600000), m = Math.floor(ms % 3600000 / 60000), sec = Math.floor(ms % 60000 / 1000); return (h ? h + ':' + String(m).padStart(2, '0') : String(m)) + ':' + String(sec).padStart(2, '0'); };
  if (kind === 'yt') return s.sung.map((x) => stamp(x.startedAt) + ' ' + x.title).join('\n');
  if (kind === 'stamp') return '今晚歌单 ' + s.sung.length + ' 首\n' + s.sung.map((x, i) => stamp(x.startedAt).padStart(5, ' ') + '  ' + (i + 1) + '. ' + x.title + (x.nick && x.source !== 'manual' ? '（' + x.nick + '）' : '')).join('\n');
  if (kind === 'x') return '✨今晚歌单✨ ' + s.sung.length + ' 首\n\n' + s.sung.map((x, i) => (i + 1) + '. ' + x.title).join('\n') + '\n\n#歌枠 #舟粥电台';
  return '今晚歌单 ' + s.sung.length + ' 首\n' + s.sung.map((x, i) => (i + 1) + '. ' + x.title + (x.nick && x.source !== 'manual' ? '（' + x.nick + '）' : '')).join('\n');
}
document.querySelectorAll('[data-copy]').forEach((b) => b.addEventListener('click', async () => { const text = buildSetlist(b.dataset.copy); if (!text) { toast('本场还没有唱过的歌', 'warning'); return; } try { await navigator.clipboard.writeText(text); toast('已复制（' + b.textContent + '）', 'check'); } catch { toast('复制失败：浏览器未授权剪贴板', 'warning'); } }));
// 健康自检页
function renderCheck(h) {
  const box = $('check-list'); const rows = [];
  const row = (name, state, detail, fix) => { const r = el('div', 'field'); const l = el('div', 'lab'); l.append(el('b', null, name)); if (detail) l.append(el('small', null, detail)); r.append(l); const right = el('span'); right.style.display = 'inline-flex'; right.style.gap = '6px'; right.style.alignItems = 'center'; const chip = el('span', 'pill ' + (state === 'ok' ? 'ok' : state === 'wait' ? 'wait' : 'bad')); chip.append(el('i', 'dot')); chip.append(el('span', null, state === 'ok' ? '✓' : state === 'wait' ? '等待' : '✗')); right.append(chip); if (fix) { const b = el('button', 'btn small ghost', fix.label); b.style.marginLeft = '6px'; b.addEventListener('click', fix.fn); right.append(b); } r.append(right); rows.push(r); };
  row('服务', 'ok', 'http://127.0.0.1:8787');
  const d = h.dyhub || {}; row('弹幕源 DyHub', d.reachable ? 'ok' : 'bad', d.reachable ? '运行中' : '未运行 → 双击「② 继续开播」', d.reachable ? null : null);
  if (d.reachable) { row('直播间连接', d.status === 'live' ? 'ok' : 'wait', d.status === 'live' ? '正在接收弹幕' : d.status === 'closed' ? '房间未开播（开播后 1 分钟内自动连上）' : String(d.status), { label: '立即重连', fn: async () => { await fetch('/fix/reconnect', { method: 'POST' }); toast('已触发重连', 'check'); } }); if (d.webhook && d.webhook !== 'ok') row('Webhook', 'bad', '未注册（每 15 秒自动补注册）', { label: '补注册', fn: async () => { await fetch('/fix/reconnect', { method: 'POST' }); } }); else row('Webhook 接收', 'ok', '已注册'); }
  row('热键 / 托盘', h.ahk ? 'ok' : 'bad', h.ahk ? 'AutoHotkey 运行中' + (h.lastActionAt ? ' · 最近按键 ' + new Date(h.lastActionAt).toLocaleTimeString() : '') : '未运行 → 双击「② 继续开播」（需管理员）');
  const o = h.obs || {}; if (!o.reachable) row('OBS', 'wait', '未运行或未开本机接口（工具 → WebSocket 服务器设置 → 启用、不设密码）'); else { row('OBS', 'ok', '场景 ' + (o.scene || '')); row('叠层源', o.overlay ? 'ok' : 'bad', o.overlay ? '舟粥电台叠层 ' + (o.overlaySize ? o.overlaySize.join('×') + '（已贴合组件范围）' : '') : '不存在 → 运行「一键配置OBS.cmd」', o.overlay ? null : null); row('虚拟摄像头', o.vcam ? 'ok' : 'wait', o.vcam ? '运行中（直播伴侣摄像头选 OBS Virtual Camera）' : '未启动 → 运行「一键配置OBS.cmd」'); }
  const sig = JSON.stringify([d.reachable, d.status, d.webhook, h.ahk, h.lastActionAt, o.reachable, o.overlay, o.vcam]);
  if (box.dataset.sig !== sig) { box.dataset.sig = sig; box.replaceChildren(el('h3', null, ''), ...rows); box.querySelector('h3').append(icon('link'), '健康自检 '); box.querySelector('h3').append(el('span', 'hint', '每 5 秒刷新')); }
}
setInterval(async () => { try { if (health && document.querySelector('.page[data-page=check].on')) renderCheck(health); } catch {} }, 2000);

// 开始 / 结束开播（PROP-11）
let endArmed = null;
$('btn-live-start').addEventListener('click', async () => { const wasEnded = !!view?.state?.endedAt; const j = await postAction('startStream'); if (j.ok) toast(wasEnded ? '新一场开始！上一场已归档（可恢复）' : '开播啦！总时长开始计时', 'play'); });
$('btn-live-end').addEventListener('click', () => {
  const b = $('btn-live-end');
  if (endArmed) { clearTimeout(endArmed); endArmed = null; b.classList.remove('armed'); b.querySelector('.lbl').textContent = '结束开播'; postAction('endStream').then((j) => { if (j.ok) { const t = deriveTimers(view.state); toast('已结束开播 · 总时长 ' + fmt.hms(t.wallMs) + ' · 唱了 ' + view.state.sung.length + ' 首', 'export'); setTimeout(() => { if (confirm('现在导出本场复盘吗？（也可以之后在「场次」页导出）')) window.open('/recap', '_blank'); }, 600); } }); }
  else { b.classList.add('armed'); b.querySelector('.lbl').textContent = '再点一次确认结束'; endArmed = setTimeout(() => { endArmed = null; b.classList.remove('armed'); b.querySelector('.lbl').textContent = '结束开播'; }, 3000); }
});

// 歌单导入（网易云 / QQ 音乐）
$('import-btn').addEventListener('click', async () => {
  const input = $('import-url'), button = $('import-btn'), before = input.value;
  if (!before.trim()) return toast('先粘贴歌单链接', 'warning');
  if (button.disabled) return;
  button.disabled = true;
  toast('正在拉取歌单…', 'export', 4000);
  const r = await postJson('/library/import', { url: before.trim() });
  button.disabled = false;
  if (!r.ok) return;
  toast('「' + r.name + '」导入 ' + r.added + ' 首' + (r.skipped ? '，跳过重复或超长歌名 ' + r.skipped + ' 首' : ''), 'check', 4000);
  if (input.value === before) input.value = '';
  renderLibrary();
});

// ---------- 分页 / 布局页 / 动作 ----------
document.addEventListener('click', (e) => {
  const tab = e.target.closest('.tab'); if (tab) { document.querySelectorAll('.tab').forEach((t) => t.classList.toggle('on', t === tab)); document.querySelectorAll('.page').forEach((p) => p.classList.toggle('on', p.dataset.page === tab.dataset.tab)); if (tab.dataset.tab === 'stats') { if (statsTimer) { clearTimeout(statsTimer); statsTimer = null; } loadStatistics(); } return; }
});
function openEditor() {
  const url = '/overlay/index.html?edit=1';
  let w = null; try { w = window.open('', 'layout'); } catch {}
  if (w && !w.closed) { let isEditor = false; try { isEditor = String(w.location.href).includes('/overlay/'); } catch {} if (isEditor) { try { w.focus(); } catch {} return; } try { w.location.href = url; w.focus(); return; } catch {} }
  window.open(url, 'layout', 'width=1000,height=1000');
}
$('open-editor').addEventListener('click', openEditor);
document.querySelector('.preview').addEventListener('click', openEditor);
$('hide-overlay').addEventListener('click', async () => { const j = await postAction('toggleHidden'); if (j.ok) toast(view?.state?.hidden ? '叠层已隐藏（F9 或再点恢复）' : '叠层已恢复', 'warning'); });
$('reset-layout').addEventListener('click', async () => { const d = await (await fetch('/settings/defaults')).json(); if (d.layout) { await fetch('/settings', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ layout: d.layout }) }); toast('已恢复默认布局', 'reset'); } });
$('approve-all').addEventListener('click', async () => { let n = 0; for (const p of [...(view?.state.pending || [])]) { const j = await postAction('approve', { requestId: p.requestId }); if (j.ok) n++; } toast('已通过 ' + n + ' 条', 'check'); });
// 重置：二段式确认（第一次按变色，3 秒内再按才执行）
let resetArmed = null;
document.addEventListener('click', async (e) => {
  const b = e.target.closest('[data-action]'); if (!b) return;
  const a = b.dataset.action;
  if (a === 'reset') {
    if (resetArmed) { clearTimeout(resetArmed); resetArmed = null; $('btn-reset').classList.remove('armed'); $('btn-reset').querySelector('.lbl').textContent = '重置本场'; postAction('reset').then((j) => { if (j.ok) toast('已重置本场', 'reset'); }); }
    else { $('btn-reset').classList.add('armed'); $('btn-reset').querySelector('.lbl').textContent = '再点一次确认（3 秒内）'; toast('再按一次才会真的重置', 'warning'); resetArmed = setTimeout(() => { resetArmed = null; $('btn-reset').classList.remove('armed'); $('btn-reset').querySelector('.lbl').textContent = '重置本场'; }, 3000); }
    return;
  }
  if (a === 'dismissRestore') { postAction('dismissRestore'); return; }
  if (a === 'addSong' || a === 'addBlindbox') {
    const input = $(a === 'addSong' ? 'add-song' : 'add-tag');
    const before = input.value;
    if (b.disabled || !before.trim() || !input.reportValidity()) return;
    b.disabled = true;
    const result = await postAction(a, { value: before.trim() });
    b.disabled = false;
    if (result.ok && input.value === before) {
      input.value = '';
      input.dispatchEvent(new Event('input'));
      if (document.activeElement === b || document.activeElement === document.body) input.focus();
    }
    return;
  }
  if (a === 'bulkAdd' || a === 'libAdd') {
    const bulk = a === 'bulkAdd';
    const input = $(bulk ? 'bulk' : 'lib-title');
    const value = input.value.trim();
    if (b.disabled || !value || !input.reportValidity()) return;
    const fields = bulk ? [input] : [input, $('lib-tags'), $('lib-artist'), $('lib-cue')];
    const before = fields.map(field => field.value);
    const body = bulk ? { op: 'bulk', text: value } : {
      op: 'add', title: value,
      tags: $('lib-tags').value.split(/[,，、]/).map(tag => tag.trim()).filter(Boolean),
      artist: $('lib-artist').value.trim(), cue: $('lib-cue').value.trim(),
    };
    b.disabled = true;
    const result = await saveLibrary(body);
    b.disabled = false;
    if (!result.ok) return;
    if (fields.every((field, i) => field.value === before[i])) {
      fields.forEach(field => { field.value = ''; });
      input.dispatchEvent(new Event('input'));
    }
    toast('已保存，曲库共 ' + result.count + ' 首', 'check');
    return;
  }
  if (a === 'exportRecap') { window.open('/recap', '_blank'); return; }
  postAction(a);
});
