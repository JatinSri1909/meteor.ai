import * as THREE from 'three';
import { callTool } from '../../shared/api.js';
import { appState } from '../../shared/state.js';
import { controls, gizmoTarget, requestViewportRender, transformControls } from './engine.js';

let gizmoStartPos = new THREE.Vector3();
let editSelectionCenter = null;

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
    for (let i = 0; i < rm.vert_positions.length / 3; i++) {
      if (rm.vert_selected && rm.vert_selected[i]) {
        sum.add(new THREE.Vector3().fromArray(rm.vert_positions, i * 3).applyMatrix4(wm));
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

export function initGizmo() {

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
}
