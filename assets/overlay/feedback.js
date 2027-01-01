const labels = { success: '点歌成功', pending: '等待确认', failed: '点歌失败' };
const displayMs = 3000;
const maxAge = 12000;
const maxWaiting = 3;
let unbind;

function parse(event) {
  try {
    return JSON.parse(event.data);
  } catch {
    return null;
  }
}

// OBS 按组件边界裁切。随身听的 x/y 是舞台百分比，宽高均以舞台宽度为基准。
function place(card, view) {
  const stage = document.getElementById('stage').getBoundingClientRect();
  if (!stage.width || !stage.height) return;
  const panel = view.state.settings?.layout?.panel || {};
  const scene = view.render?.walkman;
  const band = panel.form === 'band';
  let box = document.getElementById('panel').getBoundingClientRect();
  if ((panel.form ?? 'walkman') === 'walkman' && scene?.style === 'walkman' && scene.panel) {
    const { x, y, w, h } = scene.panel;
    box = {
      left: stage.left + stage.width * x / 100,
      top: stage.top + stage.height * y / 100,
      width: stage.width * w / 100,
      height: stage.width * h / 100,
    };
  }
  const left = Math.max(0, box.left - stage.left);
  const top = Math.max(0, box.top - stage.top);
  const right = Math.min(stage.width, box.left - stage.left + box.width);
  const bottom = Math.min(stage.height, box.top - stage.top + box.height);
  const width = (right - left) * (band ? 0.46 : 0.95);
  const height = bottom - top;
  // 横带靠右让出歌曲名，其余形态靠下，避开当前曲目。
  const font = Math.min(width / 15, height / (band ? 3.7 : 5.8), stage.width * 0.024);
  card.style.left = (band ? right - width - width * 0.025 : (left + right - width) / 2) + 'px';
  card.style.bottom = (stage.height - bottom + (band ? height / 2 : font * 0.35)) + 'px';
  card.style.width = width + 'px';
  card.style.fontSize = font + 'px';
  card.dataset.form = panel.form || 'walkman';

  const theme = ['sakura', 'lavender', 'mint', 'beige', 'custom'].includes(panel.theme) ? panel.theme : 'sakura';
  card.className = 'theme-' + theme;
  const custom = theme === 'custom' ? panel.custom : null;
  card.style.setProperty('--feedback-bg', custom?.bg || 'rgba(var(--rgb, 250,236,241), .98)');
  card.style.setProperty('--feedback-ink', custom?.ink || 'var(--ink, #6e5563)');
  card.style.setProperty('--feedback-accent', custom?.acc || 'var(--a1, #e8b4c4)');
}

export function bindRequestFeedback(events) {
  unbind?.();
  const card = document.getElementById('request-feedback');
  if (!card || new URLSearchParams(location.search).get('edit') === '1') return;
  const waiting = [];
  const seen = new Map();
  let view = { state: {} };
  let session;
  let current = null;
  let timer;
  let revealUntil = 0;

  function blocked() {
    return document.hidden || view.state.hidden || document.body.classList.contains('edit')
      || document.body.classList.contains('overlay-hidden');
  }

  function hide() {
    clearTimeout(timer);
    current = null;
    card.hidden = true;
  }

  function reset() {
    hide();
    waiting.length = 0;
  }

  function reposition() {
    if (current) place(card, view);
  }

  function showNext() {
    if (blocked()) return reset();
    if (current || !waiting.length) return;
    clearTimeout(timer);
    const now = Date.now();
    if (revealUntil > now) {
      timer = setTimeout(showNext, revealUntil - now);
      return;
    }
    while (waiting.length && now - waiting[0].at > maxAge) waiting.shift();
    if (!waiting.length) return;
    current = waiting.shift();
    const { status, nick, title, position, reason } = current;
    const ranked = status === 'success' && Number.isSafeInteger(position) && position > 0;
    card.dataset.status = status;
    document.getElementById('feedback-status').textContent = labels[status];
    document.getElementById('feedback-nick').textContent = nick;
    document.getElementById('feedback-title').textContent = title;
    document.getElementById('feedback-position').textContent = ranked ? '第 ' + position + ' 位' : '';
    document.getElementById('feedback-reason').textContent = reason === labels[status] ? '' : reason;
    reposition();
    void card.offsetWidth; // 连续两条也从淡入开始
    card.hidden = false;
    timer = setTimeout(() => {
      hide();
      showNext();
    }, displayMs);
  }

  function onState(event) {
    const next = parse(event);
    if (!next?.state) return;
    const state = next.state;
    const key = JSON.stringify([state.sessionId ?? next.sessionId, state.startedAt, state.endedAt]);
    if (session !== undefined && session !== key) {
      reset();
      seen.clear();
    }
    session = key;
    view = next;
    const duration = Number(state.settings?.revealSeconds ?? 3) * 1000;
    revealUntil = state.reveal?.at ? state.reveal.at + duration + 250 : 0;
    if (blocked()) return reset();
    if (current && revealUntil > Date.now()) {
      if (waiting.length < maxWaiting) waiting.unshift(current);
      hide();
    }
    if (current) queueMicrotask(reposition);
    else showNext();
  }

  function onFeedback(event) {
    if (blocked()) return reset();
    const item = parse(event);
    if (!item || typeof item.status !== 'string' || !Object.hasOwn(labels, item.status) || !Number.isFinite(item.at)
        || ['nick', 'title', 'reason', 'requestId'].some(key => typeof item[key] !== 'string')) return;
    if (Date.now() - item.at > maxAge || item.at < (view.state.startedAt ?? 0)) return;
    const id = item.requestId;
    if (id) {
      const previous = seen.get(id);
      if (previous && (previous !== 'pending' || item.status === 'pending')) return;
      seen.set(id, item.status);
      if (seen.size > 128) seen.delete(seen.keys().next().value);
      // 确认结果原位替换等待消息，避免排队后又播出过期的等待状态。
      const index = waiting.findIndex(entry => entry.requestId === id);
      if (index !== -1) {
        waiting[index] = item;
        return;
      }
      if (current?.requestId === id) {
        hide();
        waiting.unshift(item);
        return showNext();
      }
    }
    if (waiting.length >= maxWaiting) waiting.shift();
    waiting.push(item);
    showNext();
  }

  function onVisibility() {
    if (document.hidden) reset();
  }

  const observer = new ResizeObserver(reposition);
  observer.observe(document.getElementById('stage'));
  observer.observe(document.getElementById('panel'));
  document.addEventListener('visibilitychange', onVisibility);
  events.addEventListener('state', onState);
  events.addEventListener('request-feedback', onFeedback);
  unbind = () => {
    reset();
    observer.disconnect();
    document.removeEventListener('visibilitychange', onVisibility);
    events.removeEventListener('state', onState);
    events.removeEventListener('request-feedback', onFeedback);
  };
  return unbind;
}
