import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { SSAOPass } from 'three/addons/postprocessing/SSAOPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';

// Match Blender Z-up coordinate system!
THREE.Object3D.DEFAULT_UP.set(0, 0, 1);

const host = document.getElementById('viewport-canvas-host');
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0f1013);
scene.fog = new THREE.Fog(0x0f1013, 22, 65);

const initAspect = host.clientWidth / Math.max(host.clientHeight, 1);
const perspCamera = new THREE.PerspectiveCamera(45, initAspect, 0.05, 500);
perspCamera.up.set(0, 0, 1);
perspCamera.position.set(2.4, -2.9, 2.0);

const orthoCamera = new THREE.OrthographicCamera(-2 * initAspect, 2 * initAspect, 2, -2, 0.05, 500);
orthoCamera.up.set(0, 0, 1);
orthoCamera.position.set(2.4, -2.9, 2.0);

let activeCamera = perspCamera;
let activeOrthoHeight = null;

const renderer = new THREE.WebGLRenderer({ antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(host.clientWidth, host.clientHeight);
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.08;
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
host.appendChild(renderer.domElement);

const controls = new OrbitControls(activeCamera, renderer.domElement);
controls.enableDamping = true;
controls.dampingFactor = 0.07;
controls.target.set(0, 0, 0.5);

const initW = Math.max(host.clientWidth, 1);
const initH = Math.max(host.clientHeight, 1);
const composer = new EffectComposer(renderer);
const renderPass = new RenderPass(scene, activeCamera);
const ssaoPass = new SSAOPass(scene, activeCamera, initW, initH);
ssaoPass.kernelRadius = 0.25;
ssaoPass.minDistance = 0.002;
ssaoPass.maxDistance = 0.12;
ssaoPass.enabled = false;
const bloomPass = new UnrealBloomPass(new THREE.Vector2(initW, initH), 0.0, 0.45, 0.78);
bloomPass.enabled = false;
const outputPass = new OutputPass();
composer.addPass(renderPass);
composer.addPass(ssaoPass);
composer.addPass(bloomPass);
composer.addPass(outputPass);

const pmremGenerator = new THREE.PMREMGenerator(renderer);
pmremGenerator.compileEquirectangularShader();
let cachedEnvKey = null;
let cachedEnvRT = null;

function syncSsaoCameraUniforms(cam) {
  if (!ssaoPass) return;
  ssaoPass.camera = cam;
  const perspFlag = cam.isOrthographicCamera ? 0 : 1;
  for (const mat of [ssaoPass.ssaoMaterial, ssaoPass.depthRenderMaterial]) {
    if (!mat) continue;
    if (mat.uniforms?.cameraNear) mat.uniforms.cameraNear.value = cam.near;
    if (mat.uniforms?.cameraFar) mat.uniforms.cameraFar.value = cam.far;
    if (mat.uniforms?.cameraProjectionMatrix && cam.projectionMatrix) {
      mat.uniforms.cameraProjectionMatrix.value.copy(cam.projectionMatrix);
    }
    if (mat.uniforms?.cameraInverseProjectionMatrix && cam.projectionMatrixInverse) {
      mat.uniforms.cameraInverseProjectionMatrix.value.copy(cam.projectionMatrixInverse);
    }
    if (mat.defines && mat.defines.PERSPECTIVE_CAMERA !== perspFlag) {
      mat.defines.PERSPECTIVE_CAMERA = perspFlag;
      mat.needsUpdate = true;
    }
  }
}

function updateCameraProjection(aspect) {
  perspCamera.aspect = aspect;
  perspCamera.updateProjectionMatrix();
  if (activeOrthoHeight != null && activeOrthoHeight > 0) {
    const halfH = activeOrthoHeight * 0.5;
    const halfW = halfH * aspect;
    orthoCamera.left = -halfW;
    orthoCamera.right = halfW;
    orthoCamera.top = halfH;
    orthoCamera.bottom = -halfH;
    orthoCamera.updateProjectionMatrix();
  }
  syncSsaoCameraUniforms(activeCamera);
}

function setActiveViewportCamera(cam) {
  activeCamera = cam;
  controls.object = cam;
  renderPass.camera = cam;
  syncSsaoCameraUniforms(cam);
}

// Studio fallback lighting & dynamic scene lights
const studioLightGroup = new THREE.Group();
const hemiLight = new THREE.HemisphereLight(0xdce6f5, 0x22252b, 0.95);
studioLightGroup.add(hemiLight);
const keyLight = new THREE.DirectionalLight(0xffffff, 1.5);
keyLight.position.set(5, -6, 8);
keyLight.castShadow = true;
studioLightGroup.add(keyLight);
const fillLight = new THREE.DirectionalLight(0x8db4ff, 0.55);
fillLight.position.set(-6, 4, 3);
studioLightGroup.add(fillLight);
scene.add(studioLightGroup);

const sceneLightGroup = new THREE.Group();
scene.add(sceneLightGroup);

const fxState = {
  lighting: false,
  shadows: true,
  ao: 0.0,
  bloom: 0.0,
  pixel_size: 0,
  exposure: 1.08,
};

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
  const invQuat = activeCamera.quaternion.clone().invert();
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
  renderer.toneMappingExposure = fxState.exposure;
  composer.render();
  drawAxisGizmo();
}
animate();

function applyPostFxPreview() {
  const w = Math.max(host.clientWidth, 1);
  const h = Math.max(host.clientHeight, 1);
  renderer.toneMappingExposure = fxState.exposure;
  renderer.shadowMap.enabled = Boolean(fxState.shadows);
  renderer.domElement.style.filter = '';
  const px = Math.max(0, Math.round(fxState.pixel_size || 0));
  if (px > 1) {
    const rw = Math.max(32, Math.floor(w / px));
    const rh = Math.max(32, Math.floor(h / px));
    renderer.setPixelRatio(1);
    renderer.setSize(rw, rh, false);
    composer.setPixelRatio(1);
    composer.setSize(rw, rh);
    renderer.domElement.style.width = '100%';
    renderer.domElement.style.height = '100%';
    renderer.domElement.style.imageRendering = 'pixelated';
  } else {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    renderer.setPixelRatio(dpr);
    renderer.setSize(w, h);
    composer.setPixelRatio(dpr);
    composer.setSize(w, h);
    renderer.domElement.style.imageRendering = 'auto';
  }
  syncSsaoCameraUniforms(activeCamera);
  const aoVal = Math.max(0, fxState.ao || 0);
  ssaoPass.enabled = aoVal > 0.01;
  ssaoPass.kernelRadius = 0.16 + aoVal * 0.36;
  ssaoPass.maxDistance = 0.08 + aoVal * 0.12;

  const bloomVal = Math.max(0, fxState.bloom || 0);
  bloomPass.enabled = bloomVal > 0.01;
  bloomPass.strength = bloomVal * 0.65;
  bloomPass.radius = 0.45;
  bloomPass.threshold = 0.78;
}

window.addEventListener('resize', () => {
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  updateCameraProjection(aspect);
  applyPostFxPreview();
});

async function callTool(name, args = {}) {
  const res = await fetch('/api/tool', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name, arguments: args }),
  });
  return res.json();
}

function hash2D(ix, iy, seed) {
  let n = Math.imul(ix, 374761393) ^ Math.imul(iy, 668265263) ^ Math.imul(seed | 0, 1442695041);
  n = Math.imul(n ^ (n >>> 13), 1274126177);
  return ((n ^ (n >>> 16)) >>> 0) / 4294967295;
}

function valueNoise2D(x, y, seed) {
  const ix = Math.floor(x);
  const iy = Math.floor(y);
  const fx = x - ix;
  const fy = y - iy;
  const ux = fx * fx * (3 - 2 * fx);
  const uy = fy * fy * (3 - 2 * fy);
  const a = hash2D(ix, iy, seed);
  const b = hash2D(ix + 1, iy, seed);
  const c = hash2D(ix, iy + 1, seed);
  const d = hash2D(ix + 1, iy + 1, seed);
  return (a + (b - a) * ux) + ((c + (d - c) * ux) - (a + (b - a) * ux)) * uy;
}

function fbmNoise2D(x, y, octaves, roughness, seed) {
  let amp = 1.0, freq = 1.0, sum = 0.0, norm = 0.0;
  for (let i = 0; i < octaves; i++) {
    sum += valueNoise2D(x * freq, y * freq, seed + i * 31) * amp;
    norm += amp;
    amp *= roughness;
    freq *= 2.0;
  }
  return norm > 0 ? Math.min(1, Math.max(0, sum / norm)) : 0.5;
}

function voronoiF12D(x, y, randomness, seed) {
  const ix = Math.floor(x);
  const iy = Math.floor(y);
  let best = 999.0;
  const jitter = Math.min(1, Math.max(0, randomness));
  for (let dy = -1; dy <= 1; dy++) {
    for (let dx = -1; dx <= 1; dx++) {
      const cx = ix + dx;
      const cy = iy + dy;
      const px = cx + 0.5 + (hash2D(cx, cy, seed) - 0.5) * jitter;
      const py = cy + 0.5 + (hash2D(cx, cy, seed + 97) - 0.5) * jitter;
      const d = Math.hypot(x - px, y - py);
      if (d < best) best = d;
    }
  }
  return Math.min(1, best / 1.4142135);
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
      } else if (tex.kind === 'noise') {
        const c1 = tex.secondary_color || [0.22, 0.22, 0.24];
        const sc = tex.scale ?? 6.0;
        const oct = Math.max(1, Math.min(8, tex.octaves ?? 4));
        const rough = tex.roughness ?? 0.5;
        const seed = tex.seed ?? 0;
        const t = fbmNoise2D(u * sc, v * sc, oct, rough, seed);
        r = c0[0] + (c1[0] - c0[0]) * t;
        g = c0[1] + (c1[1] - c0[1]) * t;
        b = c0[2] + (c1[2] - c0[2]) * t;
      } else if (tex.kind === 'voronoi') {
        const c1 = tex.secondary_color || [0.16, 0.18, 0.22];
        const sc = tex.scale ?? 6.0;
        const rand = tex.randomness ?? 1.0;
        const seed = tex.seed ?? 0;
        const t = voronoiF12D(u * sc, v * sc, rand, seed);
        r = c0[0] + (c1[0] - c0[0]) * t;
        g = c0[1] + (c1[1] - c0[1]) * t;
        b = c0[2] + (c1[2] - c0[2]) * t;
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
  const normalTex = firstMat.normal_map
    ? getProceduralTexture({ base_color: [0.5, 0.5, 1.0, 1.0], texture: firstMat.normal_map })
    : null;
  const bumpTex = firstMat.bump_map
    ? getProceduralTexture({ base_color: [1.0, 1.0, 1.0, 1.0], texture: firstMat.bump_map })
    : null;
  const alphaMode = firstMat.alpha_mode || { kind: 'opaque' };
  const baseAlpha = firstMat.base_color ? (firstMat.base_color[3] ?? 1.0) : 1.0;
  const transmission = firstMat.transmission ?? 0.0;
  const isBlend = alphaMode.kind === 'blend' || (alphaMode.kind === 'opaque' && baseAlpha < 0.999);
  const isMask = alphaMode.kind === 'mask';
  const mat = new THREE.MeshPhysicalMaterial({
    vertexColors: true,
    map: texMap,
    normalMap: normalTex,
    normalScale: new THREE.Vector2(firstMat.normal_strength ?? 1.0, firstMat.normal_strength ?? 1.0),
    bumpMap: bumpTex,
    bumpScale: (firstMat.bump_strength ?? 0.5) * 0.08,
    emissive: new THREE.Color().fromArray(firstMat.emissive || [0, 0, 0]),
    metalness: firstMat.metallic ?? 0.0,
    roughness: firstMat.roughness ?? 0.5,
    transmission,
    ior: firstMat.ior ?? 1.5,
    thickness: transmission > 0 ? 0.5 : 0.0,
    transparent: isBlend || transmission > 0,
    opacity: isBlend ? baseAlpha : 1.0,
    alphaTest: isMask ? (alphaMode.cutoff ?? 0.5) : 0.0,
    sheen: firstMat.subsurface ?? 0.0,
    sheenColor: new THREE.Color().fromArray(firstMat.subsurface_color || [1.0, 0.35, 0.2]),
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
    if (!obj.visible) continue;
    if (obj.armature && obj.armature.length > 0) {
      const armMat4 = new THREE.Matrix4();
      const ac = obj.world_matrix;
      armMat4.set(
        ac[0][0], ac[1][0], ac[2][0], ac[3][0],
        ac[0][1], ac[1][1], ac[2][1], ac[3][1],
        ac[0][2], ac[1][2], ac[2][2], ac[3][2],
        ac[0][3], ac[1][3], ac[2][3], ac[3][3]
      );
      const armGroup = new THREE.Group();
      armGroup.applyMatrix4(armMat4);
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
      sceneGroup.add(armGroup);
    }
    if (!obj.render_mesh) continue;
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
      const mesh = new THREE.Mesh(geo, mat);
      mesh.castShadow = true;
      mesh.receiveShadow = true;
      objRoot.add(mesh);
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

  syncSceneLightsAndEnv(payload);
  syncRenderPanel(payload);
  syncTimelineBar(payload);
  renderOutliner(payload);
  renderProperties(payload);
}

function buildHdrEnvTexture(env) {
  const img = env.equirectangular;
  const hasImg = Boolean(
    img &&
    img.width > 0 &&
    img.height > 0 &&
    img.rgb &&
    img.rgb.length === img.width * img.height * 3
  );
  const w = hasImg ? Math.min(256, img.width) : 128;
  const h = hasImg ? Math.min(128, img.height) : 64;
  const data = new Uint16Array(w * h * 4);
  const zen = env.zenith_color || [0.28, 0.52, 0.95];
  const hor = env.horizon_color || [0.82, 0.88, 0.96];
  const gnd = env.ground_color || [0.24, 0.22, 0.2];
  const sunRaw = env.sun_direction || [0.55, -0.45, 0.7];
  const sunLen = Math.hypot(sunRaw[0], sunRaw[1], sunRaw[2]) || 1.0;
  const sunDir = [sunRaw[0] / sunLen, sunRaw[1] / sunLen, sunRaw[2] / sunLen];
  const sunCol = env.sun_color || [6.0, 5.2, 4.0];
  const intensity = Math.max(0, env.intensity ?? 1.0);
  const rad = ((env.rotation_deg || 0) * Math.PI) / 180;
  const sinR = Math.sin(rad);
  const cosR = Math.cos(rad);

  for (let y = 0; y < h; y++) {
    const v = (y + 0.5) / h;
    const phiV = (v - 0.5) * Math.PI;
    const cosPhiV = Math.cos(phiV);
    const sinPhiV = Math.sin(phiV);
    for (let x = 0; x < w; x++) {
      const u = (x + 0.5) / w;
      const theta = (u - 0.5) * Math.PI * 2;
      // Three.js equirectangular direction in Y-up -> convert to Z-up (x, -z, y)
      const dyY = sinPhiV;
      const dxY = Math.cos(theta) * cosPhiV;
      const dzY = Math.sin(theta) * cosPhiV;
      const d0x = dxY;
      const d0y = -dzY;
      const d0z = dyY;
      const dx = d0x * cosR - d0y * sinR;
      const dy = d0x * sinR + d0y * cosR;
      const dz = d0z;

      let r, g, b;
      if (hasImg) {
        const uEnv = (((Math.atan2(dy, dx) / (Math.PI * 2)) + 0.5) % 1 + 1) % 1;
        const vEnv = Math.min(1, Math.max(0, 0.5 - Math.asin(Math.max(-1, Math.min(1, dz))) / Math.PI));
        const fx = uEnv * Math.max(0, img.width - 1);
        const fy = vEnv * Math.max(0, img.height - 1);
        const x0 = Math.min(img.width - 1, Math.floor(fx));
        const y0 = Math.min(img.height - 1, Math.floor(fy));
        const x1 = Math.min(img.width - 1, x0 + 1);
        const y1 = Math.min(img.height - 1, y0 + 1);
        const tx = fx - x0;
        const ty = fy - y0;
        const i00 = (y0 * img.width + x0) * 3;
        const i10 = (y0 * img.width + x1) * 3;
        const i01 = (y1 * img.width + x0) * 3;
        const i11 = (y1 * img.width + x1) * 3;
        const bilerp = (ch) => {
          const top = img.rgb[i00 + ch] * (1 - tx) + img.rgb[i10 + ch] * tx;
          const bot = img.rgb[i01 + ch] * (1 - tx) + img.rgb[i11 + ch] * tx;
          return top * (1 - ty) + bot * ty;
        };
        r = bilerp(0);
        g = bilerp(1);
        b = bilerp(2);
      } else {
        if (dz >= 0) {
          const t = Math.pow(dz, 0.55);
          r = hor[0] + (zen[0] - hor[0]) * t;
          g = hor[1] + (zen[1] - hor[1]) * t;
          b = hor[2] + (zen[2] - hor[2]) * t;
        } else {
          const t = Math.pow(-dz, 0.45);
          r = hor[0] + (gnd[0] - hor[0]) * t;
          g = hor[1] + (gnd[1] - hor[1]) * t;
          b = hor[2] + (gnd[2] - hor[2]) * t;
        }
        const sunDot = Math.max(0, dx * sunDir[0] + dy * sunDir[1] + dz * sunDir[2]);
        const sunGlow = Math.pow(sunDot, 32.0) * 0.25 + Math.pow(sunDot, 512.0);
        r += sunCol[0] * sunGlow;
        g += sunCol[1] * sunGlow;
        b += sunCol[2] * sunGlow;
      }
      const idx = (y * w + x) * 4;
      data[idx] = THREE.DataUtils.toHalfFloat(r * intensity);
      data[idx + 1] = THREE.DataUtils.toHalfFloat(g * intensity);
      data[idx + 2] = THREE.DataUtils.toHalfFloat(b * intensity);
      data[idx + 3] = THREE.DataUtils.toHalfFloat(1.0);
    }
  }
  const tex = new THREE.DataTexture(data, w, h, THREE.RGBAFormat, THREE.HalfFloatType);
  tex.mapping = THREE.EquirectangularReflectionMapping;
  tex.colorSpace = THREE.LinearSRGBColorSpace;
  tex.magFilter = THREE.LinearFilter;
  tex.minFilter = THREE.LinearFilter;
  tex.needsUpdate = true;
  return tex;
}

function syncSceneLightsAndEnv(payload) {
  while (sceneLightGroup.children.length > 0) {
    sceneLightGroup.remove(sceneLightGroup.children[0]);
  }
  let lightCount = 0;
  for (const obj of payload.objects || []) {
    if (!obj.visible || !obj.light) continue;
    const ld = obj.light;
    const col = new THREE.Color().fromArray(ld.color || [1, 1, 1]);
    const energy = ld.energy ?? 2.0;
    const pos = obj.location || [0, 0, 4];
    if (ld.light_kind === 'sun') {
      const dl = new THREE.DirectionalLight(col, energy * 0.9);
      dl.position.set(pos[0], pos[1], pos[2]);
      dl.castShadow = true;
      sceneLightGroup.add(dl);
      lightCount++;
    } else {
      const pl = new THREE.PointLight(col, energy * 4.0, 40, 1.6);
      pl.position.set(pos[0], pos[1], pos[2]);
      pl.castShadow = true;
      sceneLightGroup.add(pl);
      lightCount++;
    }
  }
  const useSceneLights = Boolean(payload.render?.lighting) && lightCount > 0;
  sceneLightGroup.visible = useSceneLights;
  studioLightGroup.visible = !useSceneLights;

  if (payload.render?.hdr_environment) {
    const env = payload.render.hdr_environment;
    const envKey = JSON.stringify(env);
    if (envKey !== cachedEnvKey) {
      if (cachedEnvRT) {
        cachedEnvRT.dispose();
        cachedEnvRT = null;
      }
      const equirect = buildHdrEnvTexture(env);
      cachedEnvRT = pmremGenerator.fromEquirectangular(equirect);
      equirect.dispose();
      cachedEnvKey = envKey;
    }
    scene.environment = cachedEnvRT.texture;
    scene.background = cachedEnvRT.texture;
    scene.fog = null;
  } else {
    if (cachedEnvRT) {
      cachedEnvRT.dispose();
      cachedEnvRT = null;
      cachedEnvKey = null;
    }
    scene.environment = null;
    if (payload.render?.background && payload.render.background.length >= 2) {
      const bg = payload.render.background[1];
      const bgCol = new THREE.Color(bg[0], bg[1], bg[2]);
      scene.background = bgCol;
      scene.fog = new THREE.Fog(bgCol, 22, 65);
    }
  }
}

function syncRenderPanel(payload) {
  const r = payload.render || {};
  fxState.lighting = Boolean(r.lighting);
  fxState.shadows = r.shadows !== false;
  fxState.ao = r.ao ?? 0.0;
  fxState.bloom = r.bloom ?? 0.0;
  fxState.pixel_size = r.pixel_size ?? 0;
  fxState.exposure = r.hdr_environment?.exposure ?? 1.08;

  const elLight = document.getElementById('fx-lighting');
  const elShad = document.getElementById('fx-shadows');
  const elAo = document.getElementById('fx-ao');
  const elBloom = document.getElementById('fx-bloom');
  const elPixel = document.getElementById('fx-pixel');
  const elExp = document.getElementById('fx-exposure');
  if (elLight) elLight.checked = fxState.lighting;
  if (elShad) elShad.checked = fxState.shadows;
  if (elAo) { elAo.value = fxState.ao; document.getElementById('fx-ao-val').textContent = Number(fxState.ao).toFixed(2); }
  if (elBloom) { elBloom.value = fxState.bloom; document.getElementById('fx-bloom-val').textContent = Number(fxState.bloom).toFixed(2); }
  if (elPixel) { elPixel.value = fxState.pixel_size; document.getElementById('fx-pixel-val').textContent = String(Math.round(fxState.pixel_size)); }
  if (elExp) { elExp.value = fxState.exposure; document.getElementById('fx-exposure-val').textContent = Number(fxState.exposure).toFixed(2); }

  const camSel = document.getElementById('render-camera-select');
  if (camSel) {
    const cams = (payload.objects || []).filter((o) => o.kind === 'camera');
    camSel.innerHTML = '<option value="">Viewport Free</option>';
    for (const c of cams) {
      const opt = document.createElement('option');
      opt.value = c.name;
      opt.textContent = c.name + (payload.active_camera === c.name ? ' (Active)' : '');
      camSel.appendChild(opt);
    }
    camSel.value = payload.active_camera || '';
  }
  applyPostFxPreview();
}

function snapViewportToCameraObject(camName) {
  if (!latestState || !camName) return;
  const obj = (latestState.objects || []).find((o) => o.name === camName && o.camera);
  if (!obj) return;
  const loc = obj.location || [4, -4, 3];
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
    activeOrthoHeight = obj.camera.ortho_height;
    orthoCamera.position.set(loc[0], loc[1], loc[2]);
    orthoCamera.up.copy(upVec);
    orthoCamera.near = near;
    orthoCamera.far = far;
    orthoCamera.zoom = 1;
    updateCameraProjection(aspect);
    setActiveViewportCamera(orthoCamera);
  } else {
    activeOrthoHeight = null;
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
  document.getElementById('gizmo-label').textContent = camName + (isOrtho ? ' (Ortho)' : '');
  controls.update();
  applyPostFxPreview();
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
    const skElEmpty = document.getElementById('shape-keys-body');
    if (skElEmpty) {
      skElEmpty.className = 'insp-body muted-text';
      skElEmpty.textContent = 'No shape keys';
    }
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

  const skEl = document.getElementById('shape-keys-body');
  if (skEl) {
    const sks = active.shape_keys || [];
    if (sks.length === 0) {
      skEl.className = 'insp-body muted-text';
      skEl.textContent = 'No shape keys';
    } else {
      skEl.className = 'insp-body';
      skEl.innerHTML = '';
      for (const sk of sks) {
        const row = document.createElement('div');
        row.className = 'sk-row';
        row.innerHTML = `
          <div class="sk-head">
            <span>${sk.name}</span>
            <span class="sk-val">${Number(sk.value).toFixed(2)}</span>
          </div>
          <input class="fx-slider" type="range" min="${sk.min ?? 0}" max="${sk.max ?? 1}" step="0.01" value="${sk.value}" />
        `;
        const slider = row.querySelector('input');
        const valSpan = row.querySelector('.sk-val');
        slider.addEventListener('input', () => {
          valSpan.textContent = Number(slider.value).toFixed(2);
        });
        slider.addEventListener('change', () => {
          callTool('shape_key_ops', {
            operation: 'set_value',
            object: active.name,
            name: sk.name,
            value: parseFloat(slider.value) || 0,
          });
        });
        skEl.appendChild(row);
      }
    }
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
  } else if (tool === 'add_armature') {
    consoleArgs.value = JSON.stringify({ name: 'Rig', bones: [{ name: 'Root', head: [0, 0, 0], tail: [0, 0, 1] }, { name: 'Upper', parent: 'Root', head: [0, 0, 1], tail: [0, 0, 2] }] });
  } else if (tool === 'edit_armature') {
    consoleArgs.value = JSON.stringify({ operation: 'add_bone', armature: 'Rig', bone: 'Tip', parent: 'Upper', head: [0, 0, 2], tail: [0, 0, 2.8] });
  } else if (tool === 'pose_bone') {
    consoleArgs.value = JSON.stringify({ armature: 'Rig', bone: 'Upper', rotation_deg: [0, 45, 0] });
  } else if (tool === 'skin_mesh') {
    consoleArgs.value = JSON.stringify({ operation: 'bind_auto', mesh: 'Cylinder', armature: 'Rig' });
  } else if (tool === 'shape_key_ops') {
    consoleArgs.value = JSON.stringify({ operation: 'add', object: 'Cube', name: 'Lift', offset: [0, 0, 0.3], value: 0.5 });
  } else if (tool === 'animation_ops') {
    consoleArgs.value = JSON.stringify({ operation: 'set_frame', frame: 12 });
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
  const d = activeCamera.position.distanceTo(t) || 4.0;
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  if (viewName === 'front' || viewName === 'right' || viewName === 'top') {
    activeOrthoHeight = 2 * d * Math.tan((perspCamera.fov * Math.PI) / 360);
    orthoCamera.up.set(0, 0, 1);
    orthoCamera.zoom = 1;
    switch (viewName) {
      case 'front': orthoCamera.position.set(t.x, t.y - d, t.z); break;
      case 'right': orthoCamera.position.set(t.x + d, t.y, t.z); break;
      case 'top': orthoCamera.position.set(t.x, t.y - 0.001, t.z + d); break;
    }
    updateCameraProjection(aspect);
    setActiveViewportCamera(orthoCamera);
  } else {
    activeOrthoHeight = null;
    perspCamera.up.set(0, 0, 1);
    perspCamera.position.set(t.x + d * 0.6, t.y - d * 0.72, t.z + d * 0.42);
    updateCameraProjection(aspect);
    setActiveViewportCamera(perspCamera);
  }
  controls.update();
  applyPostFxPreview();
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

// Render & Post-FX Preview Controls
const fxLightingEl = document.getElementById('fx-lighting');
const fxShadowsEl = document.getElementById('fx-shadows');
const fxAoEl = document.getElementById('fx-ao');
const fxBloomEl = document.getElementById('fx-bloom');
const fxPixelEl = document.getElementById('fx-pixel');
const fxExposureEl = document.getElementById('fx-exposure');
const camSelectEl = document.getElementById('render-camera-select');

if (fxLightingEl) {
  fxLightingEl.addEventListener('change', () => {
    fxState.lighting = fxLightingEl.checked;
    if (latestState) {
      latestState.render = { ...(latestState.render || {}), lighting: fxState.lighting };
      syncSceneLightsAndEnv(latestState);
    }
  });
}
if (fxShadowsEl) {
  fxShadowsEl.addEventListener('change', () => {
    fxState.shadows = fxShadowsEl.checked;
    applyPostFxPreview();
  });
}
if (fxAoEl) {
  fxAoEl.addEventListener('input', () => {
    fxState.ao = parseFloat(fxAoEl.value) || 0;
    document.getElementById('fx-ao-val').textContent = fxState.ao.toFixed(2);
    applyPostFxPreview();
  });
}
if (fxBloomEl) {
  fxBloomEl.addEventListener('input', () => {
    fxState.bloom = parseFloat(fxBloomEl.value) || 0;
    document.getElementById('fx-bloom-val').textContent = fxState.bloom.toFixed(2);
    applyPostFxPreview();
  });
}
if (fxPixelEl) {
  fxPixelEl.addEventListener('input', () => {
    fxState.pixel_size = parseInt(fxPixelEl.value, 10) || 0;
    document.getElementById('fx-pixel-val').textContent = String(fxState.pixel_size);
    applyPostFxPreview();
  });
}
if (fxExposureEl) {
  fxExposureEl.addEventListener('input', () => {
    fxState.exposure = parseFloat(fxExposureEl.value) || 1.0;
    document.getElementById('fx-exposure-val').textContent = fxState.exposure.toFixed(2);
    applyPostFxPreview();
  });
}
if (camSelectEl) {
  camSelectEl.addEventListener('change', () => {
    const val = camSelectEl.value || null;
    callTool('set_active_camera', { camera: val });
    if (val) {
      snapViewportToCameraObject(val);
    } else {
      activeOrthoHeight = null;
      setActiveViewportCamera(perspCamera);
      updateCameraProjection(host.clientWidth / Math.max(host.clientHeight, 1));
      applyPostFxPreview();
    }
  });
}
const btnSnapCam = document.getElementById('btn-snap-camera');
if (btnSnapCam) {
  btnSnapCam.addEventListener('click', () => {
    const val = camSelectEl?.value || latestState?.active_camera;
    if (val) snapViewportToCameraObject(val);
  });
}
const btnAddCam = document.getElementById('btn-add-camera');
if (btnAddCam) {
  btnAddCam.addEventListener('click', () => {
    const args = {
      location: [activeCamera.position.x, activeCamera.position.y, activeCamera.position.z],
      target: [controls.target.x, controls.target.y, controls.target.z],
      fov_deg: perspCamera.fov,
      set_active: true,
    };
    if (activeCamera.isOrthographicCamera && activeOrthoHeight) {
      args.ortho_height = activeOrthoHeight / Math.max(activeCamera.zoom, 0.01);
    }
    callTool('add_camera', args);
  });
}
const btnSyncRender = document.getElementById('btn-sync-render');
if (btnSyncRender) {
  btnSyncRender.addEventListener('click', () => {
    callTool('set_render_settings', {
      lighting: fxState.lighting,
      shadows: fxState.shadows,
      ao: fxState.ao,
      bloom: fxState.bloom,
      pixel_size: fxState.pixel_size,
      exposure: fxState.exposure,
    });
  });
}

// ============================================================================
// Animation Timeline Sync & Playback
// ============================================================================
const animState = {
  current_frame: 0,
  frame_start: 0,
  frame_end: 120,
  fps: 24,
  playing: false,
  timer: null,
  inFlight: false,
};

function syncTimelineBar(payload) {
  const anim = payload.animation || {};
  animState.current_frame = anim.current_frame ?? 0;
  animState.frame_start = anim.frame_start ?? 0;
  animState.frame_end = anim.frame_end ?? 120;
  animState.fps = anim.fps ?? 24;

  const slider = document.getElementById('anim-frame-slider');
  const readout = document.getElementById('anim-frame-readout');
  const fpsBadge = document.getElementById('anim-fps-badge');
  if (slider) {
    slider.min = String(animState.frame_start);
    slider.max = String(animState.frame_end);
    slider.value = String(animState.current_frame);
  }
  if (readout) {
    readout.textContent = `F ${Math.round(animState.current_frame)} / ${Math.round(animState.frame_end)}`;
  }
  if (fpsBadge) {
    fpsBadge.textContent = `${Math.round(animState.fps)} fps`;
  }
}

const animPlayBtn = document.getElementById('anim-play-btn');
const animSlider = document.getElementById('anim-frame-slider');

function stopPlayback() {
  animState.playing = false;
  if (animState.timer) {
    clearInterval(animState.timer);
    animState.timer = null;
  }
  if (animPlayBtn) {
    animPlayBtn.textContent = '▶';
    animPlayBtn.classList.remove('playing');
  }
}

if (animPlayBtn) {
  animPlayBtn.addEventListener('click', () => {
    if (animState.playing) {
      stopPlayback();
      return;
    }
    animState.playing = true;
    animPlayBtn.textContent = '❚❚';
    animPlayBtn.classList.add('playing');
    const stepMs = Math.max(40, Math.round(1000 / Math.max(1, animState.fps || 24)));
    animState.timer = setInterval(async () => {
      if (animState.inFlight) return;
      animState.inFlight = true;
      try {
        let next = Math.round(animState.current_frame) + 1;
        if (next > animState.frame_end) next = animState.frame_start;
        animState.current_frame = next;
        await callTool('animation_ops', { operation: 'set_frame', frame: next });
      } finally {
        animState.inFlight = false;
      }
    }, stepMs);
  });
}

if (animSlider) {
  animSlider.addEventListener('input', () => {
    const f = parseFloat(animSlider.value) || 0;
    const readout = document.getElementById('anim-frame-readout');
    if (readout) readout.textContent = `F ${Math.round(f)} / ${Math.round(animState.frame_end)}`;
  });
  animSlider.addEventListener('change', () => {
    stopPlayback();
    const f = parseFloat(animSlider.value) || 0;
    callTool('animation_ops', { operation: 'set_frame', frame: f });
  });
}
