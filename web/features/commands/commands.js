/**
 * Structured AI command builder feature backed by /api/tools schemas.
 */

import { callTool, fetchToolSchemas } from '../../shared/api.js';
import { appState } from '../../shared/state.js';

const toolSchemas = new Map();

function buildSchemaForm(schema, cmdFields, consoleArgs) {
  const props = schema?.inputSchema?.properties || {};
  const required = new Set(schema?.inputSchema?.required || []);
  const entries = Object.entries(props);
  if (entries.length === 0) {
    consoleArgs.value = '{}';
    return;
  }

  const state = {};
  for (const [key, prop] of entries) {
    if (!required.has(key) && key !== 'object' && key !== 'brush' && key !== 'operation') continue;
    if (prop.enum && prop.enum.length > 0) state[key] = prop.enum[0];
    else if (prop.type === 'boolean') state[key] = false;
    else if (prop.type === 'integer') state[key] = prop.minimum ?? 1;
    else if (prop.type === 'number') state[key] = prop.minimum ?? 0.5;
    else if (prop.type === 'array') state[key] = prop.minItems === 3 ? [0, 0, 0] : [];
    else if (prop.type === 'object') state[key] = {};
    else if (key === 'object' && appState.latestState?.active_object) state[key] = appState.latestState.active_object;
    else state[key] = '';
  }

  for (const [key, prop] of entries.slice(0, 8)) {
    const row = document.createElement('div');
    row.className = 'cmd-row';
    const label = document.createElement('span');
    label.className = 'cmd-label';
    label.textContent = key + (required.has(key) ? '*' : '');
    row.appendChild(label);

    let input;
    if (prop.enum && prop.enum.length > 0) {
      input = document.createElement('select');
      input.className = 'cmd-field';
      if (!required.has(key)) {
        const emptyOpt = document.createElement('option');
        emptyOpt.value = '';
        emptyOpt.textContent = '(unset)';
        input.appendChild(emptyOpt);
      }
      for (const v of prop.enum) {
        const opt = document.createElement('option');
        opt.value = v;
        opt.textContent = v;
        input.appendChild(opt);
      }
      if (state[key] !== undefined) input.value = state[key];
      input.addEventListener('change', () => {
        if (input.value === '') delete state[key];
        else state[key] = input.value;
        consoleArgs.value = JSON.stringify(state);
      });
    } else if (prop.type === 'boolean') {
      input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = Boolean(state[key]);
      input.addEventListener('change', () => {
        state[key] = input.checked;
        consoleArgs.value = JSON.stringify(state);
      });
    } else if (prop.type === 'number' || prop.type === 'integer') {
      input = document.createElement('input');
      input.className = 'cmd-field';
      input.type = 'number';
      input.step = prop.type === 'integer' ? '1' : '0.05';
      if (state[key] !== undefined) input.value = String(state[key]);
      input.addEventListener('input', () => {
        if (input.value === '') delete state[key];
        else state[key] = prop.type === 'integer' ? parseInt(input.value, 10) : parseFloat(input.value);
        consoleArgs.value = JSON.stringify(state);
      });
    } else {
      input = document.createElement('input');
      input.className = 'cmd-field';
      input.type = 'text';
      const isJsonType = prop.type === 'array' || prop.type === 'object' || Array.isArray(prop.type);
      input.placeholder = isJsonType ? 'JSON' : key;
      if (state[key] !== undefined) {
        input.value = typeof state[key] === 'string' ? state[key] : JSON.stringify(state[key]);
      }
      input.addEventListener('input', () => {
        const raw = input.value.trim();
        if (!raw) {
          delete state[key];
        } else if (isJsonType) {
          try { state[key] = JSON.parse(raw); } catch { return; }
        } else {
          state[key] = raw;
        }
        consoleArgs.value = JSON.stringify(state);
      });
    }
    row.appendChild(input);
    cmdFields.appendChild(row);
  }

  consoleArgs.value = JSON.stringify(state);
}

const PRESET_JSON = {
  select_elements: { query: 'by_normal', direction: [0, 0, 1] },
  set_material: { material_name: 'OakWood', base_color: [0.62, 0.42, 0.24, 1.0], roughness: 0.45 },
  add_armature: {
    name: 'Rig',
    bones: [
      { name: 'Root', head: [0, 0, 0], tail: [0, 0, 1] },
      { name: 'Upper', parent: 'Root', head: [0, 0, 1], tail: [0, 0, 2] },
    ],
  },
  edit_armature: { operation: 'add_bone', armature: 'Rig', bone: 'Tip', parent: 'Upper', head: [0, 0, 2], tail: [0, 0, 2.8] },
  pose_bone: { armature: 'Rig', bone: 'Upper', rotation_deg: [0, 45, 0] },
  skin_mesh: { operation: 'bind_auto', mesh: 'Cylinder', armature: 'Rig' },
  shape_key_ops: { operation: 'add', object: 'Cube', name: 'Lift', offset: [0, 0, 0.3], value: 0.5 },
  animation_ops: { operation: 'set_frame', frame: 12 },
};

const NUMERIC_PRESETS = {
  extrude_region: [
    { id: 'f-ext-n', label: 'Along Normal', key: 'along_normal', step: '0.1', val: '0.5', parse: parseFloat, fallback: 0 },
    { id: 'f-ext-s', label: 'Scale', key: 'scale', step: '0.1', val: '1.0', parse: parseFloat, fallback: 1 },
  ],
  bevel: [
    { id: 'f-bev-o', label: 'Offset', key: 'offset', step: '0.01', val: '0.03', parse: parseFloat, fallback: 0.03 },
    { id: 'f-bev-s', label: 'Segments', key: 'segments', step: '1', val: '2', parse: (v) => parseInt(v, 10), fallback: 2 },
  ],
  inset_faces: [
    { id: 'f-ins-t', label: 'Thickness', key: 'thickness', step: '0.02', val: '0.08', parse: parseFloat, fallback: 0.08 },
    { id: 'f-ins-d', label: 'Depth', key: 'depth', step: '0.02', val: '0.0', parse: parseFloat, fallback: 0.0 },
  ],
  loop_cut: [
    { id: 'f-lc-c', label: 'Cuts', key: 'cuts', step: '1', val: '1', parse: (v) => parseInt(v, 10), fallback: 1 },
    { id: 'f-lc-s', label: 'Slide', key: 'slide', step: '0.1', val: '0.0', parse: parseFloat, fallback: 0.0 },
  ],
  subdivide: [
    { id: 'f-sub-c', label: 'Cuts', key: 'cuts', step: '1', val: '1', parse: (v) => parseInt(v, 10), fallback: 1 },
    { id: 'f-sub-s', label: 'Smoothness', key: 'smoothness', step: '0.1', val: '0.0', parse: parseFloat, fallback: 0.0 },
  ],
};

function renderCommandForm(cmdToolSelect, cmdFields, consoleArgs) {
  const tool = cmdToolSelect.value;
  const description = document.getElementById('cmd-description');
  description.textContent = toolSchemas.get(tool)?.description || '';
  description.hidden = !description.textContent;
  cmdFields.innerHTML = '';

  if (tool === 'add_primitive') {
    cmdFields.innerHTML = `
      <div class="cmd-row">
        <span class="cmd-label">Primitive</span>
        <select id="f-prim-type" class="cmd-field">
          <option value="torus">Torus</option>
          <option value="cube">Cube</option>
          <option value="uv_sphere">UV Sphere</option>
          <option value="icosphere">Icosphere</option>
          <option value="cylinder">Cylinder</option>
          <option value="cone">Cone</option>
          <option value="plane">Plane</option>
        </select>
      </div>
      <div class="cmd-row">
        <span class="cmd-label">Major Radius</span>
        <input id="f-maj-r" class="cmd-field" type="number" step="0.1" value="1.0" />
      </div>
      <div class="cmd-row">
        <span class="cmd-label">Minor Radius</span>
        <input id="f-min-r" class="cmd-field" type="number" step="0.05" value="0.3" />
      </div>
    `;
    const syncPrim = () => {
      const p = document.getElementById('f-prim-type').value;
      const maj = parseFloat(document.getElementById('f-maj-r').value) || 1.0;
      const min = parseFloat(document.getElementById('f-min-r').value) || 0.3;
      const obj = p === 'torus'
        ? { type: 'torus', major_radius: maj, minor_radius: min }
        : p === 'cube' || p === 'plane'
        ? { type: p, size: maj }
        : { type: p, radius: maj };
      consoleArgs.value = JSON.stringify(obj);
    };
    cmdFields.querySelectorAll('input, select').forEach((el) => el.addEventListener('input', syncPrim));
    syncPrim();
  } else if (NUMERIC_PRESETS[tool]) {
    const defs = NUMERIC_PRESETS[tool];
    cmdFields.innerHTML = defs
      .map((d) => `<div class="cmd-row"><span class="cmd-label">${d.label}</span><input id="${d.id}" class="cmd-field" type="number" step="${d.step}" value="${d.val}" /></div>`)
      .join('');
    const sync = () => {
      const obj = {};
      for (const d of defs) {
        const parsed = d.parse(document.getElementById(d.id).value);
        obj[d.key] = Number.isNaN(parsed) ? d.fallback : parsed;
      }
      consoleArgs.value = JSON.stringify(obj);
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (PRESET_JSON[tool]) {
    consoleArgs.value = JSON.stringify(PRESET_JSON[tool]);
  } else if (toolSchemas.has(tool)) {
    buildSchemaForm(toolSchemas.get(tool), cmdFields, consoleArgs);
  }
}

export async function initCommands() {
  const cmdToolSelect = document.getElementById('cmd-tool-select');
  const cmdFields = document.getElementById('cmd-fields');
  const consoleArgs = document.getElementById('console-args');
  if (!cmdToolSelect || !cmdFields || !consoleArgs) return;

  cmdToolSelect.addEventListener('change', () => renderCommandForm(cmdToolSelect, cmdFields, consoleArgs));
  renderCommandForm(cmdToolSelect, cmdFields, consoleArgs);

  document.getElementById('console-run')?.addEventListener('click', async () => {
    const selected = cmdToolSelect.value;
    const outEl = document.getElementById('console-out');
    try {
      const parsed = JSON.parse(consoleArgs.value || '{}');
      const name = selected === 'custom_json' ? parsed.name || 'get_scene_info' : selected;
      const args = selected === 'custom_json' ? parsed.arguments || parsed : parsed;
      const res = await callTool(name, args);
      outEl.classList.remove('hidden');
      outEl.textContent = res.ok ? res.text : `Error: ${res.error}`;
    } catch (err) {
      outEl.classList.remove('hidden');
      outEl.textContent = String(err);
    }
  });

  const tools = await fetchToolSchemas();
  if (tools.length === 0) return;

  const prev = cmdToolSelect.value;
  toolSchemas.clear();
  cmdToolSelect.innerHTML = '';
  for (const t of tools) {
    toolSchemas.set(t.name, t);
    const opt = document.createElement('option');
    opt.value = t.name;
    const words = t.name.replaceAll('_', ' ');
    opt.textContent = words.charAt(0).toUpperCase() + words.slice(1);
    if (t.description) opt.title = t.description;
    cmdToolSelect.appendChild(opt);
  }
  const customOpt = document.createElement('option');
  customOpt.value = 'custom_json';
  customOpt.textContent = 'Custom JSON…';
  cmdToolSelect.appendChild(customOpt);

  if (prev && (toolSchemas.has(prev) || prev === 'custom_json')) {
    cmdToolSelect.value = prev;
  }
  renderCommandForm(cmdToolSelect, cmdFields, consoleArgs);
}
