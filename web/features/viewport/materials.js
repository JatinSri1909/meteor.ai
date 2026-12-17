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

export function releaseUnusedTextures(group) {
  const used = new Set();
  group.traverse(object => {
    const materials = Array.isArray(object.material) ? object.material : [object.material];
    for (const material of materials) {
      if (!material) continue;
      for (const texture of [material.map, material.normalMap, material.bumpMap]) {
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

export function getProceduralTexture(matDef, size = 256) {
  if (!matDef || !matDef.texture) return null;
  // Embedded images are shared across meshes in the scene material table.
  // Their pixel data and dimensions are independent of preview resolution.
  const key = matDef.texture.kind === 'image'
    ? matDef.texture
    : JSON.stringify({ c: matDef.base_color, t: matDef.texture, size });
  if (texCache.has(key)) return texCache.get(key);

  if (matDef.texture.kind === 'image') {
    const { width, height, rgba } = matDef.texture;
    const map = new THREE.DataTexture(new Uint8Array(rgba), width, height, THREE.RGBAFormat);
    map.flipY = true;
    map.magFilter = THREE.LinearFilter;
    map.minFilter = THREE.LinearMipmapLinearFilter;
    map.generateMipmaps = true;
    map.wrapS = map.wrapT = THREE.RepeatWrapping;
    map.needsUpdate = true;
    texCache.set(key, map);
    return map;
  }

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

export function buildSurfaceGeoAndMat(obj, rm) {
  const geo = new THREE.BufferGeometry();
  const pos = rm.positions;
  const norm = rm.normals;
  const uvs = rm.uvs;
  const colors = new Float32Array(pos.length);

  const texturedMat = (obj.materials || []).find((m) => m && m.texture);
  const texMap = texturedMat ? getProceduralTexture(texturedMat, obj.previewTextureSize) : null;

  const triCount = rm.indices.length / 3;
  const vertColorSet = new Uint8Array(pos.length / 3);
  for (let t = 0; t < triCount; t++) {
    const mi = rm.material_indices[t] ?? 0;
    const m = obj.materials[mi] || { base_color: [0.76, 0.78, 0.82, 1.0] };
    const sel = obj.is_edit_target && rm.face_selected[t];
    const useTex = Boolean(m.texture && texMap);
    const bakedColor = useTex && m.texture.kind !== 'image';
    const baseR = bakedColor ? 1.0 : m.base_color[0];
    const baseG = bakedColor ? 1.0 : m.base_color[1];
    const baseB = bakedColor ? 1.0 : m.base_color[2];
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
  }
  geo.setAttribute('color', new THREE.BufferAttribute(colors, 3));
  geo.setIndex(new THREE.BufferAttribute(rm.indices, 1));
  geo.computeBoundingBox();
  geo.computeBoundingSphere();

  const firstMat = texturedMat || obj.materials[rm.material_indices[0]] || obj.materials[0] || { metallic: 0.0, roughness: 0.5 };
  const normalTex = firstMat.normal_map
    ? getProceduralTexture({ base_color: [0.5, 0.5, 1.0, 1.0], texture: firstMat.normal_map }, obj.previewTextureSize)
    : null;
  const bumpTex = firstMat.bump_map
    ? getProceduralTexture({ base_color: [1.0, 1.0, 1.0, 1.0], texture: firstMat.bump_map }, obj.previewTextureSize)
    : null;
  const alphaMode = firstMat.alpha_mode || { mode: 'opaque' };
  const baseAlpha = firstMat.base_color ? (firstMat.base_color[3] ?? 1.0) : 1.0;
  const transmission = firstMat.transmission ?? 0.0;
  const isBlend = (alphaMode.mode || alphaMode.kind) === 'blend' || ((alphaMode.mode || alphaMode.kind) === 'opaque' && baseAlpha < 0.999);
  const isMask = (alphaMode.mode || alphaMode.kind) === 'mask';

  const physical = transmission > 0 || firstMat.subsurface > 0;
  const Material = physical ? THREE.MeshPhysicalMaterial : THREE.MeshStandardMaterial;
  const mat = new Material({
    vertexColors: true,
    map: texMap,
    normalMap: normalTex,
    normalScale: new THREE.Vector2(firstMat.normal_strength ?? 1.0, firstMat.normal_strength ?? 1.0),
    bumpMap: bumpTex,
    bumpScale: (firstMat.bump_strength ?? 0.5) * 0.08,
    emissive: new THREE.Color().fromArray(firstMat.emissive || [0, 0, 0]),
    metalness: firstMat.metallic ?? 0.0,
    roughness: firstMat.roughness ?? 0.5,
    transparent: isBlend || transmission > 0,
    opacity: isBlend ? baseAlpha : 1.0,
    alphaTest: isMask ? (alphaMode.cutoff ?? 0.5) : 0.0,
    ...(physical && {
      transmission,
      ior: firstMat.ior ?? 1.5,
      thickness: transmission > 0 ? 0.5 : 0.0,
      sheen: firstMat.subsurface ?? 0.0,
      sheenColor: new THREE.Color().fromArray(firstMat.subsurface_color || [1.0, 0.35, 0.2]),
    }),
    side: physical || isBlend || isMask || obj.is_edit_target || !rm.closed
      ? THREE.DoubleSide : THREE.FrontSide,
    polygonOffset: obj.is_edit_target,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });

  return { geo, mat };
}
