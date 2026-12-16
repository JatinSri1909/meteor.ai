import * as THREE from 'three';
import { appState } from '../../shared/state.js';
import { sceneGroup, renderer } from './engine.js';
export { resolveViewportPickTarget } from './selection-logic.js';

export function ndcFromEvent(ev) {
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

export function collectPickableMeshes(onlyActive) {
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

// Bounded triangle ranges keep the original index order and face IDs intact.
// The tree is constructed lazily on the first pick and shared by geometry.
const trees = new WeakMap();
function rangeTree(geometry, start, count) {
  const box = new THREE.Box3();
  if (count <= 384) {
    const point = new THREE.Vector3();
    for (let i = start; i < start + count; i++) {
      point.fromBufferAttribute(geometry.attributes.position, geometry.index.getX(i));
      box.expandByPoint(point);
    }
    return { box, start, count };
  }
  const half = Math.floor(count / 6) * 3;
  const left = rangeTree(geometry, start, half);
  const right = rangeTree(geometry, start + half, count - half);
  box.union(left.box).union(right.box);
  return { box, left, right };
}

export function acceleratePicking(mesh) {
  const geo = mesh.geometry;
  if (geo.index.count < 12000) return;
  const intersect = mesh.raycast;
  mesh.raycast = function (caster, hits) {
    const inverse = new THREE.Matrix4().copy(this.matrixWorld).invert();
    const ray = caster.ray.clone().applyMatrix4(inverse);
    if (!ray.intersectsBox(geo.boundingBox)) return;
    if (!trees.has(geo)) trees.set(geo, rangeTree(geo, 0, geo.index.count));
    const visit = node => {
      if (!ray.intersectsBox(node.box)) return;
      if (node.left) {
        visit(node.left);
        visit(node.right);
      } else {
        geo.setDrawRange(node.start, node.count);
        intersect.call(this, caster, hits);
      }
    };
    const { start, count } = geo.drawRange;
    try { visit(trees.get(geo)); }
    finally { geo.setDrawRange(start, count); }
  };
}
