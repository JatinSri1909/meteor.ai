/**
 * Theme persistence and dust-dissolve theme transition effect.
 */

const THEME_KEY = 'meteor.theme';

function organicNoise(x, y) {
  const s1 = Math.sin(x * 0.032 + y * 0.022);
  const s2 = Math.cos(x * 0.068 - y * 0.058);
  const s3 = Math.sin((x + y) * 0.11);
  return (s1 * 0.5 + s2 * 0.3 + s3 * 0.2) * 0.5 + 0.5;
}

function snapshotViewportToCanvas(targetCanvas, w, h, isDark) {
  const c = targetCanvas.getContext('2d');
  if (!c) return;

  const bodyStyle = getComputedStyle(document.body);
  c.fillStyle = bodyStyle.backgroundColor || '#111111';
  c.fillRect(0, 0, w, h);

  document.body.querySelectorAll('*').forEach((el) => {
    if (el.dataset.dustOverlay === 'true') return;
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || st.opacity === '0') return;

    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return;
    if (r.bottom < 0 || r.top > h || r.right < 0 || r.left > w) return;

    if (el.tagName === 'CANVAS') {
      try { c.drawImage(el, r.left, r.top, r.width, r.height); } catch {}
      return;
    }

    const bg = st.backgroundColor;
    const hasBg = bg && bg !== 'rgba(0, 0, 0, 0)' && bg !== 'transparent';
    const borderW = parseFloat(st.borderTopWidth) || 0;
    const borderColor = st.borderTopColor;
    const radius = parseFloat(st.borderTopLeftRadius) || 0;

    if (hasBg) {
      c.fillStyle = bg;
      c.beginPath();
      c.roundRect(r.left, r.top, r.width, r.height, radius);
      c.fill();
    }

    if (borderW > 0 && borderColor && borderColor !== 'rgba(0, 0, 0, 0)') {
      c.strokeStyle = borderColor;
      c.lineWidth = borderW;
      c.beginPath();
      c.roundRect(r.left + 0.5, r.top + 0.5, r.width - 1, r.height - 1, radius);
      c.stroke();
    }

    if (el.tagName === 'INPUT' && el.type === 'range') {
      const min = Number(el.min || 0);
      const max = Number(el.max || 100);
      const val = Number(el.value || 0);
      const pct = max > min ? (val - min) / (max - min) : 0;
      const trackY = r.top + r.height / 2;

      c.fillStyle = isDark ? '#3a3a40' : '#d4d4d4';
      c.beginPath();
      c.roundRect(r.left, trackY - 2, r.width, 4, 2);
      c.fill();

      c.fillStyle = isDark ? '#f5f5f5' : '#111111';
      c.beginPath();
      c.roundRect(r.left, trackY - 2, r.width * pct, 4, 2);
      c.fill();

      c.beginPath();
      c.arc(r.left + r.width * pct, trackY, 7, 0, Math.PI * 2);
      c.fill();
    }
  });

  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let node;
  while ((node = walker.nextNode())) {
    const txt = node.nodeValue && node.nodeValue.trim();
    if (!txt) continue;
    const parent = node.parentElement;
    if (!parent || parent.dataset.dustOverlay === 'true') continue;

    const st = getComputedStyle(parent);
    if (st.display === 'none' || st.visibility === 'hidden' || st.opacity === '0') continue;

    const range = document.createRange();
    range.selectNodeContents(node);
    const tr = range.getBoundingClientRect();
    if (tr.width === 0 || tr.height === 0) continue;

    c.fillStyle = st.color;
    c.font = `${st.fontWeight} ${st.fontSize} ${st.fontFamily}`;
    c.textBaseline = 'middle';
    c.fillText(txt, tr.left, tr.top + tr.height / 2);
  }
}

function computeExpandTriggerAndVelocity(x, y, originX, originY, maxDist) {
  const norm = Math.hypot(x - originX, y - originY) / maxDist;
  const n = organicNoise(x, y);
  const trigger = Math.max(0, Math.min(0.56, norm * 0.42 + n * 0.18 + Math.random() * 0.05));
  const angle = Math.atan2(y - originY, x - originX) + (Math.random() - 0.5) * 0.9;
  const speed = 55 + Math.random() * 165;
  return {
    trigger,
    vx: Math.cos(angle) * speed + 35,
    vy: Math.sin(angle) * speed - 55,
  };
}

export function initThemeToggle() {
  const btn = document.getElementById('btn-theme-toggle');
  const logoImg = document.querySelector('.brand-logo img');
  let isDark = true;
  let busy = false;

  function applyTheme(nextDark, notify = true) {
    isDark = nextDark;
    document.documentElement.dataset.theme = nextDark ? 'dark' : 'light';
    if (btn) {
      const label = nextDark ? 'Switch to Light Mode' : 'Switch to Dark Mode';
      btn.title = label;
      btn.setAttribute('aria-label', label);
    }
    if (logoImg) {
      logoImg.src = nextDark ? '/logo-dark.png' : '/logo-light.png';
    }
    try {
      localStorage.setItem(THEME_KEY, nextDark ? 'dark' : 'light');
    } catch {}
    if (notify) {
      window.dispatchEvent(new CustomEvent('meteor:themechange', { detail: { isDark: nextDark } }));
    }
  }

  try {
    const saved = localStorage.getItem(THEME_KEY);
    applyTheme(saved !== 'light', false);
  } catch {
    applyTheme(true, false);
  }

  if (!btn) return;
  btn.addEventListener('click', (e) => {
    if (busy) return;
    busy = true;
    btn.disabled = true;

    const nextDark = !isDark;
    const rect = btn.getBoundingClientRect();
    const originX = e.clientX > 0 ? e.clientX : rect.left + rect.width / 2;
    const originY = e.clientY > 0 ? e.clientY : rect.top + rect.height / 2;

    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      applyTheme(nextDark, true);
      busy = false;
      btn.disabled = false;
      return;
    }

    const w = window.innerWidth;
    const h = window.innerHeight;
    const duration = 1400;
    const grainSize = 1.2;

    const intactCanvas = document.createElement('canvas');
    intactCanvas.width = w;
    intactCanvas.height = h;
    snapshotViewportToCanvas(intactCanvas, w, h, isDark);

    const overlay = document.createElement('canvas');
    overlay.width = w;
    overlay.height = h;
    overlay.dataset.dustOverlay = 'true';
    Object.assign(overlay.style, {
      position: 'fixed',
      inset: '0',
      width: '100%',
      height: '100%',
      pointerEvents: 'none',
      zIndex: '9999',
    });
    document.body.appendChild(overlay);

    const ctx = overlay.getContext('2d');
    const intactCtx = intactCanvas.getContext('2d');
    const imgData = intactCtx.getImageData(0, 0, w, h).data;
    const maxDist = Math.hypot(Math.max(originX, w - originX), Math.max(originY, h - originY)) || 1;

    const eroders = [];
    const motes = [];
    const step = 6;

    for (let y = 0; y < h; y += step) {
      for (let x = 0; x < w; x += step) {
        const idx = (y * w + x) * 4;
        const r = imgData[idx];
        const g = imgData[idx + 1];
        const b = imgData[idx + 2];

        const base = computeExpandTriggerAndVelocity(x, y, originX, originY, maxDist);
        eroders.push({ x, y, size: step + 3, trigger: base.trigger, done: false });

        if (Math.random() < 0.65) {
          motes.push({
            x: x + Math.random() * step,
            y: y + Math.random() * step,
            size: Math.max(0.55, grainSize * (0.45 + Math.random() * 0.65)),
            color: `rgb(${r},${g},${b})`,
            trigger: base.trigger + Math.random() * 0.03,
            vx: base.vx * (0.8 + Math.random() * 0.45),
            vy: base.vy * (0.8 + Math.random() * 0.45),
            phase: Math.random() * Math.PI * 2,
          });
        }
      }
    }

    ctx.drawImage(intactCanvas, 0, 0);
    applyTheme(nextDark, true);

    const start = performance.now();
    function frame(now) {
      const t = Math.min((now - start) / duration, 1);
      ctx.clearRect(0, 0, w, h);

      if (t <= 0.62) {
        for (let i = 0; i < eroders.length; i++) {
          const er = eroders[i];
          if (!er.done && t >= er.trigger) {
            er.done = true;
            intactCtx.clearRect(er.x - 1, er.y - 1, er.size, er.size);
          }
        }
        ctx.drawImage(intactCanvas, 0, 0);
      }

      for (let i = 0; i < motes.length; i++) {
        const m = motes[i];
        if (t < m.trigger) continue;
        const localP = (t - m.trigger) / 0.48;
        if (localP >= 1) continue;

        const ease = localP * localP;
        const swirl = Math.sin(localP * 8 + m.phase) * (10 * localP);
        const px = m.x + m.vx * ease + swirl;
        const py = m.y + m.vy * ease + Math.cos(localP * 6 + m.phase) * 5 * localP;
        const s = Math.max(0.4, m.size * (1 - localP * 0.5));

        ctx.globalAlpha = Math.pow(1 - localP, 1.35);
        ctx.fillStyle = m.color;
        ctx.fillRect(px, py, s, s);
      }
      ctx.globalAlpha = 1;

      if (t < 1) {
        requestAnimationFrame(frame);
      } else {
        overlay.remove();
        busy = false;
        btn.disabled = false;
      }
    }

    requestAnimationFrame(frame);
  });
}
