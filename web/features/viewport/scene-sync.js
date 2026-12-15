/**
 * Rebuilds the Three.js scene graph from server state snapshots and notifies features.
 */

import * as THREE from 'three';
import { emit } from '../../shared/events.js';
import { appState } from '../../shared/state.js';
import { cursorRing, sceneGroup } from './engine.js';
import { buildSurfaceGeoAndMat } from './materials.js';
import { syncSceneLightsAndEnv } from './lighting.js';
import { frameScene } from './camera.js';

function disposeGroup(group) {
  const disposedGeo = new Set();
  const disposedMat = new Set();
  group.traverse((child) => {
    if (child === group) return;
    if (child.isInstancedMesh && typeof child.dispose === 'function') {
      child.dispose();
    }
    if (child.geometry && !disposedGeo.has(child.geometry)) {
      child.geometry.dispose();
      disposedGeo.add(child.geometry);
    }
    if (child.material) {
      const mats = Array.isArray(child.material) ? child.material : [child.material];
      for (const m of mats) {
        if (m && !disposedMat.has(m)) {
          m.dispose();
          disposedMat.add(m);
        }
      }
    }
  });
  while (group.children.length > 0) {
    group.children.pop();
  }
}

function matrixFromColumns(c) {
  const m = new THREE.Matrix4();
  m.set(
    c[0][0], c[1][0], c[2][0], c[3][0],
    c[0][1], c[1][1], c[2][1], c[3][1],
    c[0][2], c[1][2], c[2][2], c[3][2],
    c[0][3], c[1][3], c[2][3], c[3][3]
  );
  return m;
}

function buildArmatureGroup(obj) {
  const armGroup = new THREE.Group();
  armGroup.applyMatrix4(matrixFromColumns(obj.world_matrix));
  const boneLinePos = [];
  const headGeo = new THREE.SphereGeometry(0.035, 10, 8);
  const headMat = new THREE.MeshBasicMaterial({ color: obj.is_active ? 0xffb020 : 0x46e5ff, depthTest: false });
  const tailGeo = new THREE.SphereGeometry(0.022, 8, 6);
  const tailMat = new THREE.MeshBasicMaterial({ color: 0x46e5ff, depthTest: false });

  for (const b of obj.armature) {
    boneLinePos.push(b.head[0], b.head[1], b.head[2], b.tail[0], b.tail[1], b.tail[2]);
    const hs = new THREE.Mesh(headGeo, headMat);
    hs.position.set(b.head[0], b.head[1], b.head[2]);
    hs.renderOrder = 11;
    armGroup.add(hs);
    const ts = new THREE.Mesh(tailGeo, tailMat);
    ts.position.set(b.tail[0], b.tail[1], b.tail[2]);
    ts.renderOrder = 11;
    armGroup.add(ts);
  }

  const boneGeo = new THREE.BufferGeometry();
  boneGeo.setAttribute('position', new THREE.Float32BufferAttribute(boneLinePos, 3));
  const boneMat = new THREE.LineBasicMaterial({
    color: obj.is_active ? 0x50e8ff : 0x2ba8c8,
    depthTest: false,
  });
  const boneLines = new THREE.LineSegments(boneGeo, boneMat);
  boneLines.renderOrder = 10;
  armGroup.add(boneLines);
  return armGroup;
}

export function rebuildThreeScene(payload, { syncModeAndGizmoUI }) {
  const hadGeometry = sceneGroup.children.length > 0;
  appState.latestState = payload;
  disposeGroup(sceneGroup);
  cursorRing.position.set(...payload.cursor_location);

  let totalVerts = 0;
  let totalTris = 0;

  const sources = new Map(payload.objects.map((obj) => [obj.name, obj]));
  const instancedBatches = new Map();

  for (const obj of payload.objects) {
    if (obj.instance_source) obj.render_mesh = sources.get(obj.instance_source)?.render_mesh;
    if (!obj.visible) continue;

    if (obj.armature && obj.armature.length > 0) {
      sceneGroup.add(buildArmatureGroup(obj));
    }
    if (!obj.render_mesh) continue;

    obj.materials = obj.materials.map((m) => payload.materials[m.name] || m);
    const rm = obj.render_mesh;
    totalVerts += rm.vert_positions.length;
    totalTris += rm.indices.length / 3;

    const mat4 = matrixFromColumns(obj.world_matrix);
    const sharedKey =
      obj.instance_source && !obj.is_edit_target
        ? JSON.stringify([obj.instance_source, obj.materials.map((m) => m.name)])
        : null;

    if (sharedKey && appState.currentShading !== 'wireframe' && rm.indices.length > 0) {
      let batch = instancedBatches.get(sharedKey);
      if (!batch) {
        batch = { sampleObj: obj, rm, matrices: [], names: [] };
        instancedBatches.set(sharedKey, batch);
      }
      batch.matrices.push(mat4);
      batch.names.push(obj.name);
      if (appState.currentShading === 'solid') continue;
    }

    const objRoot = new THREE.Group();
    objRoot.applyMatrix4(mat4);

    if (!sharedKey && appState.currentShading !== 'wireframe' && rm.indices.length > 0) {
      const { geo, mat } = buildSurfaceGeoAndMat(obj, rm);
      const mesh = new THREE.Mesh(geo, mat);
      mesh.castShadow = true;
      mesh.receiveShadow = true;
      mesh.userData.objectName = obj.name;
      objRoot.add(mesh);
    }

    if (obj.is_edit_target && payload.mode === 'edit' && rm.vert_positions.length > 0) {
      const vPos = [];
      const vCol = [];
      for (let vi = 0; vi < rm.vert_positions.length; vi++) {
        const vp = rm.vert_positions[vi];
        vPos.push(vp[0], vp[1], vp[2]);
        const sel = Boolean(rm.vert_selected && rm.vert_selected[vi]);
        if (sel) vCol.push(1.0, 0.62, 0.04);
        else vCol.push(0.42, 0.45, 0.52);
      }
      const ptsGeo = new THREE.BufferGeometry();
      ptsGeo.setAttribute('position', new THREE.Float32BufferAttribute(vPos, 3));
      ptsGeo.setAttribute('color', new THREE.Float32BufferAttribute(vCol, 3));
      const ptsMat = new THREE.PointsMaterial({ size: 5.5, sizeAttenuation: false, vertexColors: true });
      objRoot.add(new THREE.Points(ptsGeo, ptsMat));
    }

    if (appState.currentShading !== 'solid' && rm.wire_edges.length > 0) {
      const linePos = [];
      const lineCol = [];
      for (let ei = 0; ei < rm.wire_edges.length; ei++) {
        const [a, b] = rm.wire_edges[ei];
        const pa = rm.wire_positions[a];
        const pb = rm.wire_positions[b];
        linePos.push(pa[0], pa[1], pa[2], pb[0], pb[1], pb[2]);
        const sel = obj.is_edit_target && rm.wire_selected[ei];
        const col = sel ? [1.0, 0.62, 0.04] : obj.is_active ? [0.09, 0.1, 0.12] : [0.22, 0.24, 0.28];
        lineCol.push(...col, ...col);
      }
      const lineGeo = new THREE.BufferGeometry();
      lineGeo.setAttribute('position', new THREE.Float32BufferAttribute(linePos, 3));
      lineGeo.setAttribute('color', new THREE.Float32BufferAttribute(lineCol, 3));
      const lineMat = new THREE.LineBasicMaterial({ vertexColors: true });
      objRoot.add(new THREE.LineSegments(lineGeo, lineMat));
    }

    sceneGroup.add(objRoot);
  }

  for (const batch of instancedBatches.values()) {
    const { geo, mat } = buildSurfaceGeoAndMat(batch.sampleObj, batch.rm);
    const instMesh = new THREE.InstancedMesh(geo, mat, batch.matrices.length);
    for (let i = 0; i < batch.matrices.length; i++) {
      instMesh.setMatrixAt(i, batch.matrices[i]);
    }
    instMesh.instanceMatrix.needsUpdate = true;
    instMesh.userData.instanceSource = batch.sampleObj.instance_source;
    instMesh.userData.instanceNames = batch.names;
    instMesh.computeBoundingSphere();
    sceneGroup.add(instMesh);
  }

  if (payload.mode === 'edit') {
    appState.interactionMode = 'edit';
  } else if (appState.interactionMode !== 'sculpt') {
    appState.interactionMode = 'object';
  }
  syncModeAndGizmoUI(payload);

  document.getElementById('hud-active').textContent = payload.active_object || 'No selection';
  document.getElementById('hud-stats').textContent =
    totalVerts.toLocaleString() + ' vertices / ' + totalTris.toLocaleString() + ' triangles';
  document.getElementById('viewport-empty').hidden = payload.objects.length > 0;
  const hasGeometry = sceneGroup.children.length > 0;
  document.getElementById('btn-frame-scene').disabled = !hasGeometry;
  if (hasGeometry && !hadGeometry) frameScene();

  syncSceneLightsAndEnv(payload);
  emit('scene:updated', payload);
}
