import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { TransformControls } from 'three/addons/controls/TransformControls.js';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { SSAOPass } from 'three/addons/postprocessing/SSAOPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';

// Match Blender Z-up coordinate system!
THREE.Object3D.DEFAULT_UP.set(0, 0, 1);

const host = document.getElementById('viewport-canvas-host');
const colorToken = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
let stageColor = new THREE.Color(colorToken('--canvas'));
const scene = new THREE.Scene();
scene.background = stageColor;
scene.fog = new THREE.Fog(stageColor, 22, 65);

const initAspect = host.clientWidth / Math.max(host.clientHeight, 1);
const perspCamera = new THREE.PerspectiveCamera(45, initAspect, 0.05, 500);
perspCamera.up.set(0, 0, 1);
perspCamera.position.set(2.4, -2.9, 2.0);

const orthoCamera = new THREE.OrthographicCamera(-2 * initAspect, 2 * initAspect, 2, -2, 0.05, 500);
orthoCamera.up.set(0, 0, 1);
orthoCamera.position.set(2.4, -2.9, 2.0);

let activeCamera = perspCamera;
let activeOrthoHeight = null;

const renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(host.clientWidth, host.clientHeight, false);
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.08;
renderer.shadowMap.enabled = true;
renderer.shadowMap.autoUpdate = false;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
host.appendChild(renderer.domElement);

const controls = new OrbitControls(activeCamera, renderer.domElement);
controls.enableDamping = true;
controls.dampingFactor = 0.07;
controls.target.set(0, 0, 0.5);

const gizmoTarget = new THREE.Object3D();
scene.add(gizmoTarget);
const transformControls = new TransformControls(activeCamera, renderer.domElement);
transformControls.setSize(0.75);
const gizmoHelper = typeof transformControls.getHelper === 'function' ? transformControls.getHelper() : transformControls;
scene.add(gizmoHelper);
let gizmoMode = 'translate';
let gizmoDragging = false;
let gizmoStartPos = new THREE.Vector3();
let editSelectionCenter = null;

let interactionMode = 'object'; // 'object' | 'edit' | 'sculpt'
let editSelectMode = 'vertex';  // 'vertex' | 'edge' | 'face'
let boxSelectMode = false;
const raycaster = new THREE.Raycaster();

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
  cameraFlight = null;
  activeCamera = cam;
  controls.object = cam;
  transformControls.camera = cam;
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
const grid = new THREE.GridHelper(24, 24, colorToken('--muted'), colorToken('--rule'));
grid.rotation.x = Math.PI / 2;
scene.add(grid);

window.addEventListener('meteor:themechange', (e) => {
  const isDark = e.detail?.isDark ?? (document.documentElement.dataset.theme !== 'light');
  const canvasColor = colorToken('--canvas') || (isDark ? '#181818' : '#ededed');
  stageColor = new THREE.Color(canvasColor);
  if (!cachedEnvRT && !latestState?.render?.background?.[1]) {
    scene.background = stageColor;
    if (scene.fog) scene.fog.color.copy(stageColor);
  }
  const c1 = new THREE.Color(colorToken('--muted') || (isDark ? '#e0e0e0' : '#2e2e2e'));
  const c2 = new THREE.Color(colorToken('--rule') || (isDark ? '#2a2a2a' : '#d4d4d4'));
  const colors = grid.geometry?.attributes?.color;
  if (colors) {
    for (let i = 0; i < colors.count; i++) {
      const col = Math.floor(i / 4) === 12 ? c1 : c2;
      colors.setXYZ(i, col.r, col.g, col.b);
    }
    colors.needsUpdate = true;
  }
  gizmoAxes[0].color = colorToken('--signal') || (isDark ? '#e06c58' : '#b83b28');
  gizmoAxes[1].color = colorToken('--axis-y') || (isDark ? '#58b870' : '#267a3e');
  gizmoAxes[2].color = colorToken('--axis-z') || (isDark ? '#5ca3d6' : '#1e5f8c');
  gizmoEdgeColor = colorToken('--rule') || (isDark ? '#2a2a2a' : '#d4d4d4');
  requestViewportRender();
});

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
let currentShading = 'solid';
let sceneFilterText = '';

// ============================================================================
// Top-Right 3D Axis Orientation Gizmo
// ============================================================================
const gizmoCanvas = document.getElementById('axis-gizmo');
const gctx = gizmoCanvas.getContext('2d');
const gizmoAxes = [
  { label: 'X', vec: new THREE.Vector3(1, 0, 0), color: colorToken('--signal') },
  { label: 'Y', vec: new THREE.Vector3(0, 1, 0), color: colorToken('--axis-y') },
  { label: 'Z', vec: new THREE.Vector3(0, 0, 1), color: colorToken('--axis-z') },
];
let gizmoEdgeColor = colorToken('--rule');

function drawAxisGizmo() {
  const w = gizmoCanvas.width;
  const h = gizmoCanvas.height;
  const cx = w / 2;
  const cy = h / 2;
  gctx.clearRect(0, 0, w, h);

  // View rotation matrix from camera quaternion (world -> camera)
  const invQuat = activeCamera.quaternion.clone().invert();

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

const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
let viewportFrame = 0;
let cameraFlight = null;

function requestViewportRender() {
  if (!viewportFrame) viewportFrame = requestAnimationFrame(drawViewport);
}

function drawViewport(now) {
  viewportFrame = 0;
  if (cameraFlight) {
    const flight = cameraFlight;
    const progress = reducedMotion.matches ? 1 : THREE.MathUtils.clamp((now - flight.start) / 240, 0, 1);
    const eased = 1 - (1 - progress) ** 3;
    activeCamera.position.lerpVectors(flight.fromPosition, flight.toPosition, eased);
    controls.target.lerpVectors(flight.fromTarget, flight.toTarget, eased);
    if (activeCamera.isOrthographicCamera) {
      activeOrthoHeight = THREE.MathUtils.lerp(flight.fromHeight, flight.toHeight, eased);
      orthoCamera.zoom = THREE.MathUtils.lerp(flight.fromZoom, 1, eased);
      updateCameraProjection(host.clientWidth / Math.max(host.clientHeight, 1));
    }
    if (progress === 1) cameraFlight = null;
    else requestViewportRender();
  }
  controls.update();
  if (ssaoPass.enabled) syncSsaoCameraUniforms(activeCamera);
  if (ssaoPass.enabled || bloomPass.enabled) composer.render();
  else renderer.render(scene, activeCamera);
  drawAxisGizmo();
}

controls.addEventListener('change', requestViewportRender);
controls.addEventListener('start', () => { cameraFlight = null; });
transformControls.addEventListener('change', requestViewportRender);
requestViewportRender();

let viewportBufferSize = '';
let viewportResizeTimer = 0;
let currentPixelSize = -1;

function resizeViewportBuffers() {
  const pixelated = currentPixelSize > 1;
  const scale = pixelated ? currentPixelSize : 1;
  const width = Math.max(1, Math.floor(host.clientWidth / scale));
  const height = Math.max(1, Math.floor(host.clientHeight / scale));
  const dpr = pixelated ? 1 : Math.min(window.devicePixelRatio || 1, 2);
  const key = `${width}:${height}:${dpr}`;
  if (key !== viewportBufferSize) {
    viewportBufferSize = key;
    if (renderer.getPixelRatio() !== dpr) {
      renderer.setPixelRatio(dpr);
      composer.setPixelRatio(dpr);
    }
    renderer.setSize(width, height, false);
    composer.setSize(width, height);
  }
  requestViewportRender();
}

function applyPostFxPreview() {
  renderer.toneMappingExposure = fxState.exposure;
  const shadows = Boolean(fxState.shadows);
  if (renderer.shadowMap.enabled !== shadows) {
    renderer.shadowMap.enabled = shadows;
    renderer.shadowMap.needsUpdate = shadows;
  }
  const px = Math.max(0, Math.round(fxState.pixel_size || 0));
  if (px !== currentPixelSize) {
    currentPixelSize = px;
    renderer.domElement.style.imageRendering = px > 1 ? 'pixelated' : 'auto';
    resizeViewportBuffers();
  }
  const aoVal = Math.max(0, fxState.ao || 0);
  ssaoPass.enabled = aoVal > 0.01;
  ssaoPass.kernelRadius = 0.16 + aoVal * 0.36;
  ssaoPass.maxDistance = 0.08 + aoVal * 0.12;

  const bloomVal = Math.max(0, fxState.bloom || 0);
  bloomPass.enabled = bloomVal > 0.01;
  bloomPass.strength = bloomVal * 0.65;
  bloomPass.radius = 0.45;
  bloomPass.threshold = 0.78;
  requestViewportRender();
}

function onViewportResize() {
  // Stretch the last frame during the panel transition. Reallocate the render
  // targets and update the projection once the new viewport size settles.
  clearTimeout(viewportResizeTimer);
  viewportResizeTimer = setTimeout(() => {
    updateCameraProjection(host.clientWidth / Math.max(host.clientHeight, 1));
    resizeViewportBuffers();
  }, 75);
}

const viewportResize = new ResizeObserver(onViewportResize);
viewportResize.observe(host);
window.addEventListener('resize', onViewportResize);
applyPostFxPreview();

const toolFeedback = document.getElementById('tool-feedback');
let feedbackSequence = 0;
let feedbackTimer = 0;

function showToolFeedback(state, message) {
  clearTimeout(feedbackTimer);
  toolFeedback.dataset.state = state;
  toolFeedback.title = message;
  const text = document.createElement('span');
  text.textContent = message;
  toolFeedback.replaceChildren(text);
  if (state !== 'busy') {
    feedbackTimer = setTimeout(() => {
      toolFeedback.replaceChildren();
      toolFeedback.removeAttribute('title');
    }, state === 'error' ? 7500 : 3000);
  }
}

async function callTool(name, args = {}) {
  const isPlaybackFrame = name === 'animation_ops' && args.operation === 'set_frame';
  const sequence = isPlaybackFrame ? null : ++feedbackSequence;
  if (sequence !== null) {
    showToolFeedback('busy', `Running ${name.replaceAll('_', ' ')}?`);
  }
  let result;
  try {
    const response = await fetch('/api/tool', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name, arguments: args }),
    });
    result = await response.json();
  } catch {
    result = { ok: false, error: 'Could not reach Meteor. Check the connection and try again.' };
  }
  if (sequence !== null && sequence === feedbackSequence) {
    showToolFeedback(result.ok ? 'success' : 'error', result.ok
      ? result.text || 'Done'
      : result.error || 'The tool could not finish.');
  } else if (isPlaybackFrame && !result.ok && toolFeedback.dataset.state !== 'busy') {
    showToolFeedback('error', result.error || 'Could not change the frame.');
  }
  return result;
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
  const hadGeometry = sceneGroup.children.length > 0;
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

  if (payload.mode === 'edit') {
    interactionMode = 'edit';
  } else if (interactionMode !== 'sculpt') {
    interactionMode = 'object';
  }
  syncModeAndGizmoUI(payload);

  document.getElementById('hud-active').textContent = payload.active_object || 'No selection';
  document.getElementById('hud-stats').textContent = totalVerts.toLocaleString() + ' vertices / ' + totalTris.toLocaleString() + ' triangles';
  document.getElementById('viewport-empty').hidden = payload.objects.length > 0;
  const hasGeometry = sceneGroup.children.length > 0;
  document.getElementById('btn-frame-scene').disabled = !hasGeometry;
  if (hasGeometry && !hadGeometry) frameScene();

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
  renderer.shadowMap.needsUpdate = true;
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
    const rgb = payload.render?.background?.[1];
    const bgCol = rgb ? new THREE.Color().fromArray(rgb) : stageColor;
    scene.background = bgCol;
    scene.fog = new THREE.Fog(bgCol, 22, 65);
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
    camSel.innerHTML = '<option value="">Free viewport</option>';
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
  const focused = document.activeElement?.closest('.outliner-item');
  const focusedName = focused?.dataset.object;
  const focusSelector = document.activeElement?.classList.contains('vis-btn') ? '.vis-btn' : '.outliner-left';
  list.replaceChildren();
  document.getElementById('scene-object-count').textContent = payload.objects.length.toLocaleString();

  const filtered = payload.objects.filter((obj) =>
    !sceneFilterText || obj.name.toLowerCase().includes(sceneFilterText)
  );
  if (filtered.length === 0) {
    const message = document.createElement('p');
    message.className = 'list-empty';
    message.textContent = sceneFilterText ? 'No matching objects.' : 'No objects yet.';
    list.append(message);
    return;
  }

  for (const obj of filtered) {
    const item = document.createElement('div');
    item.className = 'outliner-item' + (obj.is_active ? ' active' : '');
    item.dataset.object = obj.name;
    item.innerHTML = `
      <button type="button" class="outliner-left">
        ${ICON_CUBE}
        <span class="outliner-text"><span class="outliner-name"></span><span class="outliner-meta"></span></span>
      </button>
      <div class="outliner-actions">
        <button type="button" class="vis-btn ${obj.visible ? '' : 'is-hidden'}">
          ${obj.visible ? ICON_EYE_ON : ICON_EYE_OFF}
        </button>
      </div>
    `;
    item.querySelector('.outliner-name').textContent = obj.name;
    item.querySelector('.outliner-meta').textContent = obj.kind.replaceAll('_', ' ');
    const select = item.querySelector('.outliner-left');
    select.setAttribute('aria-current', obj.is_active ? 'true' : 'false');
    select.addEventListener('click', () => callTool('object_ops', { operation: 'select_active', object: obj.name }));
    const visibility = item.querySelector('.vis-btn');
    visibility.title = `${obj.visible ? 'Hide' : 'Show'} ${obj.name}`;
    visibility.setAttribute('aria-label', visibility.title);
    visibility.addEventListener('click', () =>
      callTool('object_transform', { object: obj.name, visible: !obj.visible })
    );
    list.append(item);
    if (obj.name === focusedName) item.querySelector(focusSelector)?.focus({ preventScroll: true });
  }
}

function xyzRow(field, label, arr) {
  const axes = ['x', 'y', 'z'];
  const inputs = axes
    .map(
      (ax, i) => `
      <div class="xyz-input-wrap">
        <span class="xyz-axis ${ax}">${ax.toUpperCase()}</span>
        <input class="xyz-input" type="number" step="0.05" aria-label="${label} ${ax.toUpperCase()}" data-field="${field}" data-idx="${i}" value="${arr[i].toFixed(2)}" />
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
  document.getElementById('inspector-empty').hidden = Boolean(active);
  document.getElementById('object-details').hidden = !active;
  document.getElementById('add-modifier-select').disabled = !active || !['mesh', 'curve', 'text', 'instance'].includes(active.kind);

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
      <span class="prop-obj-name"></span>
      <span class="prop-obj-kind"></span>
    </div>
    ${xyzRow('location', 'Position', active.location)}
    ${xyzRow('rotation_deg', 'Rotation', active.rotation_deg)}
    ${xyzRow('scale', 'Scale', active.scale)}
  `;

  props.querySelector('.prop-obj-name').textContent = active.name;
  props.querySelector('.prop-obj-kind').textContent = active.kind;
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
    logEl.innerHTML = '<p class="list-empty">No actions yet.</p>';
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
// Structured AI Command Builder (Full /api/tools Schema Parity)
// ============================================================================
const cmdToolSelect = document.getElementById('cmd-tool-select');
const cmdFields = document.getElementById('cmd-fields');
const consoleArgs = document.getElementById('console-args');
const toolSchemas = new Map();

function buildSchemaForm(schema) {
  const props = schema?.inputSchema?.properties || {};
  const required = new Set(schema?.inputSchema?.required || []);
  const entries = Object.entries(props);
  if (entries.length === 0) {
    consoleArgs.value = '{}';
    return;
  }
  const state = {};
  for (const [key, prop] of entries) {
    if (!required.has(key) && key !== 'object' && key !== 'brush' && key !== 'operation') continue;
    if (prop.enum && prop.enum.length > 0) state[key] = prop.enum[0];
    else if (prop.type === 'boolean') state[key] = false;
    else if (prop.type === 'integer') state[key] = prop.minimum ?? 1;
    else if (prop.type === 'number') state[key] = prop.minimum ?? 0.5;
    else if (prop.type === 'array') state[key] = prop.minItems === 3 ? [0, 0, 0] : [];
    else if (prop.type === 'object') state[key] = {};
    else if (key === 'object' && latestState?.active_object) state[key] = latestState.active_object;
    else state[key] = '';
  }
  const visibleEntries = entries.slice(0, 8);
  for (const [key, prop] of visibleEntries) {
    const row = document.createElement('div');
    row.className = 'cmd-row';
    const label = document.createElement('span');
    label.className = 'cmd-label';
    label.textContent = key + (required.has(key) ? '*' : '');
    row.appendChild(label);

    let input;
    if (prop.enum && prop.enum.length > 0) {
      input = document.createElement('select');
      input.className = 'cmd-field';
      if (!required.has(key)) {
        const emptyOpt = document.createElement('option');
        emptyOpt.value = '';
        emptyOpt.textContent = '(unset)';
        input.appendChild(emptyOpt);
      }
      for (const v of prop.enum) {
        const opt = document.createElement('option');
        opt.value = v;
        opt.textContent = v;
        input.appendChild(opt);
      }
      if (state[key] !== undefined) input.value = state[key];
      input.addEventListener('change', () => {
        if (input.value === '') delete state[key];
        else state[key] = input.value;
        consoleArgs.value = JSON.stringify(state);
      });
    } else if (prop.type === 'boolean') {
      input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = Boolean(state[key]);
      input.addEventListener('change', () => {
        state[key] = input.checked;
        consoleArgs.value = JSON.stringify(state);
      });
    } else if (prop.type === 'number' || prop.type === 'integer') {
      input = document.createElement('input');
      input.className = 'cmd-field';
      input.type = 'number';
      input.step = prop.type === 'integer' ? '1' : '0.05';
      if (state[key] !== undefined) input.value = String(state[key]);
      input.addEventListener('input', () => {
        if (input.value === '') delete state[key];
        else state[key] = prop.type === 'integer' ? parseInt(input.value, 10) : parseFloat(input.value);
        consoleArgs.value = JSON.stringify(state);
      });
    } else {
      input = document.createElement('input');
      input.className = 'cmd-field';
      input.type = 'text';
      const isJsonType = prop.type === 'array' || prop.type === 'object' || Array.isArray(prop.type);
      input.placeholder = isJsonType ? 'JSON' : key;
      if (state[key] !== undefined) {
        input.value = typeof state[key] === 'string' ? state[key] : JSON.stringify(state[key]);
      }
      input.addEventListener('input', () => {
        const raw = input.value.trim();
        if (!raw) {
          delete state[key];
        } else if (isJsonType) {
          try { state[key] = JSON.parse(raw); } catch { return; }
        } else {
          state[key] = raw;
        }
        consoleArgs.value = JSON.stringify(state);
      });
    }
    row.appendChild(input);
    cmdFields.appendChild(row);
  }
  consoleArgs.value = JSON.stringify(state);
}

async function loadAllToolSchemas() {
  try {
    const res = await fetch('/api/tools');
    if (!res.ok) return;
    const tools = await res.json();
    if (!Array.isArray(tools) || tools.length === 0) return;
    const prev = cmdToolSelect.value;
    toolSchemas.clear();
    cmdToolSelect.innerHTML = '';
    for (const t of tools) {
      toolSchemas.set(t.name, t);
      const opt = document.createElement('option');
      opt.value = t.name;
      const words = t.name.replaceAll('_', ' ');
      opt.textContent = words.charAt(0).toUpperCase() + words.slice(1);
      if (t.description) opt.title = t.description;
      cmdToolSelect.appendChild(opt);
    }
    const customOpt = document.createElement('option');
    customOpt.value = 'custom_json';
    customOpt.textContent = 'Custom JSON…';
    cmdToolSelect.appendChild(customOpt);
    if (prev && (toolSchemas.has(prev) || prev === 'custom_json')) {
      cmdToolSelect.value = prev;
    }
    renderCommandForm();
  } catch {
    // Keep static fallback options when offline
  }
}
loadAllToolSchemas();

function renderCommandForm() {
  const tool = cmdToolSelect.value;
  const description = document.getElementById('cmd-description');
  description.textContent = toolSchemas.get(tool)?.description || '';
  description.hidden = !description.textContent;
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
  } else if (toolSchemas.has(tool)) {
    buildSchemaForm(toolSchemas.get(tool));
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
    document.getElementById('btn-start-mesh').disabled = false;
  };
  ws.onclose = () => {
    label.textContent = 'Offline';
    badge.className = 'live-badge off';
    document.getElementById('btn-start-mesh').disabled = true;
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

// Event Wiring: Modes (Object / Edit / Sculpt), Gizmos, Direct Picking, & Sculpt Strokes
function syncModeAndGizmoUI(payload) {
  requestViewportRender();
  const isEdit = interactionMode === 'edit' && payload?.mode === 'edit';
  const isSculpt = interactionMode === 'sculpt' && payload?.mode !== 'edit';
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

  // Sync TransformControls gizmo attachment
  if (!payload || isSculpt || gizmoMode === 'off') {
    transformControls.detach();
    return;
  }
  transformControls.setMode(gizmoMode);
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
    for (let i = 0; i < rm.vert_positions.length; i++) {
      if (rm.vert_selected && rm.vert_selected[i]) {
        sum.add(new THREE.Vector3(...rm.vert_positions[i]).applyMatrix4(wm));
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
    gizmoTarget.rotation.set(0, 0, 0);
    gizmoTarget.scale.set(1, 1, 1);
    transformControls.attach(gizmoTarget);
  } else {
    const active = payload.objects?.find((o) => o.name === payload.active_object);
    if (!active) {
      transformControls.detach();
      return;
    }
    const loc = active.location || [0, 0, 0];
    const rot = active.rotation_deg || [0, 0, 0];
    const scl = active.scale || [1, 1, 1];
    gizmoTarget.position.set(loc[0], loc[1], loc[2]);
    gizmoTarget.rotation.set(
      (rot[0] * Math.PI) / 180,
      (rot[1] * Math.PI) / 180,
      (rot[2] * Math.PI) / 180,
      'XYZ'
    );
    gizmoTarget.scale.set(scl[0], scl[1], scl[2]);
    transformControls.attach(gizmoTarget);
  }
}

transformControls.addEventListener('dragging-changed', (ev) => {
  gizmoDragging = Boolean(ev.value);
  controls.enabled = !gizmoDragging;
  if (gizmoDragging) {
    gizmoStartPos.copy(gizmoTarget.position);
    return;
  }
  if (!latestState) return;
  if (interactionMode === 'edit' && latestState.mode === 'edit' && editSelectionCenter) {
    const dx = gizmoTarget.position.x - gizmoStartPos.x;
    const dy = gizmoTarget.position.y - gizmoStartPos.y;
    const dz = gizmoTarget.position.z - gizmoStartPos.z;
    const rx = (gizmoTarget.rotation.x * 180) / Math.PI;
    const ry = (gizmoTarget.rotation.y * 180) / Math.PI;
    const rz = (gizmoTarget.rotation.z * 180) / Math.PI;
    const sx = gizmoTarget.scale.x;
    const sy = gizmoTarget.scale.y;
    const sz = gizmoTarget.scale.z;
    if (
      Math.hypot(dx, dy, dz) > 1e-4 ||
      Math.hypot(rx, ry, rz) > 1e-3 ||
      Math.hypot(sx - 1, sy - 1, sz - 1) > 1e-4
    ) {
      callTool('transform_selection', {
        translate: [dx, dy, dz],
        rotate_deg: [rx, ry, rz],
        scale: [sx, sy, sz],
      });
    }
  } else if (interactionMode === 'object' && latestState.active_object) {
    callTool('object_transform', {
      object: latestState.active_object,
      location: [gizmoTarget.position.x, gizmoTarget.position.y, gizmoTarget.position.z],
      rotation_deg: [
        (gizmoTarget.rotation.x * 180) / Math.PI,
        (gizmoTarget.rotation.y * 180) / Math.PI,
        (gizmoTarget.rotation.z * 180) / Math.PI,
      ],
      scale: [gizmoTarget.scale.x, gizmoTarget.scale.y, gizmoTarget.scale.z],
    });
  }
});

document.getElementById('mode-object').addEventListener('click', () => {
  interactionMode = 'object';
  if (latestState?.mode === 'edit') {
    callTool('set_mode', { mode: 'object' });
  } else {
    syncModeAndGizmoUI(latestState);
  }
});
document.getElementById('mode-edit').addEventListener('click', () => {
  interactionMode = 'edit';
  callTool('set_mode', { mode: 'edit' });
});
document.getElementById('mode-sculpt')?.addEventListener('click', () => {
  interactionMode = 'sculpt';
  if (latestState?.mode === 'edit') {
    callTool('set_mode', { mode: 'object' });
  } else {
    syncModeAndGizmoUI(latestState);
  }
});

document.querySelectorAll('.gizmo-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    gizmoMode = btn.dataset.gizmo;
    document.querySelectorAll('.gizmo-btn').forEach((b) => b.classList.toggle('active', b === btn));
    syncModeAndGizmoUI(latestState);
  });
});

document.querySelectorAll('.selmode-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    editSelectMode = btn.dataset.selmode;
    document.querySelectorAll('.selmode-btn').forEach((b) => b.classList.toggle('active', b === btn));
    callTool('select_elements', { select_mode: editSelectMode, query: 'none', action: 'set' });
  });
});

const btnBoxSelect = document.getElementById('btn-box-select');
if (btnBoxSelect) {
  btnBoxSelect.addEventListener('click', () => {
    boxSelectMode = !boxSelectMode;
    btnBoxSelect.classList.toggle('active', boxSelectMode);
  });
}

// Sculpt Toolbar Controls
const sculptRadiusEl = document.getElementById('sculpt-radius');
const sculptStrengthEl = document.getElementById('sculpt-strength');
if (sculptRadiusEl) {
  sculptRadiusEl.addEventListener('input', () => {
    document.getElementById('sculpt-radius-val').textContent = parseFloat(sculptRadiusEl.value).toFixed(2);
  });
}
if (sculptStrengthEl) {
  sculptStrengthEl.addEventListener('input', () => {
    document.getElementById('sculpt-strength-val').textContent = parseFloat(sculptStrengthEl.value).toFixed(2);
  });
}
document.getElementById('btn-voxel-remesh')?.addEventListener('click', () => {
  if (!latestState?.active_object) return;
  callTool('voxel_remesh', { object: latestState.active_object, voxel_size: 0.06 });
});

// Keyboard shortcuts for Gizmo (G/R/S) and Box Select (B)
window.addEventListener('keydown', (e) => {
  if (e.defaultPrevented || ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)) return;
  const k = e.key.toLowerCase();
  if (k === 'g' || k === 'r' || k === 's') {
    const mode = k === 'g' ? 'translate' : k === 'r' ? 'rotate' : 'scale';
    gizmoMode = mode;
    document.querySelectorAll('.gizmo-btn').forEach((b) => b.classList.toggle('active', b.dataset.gizmo === mode));
    syncModeAndGizmoUI(latestState);
  } else if (k === 'home' && !document.getElementById('btn-frame-scene').disabled) {
    e.preventDefault();
    frameScene(true);
  } else if (k === 'b' && interactionMode === 'edit') {
    boxSelectMode = !boxSelectMode;
    btnBoxSelect?.classList.toggle('active', boxSelectMode);
  }
});

// Direct Viewport Raycast Picking, Box Marquee Select, & Mouse Sculpt Strokes
let pointerOp = null; // { kind: 'click'|'box'|'sculpt', startX, startY, points: [], shift }
const marqueeEl = document.getElementById('marquee-box');

function ndcFromEvent(ev) {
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

function collectPickableMeshes(onlyActive) {
  const targets = [];
  sceneGroup.traverse((child) => {
    if (!child.isMesh) return;
    if (onlyActive && latestState?.active_object && child.userData.objectName !== latestState.active_object) {
      return;
    }
    if (child.userData.objectName || child.userData.instanceNames) {
      targets.push(child);
    }
  });
  return targets;
}

renderer.domElement.addEventListener('pointerdown', (ev) => {
  if (ev.button !== 0 || gizmoDragging || ev.altKey) return;
  const coords = ndcFromEvent(ev);
  if (interactionMode === 'sculpt' && latestState?.active_object) {
    raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
    const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
    if (hits.length > 0) {
      controls.enabled = false;
      const p = hits[0].point;
      pointerOp = { kind: 'sculpt', startX: coords.px, startY: coords.py, points: [[p.x, p.y, p.z]], ctrl: ev.ctrlKey };
    }
    return;
  }
  if (interactionMode === 'edit' && (boxSelectMode || ev.shiftKey)) {
    pointerOp = { kind: 'box', startX: coords.px, startY: coords.py, curX: coords.px, curY: coords.py, shift: ev.shiftKey };
    if (boxSelectMode) controls.enabled = false;
    return;
  }
  pointerOp = { kind: 'click', startX: coords.px, startY: coords.py, shift: ev.shiftKey };
});

renderer.domElement.addEventListener('pointermove', (ev) => {
  if (!pointerOp) return;
  const coords = ndcFromEvent(ev);
  if (pointerOp.kind === 'sculpt') {
    raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
    const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
    if (hits.length > 0) {
      const p = hits[0].point;
      const last = pointerOp.points[pointerOp.points.length - 1];
      const rad = parseFloat(sculptRadiusEl?.value || '0.35') || 0.35;
      if (Math.hypot(p.x - last[0], p.y - last[1], p.z - last[2]) >= rad * 0.15) {
        pointerOp.points.push([p.x, p.y, p.z]);
      }
    }
  } else if (pointerOp.kind === 'box') {
    const dist = Math.hypot(coords.px - pointerOp.startX, coords.py - pointerOp.startY);
    if (dist > 6 || boxSelectMode) {
      controls.enabled = false;
      pointerOp.dragging = true;
      pointerOp.curX = coords.px;
      pointerOp.curY = coords.py;
      if (marqueeEl) {
        const left = Math.min(pointerOp.startX, coords.px);
        const top = Math.min(pointerOp.startY, coords.py);
        marqueeEl.style.left = `${left}px`;
        marqueeEl.style.top = `${top}px`;
        marqueeEl.style.width = `${Math.abs(coords.px - pointerOp.startX)}px`;
        marqueeEl.style.height = `${Math.abs(coords.py - pointerOp.startY)}px`;
        marqueeEl.classList.remove('hidden');
      }
    }
  }
});

renderer.domElement.addEventListener('pointerup', (ev) => {
  if (!pointerOp) return;
  const op = pointerOp;
  pointerOp = null;
  controls.enabled = true;
  if (marqueeEl) marqueeEl.classList.add('hidden');
  const coords = ndcFromEvent(ev);
  const dragDist = Math.hypot(coords.px - op.startX, coords.py - op.startY);

  if (op.kind === 'sculpt') {
    if (op.points.length > 0 && latestState?.active_object) {
      callTool('sculpt_stroke', {
        object: latestState.active_object,
        brush: document.getElementById('sculpt-brush-select')?.value || 'draw',
        points: op.points,
        radius: parseFloat(sculptRadiusEl?.value || '0.35') || 0.35,
        strength: parseFloat(sculptStrengthEl?.value || '0.5') || 0.5,
        invert: Boolean(document.getElementById('sculpt-invert')?.checked) || op.ctrl,
        symmetry_x: Boolean(document.getElementById('sculpt-symx')?.checked),
        dyntopo: Boolean(document.getElementById('sculpt-dyntopo')?.checked),
        world_space: true,
      });
    }
    return;
  }

  if (op.kind === 'box' && op.dragging && latestState?.mode === 'edit') {
    const active = latestState.objects?.find((o) => o.is_edit_target && o.render_mesh);
    if (!active) return;
    const minX = Math.min(op.startX, coords.px);
    const maxX = Math.max(op.startX, coords.px);
    const minY = Math.min(op.startY, coords.py);
    const maxY = Math.max(op.startY, coords.py);
    const wm = new THREE.Matrix4().fromArray(active.world_matrix.flat());
    const rm = active.render_mesh;
    const bmin = [Infinity, Infinity, Infinity];
    const bmax = [-Infinity, -Infinity, -Infinity];
    let hitCount = 0;
    for (const vp of rm.vert_positions) {
      const worldP = new THREE.Vector3(...vp).applyMatrix4(wm);
      const proj = worldP.clone().project(activeCamera);
      const sx = (proj.x * 0.5 + 0.5) * coords.w;
      const sy = (0.5 - proj.y * 0.5) * coords.h;
      if (proj.z >= -1 && proj.z <= 1 && sx >= minX && sx <= maxX && sy >= minY && sy <= maxY) {
        bmin[0] = Math.min(bmin[0], worldP.x);
        bmin[1] = Math.min(bmin[1], worldP.y);
        bmin[2] = Math.min(bmin[2], worldP.z);
        bmax[0] = Math.max(bmax[0], worldP.x);
        bmax[1] = Math.max(bmax[1], worldP.y);
        bmax[2] = Math.max(bmax[2], worldP.z);
        hitCount++;
      }
    }
    if (hitCount > 0) {
      const pad = 1e-3;
      callTool('select_elements', {
        select_mode: editSelectMode,
        query: 'box',
        min: [bmin[0] - pad, bmin[1] - pad, bmin[2] - pad],
        max: [bmax[0] + pad, bmax[1] + pad, bmax[2] + pad],
        world_space: true,
        action: op.shift ? 'add' : 'set',
      });
    }
    return;
  }

  if (dragDist < 6 && !gizmoDragging) {
    raycaster.setFromCamera(new THREE.Vector2(coords.x, coords.y), activeCamera);
    if (interactionMode === 'edit' && latestState?.mode === 'edit') {
      const hits = raycaster.intersectObjects(collectPickableMeshes(true), false);
      if (hits.length > 0) {
        const p = hits[0].point;
        callTool('select_elements', {
          select_mode: editSelectMode,
          query: 'closest_to',
          point: [p.x, p.y, p.z],
          count: 1,
          world_space: true,
          action: op.shift ? 'toggle' : 'set',
        });
      } else if (!op.shift) {
        callTool('select_elements', { query: 'none', action: 'set' });
      }
    } else if (interactionMode === 'object') {
      const hits = raycaster.intersectObjects(collectPickableMeshes(false), false);
      if (hits.length > 0) {
        const h = hits[0];
        const objName = h.object.userData.instanceNames
          ? h.object.userData.instanceNames[h.instanceId]
          : h.object.userData.objectName;
        if (objName && objName !== latestState?.active_object) {
          callTool('object_ops', { operation: 'select_active', object: objName });
        }
      }
    }
  }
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

document.getElementById('btn-start-mesh').addEventListener('click', () => {
  callTool('add_primitive', { type: 'cube' });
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

function frameScene(animate = false) {
  const bounds = new THREE.Box3().setFromObject(sceneGroup);
  if (bounds.isEmpty()) return;

  const { center, radius } = bounds.getBoundingSphere(new THREE.Sphere());
  const direction = activeCamera.position.clone().sub(controls.target).normalize();
  const aspect = host.clientWidth / Math.max(host.clientHeight, 1);
  const fitAxis = Math.min(aspect, 1);
  const fitRadius = Math.max(radius, 0.05);
  const halfFov = THREE.MathUtils.degToRad(perspCamera.fov * 0.5);
  const halfAngle = Math.atan(Math.tan(halfFov) * Math.max(fitAxis, 0.05));
  const distance = 1.1 * fitRadius / Math.sin(halfAngle);

  const height = 2.2 * fitRadius / Math.max(fitAxis, 0.05);
  activeCamera.near = Math.min(activeCamera.near, (distance - fitRadius) * 0.5);
  activeCamera.far = Math.max(activeCamera.far, distance + fitRadius * 2);
  const position = center.clone().addScaledVector(direction, distance);
  if (animate && !reducedMotion.matches) {
    cameraFlight = {
      start: performance.now(),
      fromPosition: activeCamera.position.clone(),
      toPosition: position,
      fromTarget: controls.target.clone(),
      toTarget: center,
      fromHeight: activeOrthoHeight ?? height,
      toHeight: height,
      fromZoom: orthoCamera.zoom,
    };
  } else {
    cameraFlight = null;
    if (activeCamera.isOrthographicCamera) {
      activeOrthoHeight = height;
      orthoCamera.zoom = 1;
    }
    controls.target.copy(center);
    activeCamera.position.copy(position);
    controls.update();
  }
  updateCameraProjection(aspect);
  requestViewportRender();
}

document.getElementById('btn-frame-scene').addEventListener('click', () => frameScene(true));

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

const quadButton = document.getElementById('btn-quad-snap');
const quadDialog = document.getElementById('quad-modal');
const closeQuadButton = document.getElementById('btn-close-modal');

function closeQuadView() {
  quadDialog.classList.add('hidden');
  quadButton.focus();
}

quadButton.addEventListener('click', () => {
  document.getElementById('quad-img').src = `/api/render.png?view=quad&shading=${currentShading}&t=${Date.now()}`;
  quadDialog.classList.remove('hidden');
  closeQuadButton.focus();
});
closeQuadButton.addEventListener('click', closeQuadView);
quadDialog.addEventListener('click', (event) => {
  if (event.target === quadDialog) closeQuadView();
});
quadDialog.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') closeQuadView();
  if (event.key === 'Tab') event.preventDefault();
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
      requestViewportRender();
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
    readout.textContent = `Frame ${Math.round(animState.current_frame)} / ${Math.round(animState.frame_end)}`;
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
    animPlayBtn.setAttribute('aria-label', 'Pause animation');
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
    animPlayBtn.setAttribute('aria-label', 'Pause animation');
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
    if (readout) readout.textContent = `Frame ${Math.round(f)} / ${Math.round(animState.frame_end)}`;
  });
  animSlider.addEventListener('change', () => {
    stopPlayback();
    const f = parseFloat(animSlider.value) || 0;
    callTool('animation_ops', { operation: 'set_frame', frame: f });
  });
}
