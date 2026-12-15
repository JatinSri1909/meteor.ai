/**
 * Scene outliner feature: compact single-line object list, search filter, selection, and visibility toggles.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';
import { appState } from '../../shared/state.js';

const ICON_CUBE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/><polyline points="3.27 6.96 12 12.01 20.73 6.96"/><line x1="12" y1="22.08" x2="12" y2="12"/></svg>`;
const ICON_LIGHT = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>`;
const ICON_CAMERA = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>`;
const ICON_ARMATURE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8 8l8 8"/></svg>`;
const ICON_CURVE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 18C8 6 16 18 20 6"/><circle cx="4" cy="18" r="1.5"/><circle cx="20" cy="6" r="1.5"/></svg>`;
const ICON_EYE_ON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>`;
const ICON_EYE_OFF = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg>`;

function iconForKind(kind) {
  if (kind === 'light') return ICON_LIGHT;
  if (kind === 'camera') return ICON_CAMERA;
  if (kind === 'armature') return ICON_ARMATURE;
  if (kind === 'curve') return ICON_CURVE;
  return ICON_CUBE;
}

const rowHeight = 29;
let lastWindowKey;

function renderOutliner(payload) {
  const list = document.getElementById('outliner-list');
  if (!list) return;

  const focused = document.activeElement?.closest('.outliner-item');
  const focusedName = focused?.dataset.object;
  const focusSelector = document.activeElement?.classList.contains('vis-btn') ? '.vis-btn' : '.outliner-left';
  const countEl = document.getElementById('scene-object-count');
  if (countEl) countEl.textContent = payload.objects.length.toLocaleString();

  const filter = appState.sceneFilterText;
  const filtered = payload.objects.filter((obj) => !filter || obj.name.toLowerCase().includes(filter));
  const scroll = list.closest('.sidebar-body-inner');
  const virtual = filtered.length > 100;
  const offset = virtual ? Math.max(0, scroll.getBoundingClientRect().top - list.getBoundingClientRect().top) : 0;
  const first = virtual ? Math.max(0, Math.min(filtered.length - 1, Math.floor(offset / rowHeight) - 8)) : 0;
  const end = virtual ? Math.min(filtered.length, first + Math.ceil(scroll.clientHeight / rowHeight) + 18) : filtered.length;
  const rows = filtered.slice(first, end);
  const key = JSON.stringify([first, end, filtered.length, filter, rows.map(o => [o.name, o.kind, o.is_active, o.visible])]);
  if (key === lastWindowKey) return;
  lastWindowKey = key;
  list.replaceChildren();
  list.classList.toggle('virtualized', virtual);

  if (filtered.length === 0) {
    const message = document.createElement('p');
    message.className = 'list-empty';
    message.textContent = filter ? 'No matching objects.' : 'No objects yet.';
    list.append(message);
    return;
  }

  function spacer(count) {
    const element = document.createElement('div');
    element.style.height = `${count * rowHeight}px`;
    element.setAttribute('aria-hidden', 'true');
    list.append(element);
  }
  if (virtual) spacer(first);
  for (const obj of rows) {
    const item = document.createElement('div');
    item.className = 'outliner-item' + (obj.is_active ? ' active' : '');
    item.dataset.object = obj.name;
    item.innerHTML = `
      <button type="button" class="outliner-left">
        ${iconForKind(obj.kind)}
        <span class="outliner-name"></span>
      </button>
      <div class="outliner-actions">
        <button type="button" class="vis-btn ${obj.visible ? '' : 'is-hidden'}">
          ${obj.visible ? ICON_EYE_ON : ICON_EYE_OFF}
        </button>
      </div>
    `;
    item.querySelector('.outliner-name').textContent = obj.name;

    const selectBtn = item.querySelector('.outliner-left');
    selectBtn.setAttribute('aria-current', obj.is_active ? 'true' : 'false');
    selectBtn.title = `${obj.name} (${obj.kind.replaceAll('_', ' ')})`;
    selectBtn.addEventListener('click', () =>
      callTool('object_ops', { operation: 'select_active', object: obj.name })
    );

    const visBtn = item.querySelector('.vis-btn');
    visBtn.title = `${obj.visible ? 'Hide' : 'Show'} ${obj.name}`;
    visBtn.setAttribute('aria-label', visBtn.title);
    visBtn.addEventListener('click', () =>
      callTool('object_transform', { object: obj.name, visible: !obj.visible })
    );

    list.append(item);
    if (obj.name === focusedName) item.querySelector(focusSelector)?.focus({ preventScroll: true });
  }
  if (virtual) spacer(filtered.length - end);
}

export function initOutliner() {
  on('scene:updated', renderOutliner);
  const scroll = document.getElementById('outliner-list').closest('.sidebar-body-inner');
  const refresh = () => { if (appState.latestState) renderOutliner(appState.latestState); };
  scroll.addEventListener('scroll', refresh, { passive: true });
  new ResizeObserver(refresh).observe(scroll);
  document.getElementById('scene-filter')?.addEventListener('input', (e) => {
    scroll.scrollTop = 0;
    appState.sceneFilterText = e.target.value.trim().toLowerCase();
    if (appState.latestState) renderOutliner(appState.latestState);
  });
}
