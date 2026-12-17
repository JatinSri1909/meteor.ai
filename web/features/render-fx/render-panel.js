/**
 * Render settings & Post-FX preview feature.
 */

import { callTool, fetchRenderPng } from '../../shared/api.js';
import { on } from '../../shared/events.js';
import { appState } from '../../shared/state.js';
import {
  applyPostFxPreview,
  controls,
  getActiveCamera,
  getActiveOrthoHeight,
  host,
  perspCamera,
  requestViewportRender,
  setActiveOrthoHeight,
  setActiveViewportCamera,
  updateCameraProjection,
} from '../viewport/engine.js';
import { syncSceneLightsAndEnv } from '../viewport/lighting.js';
import { snapViewportToCameraObject } from '../viewport/camera.js';
import { refreshFocusGuides } from '../viewport/scene-sync.js';

let fxDirty = false;

async function syncFxToServer() {
  const fx = appState.fx;
  const motionSamples = parseInt(document.getElementById('fx-motion-samples')?.value || '8', 10) || 8;
  const res = await callTool('set_render_settings', {
    lighting: fx.lighting,
    shadows: fx.shadows,
    ao: fx.ao,
    bloom: fx.bloom,
    pixel_size: fx.pixel_size,
    exposure: fx.exposure,
    shutter_frames: fx.shutter_frames ?? 0.0,
    motion_samples: motionSamples,
  });
  if (res?.ok) fxDirty = false;
  return res;
}

function syncRenderPanel(payload) {
  const r = payload.render || {};
  const fx = appState.fx;
  if (!fxDirty) {
  fx.lighting = Boolean(r.lighting);
  fx.shadows = r.shadows !== false;
  fx.ao = r.ao ?? 0.0;
  fx.bloom = r.bloom ?? 0.0;
  fx.pixel_size = r.pixel_size ?? 0;
  fx.exposure = r.hdr_environment?.exposure ?? 1.08;
  fx.shutter_frames = r.shutter_frames ?? 0.0;
  fx.motion_samples = r.motion_samples ?? 8;
  const elShutter = document.getElementById('fx-shutter');
  if (elShutter) {
    elShutter.value = fx.shutter_frames;
    const sv = document.getElementById('fx-shutter-val');
    if (sv) sv.textContent = Number(fx.shutter_frames).toFixed(2);
  }
  const elMotionSamples = document.getElementById('fx-motion-samples');
  if (elMotionSamples) elMotionSamples.value = String(fx.motion_samples);
  }
  const fog = r.fog || {};
  const elFogEn = document.getElementById('fx-fog-enabled');
  if (elFogEn) elFogEn.checked = Boolean(fog.enabled);
  const elFogExt = document.getElementById('fx-fog-extinction');
  if (elFogExt && fog.extinction !== undefined) elFogExt.value = String(fog.extinction);
  const elFogAni = document.getElementById('fx-fog-anisotropy');
  if (elFogAni && fog.anisotropy !== undefined) elFogAni.value = String(fog.anisotropy);
  const elFogMax = document.getElementById('fx-fog-maxdist');
  if (elFogMax && fog.max_distance !== undefined) elFogMax.value = String(fog.max_distance);
  const elFogHet = document.getElementById('fx-fog-hetero');
  if (elFogHet) elFogHet.checked = Boolean(fog.heterogeneous);
  const activeCamObj = (payload.objects || []).find((o) => o.name === payload.active_camera && o.kind === 'camera');
  const optics = activeCamObj?.camera?.optics || r.camera?.optics || null;
  const elFocus = document.getElementById('fx-focus-dist');
  const elFstop = document.getElementById('fx-fstop');
  if (elFocus && optics?.focus_distance) elFocus.value = String(optics.focus_distance);
  if (elFstop) elFstop.value = optics?.f_stop != null ? String(optics.f_stop) : '';
  const activeObj = (payload.objects || []).find((o) => o.is_active);
  const activeMatName = activeObj?.materials?.[0]?.name;
  const activeMat = activeMatName ? payload.materials?.[activeMatName] : null;
  const badge = document.getElementById('graph-preview-badge');
  if (badge) badge.hidden = !activeMat?.graph;

  const elLight = document.getElementById('fx-lighting');
  const elShad = document.getElementById('fx-shadows');
  const elAo = document.getElementById('fx-ao');
  const elBloom = document.getElementById('fx-bloom');
  const elPixel = document.getElementById('fx-pixel');
  const elExp = document.getElementById('fx-exposure');

  if (elLight) elLight.checked = fx.lighting;
  if (elShad) elShad.checked = fx.shadows;
  if (elAo) {
    elAo.value = fx.ao;
    document.getElementById('fx-ao-val').textContent = Number(fx.ao).toFixed(2);
  }
  if (elBloom) {
    elBloom.value = fx.bloom;
    document.getElementById('fx-bloom-val').textContent = Number(fx.bloom).toFixed(2);
  }
  if (elPixel) {
    elPixel.value = fx.pixel_size;
    document.getElementById('fx-pixel-val').textContent = String(Math.round(fx.pixel_size));
  }
  if (elExp) {
    elExp.value = fx.exposure;
    document.getElementById('fx-exposure-val').textContent = Number(fx.exposure).toFixed(2);
  }

  const camSel = document.getElementById('render-camera-select');
  if (camSel) {
    const cams = (payload.objects || []).filter((o) => o.kind === 'camera');
    camSel.innerHTML = '<option value="">Free viewport</option>';
    for (const c of cams) {
      const opt = document.createElement('option');
      opt.value = c.name;
      opt.textContent = c.name + (payload.active_camera === c.name ? ' (Active)' : '');
      camSel.appendChild(opt);
    }
    camSel.value = payload.active_camera || '';
  }

  applyPostFxPreview();
}

export function initRenderPanel() {
  on('scene:updated', syncRenderPanel);
  initStillRender();
  initRenderMaterials();

  const fx = appState.fx;
  const fxLightingEl = document.getElementById('fx-lighting');
  const fxShadowsEl = document.getElementById('fx-shadows');
  const fxAoEl = document.getElementById('fx-ao');
  const fxBloomEl = document.getElementById('fx-bloom');
  const fxPixelEl = document.getElementById('fx-pixel');
  const fxExposureEl = document.getElementById('fx-exposure');
  const camSelectEl = document.getElementById('render-camera-select');

  fxLightingEl?.addEventListener('change', () => {
    fxDirty = true;
    fx.lighting = fxLightingEl.checked;
    if (appState.latestState) {
      appState.latestState.render = { ...(appState.latestState.render || {}), lighting: fx.lighting };
      syncSceneLightsAndEnv(appState.latestState);
      requestViewportRender();
    }
  });

  fxShadowsEl?.addEventListener('change', () => {
    fxDirty = true;
    fx.shadows = fxShadowsEl.checked;
    applyPostFxPreview();
  });

  const sliderBindings = [
    { el: fxAoEl, key: 'ao', valId: 'fx-ao-val', parse: parseFloat, fmt: (v) => v.toFixed(2) },
    { el: fxBloomEl, key: 'bloom', valId: 'fx-bloom-val', parse: parseFloat, fmt: (v) => v.toFixed(2) },
    { el: fxPixelEl, key: 'pixel_size', valId: 'fx-pixel-val', parse: (v) => parseInt(v, 10), fmt: (v) => String(v) },
    { el: fxExposureEl, key: 'exposure', valId: 'fx-exposure-val', parse: parseFloat, fmt: (v) => v.toFixed(2) },
  ];

  for (const { el, key, valId, parse, fmt } of sliderBindings) {
    el?.addEventListener('input', () => {
      fxDirty = true;
      const parsed = parse(el.value);
      fx[key] = Number.isNaN(parsed) ? 0 : parsed;
      const valEl = document.getElementById(valId);
      if (valEl) valEl.textContent = fmt(fx[key]);
      applyPostFxPreview();
    });
  }

  camSelectEl?.addEventListener('change', () => {
    const val = camSelectEl.value || null;
    callTool('set_active_camera', { camera: val });
    if (val) {
      snapViewportToCameraObject(val);
    } else {
      setActiveOrthoHeight(null);
      setActiveViewportCamera(perspCamera);
      updateCameraProjection(host.clientWidth / Math.max(host.clientHeight, 1));
      applyPostFxPreview();
    }
  });

  document.getElementById('btn-snap-camera')?.addEventListener('click', () => {
    const val = camSelectEl?.value || appState.latestState?.active_camera;
    if (val) snapViewportToCameraObject(val);
  });

  document.getElementById('btn-add-camera')?.addEventListener('click', () => {
    const activeCamera = getActiveCamera();
    const activeOrthoHeight = getActiveOrthoHeight();
    const args = {
      location: [activeCamera.position.x, activeCamera.position.y, activeCamera.position.z],
      target: [controls.target.x, controls.target.y, controls.target.z],
      fov_deg: perspCamera.fov,
      set_active: true,
    };
    if (activeCamera.isOrthographicCamera && activeOrthoHeight) {
      args.ortho_height = activeOrthoHeight / Math.max(activeCamera.zoom, 0.01);
    }
    callTool('add_camera', args);
  });

  document.getElementById('fx-shutter')?.addEventListener('input', (e) => {
    fxDirty = true;
    fx.shutter_frames = parseFloat(e.target.value) || 0.0;
    const sv = document.getElementById('fx-shutter-val');
    if (sv) sv.textContent = fx.shutter_frames.toFixed(2);
  });

  document.getElementById('btn-apply-optics')?.addEventListener('click', () => {
    const focusDist = parseFloat(document.getElementById('fx-focus-dist')?.value || '5.0');
    const fstopRaw = document.getElementById('fx-fstop')?.value?.trim();
    const args = { focus_distance: focusDist, f_stop: fstopRaw ? parseFloat(fstopRaw) : null };
    if (camSelectEl?.value) args.camera = camSelectEl.value;
    callTool('set_camera_optics', args);
  });

  document.getElementById('btn-apply-fog')?.addEventListener('click', () => {
    callTool('set_environment', {
      fog: {
        enabled: Boolean(document.getElementById('fx-fog-enabled')?.checked),
        extinction: parseFloat(document.getElementById('fx-fog-extinction')?.value || '0.05'),
        anisotropy: parseFloat(document.getElementById('fx-fog-anisotropy')?.value || '0.0'),
        max_distance: parseFloat(document.getElementById('fx-fog-maxdist')?.value || '50.0'),
        heterogeneous: Boolean(document.getElementById('fx-fog-hetero')?.checked),
      },
    });
  });

  initShaderGraphEditor();

  document.getElementById('fx-motion-samples')?.addEventListener('input', () => {
    fxDirty = true;
  });

  document.getElementById('btn-sync-render')?.addEventListener('click', () => {
    syncFxToServer();
  });
}

function initStillRender() {
  const byId = (id) => document.getElementById(id);
  const form = byId('still-render-form');
  const engine = byId('still-engine');
  const quality = byId('still-quality');
  const preset = byId('still-preset');
  const samples = byId('still-samples');
  const status = byId('still-status');
  const preview = byId('still-preview');
  const download = byId('still-download');
  const submit = form.querySelector('button[type="submit"]');
  let imageUrl;

  engine.addEventListener('change', () => {
    quality.hidden = quality.disabled = engine.value !== 'path_tracer';
  });
  byId('still-width')?.addEventListener('input', refreshFocusGuides);
  byId('still-height')?.addEventListener('input', refreshFocusGuides);
  preset.addEventListener('change', () => {
    if (preset.value === 'fast') {
      samples.value = '4';
      byId('still-bounces').value = '6';
      byId('still-backend').value = 'auto';
      byId('still-denoise').checked = true;
    } else if (preset.value) {
      samples.value = preset.value;
      byId('still-backend').value = 'cpu';
      byId('still-denoise').checked = false;
    }
  });
  samples.addEventListener('input', () => {
    preset.value = ['8', '32', '128', '512'].includes(samples.value) ? samples.value : '';
  });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (submit.disabled) return;
    const started = performance.now();
    submit.disabled = true;
    status.textContent = 'Rendering…';
    const camera = byId('render-camera-select').value;
    const args = {
      engine: engine.value,
      width: byId('still-width').valueAsNumber,
      height: byId('still-height').valueAsNumber,
      view: camera ? 'camera' : 'perspective',
      shading: 'solid',
      show_grid: false,
      show_axes: false,
      show_selection: false,
      cavity: false,
      rim_shading: false,
    };
    if (camera) {
      args.camera_object = camera;
    } else {
      const activeCam = getActiveCamera();
      const orthoH = getActiveOrthoHeight();
      args.eye = activeCam.position.toArray();
      args.target = controls.target.toArray();
      if (activeCam.isOrthographicCamera && orthoH) {
        args.ortho_height = orthoH / Math.max(activeCam.zoom, 0.01);
      } else {
        args.fov_deg = perspCamera.fov;
      }
    }
    if (args.engine === 'path_tracer') {
      args.samples = samples.valueAsNumber;
      args.backend = byId('still-backend').value;
      args.denoise = byId('still-denoise').checked;
      args.max_bounces = byId('still-bounces').valueAsNumber;
      args.seed = byId('still-seed').valueAsNumber;
    }

    try {
      if (fxDirty) {
        const syncRes = await syncFxToServer();
        if (!syncRes?.ok) {
          throw new Error(syncRes?.error || 'Failed to sync render settings before rendering.');
        }
      }
      const { blob, backend, fallback } = await fetchRenderPng(args);
      if (imageUrl) URL.revokeObjectURL(imageUrl);
      imageUrl = URL.createObjectURL(blob);
      preview.src = download.href = imageUrl;
      preview.hidden = download.hidden = false;
      status.textContent = `Rendered in ${((performance.now() - started) / 1000).toFixed(1)} s (${backend})${fallback ? ` · ${fallback}` : ''}`;
    } catch (error) {
      status.textContent = error.message;
    } finally {
      submit.disabled = false;
    }
  });
}

function initRenderMaterials() {
  const form = document.getElementById('render-material-form');
  const select = document.getElementById('render-material-select');
  const status = document.getElementById('render-material-status');
  const submit = form.querySelector('button[type="submit"]');
  const fields = {
    absorption_color: document.getElementById('render-absorption-color'),
    absorption_distance: document.getElementById('render-absorption-distance'),
    subsurface_radius: document.getElementById('render-subsurface-radius'),
  };
  let materials = {};
  let selected;
  let displayed;

  function syncFields() {
    const material = materials[select.value];
    if (!material) return;
    const next = JSON.stringify(Object.keys(fields).map((key) => material[key]));
    if (selected === select.value && displayed === next) return;
    selected = select.value;
    displayed = next;
    for (const [key, input] of Object.entries(fields)) {
      input.value = Array.isArray(material[key]) ? material[key].join(', ') : material[key] ?? '';
    }
  }
  on('scene:updated', (payload) => {
    materials = payload.materials || {};
    const names = Object.keys(materials).sort();
    form.hidden = !names.length;
    if (JSON.stringify(names) !== JSON.stringify(Array.from(select.options, (option) => option.value))) {
      const previous = select.value;
      select.replaceChildren(...names.map((name) => new Option(name, name)));
      if (names.includes(previous)) select.value = previous;
    }
    syncFields();
  });
  select.addEventListener('change', () => {
    status.textContent = '';
    syncFields();
  });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (submit.disabled) return;
    const args = { material_name: select.value };
    for (const [key, input] of Object.entries(fields)) {
      const text = input.value.trim();
      const value = !text ? null : input.type === 'number' ? Number(text) : text.split(',').map((part) => part.trim() ? Number(part) : NaN);
      const valid = value === null || (Array.isArray(value)
        ? value.length === 3 && value.every((v) => Number.isFinite(v) && (key === 'absorption_color' ? v >= 0 && v <= 1 : v > 0))
        : Number.isFinite(value) && value > 0);
      if (!valid) {
        status.textContent = 'Enter RGB absorption values from 0 to 1 and positive distances and radii.';
        input.focus();
        return;
      }
      args[key] = value;
    }
    submit.disabled = true;
    const result = await callTool('set_material', args, { quiet: true });
    submit.disabled = false;
    status.textContent = result.ok ? 'Material settings applied' : result.error || 'Could not update material.';
  });
}


function initShaderGraphEditor() {
  const matSel = document.getElementById('graph-material-select');
  const addKind = document.getElementById('graph-add-kind');
  const nodesList = document.getElementById('graph-nodes-list');
  const linksList = document.getElementById('graph-links-list');
  const jsonInput = document.getElementById('graph-json-input');
  const badge = document.getElementById('graph-preview-badge');
  if (!matSel || !jsonInput) return;

  let draft = { nodes: [{ id: 'out', kind: 'surface_output' }], links: [] };
  let selectedMat = '';
  let graphDirty = false;
  let jsonDirty = false;
  let editRevision = 0;
  let lastSyncedGraphJson = '';

  function markEdited() {
    graphDirty = true;
    editRevision += 1;
  }

  function syncDraftFromJson() {
    if (!jsonDirty) return true;
    const raw = jsonInput.value.trim();
    if (!raw) return false;
    try {
      const parsed = JSON.parse(raw);
      if (!parsed || !Array.isArray(parsed.nodes)) {
        console.error('Shader graph JSON must contain a nodes array.');
        return false;
      }
      draft = {
        nodes: parsed.nodes,
        links: Array.isArray(parsed.links) ? parsed.links : [],
      };
      jsonDirty = false;
      return true;
    } catch (err) {
      console.error('Fix invalid shader graph JSON before using visual controls:', err);
      return false;
    }
  }

  function nextUniqueNodeId(kind) {
    const used = new Set(draft.nodes.map((n) => n.id));
    let n = 1;
    while (used.has(`${kind}_${n}`)) n++;
    return `${kind}_${n}`;
  }

  const defaultNode = (kind) => {
    const id = nextUniqueNodeId(kind);
    switch (kind) {
      case 'noise': return { id, kind, scale: 6.0, octaves: 4, roughness: 0.55, seed: 0 };
      case 'voronoi': return { id, kind, scale: 6.0, randomness: 1.0, seed: 0 };
      case 'mapping': return { id, kind, scale: [1, 1, 1], offset: [0, 0, 0], rotation_deg: [0, 0, 0] };
      case 'math': return { id, kind, op: 'add', a: 0, b: 0, clamp: false };
      case 'vector_math': return { id, kind, op: 'normalize', a: [0, 0, 0], b: [0, 0, 0], scale: 1 };
      case 'fresnel': return { id, kind, ior: 1.45 };
      case 'color_ramp': return {
        id, kind, interpolation: 'linear',
        stops: [
          { position: 0.2, color: [0.1, 0.1, 0.1], alpha: 0.0 },
          { position: 0.8, color: [0.9, 0.9, 0.9], alpha: 1.0 },
        ],
      };
      case 'mix': return { id, kind, mode: 'color', factor: 0.5, a_color: [0.7, 0.15, 0.1], b_color: [0.85, 0.85, 0.88], a_scalar: 0, b_scalar: 1 };
      case 'slot_input': return { id, kind, slot: 'color' };
      case 'value': return { id, kind, value: 0.5 };
      case 'color_value': return { id, kind, color: [0.8, 0.8, 0.8] };
      default: return { id, kind: 'geometry' };
    }
  };

  function toHex(rgb) {
    return '#' + rgb.map((c) => Math.round(Math.min(1, Math.max(0, c)) * 255).toString(16).padStart(2, '0')).join('');
  }
  function fromHex(hex) {
    return [parseInt(hex.slice(1, 3), 16) / 255, parseInt(hex.slice(3, 5), 16) / 255, parseInt(hex.slice(5, 7), 16) / 255];
  }

  function renderDraft() {
    jsonInput.value = JSON.stringify(draft, null, 2);
    nodesList.innerHTML = '';
    for (let i = 0; i < draft.nodes.length; i++) {
      const n = draft.nodes[i];
      const nodeId = n.id;
      const row = document.createElement('div');
      row.style.cssText = 'border:1px solid var(--border);border-radius:4px;padding:4px;margin-bottom:4px;';
      const head = document.createElement('div');
      head.style.cssText = 'display:flex;justify-content:space-between;align-items:center;';
      const idEl = document.createElement('strong');
      idEl.textContent = String(nodeId ?? '');
      const kindEl = document.createElement('span');
      kindEl.textContent = String(n.kind ?? '');
      head.append(idEl, document.createTextNode(' '), kindEl);
      if (n.kind !== 'surface_output') {
        const rm = document.createElement('button');
        rm.type = 'button';
        rm.textContent = '×';
        rm.className = 'tb-btn';
        rm.onclick = () => {
          if (!syncDraftFromJson()) return;
          draft.nodes = draft.nodes.filter((x) => x.id !== nodeId);
          draft.links = draft.links.filter((l) => l.from_node !== nodeId && l.to_node !== nodeId);
          markEdited();
          renderDraft();
        };
        head.appendChild(rm);
      }
      row.appendChild(head);
      if (n.kind === 'color_ramp' && Array.isArray(n.stops)) {
        const sorted = [...n.stops].sort((a, b) => a.position - b.position);
        const grad = document.createElement('div');
        grad.style.cssText = `height:10px;border-radius:2px;margin:4px 0;background:linear-gradient(90deg,${sorted.map((s) => `${toHex(s.color)} ${(s.position * 100).toFixed(1)}%`).join(',')});`;
        row.appendChild(grad);
        n.stops.forEach((s, si) => {
          const sRow = document.createElement('div');
          sRow.style.cssText = 'display:flex;gap:4px;align-items:center;margin-top:2px;';
          const pos = document.createElement('input');
          pos.type = 'number'; pos.min = '0'; pos.max = '1'; pos.step = '0.05'; pos.value = String(s.position);
          pos.style.width = '54px';
          pos.onchange = () => {
            if (!syncDraftFromJson()) return;
            const target = draft.nodes.find((x) => x.id === nodeId);
            if (!target?.stops?.[si]) return;
            target.stops[si].position = Math.min(1, Math.max(0, parseFloat(pos.value) || 0));
            markEdited();
            renderDraft();
          };
          const col = document.createElement('input');
          col.type = 'color'; col.value = toHex(s.color);
          col.onchange = () => {
            if (!syncDraftFromJson()) return;
            const target = draft.nodes.find((x) => x.id === nodeId);
            if (!target?.stops?.[si]) return;
            target.stops[si].color = fromHex(col.value);
            markEdited();
            renderDraft();
          };
          sRow.append(pos, col);
          if (n.stops.length > 1) {
            const del = document.createElement('button');
            del.type = 'button'; del.textContent = '-'; del.className = 'tb-btn';
            del.onclick = () => {
              if (!syncDraftFromJson()) return;
              const target = draft.nodes.find((x) => x.id === nodeId);
              if (!Array.isArray(target?.stops) || target.stops.length <= 1 || si >= target.stops.length) return;
              target.stops.splice(si, 1);
              markEdited();
              renderDraft();
            };
            sRow.appendChild(del);
          }
          row.appendChild(sRow);
        });
        const addStop = document.createElement('button');
        addStop.type = 'button'; addStop.textContent = '+ Stop'; addStop.className = 'tb-btn';
        addStop.onclick = () => {
          if (!syncDraftFromJson()) return;
          const target = draft.nodes.find((x) => x.id === nodeId);
          if (!Array.isArray(target?.stops)) return;
          target.stops.push({ position: 0.5, color: [0.5, 0.5, 0.5], alpha: 0.5 });
          markEdited();
          renderDraft();
        };
        row.appendChild(addStop);
      }
      nodesList.appendChild(row);
    }
    linksList.innerHTML = '';
    draft.links.forEach((l) => {
      const linkSnapshot = { ...l };
      const row = document.createElement('div');
      row.style.cssText = 'display:flex;justify-content:space-between;align-items:center;margin-bottom:2px;';
      const linkSpan = document.createElement('span');
      linkSpan.textContent = `${l.from_node}.${l.from_socket} → ${l.to_node}.${l.to_socket}`;
      row.appendChild(linkSpan);
      const rm = document.createElement('button');
      rm.type = 'button'; rm.textContent = '×'; rm.className = 'tb-btn';
      rm.onclick = () => {
        if (!syncDraftFromJson()) return;
        const idx = draft.links.findIndex(
          (x) =>
            x.from_node === linkSnapshot.from_node &&
            x.from_socket === linkSnapshot.from_socket &&
            x.to_node === linkSnapshot.to_node &&
            x.to_socket === linkSnapshot.to_socket
        );
        if (idx >= 0) draft.links.splice(idx, 1);
        markEdited();
        renderDraft();
      };
      row.appendChild(rm);
      linksList.appendChild(row);
    });
  }

  function loadMaterial(name, payload = appState.latestState) {
    selectedMat = name;
    const mat = payload?.materials?.[name];
    if (badge) badge.hidden = !mat?.graph;
    const serverJson = JSON.stringify(mat?.graph ?? null);
    lastSyncedGraphJson = serverJson;
    graphDirty = false;
    jsonDirty = false;
    draft = mat?.graph
      ? JSON.parse(JSON.stringify(mat.graph))
      : { nodes: [{ id: 'out', kind: 'surface_output' }], links: [] };
    renderDraft();
  }

  jsonInput.addEventListener('input', () => {
    jsonDirty = true;
    markEdited();
  });

  on('scene:updated', (payload) => {
    const names = Object.keys(payload.materials || {}).sort();
    const prev = matSel.value || selectedMat;
    matSel.innerHTML = '';
    for (const n of names) {
      const opt = document.createElement('option');
      opt.value = n; opt.textContent = n;
      matSel.appendChild(opt);
    }
    const activeMat = (payload.objects || []).find((o) => o.is_active)?.materials?.[0]?.name;
    const next = names.includes(prev) ? prev : (names.includes(activeMat) ? activeMat : names[0] || '');
    if (next) {
      matSel.value = next;
      const serverJson = JSON.stringify(payload.materials?.[next]?.graph ?? null);
      if (badge) badge.hidden = !payload.materials?.[next]?.graph;
      if (next !== selectedMat || (!graphDirty && serverJson !== lastSyncedGraphJson)) {
        loadMaterial(next, payload);
      }
    }
  });

  matSel.addEventListener('change', () => loadMaterial(matSel.value));
  document.getElementById('btn-graph-add-node')?.addEventListener('click', () => {
    if (!syncDraftFromJson()) return;
    draft.nodes.push(defaultNode(addKind.value));
    markEdited();
    renderDraft();
  });
  document.getElementById('btn-graph-add-link')?.addEventListener('click', () => {
    if (!syncDraftFromJson()) return;
    const [from_node, from_socket] = (document.getElementById('graph-link-from')?.value || '').trim().split('.');
    const [to_node, to_socket] = (document.getElementById('graph-link-to')?.value || '').trim().split('.');
    if (!from_node || !from_socket || !to_node || !to_socket) return;
    draft.links.push({ from_node, from_socket, to_node, to_socket });
    markEdited();
    renderDraft();
  });
  document.getElementById('btn-apply-graph')?.addEventListener('click', async () => {
    const matName = matSel.value || 'DefaultMat';
    let graph;
    try {
      const parsed = JSON.parse(jsonInput.value.trim());
      if (!parsed || !Array.isArray(parsed.nodes)) {
        console.error('Shader graph JSON must contain a nodes array.');
        return;
      }
      graph = {
        nodes: parsed.nodes,
        links: Array.isArray(parsed.links) ? parsed.links : [],
      };
    } catch (err) {
      console.error('Invalid shader graph JSON:', err);
      return;
    }
    const rev = editRevision;
    const res = await callTool('set_material_graph', { material_name: matName, graph });
    if (res?.ok && (matSel.value || selectedMat) === matName) {
      const serialized = JSON.stringify(graph);
      lastSyncedGraphJson = serialized;
      if (badge) badge.hidden = false;
      if (editRevision === rev) {
        draft = JSON.parse(serialized);
        graphDirty = false;
        jsonDirty = false;
        renderDraft();
      }
    }
  });
  document.getElementById('btn-clear-graph')?.addEventListener('click', async () => {
    const matName = matSel.value || 'DefaultMat';
    const rev = editRevision;
    const res = await callTool('clear_material_graph', { material_name: matName });
    if (res?.ok && (matSel.value || selectedMat) === matName) {
      lastSyncedGraphJson = 'null';
      if (badge) badge.hidden = true;
      if (editRevision === rev) {
        draft = { nodes: [{ id: 'out', kind: 'surface_output' }], links: [] };
        graphDirty = false;
        jsonDirty = false;
        renderDraft();
      }
    }
  });
}
