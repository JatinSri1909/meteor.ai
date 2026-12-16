/**
 * Camera framing, preset orthographic/perspective views, and scene camera snapping.
 */

import * as THREE from 'three';
import { appState } from '../../shared/state.js';
import {
  applyPostFxPreview,
  controls,
  getActiveCamera,
  getActiveOrthoHeight,
  host,
  orthoCamera,
  perspCamera,
  reducedMotion,
  requestViewportRender,
  sceneGroup,
  setActiveOrthoHeight,
  setActiveViewportCamera,
  setCameraFlight,
  updateCameraProjection,
} from './engine.js';

export function frameScene(animate = false) {
  const bounds = new THREE.Box3().setFromObject(sceneGroup);
  if (bounds.isEmpty()) return;

  const activeCamera = getActiveCamera();
  const { center, radius } = bounds.getBoundingSphere(new THREE.Sphere());
  const direction = activeCamera.position.clone().sub(controls.target).normalize();
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  const fitAxis = Math.min(aspect, 1);
  const fitRadius = Math.max(radius, 0.05);
  const halfFov = THREE.MathUtils.degToRad(perspCamera.fov * 0.5);
  const halfAngle = Math.atan(Math.tan(halfFov) * Math.max(fitAxis, 0.05));
  const distance = (1.1 * fitRadius) / Math.sin(halfAngle);

  const height = (2.2 * fitRadius) / Math.max(fitAxis, 0.05);
  activeCamera.near = Math.min(activeCamera.near, (distance - fitRadius) * 0.5);
  activeCamera.far = Math.max(activeCamera.far, distance + fitRadius * 2);
  const position = center.clone().addScaledVector(direction, distance);

  if (animate && !reducedMotion.matches) {
    setCameraFlight({
      start: performance.now(),
      fromPosition: activeCamera.position.clone(),
      toPosition: position,
      fromTarget: controls.target.clone(),
      toTarget: center,
      fromHeight: getActiveOrthoHeight() ?? height,
      toHeight: height,
      fromZoom: orthoCamera.zoom,
    });
  } else {
    setCameraFlight(null);
    if (activeCamera.isOrthographicCamera) {
      setActiveOrthoHeight(height);
      orthoCamera.zoom = 1;
    }
    controls.target.copy(center);
    activeCamera.position.copy(position);
    controls.update();
  }
  updateCameraProjection(aspect);
  requestViewportRender();
}

export function setCameraView(viewName) {
  document.querySelectorAll('.cam-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.cam === viewName);
  });
  const labelMap = { persp: 'Perspective', front: 'Front Ortho', right: 'Right Ortho', top: 'Top Ortho' };
  const gizmoLabel = document.getElementById('gizmo-label');
  if (gizmoLabel) gizmoLabel.textContent = labelMap[viewName] || 'Perspective';

  const activeCamera = getActiveCamera();
  const t = controls.target.clone();
  const d = activeCamera.position.distanceTo(t) || 4.0;
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);

  if (viewName === 'front' || viewName === 'right' || viewName === 'top') {
    setActiveOrthoHeight(2 * d * Math.tan((perspCamera.fov * Math.PI) / 360));
    orthoCamera.up.set(0, 0, 1);
    orthoCamera.zoom = 1;
    switch (viewName) {
      case 'front':
        orthoCamera.position.set(t.x, t.y - d, t.z);
        break;
      case 'right':
        orthoCamera.position.set(t.x + d, t.y, t.z);
        break;
      case 'top':
        orthoCamera.position.set(t.x, t.y - 0.001, t.z + d);
        break;
    }
    updateCameraProjection(aspect);
    setActiveViewportCamera(orthoCamera);
  } else {
    setActiveOrthoHeight(null);
    perspCamera.up.set(0, 0, 1);
    perspCamera.position.set(t.x + d * 0.6, t.y - d * 0.72, t.z + d * 0.42);
    updateCameraProjection(aspect);
    setActiveViewportCamera(perspCamera);
  }
  controls.update();
  applyPostFxPreview();
}

export function snapViewportToCameraObject(camName) {
  const latestState = appState.latestState;
  if (!latestState || !camName) return;
  const obj = (latestState.objects || []).find((o) => o.name === camName && o.camera);
  if (!obj) return;

  const loc = obj.world_matrix
    ? [obj.world_matrix[3][0], obj.world_matrix[3][1], obj.world_matrix[3][2]]
    : (obj.location || [4, -4, 3]);
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  const near = Math.max(0.01, obj.camera.near || 0.05);
  const far = Math.max(near + 1, obj.camera.far || 200);
  const isOrtho = obj.camera.ortho_height != null && obj.camera.ortho_height > 0;

  let targetPos = obj.camera.target;
  let upVec = new THREE.Vector3(0, 0, 1);
  if (!targetPos && obj.world_matrix) {
    const wm = new THREE.Matrix4().fromArray(obj.world_matrix.flat());
    const fwd = new THREE.Vector3(0, 0, -1).transformDirection(wm);
    upVec = new THREE.Vector3(0, 1, 0).transformDirection(wm).normalize();
    targetPos = [loc[0] + fwd.x * 4.0, loc[1] + fwd.y * 4.0, loc[2] + fwd.z * 4.0];
  } else if (targetPos) {
    const dx = targetPos[0] - loc[0];
    const dy = targetPos[1] - loc[1];
    const dz = targetPos[2] - loc[2];
    const len = Math.hypot(dx, dy, dz) || 1.0;
    if (Math.abs(dz / len) > 0.999) upVec.set(0, 1, 0);
  }

  if (isOrtho) {
    setActiveOrthoHeight(obj.camera.ortho_height);
    orthoCamera.position.set(loc[0], loc[1], loc[2]);
    orthoCamera.up.copy(upVec);
    orthoCamera.near = near;
    orthoCamera.far = far;
    orthoCamera.zoom = 1;
    updateCameraProjection(aspect);
    setActiveViewportCamera(orthoCamera);
  } else {
    setActiveOrthoHeight(null);
    perspCamera.position.set(loc[0], loc[1], loc[2]);
    perspCamera.up.copy(upVec);
    perspCamera.fov = obj.camera.fov_deg || 45;
    perspCamera.near = near;
    perspCamera.far = far;
    updateCameraProjection(aspect);
    setActiveViewportCamera(perspCamera);
  }

  if (targetPos) {
    controls.target.set(targetPos[0], targetPos[1], targetPos[2]);
  }
  const gizmoLabel = document.getElementById('gizmo-label');
  if (gizmoLabel) gizmoLabel.textContent = camName + (isOrtho ? ' (Ortho)' : '');
  controls.update();
  applyPostFxPreview();
}
