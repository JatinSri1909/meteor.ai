/**
 * Viewport interactions: gizmo transforms, mode switching, raycast picking,
 * box marquee selection, sculpt strokes, and keyboard/toolbar bindings.
 */

import * as THREE from 'three';
import { callTool } from '../../shared/api.js';
import { appState } from '../../shared/state.js';
import {
  controls,
  getActiveCamera,
  gizmoTarget,
  raycaster,
  renderer,
  requestViewportRender,
  sceneGroup,
  transformControls,
} from './engine.js';
import { getAxisGizmoCanvas } from './axis-gizmo.js';
import { frameScene, setCameraView } from './camera.js';

let gizmoStartPos = new THREE.Vector3();
let editSelectionCenter = null;
let pointerOp = null;

export function syncModeAndGizmoUI(payload) {
  requestViewportRender();
  const isEdit = appState.interactionMode === 'edit' && payload?.mode === 'edit';
  const isSculpt = appState.interactionMode === 'sculpt' && payload?.mode !== 'edit';
  const isObj = !isEdit && !isSculpt;

  document.getElementById('mode-object')?.classList.toggle('active', isObj);
  const btnEdit = document.getElementById('mode-edit');
  if (btnEdit) {
    btnEdit.classList.toggle('active', isEdit);
    btnEdit.classList.toggle('edit-active', isEdit);
  }
  const btnSculpt = document.getElementById('mode-sculpt');
  if (btnSculpt) {
    btnSculpt.classList.toggle('active', isSculpt);
    btnSculpt.classList.toggle('sculpt-active', isSculpt);
  }
  const hudMode = document.getElementById('hud-mode');
  if (hudMode) {
    hudMode.textContent = isEdit ? 'Edit mode' : isSculpt ? 'Sculpt mode' : 'Object mode';
    hudMode.classList.toggle('is-edit', isEdit);
  }

  document.getElementById('sculpt-toolbar')?.classList.toggle('hidden', !isSculpt);
  document.getElementById('edit-select-divider')?.classList.toggle('hidden', !isEdit);
  document.getElementById('edit-select-group')?.classList.toggle('hidden', !isEdit);
  document.getElementById('btn-box-select')?.classList.toggle('hidden', !isEdit);

  if (!payload || isSculpt || appState.gizmoMode === 'off') {
    transformControls.detach();
    return;
  }
  transformControls.setMode(appState.gizmoMode);

  if (isEdit) {
    const active = payload.objects?.find((o) => o.is_edit_target && o.render_mesh);
    if (!active) {
      editSelectionCenter = null;
      transformControls.detach();
      return;
    }
    const rm = active.render_mesh;
    const wm = new THREE.Matrix4().fromArray(active.world_matrix.flat());
    const sum = new THREE.Vector3();
    let cnt = 0;
    for (let i = 0; i < rm.vert_positions.length; i++) {
      if (rm.vert_selected && rm.vert_selected[i]) {
        sum.add(new THREE.Vector3(...rm.vert_positions[i]).applyMatrix4(wm));
        cnt++;
      }
    }
    if (cnt === 0) {
      editSelectionCenter = null;
      transformControls.detach();
      return;
    }
    editSelectionCenter = sum.multiplyScalar(1 / cnt);
    gizmoTarget.position.copy(editSelectionCenter);
    gizmoTarget.rotation.set(0, 0, 0);
    gizmoTarget.scale.set(1, 1, 1);
    transformControls.attach(gizmoTarget);
  } else {
    const active = payload.objects?.find((o) => o.name === payload.active_object);
    if (!active) {
      transformControls.detach();
      return;
    }
    const loc = active.location || [0, 0, 0];
    const rot = active.rotation_deg || [0, 0, 0];
    const scl = active.scale || [1, 1, 1];
    gizmoTarget.position.set(loc[0], loc[1], loc[2]);
    gizmoTarget.rotation.set(
      (rot[0] * Math.PI) / 180,
      (rot[1] * Math.PI) / 180,
      (rot[2] * Math.PI) / 180,
      'XYZ'
    );
    gizmoTarget.scale.set(scl[0], scl[1], scl[2]);
    transformControls.attach(gizmoTarget);
  }
}

function ndcFromEvent(ev) {
  const rect = renderer.domElement.getBoundingClientRect();
  return {
    x: ((ev.clientX - rect.left) / Math.max(rect.width, 1)) * 2 - 1,
    y: -((ev.clientY - rect.top) / Math.max(rect.height, 1)) * 2 + 1,
    px: ev.clientX - rect.left,
    py: ev.clientY - rect.top,
    w: Math.max(rect.width, 1),
    h: Math.max(rect.height, 1),
  };
}

function collectPickableMeshes(onlyActive) {
  const targets = [];
  sceneGroup.traverse((child) => {
    if (!child.isMesh) return;
    if (onlyActive && appState.latestState?.active_object && child.userData.objectName !== appState.latestState.active_object) {
      return;
    }
    if (child.userData.objectName || child.userData.instanceNames) {
      targets.push(child);
    }
  });
  return targets;
}

export function initInteractions({ onShadingChange }) {
  transformControls.addEventListener('dragging-changed', (ev) => {
    appState.gizmoDragging = Boolean(ev.value);
    controls.enabled = !appState.gizmoDragging;
    if (appState.gizmoDragging) {
      gizmoStartPos.copy(gizmoTarget.position);
      return;
    }
    const latestState = appState.latestState;
    if (!latestState) return;
    if (appState.interactionMode === 'edit' && latestState.mode === 'edit' && editSelectionCenter) {
      const dx = gizmoTarget.position.x - gizmoStartPos.x;
      const dy = gizmoTarget.position.y - gizmoStartPos.y;
      const dz = gizmoTarget.position.z - gizmoStartPos.z;
      const rx = (gizmoTarget.rotation.x * 180) / Math.PI;
      const ry = (gizmoTarget.rotation.y * 180) / Math.PI;
      const rz = (gizmoTarget.rotation.z * 180) / Math.PI;
      const sx = gizmoTarget.scale.x;
      const sy = gizmoTarget.scale.y;
      const sz = gizmoTarget.scale.z;
      if (
        Math.hypot(dx, dy, dz) > 1e-4 ||
        Math.hypot(rx, ry, rz) > 1e-3 ||
        Math.hypot(sx - 1, sy - 1, sz - 1) > 1e-4
      ) {
        callTool('transform_selection', {
          translate: [dx, dy, dz],
          rotate_deg: [rx, ry, rz],
          scale: [sx, sy, sz],
        });
      }
    } else if (appState.interactionMode === 'object' && latestState.active_object) {
      callTool('object_transform', {
        object: latestState.active_object,
        location: [gizmoTarget.position.x, gizmoTarget.position.y, gizmoTarget.position.z],
        rotation_deg: [
          (gizmoTarget.rotation.x * 180) / Math.PI,
          (gizmoTarget.rotation.y * 180) / Math.PI,
          (gizmoTarget.rotation.z * 180) / Math.PI,
        ],
        scale: [gizmoTarget.scale.x, gizmoTarget.scale.y, gizmoTarget.scale.z],
      });
    }
  });

  document.getElementById('mode-object')?.addEventListener('click', () => {
    appState.interactionMode = 'object';
    if (appState.latestState?.mode === 'edit') {
      callTool('set_mode', { mode: 'object' });
    } else {
      syncModeAndGizmoUI(appState.latestState);
    }
  });

  document.getElementById('mode-edit')?.addEventListener('click', () => {
    appState.interactionMode = 'edit';
    callTool('set_mode', { mode: 'edit' });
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

  renderer.domElement.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0 || appState.gizmoDragging || ev.altKey) return;
    const coords = ndcFromEvent(ev);
    const activeCamera = getActiveCamera();
    if (appState.interactionMode === 'sculpt' && appState.latestState?.active_object) {
      raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
      const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
      if (hits.length > 0) {
        controls.enabled = false;
        const p = hits[0].point;
        pointerOp = { kind: 'sculpt', startX: coords.px, startY: coords.py, points: [[p.x, p.y, p.z]], ctrl: ev.ctrlKey };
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
      raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
      const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
      if (hits.length > 0) {
        const p = hits[0].point;
        const last = pointerOp.points[pointerOp.points.length - 1];
        const rad = parseFloat(sculptRadiusEl?.value || '0.35') || 0.35;
        if (Math.hypot(p.x - last[0], p.y - last[1], p.z - last[2]) >= rad * 0.15) {
          pointerOp.points.push([p.x, p.y, p.z]);
        }
      }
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
    const op = pointerOp;
    pointerOp = null;
    controls.enabled = true;
    if (marqueeEl) marqueeEl.classList.add('hidden');

    const coords = ndcFromEvent(ev);
    const dragDist = Math.hypot(coords.px - op.startX, coords.py - op.startY);
    const latestState = appState.latestState;
    const activeCamera = getActiveCamera();

    if (op.kind === 'sculpt') {
      if (op.points.length > 0 && latestState?.active_object) {
        callTool('sculpt_stroke', {
          object: latestState.active_object,
          brush: document.getElementById('sculpt-brush-select')?.value || 'draw',
          points: op.points,
          radius: parseFloat(sculptRadiusEl?.value || '0.35') || 0.35,
          strength: parseFloat(sculptStrengthEl?.value || '0.5') || 0.5,
          invert: Boolean(document.getElementById('sculpt-invert')?.checked) || op.ctrl,
          symmetry_x: Boolean(document.getElementById('sculpt-symx')?.checked),
          dyntopo: Boolean(document.getElementById('sculpt-dyntopo')?.checked),
          world_space: true,
        });
      }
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
      for (const vp of rm.vert_positions) {
        const worldP = new THREE.Vector3(...vp).applyMatrix4(wm);
        const proj = worldP.clone().project(activeCamera);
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
            ? h.object.userData.instanceNames[h.instanceId]
            : h.object.userData.objectName;
          if (objName && objName !== latestState?.active_object) {
            callTool('object_ops', { operation: 'select_active', object: objName });
          }
        }
      }
    }
  });

  document.getElementById('add-primitive-select')?.addEventListener('change', (e) => {
    const val = e.target.value;
    if (!val) return;
    callTool('add_primitive', { type: val });
    e.target.value = '';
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
