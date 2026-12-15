/**
 * Top-right 2D canvas 3D axis orientation gizmo.
 */

import * as THREE from 'three';
import { colorToken } from '../../shared/state.js';

const gizmoCanvas = document.getElementById('axis-gizmo');
const gctx = gizmoCanvas?.getContext('2d');

const gizmoAxes = [
  { label: 'X', vec: new THREE.Vector3(1, 0, 0), color: colorToken('--signal') },
  { label: 'Y', vec: new THREE.Vector3(0, 1, 0), color: colorToken('--axis-y') },
  { label: 'Z', vec: new THREE.Vector3(0, 0, 1), color: colorToken('--axis-z') },
];
let gizmoEdgeColor = colorToken('--rule');

export function updateAxisGizmoTheme(isDark) {
  gizmoAxes[0].color = colorToken('--signal') || (isDark ? '#e06c58' : '#b83b28');
  gizmoAxes[1].color = colorToken('--axis-y') || (isDark ? '#58b870' : '#267a3e');
  gizmoAxes[2].color = colorToken('--axis-z') || (isDark ? '#5ca3d6' : '#1e5f8c');
  gizmoEdgeColor = colorToken('--rule') || (isDark ? '#2a2a2a' : '#d4d4d4');
}

export function drawAxisGizmo(camera) {
  if (!gizmoCanvas || !gctx || !camera) return;
  const w = gizmoCanvas.width;
  const h = gizmoCanvas.height;
  const cx = w / 2;
  const cy = h / 2;
  gctx.clearRect(0, 0, w, h);

  const invQuat = camera.quaternion.clone().invert();

  const r = 13;
  const pts = [];
  for (const sx of [-1, 1]) {
    for (const sy of [-1, 1]) {
      for (const sz of [-1, 1]) {
        const v = new THREE.Vector3(sx, sy, sz).applyQuaternion(invQuat);
        pts.push({ x: cx + v.x * r, y: cy - v.y * r, z: v.z });
      }
    }
  }
  const edges = [
    [0, 1], [2, 3], [4, 5], [6, 7],
    [0, 2], [1, 3], [4, 6], [5, 7],
    [0, 4], [1, 5], [2, 6], [3, 7],
  ];
  gctx.strokeStyle = gizmoEdgeColor;
  gctx.lineWidth = 1;
  gctx.beginPath();
  for (const [a, b] of edges) {
    gctx.moveTo(pts[a].x, pts[a].y);
    gctx.lineTo(pts[b].x, pts[b].y);
  }
  gctx.stroke();

  const projected = gizmoAxes.map((ax) => {
    const v = ax.vec.clone().applyQuaternion(invQuat);
    return { ...ax, px: cx + v.x * 26, py: cy - v.y * 26, pz: v.z };
  });
  projected.sort((a, b) => a.pz - b.pz);

  for (const p of projected) {
    gctx.strokeStyle = p.color;
    gctx.lineWidth = 1.8;
    gctx.beginPath();
    gctx.moveTo(cx, cy);
    gctx.lineTo(p.px, p.py);
    gctx.stroke();

    gctx.fillStyle = p.color;
    gctx.font = '600 10.5px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
    gctx.textAlign = 'center';
    gctx.textBaseline = 'middle';
    const lx = cx + (p.px - cx) * 1.32;
    const ly = cy + (p.py - cy) * 1.32;
    gctx.fillText(p.label, lx, ly);
  }
}

export function getAxisGizmoCanvas() {
  return gizmoCanvas;
}
