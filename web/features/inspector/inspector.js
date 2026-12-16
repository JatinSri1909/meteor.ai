/**
 * Object Inspector feature: transform, materials, modifiers, and shape keys.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';

function xyzRow(field, label, arr) {
  const axes = ['x', 'y', 'z'];
  const inputs = axes
    .map(
      (ax, i) => `
      <div class="xyz-input-wrap">
        <span class="xyz-axis ${ax}">${ax.toUpperCase()}</span>
        <input class="xyz-input" type="number" step="0.05" aria-label="${label} ${ax.toUpperCase()}" data-field="${field}" data-idx="${i}" value="${arr[i].toFixed(2)}" />
      </div>
    `
    )
    .join('');
  return `
    <div class="t-row">
      <span class="t-label">${label}</span>
      <div class="xyz-group">${inputs}</div>
    </div>
  `;
}

function renderProperties(payload) {
  const props = document.getElementById('props-body');
  const matsEl = document.getElementById('materials-body');
  const mods = document.getElementById('modifiers-body');
  const skEl = document.getElementById('shape-keys-body');
  const active = payload.objects.find((o) => o.name === payload.active_object);

  document.getElementById('inspector-empty').hidden = Boolean(active);
  document.getElementById('object-details').hidden = !active;
  document.getElementById('add-modifier-select').disabled =
    !active || !['mesh', 'curve', 'text', 'instance'].includes(active.kind);

  if (!active) {
    props.className = 'insp-body muted-text';
    props.textContent = 'Select an object';
    matsEl.className = 'insp-body muted-text';
    matsEl.textContent = 'None';
    mods.className = 'insp-body muted-text';
    mods.textContent = 'No modifiers';
    if (skEl) {
      skEl.className = 'insp-body muted-text';
      skEl.textContent = 'No shape keys';
    }
    return;
  }

  props.className = 'insp-body';
  props.innerHTML = `
    <div class="prop-obj-row">
      <span class="prop-obj-name"></span>
      <span class="prop-obj-kind"></span>
    </div>
    ${xyzRow('location', 'Position', active.location)}
    ${xyzRow('rotation_deg', 'Rotation', active.rotation_deg)}
    ${xyzRow('scale', 'Scale', active.scale)}
  `;

  const hasChildren = (payload.objects || []).some((o) => o.parent === active.name);
  const kindLabel = active.kind === 'empty' && hasChildren ? 'group' : active.kind;
  const selCount = (payload.selected_objects || []).length;
  props.querySelector('.prop-obj-name').textContent = selCount > 1
    ? `${active.name} (+${selCount - 1} more)`
    : active.name;
  props.querySelector('.prop-obj-kind').textContent = active.parent
    ? `${kindLabel} • in ${active.parent}`
    : kindLabel;
  props.querySelectorAll('.xyz-input').forEach((inp) => {
    inp.addEventListener('change', () => {
      const field = inp.dataset.field;
      const idx = Number(inp.dataset.idx);
      const next = [...active[field]];
      next[idx] = Number(inp.value) || 0;
      callTool('object_transform', { object: active.name, [field]: next });
    });
  });

  const matList = active.materials || [];
  if (matList.length === 0) {
    matsEl.className = 'insp-body muted-text';
    matsEl.textContent = 'No materials assigned';
  } else {
    matsEl.className = 'insp-body';
    matsEl.innerHTML = matList
      .map((m) => {
        const rgb = m.base_color.slice(0, 3).map((v) => Math.round(v * 255));
        return `
          <div class="mat-row">
            <div class="mat-left">
              <div class="mat-swatch" style="background: rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]});"></div>
              <span class="mat-name">${m.name}</span>
            </div>
            <span class="mat-meta">M ${m.metallic.toFixed(2)} &bull; R ${m.roughness.toFixed(2)}</span>
          </div>
        `;
      })
      .join('');
  }

  if (active.modifiers.length === 0) {
    mods.className = 'insp-body muted-text';
    mods.textContent = 'No modifiers';
  } else {
    mods.className = 'insp-body';
    mods.innerHTML = '';
    active.modifiers.forEach((m, idx) => {
      const el = document.createElement('div');
      el.className = 'mod-row';
      el.innerHTML = `
        <span class="mod-title">${m.type}</span>
        <div class="mod-actions">
          <button class="mini-btn mod-apply">Apply</button>
          <button class="mini-btn danger mod-del">Remove</button>
        </div>
      `;
      el.querySelector('.mod-apply').addEventListener('click', () =>
        callTool('modifier_ops', { object: active.name, operation: 'apply', index: idx })
      );
      el.querySelector('.mod-del').addEventListener('click', () =>
        callTool('modifier_ops', { object: active.name, operation: 'remove', index: idx })
      );
      mods.appendChild(el);
    });
  }

  if (skEl) {
    const sks = active.shape_keys || [];
    if (sks.length === 0) {
      skEl.className = 'insp-body muted-text';
      skEl.textContent = 'No shape keys';
    } else {
      skEl.className = 'insp-body';
      skEl.innerHTML = '';
      for (const sk of sks) {
        const row = document.createElement('div');
        row.className = 'sk-row';
        row.innerHTML = `
          <div class="sk-head">
            <span>${sk.name}</span>
            <span class="sk-val">${Number(sk.value).toFixed(2)}</span>
          </div>
          <input class="fx-slider" type="range" min="${sk.min ?? 0}" max="${sk.max ?? 1}" step="0.01" value="${sk.value}" />
        `;
        const slider = row.querySelector('input');
        const valSpan = row.querySelector('.sk-val');
        slider.addEventListener('input', () => {
          valSpan.textContent = Number(slider.value).toFixed(2);
        });
        slider.addEventListener('change', () => {
          callTool('shape_key_ops', {
            operation: 'set_value',
            object: active.name,
            name: sk.name,
            value: parseFloat(slider.value) || 0,
          });
        });
        skEl.appendChild(row);
      }
    }
  }
}

export function initInspector() {
  on('scene:updated', renderProperties);
  document.getElementById('add-modifier-select')?.addEventListener('change', (e) => {
    const val = e.target.value;
    if (!val) return;
    const mod = val === 'mirror' ? { type: 'mirror', axis_x: true } : { type: val };
    callTool('add_modifier', mod);
    e.target.value = '';
  });
}
