/**
 * Scene lights, procedural/equirectangular HDR environment map, and background sync.
 */

import * as THREE from 'three';
import {
  getStageColor,
  pmremGenerator,
  renderer,
  scene,
  sceneLightGroup,
  studioLightGroup,
} from './engine.js';

let cachedEnvKey = null;
let cachedEnvRT = null;

export function hasHdrEnv() {
  return Boolean(cachedEnvRT);
}

function buildHdrEnvTexture(env) {
  const img = env.equirectangular;
  const hasImg = Boolean(
    img && img.width > 0 && img.height > 0 && img.rgb && img.rgb.length === img.width * img.height * 3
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

let lightKey;
function isLightVisible(obj, byName) {
  let curr = obj;
  const seen = new Set();
  while (curr && !seen.has(curr.name)) {
    if (!curr.visible) return false;
    seen.add(curr.name);
    curr = curr.parent ? byName.get(curr.parent) : null;
  }
  return true;
}

export function syncSceneLightsAndEnv(payload) {
  const byName = new Map((payload.objects || []).map(o => [o.name, o]));
  const lights = (payload.objects || []).filter(o => o.light && isLightVisible(o, byName));
  const key = JSON.stringify([payload.render?.lighting, lights.map(o => [o.light, o.world_matrix || o.location])]);
  if (key !== lightKey) {
    lightKey = key;
    renderer.shadowMap.needsUpdate = true;
    while (sceneLightGroup.children.length > 0) {
      sceneLightGroup.children[0].dispose?.();
      sceneLightGroup.remove(sceneLightGroup.children[0]);
    }
    let lightCount = 0;
    for (const obj of lights) {
      const ld = obj.light;
      const col = new THREE.Color().fromArray(ld.color || [1, 1, 1]);
      const energy = ld.energy ?? 2.0;
      const pos = obj.world_matrix
        ? [obj.world_matrix[3][0], obj.world_matrix[3][1], obj.world_matrix[3][2]]
        : (obj.location || [0, 0, 4]);
      if (ld.light_kind === 'sun') {
        const dl = new THREE.DirectionalLight(col, energy * 0.9);
        const dir = obj.world_matrix
          ? new THREE.Vector3(obj.world_matrix[2][0], obj.world_matrix[2][1], obj.world_matrix[2][2])
          : new THREE.Vector3(0, 0, 1);
        if (dir.lengthSq() < 1e-8) dir.set(0, 0, 1);
        dir.normalize().multiplyScalar(10);
        dl.position.copy(dir);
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

  }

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
    const bgCol = rgb ? new THREE.Color().fromArray(rgb) : getStageColor();
    scene.background = bgCol;
    scene.fog = new THREE.Fog(bgCol, 22, 65);
  }

  const volFog = payload.render?.fog;
  if (volFog && volFog.enabled && volFog.extinction > 0) {
    const alb = Array.isArray(volFog.albedo) ? volFog.albedo : [0.9, 0.92, 0.95];
    const fogColor = new THREE.Color(alb[0], alb[1], alb[2]);
    scene.fog = new THREE.FogExp2(fogColor, volFog.extinction);
  }
}
