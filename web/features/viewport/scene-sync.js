/**
 * Updates the Three.js scene graph from server state snapshots and notifies features.
 */

import * as THREE from 'three';
import { acceleratePicking } from './picking.js';
import { emit } from '../../shared/events.js';
import { appState } from '../../shared/state.js';
import { setSceneLoading, cursorRing, sceneGroup, renderer, requestViewportRender } from './engine.js';
import { buildSurfaceGeoAndMat, releaseUnusedTextures } from './materials.js';
import { syncSceneLightsAndEnv } from './lighting.js';
import { frameScene } from './camera.js';

function disposeGroup(group) {
  const disposedGeo = new Set();
  const disposedMat = new Set();
  group.traverse((child) => {
    if (child.isBatchedMesh) {
      child.dispose();
      child.material.dispose();
      return;
    }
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
  armGroup.userData.editingOverlay = true;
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
    hs.userData.objectName = obj.name;
    armGroup.add(hs);
    const ts = new THREE.Mesh(tailGeo, tailMat);
    ts.position.set(b.tail[0], b.tail[1], b.tail[2]);
    ts.renderOrder = 11;
    ts.userData.objectName = obj.name;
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
const materialRevisions = new Map();
let nextMaterialRevision = 0;

export function isEffectivelyVisible(obj, sources) {
  let curr = obj;
  const visited = new Set();
  while (curr && !visited.has(curr.name)) {
    if (!curr.visible) return false;
    visited.add(curr.name);
    curr = curr.parent ? sources.get(curr.parent) : null;
  }
  return true;
}

function collectDescendants(rootName, childrenMap) {
  const out = [];
  const stack = [rootName];
  const seen = new Set();
  while (stack.length > 0) {
    const curr = stack.pop();
    if (seen.has(curr)) continue;
    seen.add(curr);
    out.push(curr);
    for (const ch of childrenMap.get(curr) || []) {
      stack.push(ch.name);
    }
  }
  return out;
}

function syncSelectionOverlays(payload, sources, live) {
  if (appState.viewMode || payload.mode === 'edit') return;
  const selected = new Set(payload.selected_objects || []);
  if (payload.active_object) selected.add(payload.active_object);
  if (selected.size === 0) return;

  const childrenMap = new Map();
  for (const obj of payload.objects) {
    if (obj.parent) {
      if (!childrenMap.has(obj.parent)) childrenMap.set(obj.parent, []);
      childrenMap.get(obj.parent).push(obj);
    }
  }

  for (const name of selected) {
    const obj = sources.get(name);
    if (!obj || !isEffectivelyVisible(obj, sources)) continue;
    const isActive = name === payload.active_object;
    const box = new THREE.Box3();
    for (const memberName of collectDescendants(name, childrenMap)) {
      const member = sources.get(memberName);
      if (!member || !isEffectivelyVisible(member, sources)) continue;
      const rm = member.render_mesh;
      if (rm?.vert_positions?.length) {
        const wm = matrixFromColumns(member.world_matrix);
        const p = new THREE.Vector3();
        for (let i = 0; i < rm.vert_positions.length; i += 3) {
          p.fromArray(rm.vert_positions, i).applyMatrix4(wm);
          box.expandByPoint(p);
        }
      } else if (memberName === name && !childrenMap.get(name)?.length) {
        const wm = matrixFromColumns(member.world_matrix);
        const center = new THREE.Vector3().setFromMatrixPosition(wm);
        box.expandByPoint(center.clone().addScalar(-0.18));
        box.expandByPoint(center.clone().addScalar(0.18));
      }
    }
    if (box.isEmpty()) continue;
    const color = isActive ? 0xf59e0b : 0x58a6ff;
    const id = `selbox:${name}`;
    const key = JSON.stringify([color, box.min.toArray(), box.max.toArray()]);
    live.add(id);
    let node = nodes.get(id);
    if (node?.key !== key) {
      if (node) disposeGroup(node.root);
      const helper = new THREE.Box3Helper(box.clone(), color);
      helper.renderOrder = 9;
      node = { rm: null, key, root: helper };
      nodes.set(id, node);
      sceneGroup.add(node.root);
    }
  }
}

function resolveMaterialRevisions(materials) {
  const keys = new Map();
  for (const [name, material] of Object.entries(materials)) {
    let entry = materialRevisions.get(name);
    if (entry?.material !== material) {
      const signature = JSON.stringify(material);
      const revision = entry?.signature === signature ? entry.revision : ++nextMaterialRevision;
      entry = { material, signature, revision };
      materialRevisions.set(name, entry);
    }
    keys.set(name, entry.revision);
  }
  for (const name of materialRevisions.keys()) if (!keys.has(name)) materialRevisions.delete(name);
  return keys;
}

let needsInitialFrame = false;

function wire(root, obj, rm) {
  if (appState.viewMode) return;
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
  if (!appState.viewMode && obj.is_edit_target && rm.vert_positions.length) {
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

export function rebuildThreeScene(payload, { syncModeAndGizmoUI, partial = false, preview = false }) {
  if (!preview) setSceneLoading(partial);
  const hadGeometry = sceneGroup.children.length > 0;
  if (!preview) appState.latestState = payload;
  cursorRing.position.set(...payload.cursor_location);
  let totalVerts = 0, totalTris = 0;
  const sources = new Map(payload.objects.map(obj => [obj.name, obj]));
  const batches = new Map();
  const staticGroups = new Map();
  const shouldBatch = (!partial || preview) && payload.objects.length >= 250 &&
    (appState.viewMode || appState.currentShading === 'solid');
  const staticMembers = new Set();
  if (shouldBatch) {
    for (const object of payload.objects) {
      const mesh = object.render_mesh;
      if (!mesh?.indices.length || !isEffectivelyVisible(object, sources) || object.is_active || object.is_edit_target ||
          object.instance_source || !object.materials.length ||
          matrixFromColumns(object.world_matrix).determinant() <= 0) continue;
      const materials = object.materials.map(source => payload.materials[source.name] || source);
      if (materials.length > 1 || materials.some(material => material.transmission > 0 || material.base_color?.[3] < 0.999 ||
          ['blend', 'mask'].includes(material.alpha_mode?.mode))) continue;
      const key = JSON.stringify([materials.map(material => material.name), mesh.closed, mesh.uvs.length > 0,
        mesh.material_indices[0]]);
      if (!staticGroups.has(key)) staticGroups.set(key, []);
      staticGroups.get(key).push(object);
    }
    for (const objects of staticGroups.values()) {
      if (objects.length >= 8) for (const object of objects) staticMembers.add(object.name);
    }
  }
  const live = new Set();
  const shading = appState.viewMode ? 'solid' : appState.currentShading;
  const materialKeys = resolveMaterialRevisions(payload.materials);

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
    if (!isEffectivelyVisible(obj, sources)) continue;
    if (!appState.viewMode && obj.armature?.length) {
      retain('bones:' + obj.name, null, JSON.stringify([obj.armature, obj.world_matrix, obj.is_active]),
        () => buildArmatureGroup(obj));
    }
    if (!appState.viewMode && obj.kind === 'camera' && obj.camera?.optics?.f_stop != null && !obj.camera?.ortho_height) {
      const opt = obj.camera.optics;
      const fd = opt.focus_distance || 5.0;
      const fov = obj.camera.fov_deg || 45.0;
      const target = obj.camera.target || null;
      const aspect = currentRenderAspect();
      retain('focus:' + obj.name, null, JSON.stringify([fd, fov, target, aspect, obj.world_matrix, obj.is_active]), () => {
        const geo = buildFocusGuideGeometry(obj.world_matrix, fd, fov, target, aspect);
        const mat = new THREE.LineBasicMaterial({ color: obj.is_active ? 0x22d3ee : 0x64748b });
        const line = new THREE.Line(geo, mat);
        line.userData.focusParams = { world_matrix: obj.world_matrix, fd, fov, target };
        return line;
      });
    }
    const rm = obj.render_mesh;
    if (!rm) continue;
    obj.materials = obj.materials.map(m => payload.materials[m.name] || m);
    obj.previewTextureSize = payload.objects.length >= 250 ? 128 : 256;
    totalVerts += rm.vert_positions.length / 3;
    totalTris += rm.indices.length / 3;
    if (staticMembers.has(obj.name)) continue;
    const matrix = matrixFromColumns(obj.world_matrix);
    const surface = shading !== 'wireframe' && rm.indices.length > 0;
    const batchable = surface && obj.instance_source && !obj.is_edit_target && !obj.is_active;
    if (batchable) {
      const id = 'batch:' + JSON.stringify([obj.instance_source, obj.materials.map(m => m.name)]);
      if (!batches.has(id)) batches.set(id, { obj, rm, matrices: [], names: [] });
      const batch = batches.get(id);
      batch.matrices.push(matrix);
      batch.names.push(obj.name);
      if (shading === 'solid') continue;
    }
    const key = JSON.stringify([shading, appState.viewMode, obj.is_edit_target, obj.previewTextureSize, obj.materials.map(m => materialKeys.get(m.name) || m.name), !!batchable]);
    const root = retain('object:' + obj.name, rm, key, () => buildRoot(appState.viewMode ? { ...obj, is_edit_target: false } : obj, rm, surface && !batchable));
    const color = root.userData.wireColor;
    if (color) obj.is_active ? color.setRGB(0.09, 0.1, 0.12) : color.setRGB(0.22, 0.24, 0.28);
    if (!root.matrix.equals(matrix)) {
      root.matrixAutoUpdate = false;
      root.matrix.copy(matrix);
      root.matrixWorldNeedsUpdate = true;
      renderer.shadowMap.needsUpdate = true;
    }
  }

  for (const [group, objects] of staticGroups) {
    if (objects.length < 8) continue;
    for (let offset = 0; offset < objects.length; offset += 128) {
      const chunk = objects.slice(offset, offset + 128);
      const id = `static:${group}:${offset}`;
      const key = JSON.stringify(chunk[0].materials.map(material => materialKeys.get(material.name)));
      const previous = nodes.get(id)?.rm;
      const meshes = chunk.map(object => object.render_mesh);
      const sameLayout = previous?.length === meshes.length && meshes.every((mesh, i) =>
        mesh.positions.length === previous[i].positions.length && mesh.indices.length === previous[i].indices.length);
      const reusable = sameLayout && nodes.get(id).key === key;
      const batch = retain(id, reusable ? previous : meshes, key, () => {
        const vertices = meshes.reduce((sum, mesh) => sum + mesh.positions.length / 3, 0);
        const indices = meshes.reduce((sum, mesh) => sum + mesh.indices.length, 0);
        let result;
        for (const object of chunk) {
          const existing = nodes.get('object:' + object.name);
          const previousSurface = existing?.rm === object.render_mesh &&
            existing.root.children.find(child => child.isMesh);
          const { geo, mat } = previousSurface
            ? { geo: previousSurface.geometry, mat: previousSurface.material.clone() }
            : buildSurfaceGeoAndMat(object, object.render_mesh);
          if (!result) {
            result = new THREE.BatchedMesh(chunk.length, vertices, indices, mat);
            result.castShadow = result.receiveShadow = true;
            result.frustumCulled = false;
            result.perObjectFrustumCulled = true;
            result.userData.instanceNames = [];
          } else {
            mat.dispose();
          }
          const instance = result.addInstance(result.addGeometry(geo));
          if (!previousSurface) geo.dispose();
          result.userData.instanceNames[instance] = object.name;
        }
        return result;
      });
      if (reusable) {
        chunk.forEach((object, index) => {
          if (meshes[index] === previous[index]) return;
          const { geo, mat } = buildSurfaceGeoAndMat(object, meshes[index]);
          batch.setGeometryAt(index, geo);
          geo.dispose();
          mat.dispose();
          renderer.shadowMap.needsUpdate = true;
        });
        nodes.get(id).rm = meshes;
      }
      const old = new THREE.Matrix4();
      chunk.forEach((object, i) => {
        batch.userData.instanceNames[i] = object.name;
        const next = matrixFromColumns(object.world_matrix);
        batch.getMatrixAt(i, old);
        if (!next.equals(old)) {
          batch.setMatrixAt(i, next);
          renderer.shadowMap.needsUpdate = true;
        }
      });
    }
  }

  // Batch live procedural generated_instances into InstancedMesh per (host, source)
  for (const obj of payload.objects || []) {
    if (!obj.visible || !Array.isArray(obj.generated_instances) || !obj.generated_instances.length) continue;
    const hostMat = matrixFromColumns(obj.world_matrix);
    const bySource = new Map();
    for (const inst of obj.generated_instances) {
      if (!bySource.has(inst.source)) bySource.set(inst.source, []);
      const worldInst = hostMat.clone().multiply(matrixFromColumns(inst.transform));
      bySource.get(inst.source).push(worldInst);
    }
    for (const [srcName, instMats] of bySource) {
      const srcObj = sources.get(srcName);
      if (!srcObj?.render_mesh) continue;
      const batchId = `proc_inst:${obj.name}:${srcName}`;
      batches.set(batchId, {
        obj: { ...srcObj, instance_source: srcName },
        rm: srcObj.render_mesh,
        names: instMats.map(() => obj.name),
        matrices: instMats,
      });
      totalVerts += (srcObj.render_mesh.positions?.length || 0) * instMats.length;
      totalTris += ((srcObj.render_mesh.indices?.length || 0) / 3) * instMats.length;
    }
  }

  for (const [id, { obj, rm, names, matrices }] of batches) {
    const mesh = retain(id, rm, JSON.stringify([names.length, obj.materials.map(m => materialKeys.get(m.name) || m.name)]), () => {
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
  syncSelectionOverlays(payload, sources, live);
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

  document.getElementById('hud-stats').textContent =
    totalVerts.toLocaleString() + ' vertices \u2022 ' + totalTris.toLocaleString() + ' triangles';
  document.getElementById('viewport-empty').hidden = payload.objects.length > 0;
  const hasGeometry = sceneGroup.children.length > 0;
  const frameBtn = document.getElementById('btn-frame-scene');
  if (frameBtn) frameBtn.disabled = !hasGeometry;
  if (hasGeometry && !hadGeometry) {
    needsInitialFrame = partial;
    frameScene();
  } else if (needsInitialFrame && !partial && hasGeometry) {
    needsInitialFrame = false;
    frameScene();
  }

  syncSceneLightsAndEnv(payload);
  if (!partial) {
    releaseUnusedTextures(sceneGroup);
    emit('scene:updated', payload);
  }
}

export function previewObjectTransform(payload, name, next) {
  const byName = new Map(payload.objects.map(object => [object.name, object]));
  const active = byName.get(name);
  if (!active) return;
  const delta = next.clone().multiply(matrixFromColumns(active.world_matrix).invert());
  for (const object of payload.objects) {
    let ancestor = object;
    while (ancestor && ancestor.name !== name) ancestor = byName.get(ancestor.parent);
    if (!ancestor) continue;
    const matrix = delta.clone().multiply(matrixFromColumns(object.world_matrix));
    const root = nodes.get('object:' + object.name)?.root;
    if (root) {
      root.matrix.copy(matrix);
      root.matrixWorldNeedsUpdate = true;
    }
    if (!root || (object.instance_source && !object.is_active)) {
      for (const node of nodes.values()) {
        const index = node.root.userData.instanceNames?.indexOf(object.name) ?? -1;
        if (index < 0) continue;
        node.root.setMatrixAt(index, matrix);
        if (node.root.instanceMatrix) {
          node.root.instanceMatrix.needsUpdate = true;
          node.root.computeBoundingSphere();
        }
        break;
      }
    }
  }
}

export function previewGeometry(payload, name, mesh, syncModeAndGizmoUI) {
  if (!payload) return;
  const objects = payload.objects.map(object => ({
    ...object,
    render_mesh: object.name === name && mesh ? mesh : object.render_mesh,
  }));
  rebuildThreeScene({ ...payload, objects }, { syncModeAndGizmoUI, partial: true, preview: true });
}

function currentRenderAspect() {
  const stillW = Number(document.getElementById('still-width')?.value) || 0;
  const stillH = Number(document.getElementById('still-height')?.value) || 0;
  return stillW > 0 && stillH > 0 ? stillW / stillH : 1.0;
}

function buildFocusGuideGeometry(worldMatrix, fd, fov, target, aspect) {
  const wm = matrixFromColumns(worldMatrix);
  const eye = new THREE.Vector3(0, 0, 0).applyMatrix4(wm);
  let dir, up;
  if (Array.isArray(target) && target.length === 3) {
    dir = new THREE.Vector3(target[0], target[1], target[2]).sub(eye);
    if (dir.lengthSq() > 1e-10) dir.normalize();
    else dir.set(0, 1, 0);
    up = Math.abs(dir.z) > 0.999 ? new THREE.Vector3(0, 1, 0) : new THREE.Vector3(0, 0, 1);
  } else {
    dir = new THREE.Vector3(0, 0, -1).applyMatrix4(wm).sub(eye);
    if (dir.lengthSq() > 1e-10) dir.normalize();
    else dir.set(0, 1, 0);
    up = new THREE.Vector3(0, 1, 0).applyMatrix4(wm).sub(eye);
    if (up.lengthSq() > 1e-10) up.normalize();
    else up.set(0, 0, 1);
  }
  const right = new THREE.Vector3().crossVectors(dir, up);
  if (right.lengthSq() > 1e-10) right.normalize();
  else right.set(1, 0, 0);
  const orthoUp = new THREE.Vector3().crossVectors(right, dir).normalize();
  const halfH = fd * Math.tan((fov * Math.PI / 180) * 0.5);
  const halfW = halfH * aspect;
  const center = eye.clone().addScaledVector(dir, fd);
  const corner = (sx, sy) =>
    center.clone().addScaledVector(right, sx * halfW).addScaledVector(orthoUp, sy * halfH);
  return new THREE.BufferGeometry().setFromPoints([
    corner(-1, -1),
    corner(1, -1),
    corner(1, 1),
    corner(-1, 1),
    corner(-1, -1),
  ]);
}

export function refreshFocusGuides() {
  const aspect = currentRenderAspect();
  let updated = false;
  for (const [id, node] of nodes) {
    if (!id.startsWith('focus:')) continue;
    const params = node.root?.userData?.focusParams;
    if (!params) continue;
    const nextGeo = buildFocusGuideGeometry(params.world_matrix, params.fd, params.fov, params.target, aspect);
    node.root.geometry?.dispose();
    node.root.geometry = nextGeo;
    updated = true;
  }
  if (updated) requestViewportRender();
}
