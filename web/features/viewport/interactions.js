/**
 * Viewport interactions: gizmo transforms, mode switching, raycast picking,
 * box marquee selection, sculpt strokes, and keyboard/toolbar bindings.
 */

import * as THREE from 'three';
import { callTool } from '../../shared/api.js';
import { appState } from '../../shared/state.js';
import { closeOtherMenus } from '../../shared/shell.js';
import {
  controls,
  getActiveCamera,
  isGridVisible,
  raycaster,
  renderer,
  setGridVisible,
} from './engine.js';
import { getAxisGizmoCanvas } from './axis-gizmo.js';
import { frameScene, setCameraView } from './camera.js';

import { initGizmo, syncModeAndGizmoUI } from './gizmo.js';
import { collectPickableMeshes, ndcFromEvent } from './picking.js';
import { geometryGesture } from './gesture-preview.js';
import { queueDab, flushDab } from './sculpt-brush.js';
export { syncModeAndGizmoUI };
let pointerOp = null;

export function initInteractions({ onShadingChange }) {
  initGizmo();
  document.getElementById('mode-object')?.addEventListener('click', () => {
    appState.interactionMode = 'object';
    if (appState.latestState?.mode === 'edit') {
      callTool('set_mode', { mode: 'object' });
    } else {
      syncModeAndGizmoUI(appState.latestState);
    }
  });

  document.getElementById('mode-edit')?.addEventListener('click', async () => {
    const payload = appState.latestState;
    const active = payload?.objects?.find((o) => o.name === payload.active_object);
    const args = { mode: 'edit' };
    if (!active || active.kind !== 'mesh') {
      const fallbackMesh = payload?.objects?.find((o) => o.kind === 'mesh' && o.visible)
        || payload?.objects?.find((o) => o.kind === 'mesh');
      if (fallbackMesh) args.object = fallbackMesh.name;
    }
    appState.interactionMode = 'edit';
    const result = await callTool('set_mode', args);
    if (!result.ok) {
      appState.interactionMode = payload?.mode === 'edit' ? 'edit' : 'object';
      syncModeAndGizmoUI(appState.latestState);
    }
  });

  document.getElementById('mode-sculpt')?.addEventListener('click', () => {
    appState.interactionMode = 'sculpt';
    if (appState.latestState?.mode === 'edit') {
      callTool('set_mode', { mode: 'object' });
    } else {
      syncModeAndGizmoUI(appState.latestState);
    }
  });

  document.querySelectorAll('.gizmo-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      appState.gizmoMode = btn.dataset.gizmo;
      document.querySelectorAll('.gizmo-btn').forEach((b) => b.classList.toggle('active', b === btn));
      syncModeAndGizmoUI(appState.latestState);
    });
  });

  document.querySelectorAll('.selmode-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      appState.editSelectMode = btn.dataset.selmode;
      document.querySelectorAll('.selmode-btn').forEach((b) => b.classList.toggle('active', b === btn));
      callTool('select_elements', { select_mode: appState.editSelectMode, query: 'none', action: 'set' });
    });
  });

  const btnBoxSelect = document.getElementById('btn-box-select');
  btnBoxSelect?.addEventListener('click', () => {
    appState.boxSelectMode = !appState.boxSelectMode;
    btnBoxSelect.classList.toggle('active', appState.boxSelectMode);
  });

  const sculptRadiusEl = document.getElementById('sculpt-radius');
  const sculptStrengthEl = document.getElementById('sculpt-strength');
  sculptRadiusEl?.addEventListener('input', () => {
    document.getElementById('sculpt-radius-val').textContent = parseFloat(sculptRadiusEl.value).toFixed(2);
  });
  sculptStrengthEl?.addEventListener('input', () => {
    document.getElementById('sculpt-strength-val').textContent = parseFloat(sculptStrengthEl.value).toFixed(2);
  });
  document.getElementById('btn-voxel-remesh')?.addEventListener('click', () => {
    if (!appState.latestState?.active_object) return;
    callTool('voxel_remesh', { object: appState.latestState.active_object, voxel_size: 0.06 });
  });

  window.addEventListener('keydown', (e) => {
    if (e.defaultPrevented || ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)) return;
    if (appState.viewMode) return;
    const k = e.key.toLowerCase();
    if (k === 'g' || k === 'r' || k === 's') {
      const mode = k === 'g' ? 'translate' : k === 'r' ? 'rotate' : 'scale';
      appState.gizmoMode = mode;
      document.querySelectorAll('.gizmo-btn').forEach((b) => b.classList.toggle('active', b.dataset.gizmo === mode));
      syncModeAndGizmoUI(appState.latestState);
    } else if (k === 'home' && !document.getElementById('btn-frame-scene').disabled) {
      e.preventDefault();
      frameScene(true);
    } else if (k === 'b' && appState.interactionMode === 'edit') {
      appState.boxSelectMode = !appState.boxSelectMode;
      btnBoxSelect?.classList.toggle('active', appState.boxSelectMode);
    }
  });

  const marqueeEl = document.getElementById('marquee-box');
  function sculptArgs(op) {
    return {
      object: op.object,
      brush: document.getElementById('sculpt-brush-select')?.value || 'draw',
      points: op.points,
      radius: parseFloat(sculptRadiusEl?.value || '0.35') || 0.35,
      strength: parseFloat(sculptStrengthEl?.value || '0.5') || 0.5,
      invert: Boolean(document.getElementById('sculpt-invert')?.checked) || op.ctrl,
      symmetry_x: Boolean(document.getElementById('sculpt-symx')?.checked),
      dyntopo: Boolean(document.getElementById('sculpt-dyntopo')?.checked),
      world_space: true,
    };
  }

  function cancelPointerOperation() {
    if (!pointerOp) return;
    const op = pointerOp;
    flushDab();
    pointerOp = null;
    op.geometry?.stop();
    controls.enabled = true;
    marqueeEl?.classList.add('hidden');
  }
  renderer.domElement.addEventListener('pointercancel', cancelPointerOperation);
  window.addEventListener('blur', cancelPointerOperation);
  window.addEventListener('keydown', event => { if (event.key === 'Escape') cancelPointerOperation(); });

  renderer.domElement.addEventListener('pointerdown', (ev) => {
    if (appState.viewMode || ev.button !== 0 || appState.gizmoDragging || ev.altKey) return;
    const coords = ndcFromEvent(ev);
    const activeCamera = getActiveCamera();
    if (appState.interactionMode === 'sculpt' && appState.latestState?.active_object) {
      raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
      const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
      if (hits.length > 0) {
        controls.enabled = false;
        const p = hits[0].point;
        const payload = appState.latestState;
        const object = payload.active_object;
        const geometry = geometryGesture(payload, object, 'sculpt_stroke', syncModeAndGizmoUI);
        pointerOp = { kind: 'sculpt', startX: coords.px, startY: coords.py,
          points: [[p.x, p.y, p.z]], ctrl: ev.ctrlKey, object, geometry };
        pointerOp.onDab = () => geometry.update(sculptArgs(pointerOp));
        renderer.domElement.setPointerCapture(ev.pointerId);
        pointerOp.onDab();
      }
      return;
    }
    if (appState.interactionMode === 'edit' && (appState.boxSelectMode || ev.shiftKey)) {
      pointerOp = { kind: 'box', startX: coords.px, startY: coords.py, curX: coords.px, curY: coords.py, shift: ev.shiftKey };
      if (appState.boxSelectMode) controls.enabled = false;
      return;
    }
    pointerOp = { kind: 'click', startX: coords.px, startY: coords.py, shift: ev.shiftKey };
  });

  renderer.domElement.addEventListener('pointermove', (ev) => {
    if (!pointerOp) return;
    const coords = ndcFromEvent(ev);
    const activeCamera = getActiveCamera();
    if (pointerOp.kind === 'sculpt') {
      queueDab(pointerOp, coords, activeCamera, sculptRadiusEl);
    } else if (pointerOp.kind === 'box') {
      const dist = Math.hypot(coords.px - pointerOp.startX, coords.py - pointerOp.startY);
      if (dist > 6 || appState.boxSelectMode) {
        controls.enabled = false;
        pointerOp.dragging = true;
        pointerOp.curX = coords.px;
        pointerOp.curY = coords.py;
        if (marqueeEl) {
          const left = Math.min(pointerOp.startX, coords.px);
          const top = Math.min(pointerOp.startY, coords.py);
          marqueeEl.style.left = `${left}px`;
          marqueeEl.style.top = `${top}px`;
          marqueeEl.style.width = `${Math.abs(coords.px - pointerOp.startX)}px`;
          marqueeEl.style.height = `${Math.abs(coords.py - pointerOp.startY)}px`;
          marqueeEl.classList.remove('hidden');
        }
      }
    }
  });

  renderer.domElement.addEventListener('pointerup', (ev) => {
    if (!pointerOp) return;
    flushDab();
    const op = pointerOp;
    pointerOp = null;
    controls.enabled = true;
    if (marqueeEl) marqueeEl.classList.add('hidden');

    const coords = ndcFromEvent(ev);
    const dragDist = Math.hypot(coords.px - op.startX, coords.py - op.startY);
    const latestState = appState.latestState;
    const activeCamera = getActiveCamera();

    if (op.kind === 'sculpt') {
      if (op.geometry.stop()) callTool('sculpt_stroke', sculptArgs(op));
      return;
    }

    if (op.kind === 'box' && op.dragging && latestState?.mode === 'edit') {
      const active = latestState.objects?.find((o) => o.is_edit_target && o.render_mesh);
      if (!active) return;
      const minX = Math.min(op.startX, coords.px);
      const maxX = Math.max(op.startX, coords.px);
      const minY = Math.min(op.startY, coords.py);
      const maxY = Math.max(op.startY, coords.py);
      const wm = new THREE.Matrix4().fromArray(active.world_matrix.flat());
      const rm = active.render_mesh;
      const bmin = [Infinity, Infinity, Infinity];
      const bmax = [-Infinity, -Infinity, -Infinity];
      let hitCount = 0;
      const worldP = new THREE.Vector3(), proj = new THREE.Vector3();
      for (let i = 0; i < rm.vert_positions.length; i += 3) {
        worldP.fromArray(rm.vert_positions, i).applyMatrix4(wm);
        proj.copy(worldP).project(activeCamera);
        const sx = (proj.x * 0.5 + 0.5) * coords.w;
        const sy = (0.5 - proj.y * 0.5) * coords.h;
        if (proj.z >= -1 && proj.z <= 1 && sx >= minX && sx <= maxX && sy >= minY && sy <= maxY) {
          bmin[0] = Math.min(bmin[0], worldP.x);
          bmin[1] = Math.min(bmin[1], worldP.y);
          bmin[2] = Math.min(bmin[2], worldP.z);
          bmax[0] = Math.max(bmax[0], worldP.x);
          bmax[1] = Math.max(bmax[1], worldP.y);
          bmax[2] = Math.max(bmax[2], worldP.z);
          hitCount++;
        }
      }
      if (hitCount > 0) {
        const pad = 1e-3;
        callTool('select_elements', {
          select_mode: appState.editSelectMode,
          query: 'box',
          min: [bmin[0] - pad, bmin[1] - pad, bmin[2] - pad],
          max: [bmax[0] + pad, bmax[1] + pad, bmax[2] + pad],
          world_space: true,
          action: op.shift ? 'add' : 'set',
        });
      }
      return;
    }

    if (dragDist < 6 && !appState.gizmoDragging) {
      raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
      if (appState.interactionMode === 'edit' && latestState?.mode === 'edit') {
        const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
        if (hits.length > 0) {
          const p = hits[0].point;
          callTool('select_elements', {
            select_mode: appState.editSelectMode,
            query: 'closest_to',
            point: [p.x, p.y, p.z],
            count: 1,
            world_space: true,
            action: op.shift ? 'toggle' : 'set',
          });
        } else if (!op.shift) {
          callTool('select_elements', { query: 'none', action: 'set' });
        }
      } else if (appState.interactionMode === 'object') {
        const hits = raycaster.intersectObjects(collectPickableMeshes(false), false);
        if (hits.length > 0) {
          const h = hits[0];
          const objName = h.object.userData.instanceNames
            ? h.object.userData.instanceNames[h.instanceId ?? h.batchId]
            : h.object.userData.objectName;
          if (objName && objName !== latestState?.active_object) {
            callTool('object_ops', { operation: 'select_active', object: objName });
          }
        }
      }
    }
  });

  const addBtn = document.getElementById('add-primitive-btn');
  const addDropdown = document.getElementById('add-primitive-dropdown');
  if (addBtn && addDropdown) {
    const closeAdd = () => {
      addDropdown.hidden = true;
      addBtn.setAttribute('aria-expanded', 'false');
    };
    addBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      const willOpen = addDropdown.hidden;
      if (willOpen) closeOtherMenus(addDropdown);
      addDropdown.hidden = !willOpen;
      addBtn.setAttribute('aria-expanded', String(willOpen));
    });
    addDropdown.addEventListener('click', (e) => {
      const item = e.target.closest('[data-primitive]');
      if (!item) return;
      callTool('add_primitive', { type: item.dataset.primitive });
      closeAdd();
    });
    document.addEventListener('pointerdown', (e) => {
      if (!addDropdown.hidden && !e.target.closest('.add-wrap')) closeAdd();
    });
    window.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && !addDropdown.hidden) closeAdd();
    });
  }

  document.getElementById('add-primitive-select')?.addEventListener('change', (e) => {
    const val = e.target.value;
    if (!val) return;
    callTool('add_primitive', { type: val });
    e.target.value = '';
  });

  const gridToggle = document.getElementById('btn-grid-toggle');
  gridToggle?.addEventListener('click', () => {
    const next = !isGridVisible();
    setGridVisible(next);
    gridToggle.setAttribute('aria-pressed', String(next));
  });

  document.getElementById('btn-start-mesh')?.addEventListener('click', () => {
    callTool('add_primitive', { type: 'cube' });
  });

  document.querySelectorAll('.shading-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('.shading-btn').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      appState.currentShading = btn.dataset.shading;
      if (appState.latestState) onShadingChange(appState.latestState);
    });
  });

  document.getElementById('btn-frame-scene')?.addEventListener('click', () => frameScene(true));

  document.querySelectorAll('.cam-btn').forEach((btn) => {
    btn.addEventListener('click', () => setCameraView(btn.dataset.cam));
  });

  getAxisGizmoCanvas()?.addEventListener('click', () => setCameraView('persp'));
  document.getElementById('btn-undo')?.addEventListener('click', () => callTool('undo'));
  document.getElementById('btn-redo')?.addEventListener('click', () => callTool('redo'));
}
