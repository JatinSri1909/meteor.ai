/**
 * Render settings & Post-FX preview feature.
 */

import { callTool, fetchMediaCapabilities, fetchRenderPng } from '../../shared/api.js';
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
  initSequenceRender();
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
  const stillDiagState = { manifest: null, artifacts: {}, buffers: {} };
  const passViewSel = byId('still-pass-view');
  const passCanvas = byId('still-pass-canvas');
  const passLegend = byId('still-pass-legend');
  async function loadPassBuffer(key, Ctor) {
    if (stillDiagState.buffers[key]) return stillDiagState.buffers[key];
    const url = stillDiagState.artifacts[key];
    if (!url) return null;
    const resp = await fetch(url);
    if (!resp.ok) return null;
    const arr = new Ctor(await resp.arrayBuffer());
    stillDiagState.buffers[key] = arr;
    return arr;
  }
  function idToRgb(id) {
    if (id === 0) return [18, 22, 30];
    const h = ((id * 2654435761) >>> 0) % 360;
    const c = 0.78;
    const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
    let r = 0, g = 0, b = 0;
    if (h < 60) [r, g, b] = [c, x, 0];
    else if (h < 120) [r, g, b] = [x, c, 0];
    else if (h < 180) [r, g, b] = [0, c, x];
    else if (h < 240) [r, g, b] = [0, x, c];
    else if (h < 300) [r, g, b] = [x, 0, c];
    else [r, g, b] = [c, 0, x];
    return [Math.round((r + 0.15) * 255), Math.round((g + 0.15) * 255), Math.round((b + 0.15) * 255)];
  }
  async function renderSelectedPassView() {
    const m = stillDiagState.manifest;
    if (!m || !passViewSel || !passCanvas) return;
    const mode = passViewSel.value || 'beauty';
    if (mode === 'beauty') {
      preview.hidden = false;
      passCanvas.hidden = true;
      if (passLegend) passLegend.textContent = 'Beauty render (display sRGB).';
      return;
    }
    const w = m.width;
    const h = m.height;
    passCanvas.width = w;
    passCanvas.height = h;
    const ctx = passCanvas.getContext('2d');
    const imgData = ctx.createImageData(w, h);
    const out = imgData.data;
    const covBuf = await loadPassBuffer('coverage.u8', Uint8Array);
    const idBuf = await loadPassBuffer('object_id.u32', Uint32Array);
    const dBuf = await loadPassBuffer('depth.f32', Float32Array);
    const isCovered = (i) => (covBuf ? covBuf[i] > 0 : idBuf ? idBuf[i] > 0 : dBuf ? dBuf[i] > 0 : true);

    if (mode === 'object_id' && idBuf) {
      for (let i = 0; i < w * h; i++) {
        const [r, g, b] = idToRgb(idBuf[i]);
        out[i * 4] = r; out[i * 4 + 1] = g; out[i * 4 + 2] = b; out[i * 4 + 3] = 255;
      }
      if (passLegend) passLegend.textContent = 'Object ID false-color (dark = background 0; deterministic per-ID hue).';
    } else if (mode === 'depth' && dBuf) {
      let minD = Infinity, maxD = 0;
      for (let i = 0; i < w * h; i++) {
        const d = dBuf[i];
        if (d > 0 && Number.isFinite(d)) {
          if (d < minD) minD = d;
          if (d > maxD) maxD = d;
        }
      }
      const span = Math.max(maxD - minD, 1e-5);
      for (let i = 0; i < w * h; i++) {
        const d = dBuf[i];
        if (d > 0 && Number.isFinite(d)) {
          const t = 1 - Math.min(1, Math.max(0, (d - minD) / span));
          const v = Math.round(30 + t * 225);
          out[i * 4] = v; out[i * 4 + 1] = v; out[i * 4 + 2] = v; out[i * 4 + 3] = 255;
        } else {
          out[i * 4] = 16; out[i * 4 + 1] = 22; out[i * 4 + 2] = 32; out[i * 4 + 3] = 255;
        }
      }
      if (passLegend) {
        passLegend.textContent = Number.isFinite(minD)
          ? `Linear depth: near ${minD.toFixed(2)}u (bright) -> far ${maxD.toFixed(2)}u (dark), 0 = background.`
          : 'Linear depth: no visible surface hits.';
      }
    } else if (mode === 'normal') {
      const nBuf = await loadPassBuffer('normal.f32', Float32Array);
      if (nBuf) {
        for (let i = 0; i < w * h; i++) {
          if (isCovered(i)) {
            out[i * 4] = Math.round((nBuf[i * 3] * 0.5 + 0.5) * 255);
            out[i * 4 + 1] = Math.round((nBuf[i * 3 + 1] * 0.5 + 0.5) * 255);
            out[i * 4 + 2] = Math.round((nBuf[i * 3 + 2] * 0.5 + 0.5) * 255);
          } else {
            out[i * 4] = 18; out[i * 4 + 1] = 22; out[i * 4 + 2] = 30;
          }
          out[i * 4 + 3] = 255;
        }
      }
      if (passLegend) passLegend.textContent = 'Signed world normal XYZ -> RGB ([-1, 1] mapped to [0, 255]).';
    } else if (mode === 'albedo') {
      const aBuf = await loadPassBuffer('albedo.f32', Float32Array);
      if (aBuf) {
        for (let i = 0; i < w * h; i++) {
          if (isCovered(i)) {
            out[i * 4] = Math.round(Math.pow(Math.min(1, Math.max(0, aBuf[i * 3])), 1 / 2.2) * 255);
            out[i * 4 + 1] = Math.round(Math.pow(Math.min(1, Math.max(0, aBuf[i * 3 + 1])), 1 / 2.2) * 255);
            out[i * 4 + 2] = Math.round(Math.pow(Math.min(1, Math.max(0, aBuf[i * 3 + 2])), 1 / 2.2) * 255);
          } else {
            out[i * 4] = 18; out[i * 4 + 1] = 22; out[i * 4 + 2] = 30;
          }
          out[i * 4 + 3] = 255;
        }
      }
      if (passLegend) passLegend.textContent = 'Unlit linear base albedo RGB (gamma-encoded preview).';
    } else if (mode === 'roughness') {
      const rBuf = await loadPassBuffer('roughness.f32', Float32Array);
      if (rBuf) {
        for (let i = 0; i < w * h; i++) {
          const v = isCovered(i) ? Math.round(Math.min(1, Math.max(0, rBuf[i])) * 255) : 18;
          out[i * 4] = v; out[i * 4 + 1] = v; out[i * 4 + 2] = v; out[i * 4 + 3] = 255;
        }
      }
      if (passLegend) passLegend.textContent = 'Roughness: 0.0 (black/smooth) -> 1.0 (white/rough).';
    } else if (mode === 'uv') {
      const uvBuf = await loadPassBuffer('uv.f32', Float32Array);
      const uvValidBuf = await loadPassBuffer('uv_valid.u8', Uint8Array);
      if (uvBuf) {
        for (let i = 0; i < w * h; i++) {
          if (!isCovered(i)) {
            out[i * 4] = 18; out[i * 4 + 1] = 22; out[i * 4 + 2] = 30;
          } else if (uvValidBuf && uvValidBuf[i] === 0) {
            out[i * 4] = 96; out[i * 4 + 1] = 48; out[i * 4 + 2] = 96;
          } else {
            const fu = ((uvBuf[i * 2] % 1) + 1) % 1;
            const fv = ((uvBuf[i * 2 + 1] % 1) + 1) % 1;
            out[i * 4] = Math.round(fu * 255); out[i * 4 + 1] = Math.round(fv * 255); out[i * 4 + 2] = 0;
          }
          out[i * 4 + 3] = 255;
        }
      }
      if (passLegend) passLegend.textContent = 'Mesh UV: R=fract(U), G=fract(V); purple = missing UV.';
    }
    ctx.putImageData(imgData, 0, 0);
    preview.hidden = true;
    passCanvas.hidden = false;
  }
  passViewSel?.addEventListener('change', () => { renderSelectedPassView(); });

  async function inspectPixelAtEvent(targetEl, ev) {
    const m = stillDiagState.manifest;
    const inspectorEl = byId('still-pixel-inspector');
    if (!m || !inspectorEl) return;
    const rect = targetEl.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const px = Math.min(m.width - 1, Math.max(0, Math.floor(((ev.clientX - rect.left) / rect.width) * m.width)));
    const py = Math.min(m.height - 1, Math.max(0, Math.floor(((ev.clientY - rect.top) / rect.height) * m.height)));
    const idx = py * m.width + px;
    const parts = [`(${px}, ${py})`];
    const covBuf = await loadPassBuffer('coverage.u8', Uint8Array);
    const idBuf = await loadPassBuffer('object_id.u32', Uint32Array);
    const dBuf = await loadPassBuffer('depth.f32', Float32Array);
    const covered = covBuf ? covBuf[idx] > 0 : idBuf ? idBuf[idx] > 0 : dBuf ? dBuf[idx] > 0 : true;
    if (!covered) {
      parts.push('bg (uncovered)');
      inspectorEl.textContent = parts.join(' · ');
      return;
    }
    if (idBuf) {
      const id = idBuf[idx];
      const obj = (m.objects || []).find((o) => o.id === id);
      parts.push(id === 0 ? 'bg' : `${obj ? obj.name : 'obj'} (#${id})`);
    }
    if (dBuf) parts.push(`depth=${dBuf[idx].toFixed(3)}u`);
    const nBuf = await loadPassBuffer('normal.f32', Float32Array);
    if (nBuf) parts.push(`n=(${nBuf[idx * 3].toFixed(2)},${nBuf[idx * 3 + 1].toFixed(2)},${nBuf[idx * 3 + 2].toFixed(2)})`);
    const aBuf = await loadPassBuffer('albedo.f32', Float32Array);
    if (aBuf) parts.push(`albedo=(${aBuf[idx * 3].toFixed(2)},${aBuf[idx * 3 + 1].toFixed(2)},${aBuf[idx * 3 + 2].toFixed(2)})`);
    const rBuf = await loadPassBuffer('roughness.f32', Float32Array);
    if (rBuf) parts.push(`rough=${rBuf[idx].toFixed(2)}`);
    const uvBuf = await loadPassBuffer('uv.f32', Float32Array);
    if (uvBuf) {
      const uvValidBuf = await loadPassBuffer('uv_valid.u8', Uint8Array);
      if (uvValidBuf && uvValidBuf[idx] === 0) {
        parts.push('uv=n/a');
      } else {
        parts.push(`uv=(${uvBuf[idx * 2].toFixed(2)},${uvBuf[idx * 2 + 1].toFixed(2)})`);
      }
    }
    inspectorEl.textContent = parts.join(' · ');
  }
  preview?.addEventListener('click', (ev) => inspectPixelAtEvent(preview, ev));
  passCanvas?.addEventListener('click', (ev) => inspectPixelAtEvent(passCanvas, ev));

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
      const selectedPasses = Array.from(document.querySelectorAll('.still-pass-cb:checked')).map((el) => el.value);
      const diagPanel = byId('still-diag-panel');
      const statsEl = byId('still-object-stats');
      const artifactsEl = byId('still-artifacts-list');
      const inspectorEl = byId('still-pixel-inspector');
      if (selectedPasses.length > 0) {
        const res = await callTool('render_viewport', {
          ...args,
          passes: ['beauty', ...selectedPasses],
          include_stats: true,
        }, { quiet: true });
        if (!res?.ok) throw new Error(res?.error || 'Diagnostic render failed.');
        if (res.image_base64) {
          if (imageUrl) URL.revokeObjectURL(imageUrl);
          const bin = atob(res.image_base64);
          const bytes = new Uint8Array(bin.length);
          for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
          imageUrl = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
          preview.src = download.href = imageUrl;
          preview.hidden = download.hidden = false;
        }
        const data = res.data || {};
        const manifest = data.manifest || null;
        const artifacts = data.artifacts || {};
        stillDiagState.manifest = manifest;
        stillDiagState.artifacts = artifacts;
        stillDiagState.buffers = {};
        if (diagPanel) diagPanel.hidden = false;
        if (passViewSel) {
          passViewSel.replaceChildren(new Option('Beauty', 'beauty'));
          for (const passName of selectedPasses) {
            passViewSel.appendChild(new Option(passName, passName));
          }
          passViewSel.value = 'beauty';
          renderSelectedPassView();
        }
        if (inspectorEl) inspectorEl.textContent = 'Click rendered image to inspect pixel values.';
        if (statsEl) {
          statsEl.replaceChildren();
          const stats = manifest?.object_stats || [];
          for (const st of stats) {
            const row = document.createElement('div');
            const range = st.depth_range ? ` · z [${st.depth_range[0].toFixed(2)}, ${st.depth_range[1].toFixed(2)}]` : '';
            const occ = st.pixel_count === 0 ? ' (occluded)' : '';
            row.textContent = `#${st.id} ${st.name}: ${st.pixel_count} px${occ}${range}`;
            statsEl.appendChild(row);
          }
        }
        if (artifactsEl) {
          artifactsEl.replaceChildren();
          for (const [name, url] of Object.entries(artifacts)) {
            const a = document.createElement('a');
            a.href = url;
            a.download = name.split('/').pop();
            a.textContent = name;
            artifactsEl.appendChild(a);
          }
        }
        status.textContent = `Rendered ${selectedPasses.length} diagnostic pass(es) in ${((performance.now() - started) / 1000).toFixed(1)} s`;
      } else {
        if (diagPanel) diagPanel.hidden = true;
        if (passCanvas) passCanvas.hidden = true;
        stillDiagState.manifest = null;
        stillDiagState.artifacts = {};
        stillDiagState.buffers = {};
        const { blob, backend, fallback } = await fetchRenderPng(args);
        if (imageUrl) URL.revokeObjectURL(imageUrl);
        imageUrl = URL.createObjectURL(blob);
        preview.src = download.href = imageUrl;
        preview.hidden = download.hidden = false;
        status.textContent = `Rendered in ${((performance.now() - started) / 1000).toFixed(1)} s (${backend})${fallback ? ` · ${fallback}` : ''}`;
      }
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

function initSequenceRender() {
  const form = document.getElementById('sequence-render-form');
  if (!form) return;
  const modeSel = document.getElementById('seq-mode');
  const animFields = document.getElementById('seq-anim-fields');
  const turnFields = document.getElementById('seq-turn-fields');
  const mp4Cb = document.getElementById('seq-out-mp4');
  const mp4Note = document.getElementById('seq-mp4-note');
  const estimateEl = document.getElementById('seq-estimate');
  const startBtn = document.getElementById('btn-seq-start');
  const cancelBtn = document.getElementById('btn-seq-cancel');
  const statusEl = document.getElementById('seq-status');
  const artifactsEl = document.getElementById('seq-artifacts-list');
  let activeJobId = null;
  let pollTimer = null;

  fetchMediaCapabilities().then((caps) => {
    if (!caps.mp4) {
      if (mp4Cb) {
        mp4Cb.checked = false;
        mp4Cb.disabled = true;
      }
      if (mp4Note) {
        mp4Note.hidden = false;
        mp4Note.textContent = caps.mp4_unavailable_reason || 'MP4 unavailable (ffmpeg not found).';
      }
    }
  });

  function updateEstimate() {
    if (!estimateEl) return;
    const mode = modeSel.value;
    const explicitFps = parseFloat(document.getElementById('seq-output-fps')?.value || '');
    const tlFps = appState.latestState?.animation?.fps || 24;
    const w = Math.max(64, parseInt(document.getElementById('seq-width')?.value || '512', 10) || 512);
    const h = Math.max(64, parseInt(document.getElementById('seq-height')?.value || '512', 10) || 512);
    const selectedPasses = Array.from(document.querySelectorAll('.still-pass-cb:checked')).map((el) => el.value);
    let bpf = w * h * 2;
    for (const p of selectedPasses) {
      bpf += p === 'normal' || p === 'albedo' ? w * h * 12 : p === 'uv' ? w * h * 9 : w * h * 4;
    }
    if (mode === 'turntable') {
      const views = Math.max(1, parseInt(document.getElementById('seq-views')?.value || '12', 10) || 12);
      const fps = Number.isFinite(explicitFps) && explicitFps > 0 ? explicitFps : 12;
      const estMb = (views * bpf) / (1024 * 1024);
      estimateEl.textContent = `Turntable: ${views} view(s) @ ${fps.toFixed(1)} FPS (${(views / fps).toFixed(2)} s · ~${estMb.toFixed(1)} MiB)`;
    } else {
      const s = parseFloat(document.getElementById('seq-frame-start')?.value || '1');
      const e = parseFloat(document.getElementById('seq-frame-end')?.value || '24');
      const step = Math.max(0.01, parseFloat(document.getElementById('seq-step')?.value || '1') || 1);
      const count = Number.isFinite(s) && Number.isFinite(e) && e >= s ? Math.floor((e - s) / step + 1e-6) + 1 : 0;
      const fps = Number.isFinite(explicitFps) && explicitFps > 0 ? explicitFps : tlFps / step;
      const estMb = (count * bpf) / (1024 * 1024);
      estimateEl.textContent = `Animation: ${count} frame(s) @ ${fps.toFixed(1)} FPS (${(count / Math.max(fps, 0.1)).toFixed(2)} s · ~${estMb.toFixed(1)} MiB)`;
    }
  }

  modeSel?.addEventListener('change', () => {
    const isTurn = modeSel.value === 'turntable';
    if (animFields) animFields.hidden = isTurn;
    if (turnFields) turnFields.hidden = !isTurn;
    updateEstimate();
  });
  form.addEventListener('input', updateEstimate);
  updateEstimate();

  function renderJobArtifacts(artifacts) {
    if (!artifactsEl) return;
    artifactsEl.replaceChildren();
    const entries = Object.entries(artifacts || {});
    const primary = entries.filter(([name]) => !name.startsWith('frames/'));
    const frameEntries = entries.filter(([name]) => name.startsWith('frames/'));
    for (const [name, url] of primary) {
      const a = document.createElement('a');
      a.href = url;
      a.download = name.split('/').pop();
      a.textContent = name;
      artifactsEl.appendChild(a);
    }
    if (frameEntries.length > 0) {
      const details = document.createElement('details');
      details.open = frameEntries.length <= 16;
      details.style.width = '100%';
      const summary = document.createElement('summary');
      summary.textContent = `Frames (${frameEntries.length})`;
      details.appendChild(summary);
      const list = document.createElement('div');
      list.style.display = 'flex';
      list.style.flexWrap = 'wrap';
      list.style.gap = '6px';
      list.style.maxHeight = '160px';
      list.style.overflowY = 'auto';
      for (const [name, url] of frameEntries) {
        const a = document.createElement('a');
        a.href = url;
        a.download = name.split('/').pop();
        a.textContent = name.slice('frames/'.length);
        list.appendChild(a);
      }
      details.appendChild(list);
      artifactsEl.appendChild(details);
    }
  }

  function stopPolling() {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
    activeJobId = null;
    if (startBtn) startBtn.disabled = false;
    if (cancelBtn) cancelBtn.hidden = true;
  }

  cancelBtn?.addEventListener('click', async () => {
    if (!activeJobId) return;
    cancelBtn.disabled = true;
    await callTool('cancel_render_job', { job_id: activeJobId }, { quiet: true });
    if (statusEl) statusEl.textContent = 'Cancelling…';
  });

  form.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    if (activeJobId) return;
    const outputs = [];
    if (document.getElementById('seq-out-frames')?.checked) outputs.push('frames');
    if (document.getElementById('seq-out-sheet')?.checked) outputs.push('sheet');
    if (document.getElementById('seq-out-gif')?.checked) outputs.push('gif');
    if (document.getElementById('seq-out-mp4')?.checked) outputs.push('mp4');
    if (!outputs.length) {
      if (statusEl) statusEl.textContent = 'Select at least one output format.';
      return;
    }
    const args = {
      mode: modeSel.value,
      engine: document.getElementById('seq-engine')?.value || 'raster',
      width: parseInt(document.getElementById('seq-width')?.value || '512', 10) || 512,
      height: parseInt(document.getElementById('seq-height')?.value || '512', 10) || 512,
      outputs,
    };
    const explicitFps = parseFloat(document.getElementById('seq-output-fps')?.value || '');
    if (Number.isFinite(explicitFps) && explicitFps > 0) args.output_fps = explicitFps;
    if (args.mode === 'turntable') {
      args.views = parseInt(document.getElementById('seq-views')?.value || '12', 10) || 12;
      const startAngle = parseFloat(document.getElementById('seq-start-angle')?.value ?? '');
      const sweep = parseFloat(document.getElementById('seq-sweep')?.value ?? '');
      const elevation = parseFloat(document.getElementById('seq-elevation')?.value ?? '');
      args.start_angle = Number.isFinite(startAngle) ? startAngle : 0;
      args.sweep = Number.isFinite(sweep) ? sweep : 360;
      args.elevation = Number.isFinite(elevation) ? elevation : 20;
    } else {
      args.frame_start = parseFloat(document.getElementById('seq-frame-start')?.value || '1');
      args.frame_end = parseFloat(document.getElementById('seq-frame-end')?.value || '24');
      args.step = parseFloat(document.getElementById('seq-step')?.value || '1') || 1;
    }
    const selectedPasses = Array.from(document.querySelectorAll('.still-pass-cb:checked')).map((el) => el.value);
    if (selectedPasses.length) args.passes = ['beauty', ...selectedPasses];

    if (startBtn) startBtn.disabled = true;
    if (artifactsEl) artifactsEl.replaceChildren();
    if (statusEl) statusEl.textContent = 'Starting sequence job…';
    const res = await callTool('render_sequence', args, { quiet: true });
    if (!res?.ok) {
      if (statusEl) statusEl.textContent = res?.error || 'Failed to start sequence.';
      if (startBtn) startBtn.disabled = false;
      return;
    }
    const job = res.data || {};
    activeJobId = job.job_id;
    if (cancelBtn) {
      cancelBtn.hidden = false;
      cancelBtn.disabled = false;
    }
    pollTimer = setInterval(async () => {
      if (!activeJobId) return;
      const poll = await callTool('get_render_job', { job_id: activeJobId }, { quiet: true });
      if (!poll?.ok) {
        if (statusEl) statusEl.textContent = poll?.error || 'Lost job status.';
        stopPolling();
        return;
      }
      const d = poll.data || {};
      if (statusEl) {
        statusEl.textContent = `${d.status}: ${d.completed_frames}/${d.total_frames} frames (${(d.elapsed_ms / 1000).toFixed(1)} s)${d.error ? ` · ${d.error}` : ''}`;
      }
      if (!['queued', 'running'].includes(d.status)) {
        renderJobArtifacts(d.artifacts);
        stopPolling();
      }
    }, 500);
  });
}
