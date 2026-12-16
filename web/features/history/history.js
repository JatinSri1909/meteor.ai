/**
 * Tool execution history timeline feature.
 */

import { on } from '../../shared/events.js';
import { icon, primitiveIcon } from '../../shared/icons.js';

const HISTORY_META = {
  add_primitive: { label: 'Create Mesh' },
  set_mode: { label: 'Switch Mode', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>' },
  set_material: { label: 'Material', icon: icon('material') },
  bevel: { label: 'Bevel', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="4" y="4" width="16" height="16" rx="4"/></svg>' },
  select_elements: { label: 'Select', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M3 3l7.07 16.97 2.51-7.39 7.39-2.51L3 3z"/></svg>' },
  extrude_region: { label: 'Extrude', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="4" y="10" width="16" height="10" rx="1"/><path d="M12 10V3m-3 3l3-3 3 3"/></svg>' },
  inset_faces: { label: 'Inset', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="3" width="18" height="18" rx="2"/><rect x="8" y="8" width="8" height="8" rx="1"/></svg>' },
  transform_selection: { label: 'Transform', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polyline points="5 9 2 12 5 15"/><polyline points="9 5 12 2 15 5"/><polyline points="15 19 12 22 9 19"/><polyline points="19 9 22 12 19 15"/><line x1="2" y1="12" x2="22" y2="12"/><line x1="12" y1="2" x2="12" y2="22"/></svg>' },
  add_modifier: { label: 'Modifier', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/></svg>' },
  object_ops: { label: 'Object Action', icon: icon('select') },
  object_transform: { label: 'Transform Object', icon: icon('transform') },
  undo: { label: 'Undo', icon: icon('undo') },
  redo: { label: 'Redo', icon: icon('redo') },
  sculpt_stroke: { label: 'Sculpt Stroke', icon: icon('sculpt') },
  voxel_remesh: { label: 'Voxel Remesh', icon: icon('remesh') },
  add_camera: { label: 'Add Camera', icon: icon('camera') },
  add_light: { label: 'Add Light', icon: icon('light') },
  animation_ops: { label: 'Animation', icon: icon('animation') },
};

const OBJECT_ACTIONS = {
  group: ['Group', 'group'],
  ungroup: ['Ungroup', 'ungroup'],
  rename: ['Rename', 'rename'],
  delete: ['Delete', 'delete'],
  duplicate: ['Duplicate', 'duplicate'],
  select: ['Select', 'select'],
  select_active: ['Select', 'select'],
};

const DEFAULT_ICON = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="5"/></svg>';

function renderLog(entries) {
  const logEl = document.getElementById('tool-log');
  if (!logEl) return;
  logEl.innerHTML = '';
  if (!entries || entries.length === 0) {
    logEl.innerHTML = '<p class="list-empty">No actions yet.</p>';
    return;
  }
  for (const e of entries) {
    const action = e.tool === 'object_ops' && Object.hasOwn(OBJECT_ACTIONS, e.operation)
      ? OBJECT_ACTIONS[e.operation] : null;
    const tool = Object.hasOwn(HISTORY_META, e.tool) ? HISTORY_META[e.tool] : null;
    const meta = action ? { label: action[0], icon: icon(action[1]) }
      : tool || { label: e.tool, icon: DEFAULT_ICON };
    const historyIcon = e.tool === 'add_primitive' ? primitiveIcon(e.source_primitive) : meta.icon;
    const div = document.createElement('div');
    div.className = 'hist-item' + (e.ok ? '' : ' err');
    div.innerHTML = `
      <span class="hist-icon" aria-hidden="true">${historyIcon}</span>
      <div style="min-width:0;">
        <div class="hist-title"></div>
        <div class="hist-sub"></div>
      </div>
    `;
    div.querySelector('.hist-title').textContent = meta.label;
    div.querySelector('.hist-sub').textContent = e.message;
    logEl.appendChild(div);
  }
}

export function initHistory() {
  on('tool_log:updated', renderLog);
}
