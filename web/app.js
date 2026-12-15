import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';

// Match Blender Z-up coordinate system!
THREE.Object3D.DEFAULT_UP.set(0, 0, 1);

const host = document.getElementById('viewport-canvas-host');
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0f1013);
scene.fog = new THREE.Fog(0x0f1013, 22, 65);

const camera = new THREE.PerspectiveCamera(45, host.clientWidth / Math.max(host.clientHeight, 1), 0.05, 500);
camera.up.set(0, 0, 1);
camera.position.set(2.4, -2.9, 2.0);

const renderer = new THREE.WebGLRenderer({ antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(host.clientWidth, host.clientHeight);
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.08;
host.appendChild(renderer.domElement);

const controls = new OrbitControls(camera, renderer.domElement);
controls.enableDamping = true;
controls.dampingFactor = 0.07;
controls.target.set(0, 0, 0.5);

// Studio lighting
scene.add(new THREE.HemisphereLight(0xdce6f5, 0x22252b, 0.95));
const keyLight = new THREE.DirectionalLight(0xffffff, 1.5);
keyLight.position.set(5, -6, 8);
scene.add(keyLight);
const fillLight = new THREE.DirectionalLight(0x8db4ff, 0.55);
fillLight.position.set(-6, 4, 3);
scene.add(fillLight);

// Subtle XY Grid + RGB Axes
const grid = new THREE.GridHelper(24, 24, 0x2a2d36, 0x1b1d23);
grid.rotation.x = Math.PI / 2;
scene.add(grid);

const axes = new THREE.AxesHelper(4.0);
scene.add(axes);

const sceneGroup = new THREE.Group();
scene.add(sceneGroup);

// 3D Cursor
const cursorRing = new THREE.Mesh(
  new THREE.TorusGeometry(0.1, 0.01, 8, 24),
  new THREE.MeshBasicMaterial({ color: 0xb0b5c0 })
);
scene.add(cursorRing);

let latestState = null;
let currentShading = 'solid_wireframe';
let sceneFilterText = '';

// ============================================================================
// Top-Right 3D Axis Orientation Gizmo
// ============================================================================
const gizmoCanvas = document.getElementById('axis-gizmo');
const gctx = gizmoCanvas.getContext('2d');

function drawAxisGizmo() {
  const w = gizmoCanvas.width;
  const h = gizmoCanvas.height;
  const cx = w / 2;
  const cy = h / 2;
  gctx.clearRect(0, 0, w, h);

  // View rotation matrix from camera quaternion (world -> camera)
  const invQuat = camera.quaternion.clone().invert();
  const axesDefs = [
    { label: 'X', vec: new THREE.Vector3(1, 0, 0), color: '#ff5a5f' },
    { label: 'Y', vec: new THREE.Vector3(0, 1, 0), color: '#34c759' },
    { label: 'Z', vec: new THREE.Vector3(0, 0, 1), color: '#4da3ff' },
  ];

  // Draw isometric subtle cube outline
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
  gctx.strokeStyle = 'rgba(160, 166, 180, 0.35)';
  gctx.lineWidth = 1;
  gctx.beginPath();
  for (const [a, b] of edges) {
    gctx.moveTo(pts[a].x, pts[a].y);
    gctx.lineTo(pts[b].x, pts[b].y);
  }
  gctx.stroke();

  const projected = axesDefs.map((ax) => {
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

function animate() {
  requestAnimationFrame(animate);
  controls.update();
  renderer.render(scene, camera);
  drawAxisGizmo();
}
animate();

window.addEventListener('resize', () => {
  camera.aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  camera.updateProjectionMatrix();
  renderer.setSize(host.clientWidth, host.clientHeight);
});

async function callTool(name, args = {}) {
  const res = await fetch('/api/tool', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name, arguments: args }),
  });
  return res.json();
}

const texCache = new Map();

function getProceduralTexture(matDef) {
  if (!matDef || !matDef.texture) return null;
  const key = JSON.stringify({ c: matDef.base_color, t: matDef.texture });
  if (texCache.has(key)) return texCache.get(key);

  if (matDef.texture.kind === 'image') {
    const {width, height, rgba} = matDef.texture;
    const map = new THREE.DataTexture(new Uint8Array(rgba), width, height, THREE.RGBAFormat);
    map.flipY = true;
    map.wrapS = map.wrapT = THREE.RepeatWrapping;
    map.needsUpdate = true;
    texCache.set(key, map);
    return map;
  }
  const size = 256;
  const cvs = document.createElement('canvas');
  cvs.width = size;
  cvs.height = size;
  const ctx = cvs.getContext('2d');
  const img = ctx.createImageData(size, size);
  const c0 = matDef.base_color;
  const tex = matDef.texture;

  for (let y = 0; y < size; y++) {
    const v = y / size;
    for (let x = 0; x < size; x++) {
      const u = x / size;
      let r = c0[0], g = c0[1], b = c0[2];
      if (tex.kind === 'wood') {
        const c1 = tex.secondary_color || [0.42, 0.25, 0.13];
        const ringS = tex.ring_scale ?? 14.0;
        const grainS = tex.grain_scale ?? 4.0;
        const warp = Math.sin(v * grainS * 2.1) * 0.18 + Math.sin(v * grainS * 5.3 + u * 2.0) * 0.06;
        const ring = Math.sin((u * ringS + warp) * Math.PI * 2.0) * 0.5 + 0.5;
        const fiber = (Math.sin(u * ringS * 4.7 + v * 1.5) * 0.5 + 0.5) * 0.25;
        const t = Math.min(1, Math.max(0, ring * 0.75 + fiber));
        r = c0[0] + (c1[0] - c0[0]) * t;
        g = c0[1] + (c1[1] - c0[1]) * t;
        b = c0[2] + (c1[2] - c0[2]) * t;
      } else if (tex.kind === 'checker') {
        const c1 = tex.secondary_color || [0.18, 0.18, 0.2];
        const sc = tex.scale ?? 8.0;
        const ix = Math.floor(u * sc);
        const iy = Math.floor(v * sc);
        if (((ix + iy) % 2 + 2) % 2 !== 0) {
          r = c1[0]; g = c1[1]; b = c1[2];
        }
      }
      const idx = (y * size + x) * 4;
      img.data[idx] = Math.round(Math.min(1, Math.max(0, r)) * 255);
      img.data[idx + 1] = Math.round(Math.min(1, Math.max(0, g)) * 255);
      img.data[idx + 2] = Math.round(Math.min(1, Math.max(0, b)) * 255);
      img.data[idx + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  const threeTex = new THREE.CanvasTexture(cvs);
  threeTex.wrapS = THREE.RepeatWrapping;
  threeTex.wrapT = THREE.RepeatWrapping;
  threeTex.colorSpace = THREE.SRGBColorSpace;
  texCache.set(key, threeTex);
  return threeTex;
}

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

function buildSurfaceGeoAndMat(obj, rm) {
  const geo = new THREE.BufferGeometry();
  const pos = new Float32Array(rm.positions.flat());
  const norm = new Float32Array(rm.normals.flat());
  const uvs = new Float32Array((rm.uvs || []).flat());
  const colors = new Float32Array(rm.positions.length * 3);

  const texturedMat = (obj.materials || []).find((m) => m && m.texture);
  const texMap = texturedMat ? getProceduralTexture(texturedMat) : null;

  const triCount = rm.indices.length / 3;
  const vertColorSet = new Uint8Array(rm.positions.length);
  for (let t = 0; t < triCount; t++) {
    const mi = rm.material_indices[t] ?? 0;
    const m = obj.materials[mi] || { base_color: [0.76, 0.78, 0.82, 1.0] };
    const sel = obj.is_edit_target && rm.face_selected[t];
    const useTex = Boolean(m.texture && texMap);
    const baseR = useTex ? 1.0 : m.base_color[0];
    const baseG = useTex ? 1.0 : m.base_color[1];
    const baseB = useTex ? 1.0 : m.base_color[2];
    const r = sel ? baseR * 0.4 + 0.6 : baseR;
    const g = sel ? baseG * 0.4 + 0.36 : baseG;
    const b = sel ? baseB * 0.4 + 0.04 : baseB;
    for (let k = 0; k < 3; k++) {
      const vi = rm.indices[t * 3 + k];
      if (!vertColorSet[vi]) {
        const mask = rm.masks ? (rm.masks[vi] || 0) : 0;
        const mt = Math.min(1, Math.max(0, mask)) * 0.65;
        colors[vi * 3] = r * (1 - mt) + 0.14 * mt;
        colors[vi * 3 + 1] = g * (1 - mt) + 0.11 * mt;
        colors[vi * 3 + 2] = b * (1 - mt) + 0.18 * mt;
        vertColorSet[vi] = 1;
      }
    }
  }

  geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
  geo.setAttribute('normal', new THREE.BufferAttribute(norm, 3));
  if (uvs.length === rm.positions.length * 2) {
    geo.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
  }
  geo.setAttribute('color', new THREE.BufferAttribute(colors, 3));
  geo.setIndex(rm.indices);

  const firstMat = texturedMat || obj.materials[rm.material_indices[0]] || obj.materials[0] || { metallic: 0.0, roughness: 0.5 };
  const mat = new THREE.MeshStandardMaterial({
    vertexColors: true,
    map: texMap,
    emissive: new THREE.Color().fromArray(firstMat.emissive || [0, 0, 0]),
    metalness: firstMat.metallic ?? 0.0,
    roughness: firstMat.roughness ?? 0.5,
    side: THREE.DoubleSide,
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });
  return { geo, mat };
}

function rebuildThreeScene(payload) {
  latestState = payload;
  disposeGroup(sceneGroup);
  cursorRing.position.set(...payload.cursor_location);

  let totalVerts = 0;
  let totalTris = 0;

  const sources = new Map(payload.objects.map(obj => [obj.name, obj]));
  const instancedBatches = new Map();
  for (const obj of payload.objects) {
    if (obj.instance_source) obj.render_mesh = sources.get(obj.instance_source)?.render_mesh;
    if (!obj.visible || !obj.render_mesh) continue;
    obj.materials = obj.materials.map(m => payload.materials[m.name] || m);
    const rm = obj.render_mesh;
    totalVerts += rm.vert_positions.length;
    totalTris += rm.indices.length / 3;

    const mat4 = new THREE.Matrix4();
    const c = obj.world_matrix;
    mat4.set(
      c[0][0], c[1][0], c[2][0], c[3][0],
      c[0][1], c[1][1], c[2][1], c[3][1],
      c[0][2], c[1][2], c[2][2], c[3][2],
      c[0][3], c[1][3], c[2][3], c[3][3]
    );

    const sharedKey = obj.instance_source && !obj.is_edit_target
      ? JSON.stringify([obj.instance_source, obj.materials.map(m => m.name)])
      : null;

    if (sharedKey && currentShading !== 'wireframe' && rm.indices.length > 0) {
      let batch = instancedBatches.get(sharedKey);
      if (!batch) {
        batch = { sampleObj: obj, rm, matrices: [], names: [] };
        instancedBatches.set(sharedKey, batch);
      }
      batch.matrices.push(mat4);
      batch.names.push(obj.name);
      if (currentShading === 'solid') continue;
    }

    const objRoot = new THREE.Group();
    objRoot.applyMatrix4(mat4);

    if (!sharedKey && currentShading !== 'wireframe' && rm.indices.length > 0) {
      const { geo, mat } = buildSurfaceGeoAndMat(obj, rm);
      objRoot.add(new THREE.Mesh(geo, mat));
    }

    if (currentShading !== 'solid' && rm.wire_edges.length > 0) {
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

  const isEdit = payload.mode === 'edit';
  document.getElementById('mode-object').classList.toggle('active', !isEdit);
  const btnEdit = document.getElementById('mode-edit');
  btnEdit.classList.toggle('active', isEdit);
  btnEdit.classList.toggle('edit-active', isEdit);

  const hudMode = document.getElementById('hud-mode');
  hudMode.textContent = isEdit ? 'Edit' : 'Object';
  hudMode.classList.toggle('is-edit', isEdit);

  document.getElementById('hud-active').textContent = payload.active_object || 'No Selection';
  document.getElementById('hud-stats').textContent = `${totalVerts.toLocaleString()} verts · ${totalTris.toLocaleString()} tris`;

  renderOutliner(payload);
  renderProperties(payload);
}

const ICON_CUBE = `<svg class="outliner-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/><polyline points="3.27 6.96 12 12.01 20.73 6.96"/><line x1="12" y1="22.08" x2="12" y2="12"/></svg>`;
const ICON_EYE_ON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>`;
const ICON_EYE_OFF = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg>`;

function renderOutliner(payload) {
  const list = document.getElementById('outliner-list');
  list.innerHTML = '';

  const filtered = payload.objects.filter((o) =>
    !sceneFilterText || o.name.toLowerCase().includes(sceneFilterText)
  );

  if (filtered.length === 0) {
    list.innerHTML = '<div class="muted-text" style="padding: 8px 10px;">No objects</div>';
    return;
  }

  for (const obj of filtered) {
    const item = document.createElement('div');
    item.className = 'outliner-item' + (obj.is_active ? ' active' : '');
    const verts = obj.render_mesh ? obj.render_mesh.vert_positions.length : 0;
    const tris = obj.render_mesh ? obj.render_mesh.indices.length / 3 : 0;
    const kindLabel = obj.kind.charAt(0).toUpperCase() + obj.kind.slice(1);
    item.innerHTML = `
      <div class="outliner-left">
        ${ICON_CUBE}
        <div style="min-width:0;">
          <div class="outliner-name">${obj.name}</div>
          <div class="outliner-meta">${kindLabel} · ${verts} verts, ${tris} tris</div>
        </div>
      </div>
      <div class="outliner-actions">
        <button class="vis-btn ${obj.visible ? '' : 'is-hidden'}" title="Toggle Visibility">
          ${obj.visible ? ICON_EYE_ON : ICON_EYE_OFF}
        </button>
      </div>
    `;
    item.addEventListener('click', (e) => {
      if (e.target.closest('.vis-btn')) return;
      callTool('object_ops', { operation: 'select_active', object: obj.name });
    });
    item.querySelector('.vis-btn').addEventListener('click', () => {
      callTool('object_transform', { object: obj.name, visible: !obj.visible });
    });
    list.appendChild(item);
  }
}

function xyzRow(objName, field, label, arr) {
  const axes = ['x', 'y', 'z'];
  const inputs = axes
    .map(
      (ax, i) => `
      <div class="xyz-input-wrap">
        <span class="xyz-axis ${ax}">${ax.toUpperCase()}</span>
        <input class="xyz-input" type="number" step="0.05" data-obj="${objName}" data-field="${field}" data-idx="${i}" value="${arr[i].toFixed(2)}" />
      </div>
    `
    )
    .join('');
  return `
    <div class="t-row">
      <span class="t-label">${label}</span>
      <div class="xyz-group">${inputs}</div>
    </div>
  `;
}

function renderProperties(payload) {
  const props = document.getElementById('props-body');
  const matsEl = document.getElementById('materials-body');
  const mods = document.getElementById('modifiers-body');
  const active = payload.objects.find((o) => o.name === payload.active_object);

  if (!active) {
    props.className = 'insp-body muted-text';
    props.textContent = 'Select an object';
    matsEl.className = 'insp-body muted-text';
    matsEl.textContent = 'None';
    mods.className = 'insp-body muted-text';
    mods.textContent = 'No modifiers';
    return;
  }

  props.className = 'insp-body';
  props.innerHTML = `
    <div class="prop-obj-row">
      <span class="prop-obj-name">${active.name}</span>
      <span class="prop-obj-kind">${active.kind}</span>
    </div>
    ${xyzRow(active.name, 'location', 'Position', active.location)}
    ${xyzRow(active.name, 'rotation_deg', 'Rotation', active.rotation_deg)}
    ${xyzRow(active.name, 'scale', 'Scale', active.scale)}
  `;

  props.querySelectorAll('.xyz-input').forEach((inp) => {
    inp.addEventListener('change', () => {
      const field = inp.dataset.field;
      const idx = Number(inp.dataset.idx);
      const next = [...active[field]];
      next[idx] = Number(inp.value) || 0;
      callTool('object_transform', { object: active.name, [field]: next });
    });
  });

  // Materials: show object's assigned materials (and any scene materials)
  const matList = active.materials || [];
  if (matList.length === 0) {
    matsEl.className = 'insp-body muted-text';
    matsEl.textContent = 'No materials assigned';
  } else {
    matsEl.className = 'insp-body';
    matsEl.innerHTML = matList
      .map((m) => {
        const rgb = m.base_color.slice(0, 3).map((v) => Math.round(v * 255));
        return `
          <div class="mat-row">
            <div class="mat-left">
              <div class="mat-swatch" style="background: rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]});"></div>
              <span class="mat-name">${m.name}</span>
            </div>
            <span class="mat-meta">M ${m.metallic.toFixed(2)} · R ${m.roughness.toFixed(2)}</span>
          </div>
        `;
      })
      .join('');
  }

  if (active.modifiers.length === 0) {
    mods.className = 'insp-body muted-text';
    mods.textContent = 'No modifiers';
  } else {
    mods.className = 'insp-body';
    mods.innerHTML = '';
    active.modifiers.forEach((m, idx) => {
      const el = document.createElement('div');
      el.className = 'mod-row';
      el.innerHTML = `
        <span class="mod-title">${m.type}</span>
        <div class="mod-actions">
          <button class="mini-btn mod-apply">Apply</button>
          <button class="mini-btn danger mod-del">Remove</button>
        </div>
      `;
      el.querySelector('.mod-apply').addEventListener('click', () =>
        callTool('modifier_ops', { object: active.name, operation: 'apply', index: idx })
      );
      el.querySelector('.mod-del').addEventListener('click', () =>
        callTool('modifier_ops', { object: active.name, operation: 'remove', index: idx })
      );
      mods.appendChild(el);
    });
  }
}

const HISTORY_META = {
  add_primitive: { label: 'Create Mesh', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/></svg>' },
  set_mode: { label: 'Switch Mode', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>' },
  set_material: { label: 'Material', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M12 3a9 9 0 0 0 0 18z" fill="currentColor"/></svg>' },
  bevel: { label: 'Bevel', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="4" y="4" width="16" height="16" rx="4"/></svg>' },
  select_elements: { label: 'Select', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M3 3l7.07 16.97 2.51-7.39 7.39-2.51L3 3z"/></svg>' },
  extrude_region: { label: 'Extrude', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="4" y="10" width="16" height="10" rx="1"/><path d="M12 10V3m-3 3l3-3 3 3"/></svg>' },
  inset_faces: { label: 'Inset', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="3" y="3" width="18" height="18" rx="2"/><rect x="8" y="8" width="8" height="8" rx="1"/></svg>' },
  transform_selection: { label: 'Transform', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polyline points="5 9 2 12 5 15"/><polyline points="9 5 12 2 15 5"/><polyline points="15 19 12 22 9 19"/><polyline points="19 9 22 12 19 15"/><line x1="2" y1="12" x2="22" y2="12"/><line x1="12" y1="2" x2="12" y2="22"/></svg>' },
  add_modifier: { label: 'Modifier', icon: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/></svg>' },
};

function renderLog(entries) {
  const logEl = document.getElementById('tool-log');
  logEl.innerHTML = '';
  if (!entries || entries.length === 0) {
    logEl.innerHTML = '<div class="muted-text" style="padding: 6px 0;">No actions yet</div>';
    return;
  }
  for (const e of entries) {
    const meta = HISTORY_META[e.tool] || {
      label: e.tool,
      icon: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="5"/></svg>',
    };
    const div = document.createElement('div');
    div.className = 'hist-item' + (e.ok ? '' : ' err');
    div.innerHTML = `
      <span class="hist-icon">${meta.icon}</span>
      <div style="min-width:0;">
        <div class="hist-title">${meta.label}</div>
        <div class="hist-sub">${e.message}</div>
      </div>
    `;
    logEl.appendChild(div);
  }
}

// ============================================================================
// Structured AI Command Builder
// ============================================================================
const cmdToolSelect = document.getElementById('cmd-tool-select');
const cmdFields = document.getElementById('cmd-fields');
const consoleArgs = document.getElementById('console-args');

function renderCommandForm() {
  const tool = cmdToolSelect.value;
  cmdFields.innerHTML = '';

  if (tool === 'add_primitive') {
    cmdFields.innerHTML = `
      <div class="cmd-row">
        <span class="cmd-label">Primitive</span>
        <select id="f-prim-type" class="cmd-field">
          <option value="torus">Torus</option>
          <option value="cube">Cube</option>
          <option value="uv_sphere">UV Sphere</option>
          <option value="icosphere">Icosphere</option>
          <option value="cylinder">Cylinder</option>
          <option value="cone">Cone</option>
          <option value="plane">Plane</option>
        </select>
      </div>
      <div class="cmd-row">
        <span class="cmd-label">Major Radius</span>
        <input id="f-maj-r" class="cmd-field" type="number" step="0.1" value="1.0" />
      </div>
      <div class="cmd-row">
        <span class="cmd-label">Minor Radius</span>
        <input id="f-min-r" class="cmd-field" type="number" step="0.05" value="0.3" />
      </div>
    `;
    const syncPrim = () => {
      const p = document.getElementById('f-prim-type').value;
      const maj = parseFloat(document.getElementById('f-maj-r').value) || 1.0;
      const min = parseFloat(document.getElementById('f-min-r').value) || 0.3;
      const obj = p === 'torus'
        ? { type: 'torus', major_radius: maj, minor_radius: min }
        : p === 'cube' || p === 'plane'
        ? { type: p, size: maj }
        : { type: p, radius: maj };
      consoleArgs.value = JSON.stringify(obj);
    };
    cmdFields.querySelectorAll('input, select').forEach((el) => el.addEventListener('input', syncPrim));
    syncPrim();
  } else if (tool === 'extrude_region') {
    cmdFields.innerHTML = `
      <div class="cmd-row"><span class="cmd-label">Along Normal</span><input id="f-ext-n" class="cmd-field" type="number" step="0.1" value="0.5" /></div>
      <div class="cmd-row"><span class="cmd-label">Scale</span><input id="f-ext-s" class="cmd-field" type="number" step="0.1" value="1.0" /></div>
    `;
    const sync = () => {
      consoleArgs.value = JSON.stringify({
        along_normal: parseFloat(document.getElementById('f-ext-n').value) || 0,
        scale: parseFloat(document.getElementById('f-ext-s').value) || 1,
      });
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (tool === 'bevel') {
    cmdFields.innerHTML = `
      <div class="cmd-row"><span class="cmd-label">Offset</span><input id="f-bev-o" class="cmd-field" type="number" step="0.01" value="0.03" /></div>
      <div class="cmd-row"><span class="cmd-label">Segments</span><input id="f-bev-s" class="cmd-field" type="number" step="1" value="2" /></div>
    `;
    const sync = () => {
      consoleArgs.value = JSON.stringify({
        offset: parseFloat(document.getElementById('f-bev-o').value) || 0.03,
        segments: parseInt(document.getElementById('f-bev-s').value, 10) || 2,
      });
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (tool === 'inset_faces') {
    cmdFields.innerHTML = `
      <div class="cmd-row"><span class="cmd-label">Thickness</span><input id="f-ins-t" class="cmd-field" type="number" step="0.02" value="0.08" /></div>
      <div class="cmd-row"><span class="cmd-label">Depth</span><input id="f-ins-d" class="cmd-field" type="number" step="0.02" value="0.0" /></div>
    `;
    const sync = () => {
      consoleArgs.value = JSON.stringify({
        thickness: parseFloat(document.getElementById('f-ins-t').value) || 0.08,
        depth: parseFloat(document.getElementById('f-ins-d').value) || 0.0,
      });
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (tool === 'loop_cut') {
    cmdFields.innerHTML = `
      <div class="cmd-row"><span class="cmd-label">Cuts</span><input id="f-lc-c" class="cmd-field" type="number" step="1" value="1" /></div>
      <div class="cmd-row"><span class="cmd-label">Slide</span><input id="f-lc-s" class="cmd-field" type="number" step="0.1" value="0.0" /></div>
    `;
    const sync = () => {
      consoleArgs.value = JSON.stringify({
        cuts: parseInt(document.getElementById('f-lc-c').value, 10) || 1,
        slide: parseFloat(document.getElementById('f-lc-s').value) || 0.0,
      });
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (tool === 'subdivide') {
    cmdFields.innerHTML = `
      <div class="cmd-row"><span class="cmd-label">Cuts</span><input id="f-sub-c" class="cmd-field" type="number" step="1" value="1" /></div>
      <div class="cmd-row"><span class="cmd-label">Smoothness</span><input id="f-sub-s" class="cmd-field" type="number" step="0.1" value="0.0" /></div>
    `;
    const sync = () => {
      consoleArgs.value = JSON.stringify({
        cuts: parseInt(document.getElementById('f-sub-c').value, 10) || 1,
        smoothness: parseFloat(document.getElementById('f-sub-s').value) || 0.0,
      });
    };
    cmdFields.querySelectorAll('input').forEach((el) => el.addEventListener('input', sync));
    sync();
  } else if (tool === 'select_elements') {
    consoleArgs.value = JSON.stringify({ query: 'by_normal', direction: [0, 0, 1] });
  } else if (tool === 'set_material') {
    consoleArgs.value = JSON.stringify({ material_name: 'OakWood', base_color: [0.62, 0.42, 0.24, 1.0], roughness: 0.45 });
  }
}
cmdToolSelect.addEventListener('change', renderCommandForm);
renderCommandForm();

function connectWS() {
  const badge = document.getElementById('ws-status');
  const label = badge.querySelector('.live-text');
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${location.host}/ws`);
  ws.onopen = () => {
    label.textContent = 'Live';
    badge.className = 'live-badge';
  };
  ws.onclose = () => {
    label.textContent = 'Offline';
    badge.className = 'live-badge off';
    setTimeout(connectWS, 1500);
  };
  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.type === 'scene_update') {
      rebuildThreeScene(msg.scene);
      if (msg.tool_log) renderLog(msg.tool_log);
    }
  };
}
connectWS();

// Event Wiring
document.getElementById('mode-object').addEventListener('click', () => {
  callTool('set_mode', { mode: 'object' });
});
document.getElementById('mode-edit').addEventListener('click', () => {
  callTool('set_mode', { mode: 'edit' });
});

document.getElementById('add-primitive-select').addEventListener('change', (e) => {
  const val = e.target.value;
  if (!val) return;
  callTool('add_primitive', { type: val });
  e.target.value = '';
});

document.getElementById('add-modifier-select').addEventListener('change', (e) => {
  const val = e.target.value;
  if (!val) return;
  const mod = val === 'mirror' ? { type: 'mirror', axis_x: true } : { type: val };
  callTool('add_modifier', mod);
  e.target.value = '';
});

document.getElementById('btn-scene-search').addEventListener('click', () => {
  const inp = document.getElementById('scene-filter');
  inp.classList.toggle('hidden');
  if (!inp.classList.contains('hidden')) inp.focus();
  else {
    inp.value = '';
    sceneFilterText = '';
    if (latestState) renderOutliner(latestState);
  }
});

document.getElementById('scene-filter').addEventListener('input', (e) => {
  sceneFilterText = e.target.value.trim().toLowerCase();
  if (latestState) renderOutliner(latestState);
});

document.querySelectorAll('.shading-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('.shading-btn').forEach((b) => b.classList.remove('active'));
    btn.classList.add('active');
    currentShading = btn.dataset.shading;
    if (latestState) rebuildThreeScene(latestState);
  });
});

function setCameraView(viewName) {
  document.querySelectorAll('.cam-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.cam === viewName);
  });
  const labelMap = { persp: 'Perspective', front: 'Front Ortho', right: 'Right Ortho', top: 'Top Ortho' };
  document.getElementById('gizmo-label').textContent = labelMap[viewName] || 'Perspective';
  const t = controls.target.clone();
  const d = camera.position.distanceTo(t) || 4.0;
  switch (viewName) {
    case 'front': camera.position.set(t.x, t.y - d, t.z); break;
    case 'right': camera.position.set(t.x + d, t.y, t.z); break;
    case 'top': camera.position.set(t.x, t.y - 0.001, t.z + d); break;
    default: camera.position.set(t.x + d * 0.6, t.y - d * 0.72, t.z + d * 0.42); break;
  }
  controls.update();
}

document.querySelectorAll('.cam-btn').forEach((btn) => {
  btn.addEventListener('click', () => setCameraView(btn.dataset.cam));
});

gizmoCanvas.addEventListener('click', () => {
  setCameraView('persp');
});

document.getElementById('btn-undo').addEventListener('click', () => callTool('undo'));
document.getElementById('btn-redo').addEventListener('click', () => callTool('redo'));

document.getElementById('btn-quad-snap').addEventListener('click', () => {
  const modal = document.getElementById('quad-modal');
  const img = document.getElementById('quad-img');
  img.src = `/api/render.png?view=quad&shading=${currentShading}&t=${Date.now()}`;
  modal.classList.remove('hidden');
});

document.getElementById('btn-close-modal').addEventListener('click', () => {
  document.getElementById('quad-modal').classList.add('hidden');
});

document.getElementById('quad-modal').addEventListener('click', (e) => {
  if (e.target.id === 'quad-modal') e.target.classList.add('hidden');
});

document.getElementById('console-run').addEventListener('click', async () => {
  const selected = cmdToolSelect.value;
  const outEl = document.getElementById('console-out');
  try {
    const parsed = JSON.parse(consoleArgs.value || '{}');
    const name = selected === 'custom_json' ? (parsed.name || 'get_scene_info') : selected;
    const args = selected === 'custom_json' ? (parsed.arguments || parsed) : parsed;
    const res = await callTool(name, args);
    outEl.classList.remove('hidden');
    outEl.textContent = res.ok ? res.text : `Error: ${res.error}`;
  } catch (err) {
    outEl.classList.remove('hidden');
    outEl.textContent = String(err);
  }
});
