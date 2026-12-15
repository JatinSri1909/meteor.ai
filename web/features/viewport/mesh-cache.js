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
