import * as THREE from 'three';
import { callTool } from '../../shared/api.js';
import { appState } from '../../shared/state.js';
import { controls, gizmoTarget, requestViewportRender, transformControls } from './engine.js';

import { previewObjectTransform, previewGeometry } from './scene-sync.js';
import { geometryGesture } from './gesture-preview.js';

let drag;
let frame = 0;
let cancelling = false;
const startPosition = new THREE.Vector3();
const startOrientation = new THREE.Quaternion();
const eulerDegrees = quaternion => new THREE.Euler().setFromQuaternion(quaternion, 'ZYX')
  .toArray().slice(0, 3).map(THREE.MathUtils.radToDeg);
const matrix = object => object ? new THREE.Matrix4().fromArray(object.world_matrix.flat()) : new THREE.Matrix4();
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

  if (appState.gizmoDragging) return;
  if (appState.viewMode || !payload || isSculpt || appState.gizmoMode === 'off') {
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
    wm.decompose(new THREE.Vector3(), gizmoTarget.quaternion, new THREE.Vector3());
    transformControls.setSpace('local');
    gizmoTarget.scale.set(1, 1, 1);
    transformControls.attach(gizmoTarget);
  } else {
    const active = payload.objects?.find((o) => o.name === payload.active_object);
    if (!active) {
      transformControls.detach();
      return;
    }
    matrix(active).decompose(gizmoTarget.position, gizmoTarget.quaternion, gizmoTarget.scale);
    transformControls.setSpace('local');
    transformControls.attach(gizmoTarget);
  }
}


function argumentsFor(current) {
  if (current.tool === 'transform_selection') {
    const shift = gizmoTarget.position.clone().sub(startPosition);
    const inverse = matrix(current.object).invert();
    const origin = new THREE.Vector3().applyMatrix4(inverse);
    const translate = shift.applyMatrix4(inverse).sub(origin).toArray();
    const rotate = startOrientation.clone().invert().multiply(gizmoTarget.quaternion);
    return { object: current.object.name, translate, rotate_deg: eulerDegrees(rotate), scale: gizmoTarget.scale.toArray() };
  }
  gizmoTarget.updateMatrix();
  const parent = current.payload.objects.find(object => object.name === current.object.parent);
  const local = matrix(parent).invert().multiply(gizmoTarget.matrix);
  const position = new THREE.Vector3(), quaternion = new THREE.Quaternion(), scale = new THREE.Vector3();
  local.decompose(position, quaternion, scale);
  return { object: current.object.name, location: position.toArray(), rotation_deg: eulerDegrees(quaternion), scale: scale.toArray() };
}

export function initGizmo() {
  function stop(cancelled) {
    if (!drag) return;
    const current = drag;
    drag = null;
    cancelAnimationFrame(frame);
    frame = 0;
    gizmoTarget.updateMatrix();
    const args = argumentsFor(current);
    const unchanged = gizmoTarget.matrix.equals(current.startMatrix);
    const valid = current.geometry ? current.geometry.stop() : appState.latestState === current.payload;
    if (!cancelled && valid && !unchanged) {
      callTool(current.tool, args).then(result => {
        if (!result.ok) previewGeometry(appState.latestState, current.object.name, null, syncModeAndGizmoUI);
      });
    } else {
      previewGeometry(appState.latestState, current.object.name, null, syncModeAndGizmoUI);
    }
  }

  transformControls.addEventListener('dragging-changed', event => {
    appState.gizmoDragging = Boolean(event.value);
    controls.enabled = !appState.gizmoDragging;
    if (!event.value) {
      stop(cancelling);
      return;
    }
    const payload = appState.latestState;
    const object = payload?.objects.find(obj => obj.name === payload.active_object);
    if (!object || appState.viewMode) return;
    startPosition.copy(gizmoTarget.position);
    startOrientation.copy(gizmoTarget.quaternion);
    gizmoTarget.updateMatrix();
    const tool = appState.interactionMode === 'edit' ? 'transform_selection' : 'object_transform';
    drag = { payload, object, tool, startMatrix: gizmoTarget.matrix.clone() };
    if (tool === 'transform_selection') drag.geometry = geometryGesture(payload, object.name, tool, syncModeAndGizmoUI);
  });

  transformControls.addEventListener('objectChange', () => {
    if (!drag || frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (!drag || appState.latestState !== drag.payload) return;
      if (drag.geometry) {
        drag.geometry.update(argumentsFor(drag));
      } else {
        gizmoTarget.updateMatrix();
        previewObjectTransform(drag.payload, drag.object.name, gizmoTarget.matrix);
        requestViewportRender();
      }
    });
  });
  function cancel() {
    if (!drag) return;
    cancelling = true;
    transformControls.reset();
    transformControls.pointerUp(null);
    cancelling = false;
  }
  window.addEventListener('blur', cancel);
  window.addEventListener('pointercancel', cancel);
  window.addEventListener('keydown', event => { if (event.key === 'Escape') cancel(); });
}
