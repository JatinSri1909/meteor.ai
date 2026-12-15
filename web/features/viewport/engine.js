/**
 * Core Three.js viewport engine: scene, cameras, renderer, post-processing, controls, and render loop.
 */

import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { TransformControls } from 'three/addons/controls/TransformControls.js';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { SSAOPass } from 'three/addons/postprocessing/SSAOPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';
import { appState, colorToken } from '../../shared/state.js';
import { drawAxisGizmo, updateAxisGizmoTheme } from './axis-gizmo.js';

// Match Blender Z-up coordinate system.
THREE.Object3D.DEFAULT_UP.set(0, 0, 1);

export const host = document.getElementById('viewport-canvas-host');
export const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');

let stageColor = new THREE.Color(colorToken('--canvas'));
export const scene = new THREE.Scene();
scene.background = stageColor;
scene.fog = new THREE.Fog(stageColor, 22, 65);

const initAspect = host.clientWidth / Math.max(host.clientHeight, 1);
export const perspCamera = new THREE.PerspectiveCamera(45, initAspect, 0.05, 500);
perspCamera.up.set(0, 0, 1);
perspCamera.position.set(2.4, -2.9, 2.0);

export const orthoCamera = new THREE.OrthographicCamera(-2 * initAspect, 2 * initAspect, 2, -2, 0.05, 500);
orthoCamera.up.set(0, 0, 1);
orthoCamera.position.set(2.4, -2.9, 2.0);

let activeCamera = perspCamera;
let activeOrthoHeight = null;
let cameraFlight = null;

export function getActiveCamera() {
  return activeCamera;
}

export function getActiveOrthoHeight() {
  return activeOrthoHeight;
}

export function setActiveOrthoHeight(val) {
  activeOrthoHeight = val;
}

export function getStageColor() {
  return stageColor;
}

export function setCameraFlight(flight) {
  cameraFlight = flight;
}

export const renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: false });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.setSize(host.clientWidth, host.clientHeight, false);
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.08;
renderer.shadowMap.enabled = true;
renderer.shadowMap.autoUpdate = false;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
host.appendChild(renderer.domElement);

export const controls = new OrbitControls(activeCamera, renderer.domElement);
controls.enableDamping = true;
controls.dampingFactor = 0.07;
controls.target.set(0, 0, 0.5);

export const gizmoTarget = new THREE.Object3D();
scene.add(gizmoTarget);

export const transformControls = new TransformControls(activeCamera, renderer.domElement);
transformControls.setSize(0.75);
const gizmoHelper = typeof transformControls.getHelper === 'function' ? transformControls.getHelper() : transformControls;
scene.add(gizmoHelper);

export const raycaster = new THREE.Raycaster();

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

export const pmremGenerator = new THREE.PMREMGenerator(renderer);
pmremGenerator.compileEquirectangularShader();

// Studio fallback lighting & dynamic scene lights
export const studioLightGroup = new THREE.Group();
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

export const sceneLightGroup = new THREE.Group();
scene.add(sceneLightGroup);

const grid = new THREE.GridHelper(24, 24, colorToken('--muted'), colorToken('--rule'));
grid.rotation.x = Math.PI / 2;
scene.add(grid);

const axes = new THREE.AxesHelper(4.0);
scene.add(axes);

export const sceneGroup = new THREE.Group();
scene.add(sceneGroup);

export const cursorRing = new THREE.Mesh(
  new THREE.TorusGeometry(0.1, 0.01, 8, 24),
  new THREE.MeshBasicMaterial({ color: 0xb0b5c0 })
);
scene.add(cursorRing);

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

export function updateCameraProjection(aspect) {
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

export function setActiveViewportCamera(cam) {
  cameraFlight = null;
  activeCamera = cam;
  controls.object = cam;
  transformControls.camera = cam;
  renderPass.camera = cam;
  syncSsaoCameraUniforms(cam);
}

let viewportFrame = 0;

export function requestViewportRender() {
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
  drawAxisGizmo(activeCamera);
}

let viewportBufferSize = '';
let viewportResizeTimer = 0;
let currentPixelSize = -1;

function resizeViewportBuffers() {
  const pixelated = currentPixelSize > 1;
  const scale = pixelated ? currentPixelSize : 1;
  const width = Math.max(1, Math.floor(host.clientWidth / scale));
  const height = Math.max(1, Math.floor(host.clientHeight / scale));
  const dpr = pixelated ? 1 : Math.min(window.devicePixelRatio || 1, 2, Math.max(1, Math.sqrt(3000000 / (width * height))));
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

export function applyPostFxPreview() {
  const fx = appState.fx;
  renderer.toneMappingExposure = fx.exposure;
  const shadows = Boolean(fx.shadows);
  if (renderer.shadowMap.enabled !== shadows) {
    renderer.shadowMap.enabled = shadows;
    renderer.shadowMap.needsUpdate = shadows;
  }
  const px = Math.max(0, Math.round(fx.pixel_size || 0));
  if (px !== currentPixelSize) {
    currentPixelSize = px;
    renderer.domElement.style.imageRendering = px > 1 ? 'pixelated' : 'auto';
    resizeViewportBuffers();
  }
  const aoVal = Math.max(0, fx.ao || 0);
  ssaoPass.enabled = aoVal > 0.01;
  ssaoPass.kernelRadius = 0.16 + aoVal * 0.36;
  ssaoPass.maxDistance = 0.08 + aoVal * 0.12;

  const bloomVal = Math.max(0, fx.bloom || 0);
  bloomPass.enabled = bloomVal > 0.01;
  bloomPass.strength = bloomVal * 0.65;
  bloomPass.radius = 0.45;
  bloomPass.threshold = 0.78;
  requestViewportRender();
}

function onViewportResize() {
  clearTimeout(viewportResizeTimer);
  viewportResizeTimer = setTimeout(() => {
    updateCameraProjection(host.clientWidth / Math.max(host.clientHeight, 1));
    resizeViewportBuffers();
  }, 75);
}

export function initEngine({ hasHdrEnv }) {
  controls.addEventListener('change', requestViewportRender);
  controls.addEventListener('start', () => { cameraFlight = null; });
  transformControls.addEventListener('change', requestViewportRender);

  window.addEventListener('meteor:themechange', (e) => {
    const isDark = e.detail?.isDark ?? (document.documentElement.dataset.theme !== 'light');
    const canvasColor = colorToken('--canvas') || (isDark ? '#181818' : '#ededed');
    stageColor = new THREE.Color(canvasColor);
    if (!hasHdrEnv() && !appState.latestState?.render?.background?.[1]) {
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
    updateAxisGizmoTheme(isDark);
    requestViewportRender();
  });

  const viewportResize = new ResizeObserver(onViewportResize);
  viewportResize.observe(host);
  window.addEventListener('resize', onViewportResize);

  applyPostFxPreview();
  requestViewportRender();
}
