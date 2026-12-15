/**
 * Updates the Three.js scene graph from server state snapshots and notifies features.
 */

import * as THREE from 'three';
import { acceleratePicking } from './picking.js';
import { emit } from '../../shared/events.js';
import { appState } from '../../shared/state.js';
import { cursorRing, sceneGroup, renderer } from './engine.js';
import { buildSurfaceGeoAndMat } from './materials.js';
import { syncSceneLightsAndEnv } from './lighting.js';
import { frameScene } from './camera.js';

function disposeGroup(group) {
  const disposedGeo = new Set();
  const disposedMat = new Set();
  group.traverse((child) => {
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
  group.removeFromParent();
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

const nodes = new Map();

function wire(root, obj, rm) {
  const edges = rm.wire_edges;
  if (!edges.length || appState.currentShading === 'solid') return;
  const full = obj.is_edit_target || appState.currentShading === 'wireframe';
  const stride = full ? 1 : Math.max(1, Math.ceil(edges.length / 80000));
  const position = new THREE.BufferAttribute(rm.wire_positions, 3);
  const indices = stride === 1 ? edges : new Uint32Array(2 * Math.ceil(edges.length / (2 * stride)));
  if (stride > 1) {
    for (let i = 0; i < indices.length; i += 2) {
      indices[i] = edges[i * stride];
      indices[i + 1] = edges[i * stride + 1];
    }
  }
  function lines(index, selected) {
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', position);
    geo.setIndex(new THREE.BufferAttribute(index, 1));
    const line = new THREE.LineSegments(geo, new THREE.LineBasicMaterial());
    if (selected) {
      line.material.color.setRGB(1, 0.62, 0.04);
      line.renderOrder = 2;
    } else root.userData.wireColor = line.material.color;
    root.add(line);
  }
  lines(indices, false);
  if (obj.is_edit_target) {
    const selected = new Uint32Array(2 * rm.wire_selected.reduce((n, x) => n + x, 0));
    let j = 0;
    rm.wire_selected.forEach((flag, i) => {
      if (flag) {
        selected[j++] = edges[i * 2];
        selected[j++] = edges[i * 2 + 1];
      }
    });
    if (j) lines(selected, true);
  }
}

function buildRoot(obj, rm, surface) {
  const root = new THREE.Group();
  if (surface) {
    const { geo, mat } = buildSurfaceGeoAndMat(obj, rm);
    const mesh = new THREE.Mesh(geo, mat);
    acceleratePicking(mesh);
    mesh.castShadow = mesh.receiveShadow = true;
    mesh.userData.objectName = obj.name;
    root.add(mesh);
  }
  if (obj.is_edit_target && rm.vert_positions.length) {
    const colors = new Float32Array(rm.vert_positions.length);
    const selected = [1, 0.62, 0.04], idle = [0.42, 0.45, 0.52];
    rm.vert_selected.forEach((flag, i) => colors.set(flag ? selected : idle, 3 * i));
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.BufferAttribute(rm.vert_positions, 3));
    geo.setAttribute('color', new THREE.BufferAttribute(colors, 3));
    root.add(new THREE.Points(geo, new THREE.PointsMaterial({
      size: 5.5, sizeAttenuation: false, vertexColors: true,
    })));
  }
  wire(root, obj, rm);
  return root;
}

export function rebuildThreeScene(payload, { syncModeAndGizmoUI }) {
  const hadGeometry = sceneGroup.children.length > 0;
  appState.latestState = payload;
  cursorRing.position.set(...payload.cursor_location);
  let totalVerts = 0, totalTris = 0;
  const sources = new Map(payload.objects.map(obj => [obj.name, obj]));
  const batches = new Map();
  const live = new Set();
  const shading = appState.currentShading;

  function retain(id, rm, key, build) {
    live.add(id);
    let node = nodes.get(id);
    if (node?.rm !== rm || node?.key !== key) {
      if (node) disposeGroup(node.root);
      node = { rm, key, root: build() };
      nodes.set(id, node);
      sceneGroup.add(node.root);
      renderer.shadowMap.needsUpdate = true;
    }
    return node.root;
  }

  for (const obj of payload.objects) {
    if (obj.instance_source) obj.render_mesh = sources.get(obj.instance_source)?.render_mesh;
    if (!obj.visible) continue;
    if (obj.armature?.length) {
      retain('bones:' + obj.name, null, JSON.stringify([obj.armature, obj.world_matrix, obj.is_active]),
        () => buildArmatureGroup(obj));
    }
    const rm = obj.render_mesh;
    if (!rm) continue;
    obj.materials = obj.materials.map(m => payload.materials[m.name] || m);
    totalVerts += rm.vert_positions.length / 3;
    totalTris += rm.indices.length / 3;
    const matrix = matrixFromColumns(obj.world_matrix);
    const surface = shading !== 'wireframe' && rm.indices.length > 0;
    const batchable = surface && obj.instance_source && !obj.is_edit_target;
    if (batchable) {
      const id = 'batch:' + JSON.stringify([obj.instance_source, obj.materials.map(m => m.name)]);
      if (!batches.has(id)) batches.set(id, { obj, rm, matrices: [], names: [] });
      const batch = batches.get(id);
      batch.matrices.push(matrix);
      batch.names.push(obj.name);
      if (shading === 'solid') continue;
    }
    const key = JSON.stringify([shading, obj.is_edit_target, obj.materials, !!batchable]);
    const root = retain('object:' + obj.name, rm, key, () => buildRoot(obj, rm, surface && !batchable));
    const color = root.userData.wireColor;
    if (color) obj.is_active ? color.setRGB(0.09, 0.1, 0.12) : color.setRGB(0.22, 0.24, 0.28);
    if (!root.matrix.equals(matrix)) {
      root.matrixAutoUpdate = false;
      root.matrix.copy(matrix);
      root.matrixWorldNeedsUpdate = true;
      renderer.shadowMap.needsUpdate = true;
    }
  }

  for (const [id, { obj, rm, names, matrices }] of batches) {
    const mesh = retain(id, rm, JSON.stringify([names.length, obj.materials]), () => {
      const { geo, mat } = buildSurfaceGeoAndMat(obj, rm);
      const batch = new THREE.InstancedMesh(geo, mat, names.length);
      batch.userData.instanceSource = obj.instance_source;
      return batch;
    });
    mesh.userData.instanceNames = names;
    const old = new THREE.Matrix4();
    let dirty = !mesh.boundingSphere;
    matrices.forEach((matrix, i) => {
      mesh.getMatrixAt(i, old);
      if (!old.equals(matrix)) {
        mesh.setMatrixAt(i, matrix);
        dirty = true;
      }
    });
    if (dirty) {
      mesh.instanceMatrix.needsUpdate = true;
      mesh.computeBoundingSphere();
      mesh.computeBoundingBox();
      renderer.shadowMap.needsUpdate = true;
    }
  }
  for (const [id, node] of nodes) {
    if (live.has(id)) continue;
    disposeGroup(node.root);
    nodes.delete(id);
    renderer.shadowMap.needsUpdate = true;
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
