/**
 * Procedural 2D texture generation and Three.js PBR material/geometry builder.
 */

import * as THREE from 'three';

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
  return a + (b - a) * ux + (c + (d - c) * ux - (a + (b - a) * ux)) * uy;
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
const imageIds = new WeakMap();
let nextImageId = 1;

function getImageIdentity(tex) {
  if (!tex || typeof tex !== 'object') return 'none';
  if (!imageIds.has(tex)) imageIds.set(tex, nextImageId++);
  return imageIds.get(tex);
}

export function releaseUnusedTextures(group) {
  const used = new Set();
  group.traverse(object => {
    const materials = Array.isArray(object.material) ? object.material : [object.material];
    for (const material of materials) {
      if (!material) continue;
      for (const texture of [
        material.map,
        material.normalMap,
        material.bumpMap,
        material.roughnessMap,
        material.metalnessMap,
        material.emissiveMap,
        material.aoMap,
      ]) {
        if (texture) used.add(texture);
      }
    }
  });
  for (const [key, texture] of texCache) {
    if (used.has(texture)) continue;
    texture.dispose();
    texCache.delete(key);
  }
}

function slotConfigFor(matDef, slot) {
  const cfg = matDef?.slot_configs?.[slot] || {};
  return {
    uv_scale: Array.isArray(cfg.uv_scale) ? cfg.uv_scale : [1.0, 1.0],
    uv_offset: Array.isArray(cfg.uv_offset) ? cfg.uv_offset : [0.0, 0.0],
    channel: cfg.channel || 'r',
    multiplier: cfg.multiplier ?? null,
    color_multiplier: Array.isArray(cfg.color_multiplier) ? cfg.color_multiplier : null,
  };
}

function extractChannelByte(rgba, offset, channel) {
  const r = rgba[offset];
  const g = rgba[offset + 1];
  const b = rgba[offset + 2];
  const a = rgba[offset + 3];
  switch (channel) {
    case 'g': return g;
    case 'b': return b;
    case 'a': return a;
    case 'luma': return Math.round(0.2126 * r + 0.7152 * g + 0.0722 * b);
    default: return r;
  }
}

function applyUvTransform(threeTex, cfg) {
  threeTex.wrapS = THREE.RepeatWrapping;
  threeTex.wrapT = THREE.RepeatWrapping;
  threeTex.repeat.set(cfg.uv_scale[0] ?? 1.0, cfg.uv_scale[1] ?? 1.0);
  threeTex.offset.set(cfg.uv_offset[0] ?? 0.0, cfg.uv_offset[1] ?? 0.0);
}

export function getSlotTexture(matDef, slot, tex, size = 256) {
  if (!matDef || !tex) return null;
  const cfg = slotConfigFor(matDef, slot);
  const isScalar = slot === 'roughness' || slot === 'metallic' || slot === 'ao';
  const isSrgb = slot === 'emissive' || (slot === 'color' && tex.kind !== 'image');
  const key = JSON.stringify({
    slot,
    kind: tex.kind,
    imgId: tex.kind === 'image' ? getImageIdentity(tex) : null,
    c: tex.kind === 'image' ? null : (slot === 'color' ? matDef.base_color : null),
    t: tex.kind === 'image' ? null : tex,
    size: tex.kind === 'image' ? null : size,
    uv_scale: cfg.uv_scale,
    uv_offset: cfg.uv_offset,
    channel: isScalar ? cfg.channel : null,
  });
  if (texCache.has(key)) return texCache.get(key);

  if (tex.kind === 'image') {
    const { width, height, rgba } = tex;
    const raw = new Uint8Array(rgba);
    let data = raw;
    if (isScalar) {
      // Broadcast selected channel to RGB so Three.js reads the same scalar for R (ao), G (roughness), and B (metalness).
      data = new Uint8Array(raw.length);
      for (let i = 0; i < raw.length; i += 4) {
        const v = extractChannelByte(raw, i, cfg.channel);
        data[i] = v;
        data[i + 1] = v;
        data[i + 2] = v;
        data[i + 3] = 255;
      }
    }
    const map = new THREE.DataTexture(data, width, height, THREE.RGBAFormat);
    map.flipY = true;
    map.magFilter = THREE.LinearFilter;
    map.minFilter = THREE.LinearMipmapLinearFilter;
    map.generateMipmaps = true;
    map.colorSpace = isSrgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
    applyUvTransform(map, cfg);
    map.needsUpdate = true;
    texCache.set(key, map);
    return map;
  }

  const cvs = document.createElement('canvas');
  cvs.width = size;
  cvs.height = size;
  const ctx = cvs.getContext('2d');
  const img = ctx.createImageData(size, size);
  const c0 = slot === 'color'
    ? (matDef.base_color || [0.8, 0.8, 0.8, 1.0])
    : slot === 'normal'
      ? [0.5, 0.5, 1.0, 1.0]
      : [1.0, 1.0, 1.0, 1.0];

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
      const br = Math.round(Math.min(1, Math.max(0, r)) * 255);
      const bg = Math.round(Math.min(1, Math.max(0, g)) * 255);
      const bb = Math.round(Math.min(1, Math.max(0, b)) * 255);
      if (isScalar) {
        const tmp = [br, bg, bb, 255];
        const vByte = extractChannelByte(tmp, 0, cfg.channel);
        img.data[idx] = vByte;
        img.data[idx + 1] = vByte;
        img.data[idx + 2] = vByte;
        img.data[idx + 3] = 255;
      } else {
        img.data[idx] = br;
        img.data[idx + 1] = bg;
        img.data[idx + 2] = bb;
        img.data[idx + 3] = 255;
      }
    }
  }
  ctx.putImageData(img, 0, 0);
  const threeTex = new THREE.CanvasTexture(cvs);
  threeTex.colorSpace = isSrgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  applyUvTransform(threeTex, cfg);
  texCache.set(key, threeTex);
  return threeTex;
}

export function getProceduralTexture(matDef, size = 256) {
  if (!matDef || !matDef.texture) return null;
  return getSlotTexture(matDef, 'color', matDef.texture, size);
}

function hasAnyMap(m) {
  return Boolean(
    m && (m.texture || m.normal_map || m.bump_map || m.roughness_map || m.metallic_map || m.emissive_map || m.ao_map)
  );
}

function buildThreeMaterial(matDef, obj, rm) {
  const size = obj.previewTextureSize;
  const colorTex = matDef.texture ? getSlotTexture(matDef, 'color', matDef.texture, size) : null;
  const normalTex = matDef.normal_map ? getSlotTexture(matDef, 'normal', matDef.normal_map, size) : null;
  const bumpTex = matDef.bump_map ? getSlotTexture(matDef, 'bump', matDef.bump_map, size) : null;
  const roughnessTex = matDef.roughness_map ? getSlotTexture(matDef, 'roughness', matDef.roughness_map, size) : null;
  const metallicTex = matDef.metallic_map ? getSlotTexture(matDef, 'metallic', matDef.metallic_map, size) : null;
  const emissiveTex = matDef.emissive_map ? getSlotTexture(matDef, 'emissive', matDef.emissive_map, size) : null;
  const aoTex = matDef.ao_map ? getSlotTexture(matDef, 'ao', matDef.ao_map, size) : null;

  const roughCfg = slotConfigFor(matDef, 'roughness');
  const metalCfg = slotConfigFor(matDef, 'metallic');
  const emissiveCfg = slotConfigFor(matDef, 'emissive');
  const aoCfg = slotConfigFor(matDef, 'ao');
  const normalCfg = slotConfigFor(matDef, 'normal');
  const bumpCfg = slotConfigFor(matDef, 'bump');

  const alphaMode = matDef.alpha_mode || { mode: 'opaque' };
  const baseAlpha = matDef.base_color ? (matDef.base_color[3] ?? 1.0) : 1.0;
  const transmission = matDef.transmission ?? 0.0;
  const isBlend = (alphaMode.mode || alphaMode.kind) === 'blend' || ((alphaMode.mode || alphaMode.kind) === 'opaque' && baseAlpha < 0.999);
  const isMask = (alphaMode.mode || alphaMode.kind) === 'mask';

  const roughnessVal = roughnessTex ? (roughCfg.multiplier ?? 1.0) : (matDef.roughness ?? 0.5);
  const metalnessVal = metallicTex ? (metalCfg.multiplier ?? 1.0) : (matDef.metallic ?? 0.0);
  const emissiveRgb = emissiveTex
    ? (emissiveCfg.color_multiplier || [1.0, 1.0, 1.0])
    : (matDef.emissive || [0, 0, 0]);
  const emissiveIntensity = emissiveTex ? (emissiveCfg.multiplier ?? 1.0) : 1.0;
  const normalScale = (matDef.normal_strength ?? 1.0) * (normalCfg.multiplier ?? 1.0);
  const bumpScale = (matDef.bump_strength ?? 0.5) * (bumpCfg.multiplier ?? 1.0) * 0.08;

  const physical = transmission > 0 || (matDef.subsurface ?? 0) > 0;
  const Material = physical ? THREE.MeshPhysicalMaterial : THREE.MeshStandardMaterial;
  const mat = new Material({
    vertexColors: true,
    map: colorTex,
    normalMap: normalTex,
    normalScale: new THREE.Vector2(normalScale, normalScale),
    bumpMap: bumpTex,
    bumpScale,
    roughnessMap: roughnessTex,
    metalnessMap: metallicTex,
    emissiveMap: emissiveTex,
    aoMap: aoTex,
    aoMapIntensity: aoTex ? (aoCfg.multiplier ?? 1.0) : 1.0,
    emissive: new THREE.Color().fromArray(emissiveRgb),
    emissiveIntensity,
    metalness: metalnessVal,
    roughness: roughnessVal,
    transparent: isBlend || transmission > 0,
    opacity: isBlend ? baseAlpha : 1.0,
    alphaTest: isMask ? (alphaMode.cutoff ?? 0.5) : 0.0,
    ...(physical && {
      transmission,
      ior: matDef.ior ?? 1.5,
      thickness: transmission > 0 ? 0.5 : 0.0,
      sheen: matDef.subsurface ?? 0.0,
      sheenColor: new THREE.Color().fromArray(matDef.subsurface_color || [1.0, 0.35, 0.2]),
    }),
    side: physical || isBlend || isMask || obj.is_edit_target || !rm.closed
      ? THREE.DoubleSide : THREE.FrontSide,
    polygonOffset: obj.is_edit_target,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });
  if (matDef.graph) {
    mat.userData.graphFallbackLabel = 'Base material preview (CPU render evaluates full shader graph)';
  }
  return mat;
}

export function buildSurfaceGeoAndMat(obj, rm) {
  const geo = new THREE.BufferGeometry();
  const pos = rm.positions;
  const norm = rm.normals;
  const uvs = rm.uvs;
  const colors = new Float32Array(pos.length);
  const materialsList = obj.materials || [];
  const triCount = rm.indices.length / 3;

  // Determine unique material indices referenced by triangles.
  const usedSlots = [];
  const slotToGroup = new Map();
  for (let t = 0; t < triCount; t++) {
    const mi = rm.material_indices[t] ?? 0;
    if (!slotToGroup.has(mi)) {
      slotToGroup.set(mi, usedSlots.length);
      usedSlots.push(mi);
    }
  }
  if (usedSlots.length === 0) {
    usedSlots.push(0);
    slotToGroup.set(0, 0);
  }

  const needsMultiMaterial = usedSlots.length > 1 && usedSlots.some((mi) => {
    const m = materialsList[mi];
    return hasAnyMap(m) || (m && (m.metallic !== materialsList[usedSlots[0]]?.metallic || m.roughness !== materialsList[usedSlots[0]]?.roughness));
  });

  const vertColorSet = new Uint8Array(pos.length / 3);
  for (let t = 0; t < triCount; t++) {
    const mi = rm.material_indices[t] ?? 0;
    const m = materialsList[mi] || { base_color: [0.76, 0.78, 0.82, 1.0] };
    const sel = obj.is_edit_target && rm.face_selected[t];
    const hasColorTex = Boolean(m.texture);
    const bakedColor = hasColorTex && m.texture.kind !== 'image';
    const baseR = bakedColor ? 1.0 : (m.base_color ? m.base_color[0] : 0.76);
    const baseG = bakedColor ? 1.0 : (m.base_color ? m.base_color[1] : 0.78);
    const baseB = bakedColor ? 1.0 : (m.base_color ? m.base_color[2] : 0.82);
    const r = sel ? baseR * 0.4 + 0.6 : baseR;
    const g = sel ? baseG * 0.4 + 0.36 : baseG;
    const b = sel ? baseB * 0.4 + 0.04 : baseB;
    for (let k = 0; k < 3; k++) {
      const vi = rm.indices[t * 3 + k];
      if (!vertColorSet[vi]) {
        const mask = rm.masks ? rm.masks[vi] || 0 : 0;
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
  if (uvs.length === pos.length / 3 * 2) {
    geo.setAttribute('uv', new THREE.BufferAttribute(uvs, 2));
    // Three.js aoMap uses uv1 (second UV channel) by default; alias uv to uv1.
    geo.setAttribute('uv1', new THREE.BufferAttribute(uvs, 2));
  }
  geo.setAttribute('color', new THREE.BufferAttribute(colors, 3));

  let mat;
  if (needsMultiMaterial) {
    // Group triangle indices by material group so each face group gets its own Three.js material and maps.
    const buckets = usedSlots.map(() => []);
    for (let t = 0; t < triCount; t++) {
      const mi = rm.material_indices[t] ?? 0;
      const gIdx = slotToGroup.get(mi) ?? 0;
      buckets[gIdx].push(rm.indices[t * 3], rm.indices[t * 3 + 1], rm.indices[t * 3 + 2]);
    }
    const groupedIndices = new Uint32Array(rm.indices.length);
    let cursor = 0;
    for (let gIdx = 0; gIdx < buckets.length; gIdx++) {
      const arr = buckets[gIdx];
      groupedIndices.set(arr, cursor);
      if (arr.length > 0) {
        geo.addGroup(cursor, arr.length, gIdx);
      }
      cursor += arr.length;
    }
    geo.setIndex(new THREE.BufferAttribute(groupedIndices, 1));
    mat = usedSlots.map((mi) => buildThreeMaterial(materialsList[mi] || { metallic: 0.0, roughness: 0.5 }, obj, rm));
  } else {
    geo.setIndex(new THREE.BufferAttribute(rm.indices, 1));
    const firstMat = materialsList[usedSlots[0]] || materialsList[0] || { metallic: 0.0, roughness: 0.5 };
    mat = buildThreeMaterial(firstMat, obj, rm);
  }

  geo.computeBoundingBox();
  geo.computeBoundingSphere();
  return { geo, mat };
}
