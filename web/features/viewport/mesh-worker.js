import { decodeMeshBatch } from './mesh-cache.js';

self.onmessage = ({ data }) => {
  try {
    const meshes = decodeMeshBatch(data.bytes, data.count);
    const buffers = meshes.map(mesh => mesh.positions.buffer);
    self.postMessage({ meshes }, buffers);
  } catch (error) {
    self.postMessage({ error: error.message });
  }
};
