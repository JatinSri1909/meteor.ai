// MET1 stores scalar counts followed by aligned typed arrays in this order.
const fields = [
  'positions', 'normals', 'uvs', 'masks', 'curvatures', 'source_vert_ids',
  'indices', 'material_indices', 'wire_edges', 'wire_positions', 'vert_positions',
  'vert_masks', 'face_selected', 'wire_selected', 'vert_selected',
];

export function decodeMesh(buffer) {
  const header = new Uint32Array(buffer, 0, 17);
  if (header[0] !== 0x3154454d) throw new Error('Unsupported Meteor mesh');
  const mesh = { closed: Boolean(header[1]) };
  let offset = 68;
  fields.forEach((key, i) => {
    const Type = i >= 12 ? Uint8Array : i >= 5 && i <= 8 ? Uint32Array : Float32Array;
    const array = new Type(buffer, offset, header[i + 2]);
    mesh[key] = array;
    offset += array.byteLength;
  });
  if (offset !== buffer.byteLength) throw new Error('Invalid Meteor mesh length');
  return mesh;
}

// Keep requests local to a connection. A restarted server can reuse revision numbers.
export function createMeshLoader() {
  const pending = new Map();
  return async (scene) => {
    const live = new Set();
    const jobs = [];
    for (const obj of scene.objects) {
      if (!obj.mesh_rev) continue;
      const url = '/api/mesh/' + encodeURIComponent(obj.name) + '/' + obj.mesh_rev + '.bin';
      live.add(url);
      if (!pending.has(url)) {
        const controller = new AbortController();
        const request = fetch(url, { signal: controller.signal }).then(async response => {
          if (!response.ok) throw new Error('Mesh revision unavailable');
          return decodeMesh(await response.arrayBuffer());
        });
        pending.set(url, { request, controller });
      }
      jobs.push(pending.get(url).request.then(mesh => { obj.render_mesh = mesh; }));
    }
    for (const [url, entry] of pending) {
      if (!live.has(url)) {
        entry.controller.abort();
        pending.delete(url);
      }
    }
    await Promise.all(jobs);
  };
}

export function decodeMeshBatch(bytes, count) {
  const view = new DataView(bytes);
  const meshes = [];
  let offset = 0;
  for (let index = 0; index < count; index++) {
    const size = view.getUint32(offset, true);
    offset += 4;
    if (!size || offset + size > bytes.byteLength) throw new Error('Mesh revision unavailable');
    meshes.push(decodeMesh(bytes.slice(offset, offset + size)));
    offset += size;
  }
  if (offset !== bytes.byteLength) throw new Error('Invalid mesh batch length');
  return meshes;
}

function decodeInWorker(worker, bytes, count, signal) {
  if (!worker) return Promise.resolve(decodeMeshBatch(bytes, count));
  return new Promise((resolve, reject) => {
    function finish(callback, value) {
      signal.removeEventListener('abort', abort);
      worker.onmessage = null;
      worker.onerror = null;
      callback(value);
    }
    function abort() { finish(reject, new DOMException('Mesh load cancelled', 'AbortError')); }
    signal.addEventListener('abort', abort, { once: true });
    if (signal.aborted) { abort(); return; }
    worker.onmessage = ({ data }) => data.error ? finish(reject, new Error(data.error)) : finish(resolve, data.meshes);
    worker.onerror = event => finish(reject, new Error(event.message));
    worker.postMessage({ bytes, count }, [bytes]);
  });
}

export function createProgressiveMeshLoader() {
  const cache = new Map();
  let controller;
  return async (scene, publish) => {
    controller?.abort();
    controller = new AbortController();
    const { signal } = controller;
    const live = new Set();
    const work = [];
    const needed = new Set();
    for (const obj of scene.objects) {
      if (!obj.visible) continue;
      if (obj.instance_source) needed.add(obj.instance_source);
      for (const inst of obj.generated_instances || []) {
        if (inst && inst.source) needed.add(inst.source);
      }
    }
    for (const object of scene.objects) {
      if (!object.mesh_rev || !(object.visible || needed.has(object.name))) continue;
      const path = encodeURIComponent(object.name) + '/' + object.mesh_rev + '.bin';
      live.add(path);
      if (cache.has(path)) object.render_mesh = cache.get(path);
      else work.push({ object, path });
    }
    for (const key of cache.keys()) if (!live.has(key)) cache.delete(key);
    let cursor = 0;
    let scheduled = false;
    let presented = false;
    let complete = false;
    const progress = () => {
      if (scheduled || presented || signal.aborted) return;
      scheduled = true;
      requestAnimationFrame(() => {
        scheduled = false;
        if (!signal.aborted && !complete) { presented = true; publish(); }
      });
    };
    async function download() {
      const worker = typeof Worker !== 'undefined' && work.length > 24
        ? new Worker(new URL('./mesh-worker.js', import.meta.url), { type: 'module' }) : null;
      try {
        while (cursor < work.length && !signal.aborted) {
          const batch = work.slice(cursor, cursor + 24);
          cursor += batch.length;
          const response = await fetch('/api/meshes', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(batch.map(item => item.path)),
            signal,
          });
          if (!response.ok) throw new Error('Mesh batch unavailable');
          const bytes = await response.arrayBuffer();
          const meshes = work.length > 24
            ? await decodeInWorker(worker, bytes, batch.length, signal)
            : decodeMeshBatch(bytes, batch.length);
          if (signal.aborted) return;
          batch.forEach(({ object, path }, index) => {
            object.render_mesh = meshes[index];
            cache.set(path, meshes[index]);
          });
          if (work.length > 24) progress();
        }
      } finally {
        worker?.terminate();
      }
    }
    await Promise.all(Array.from({ length: Math.min(4, Math.ceil(work.length / 24)) }, download));
    complete = true;
  };
}
