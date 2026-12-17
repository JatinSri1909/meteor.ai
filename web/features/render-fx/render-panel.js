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

function syncRenderPanel(payload) {
  const r = payload.render || {};
  const fx = appState.fx;
  fx.lighting = Boolean(r.lighting);
  fx.shadows = r.shadows !== false;
  fx.ao = r.ao ?? 0.0;
  fx.bloom = r.bloom ?? 0.0;
  fx.pixel_size = r.pixel_size ?? 0;
  fx.exposure = r.hdr_environment?.exposure ?? 1.08;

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
    fx.lighting = fxLightingEl.checked;
    if (appState.latestState) {
      appState.latestState.render = { ...(appState.latestState.render || {}), lighting: fx.lighting };
      syncSceneLightsAndEnv(appState.latestState);
      requestViewportRender();
    }
  });

  fxShadowsEl?.addEventListener('change', () => {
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

  document.getElementById('btn-sync-render')?.addEventListener('click', () => {
    callTool('set_render_settings', {
      lighting: fx.lighting,
      shadows: fx.shadows,
      ao: fx.ao,
      bloom: fx.bloom,
      pixel_size: fx.pixel_size,
      exposure: fx.exposure,
    });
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
      args.eye = getActiveCamera().position.toArray();
      args.target = controls.target.toArray();
    }
    if (args.engine === 'path_tracer') {
      args.samples = samples.valueAsNumber;
      args.backend = byId('still-backend').value;
      args.denoise = byId('still-denoise').checked;
      args.max_bounces = byId('still-bounces').valueAsNumber;
      args.seed = byId('still-seed').valueAsNumber;
    }

    try {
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
