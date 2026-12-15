import * as THREE from 'three';
import { raycaster } from './engine.js';
import { collectPickableMeshes } from './picking.js';

let pending, frame;
export function queueDab(op, coords, activeCamera, sculptRadiusEl) {
  pending = () => {
    raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
    const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
    if (hits.length > 0) {
      const p = hits[0].point;
      const last = op.points[op.points.length - 1];
      const rad = parseFloat(sculptRadiusEl?.value || '0.35') || 0.35;
      if (Math.hypot(p.x - last[0], p.y - last[1], p.z - last[2]) >= rad * 0.15) {
        op.points.push([p.x, p.y, p.z]);
        op.onDab?.();
      }
    }
  };
  if (!frame) frame = requestAnimationFrame(flushDab);
}

export function flushDab() {
  cancelAnimationFrame(frame);
  frame = 0;
  pending?.();
  pending = null;
}
