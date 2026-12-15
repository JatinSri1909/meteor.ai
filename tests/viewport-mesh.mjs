// Run with node --test tests/viewport-mesh.mjs. No bundler or browser required.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const source = await readFile(new URL('../web/features/viewport/mesh-cache.js', import.meta.url));
const { createMeshLoader, decodeMesh } = await import('data:text/javascript;base64,' + source.toString('base64'));

function fixture() {
  const buffer = new ArrayBuffer(85);
  const header = new Uint32Array(buffer, 0, 17);
  header[0] = 0x3154454d;
  header[1] = 1;
  header[2] = 3;
  header[8] = 1;
  header[16] = 1;
  new Float32Array(buffer, 68, 3).set([1, 2, -3]);
  new Uint32Array(buffer, 80, 1)[0] = 123456;
  new Uint8Array(buffer)[84] = 1;
  return buffer;
}

test('MET1 uses aligned views of the response buffer', () => {
  const buffer = fixture();
  const mesh = decodeMesh(buffer);
  assert.equal(mesh.closed, true);
  assert.equal(mesh.positions.buffer, buffer);
  assert.deepEqual([...mesh.positions], [1, 2, -3]);
  assert.equal(mesh.indices[0], 123456);
  assert.equal(mesh.vert_selected[0], 1);
  assert.throws(() => decodeMesh(buffer.slice(0, -1)));
  assert.throws(() => decodeMesh(new ArrayBuffer(68)));
});

test('only fetch changed revisions and discard removed sources', async () => {
  const original = globalThis.fetch;
  const requests = [];
  globalThis.fetch = async url => {
    requests.push(url);
    return { ok: true, arrayBuffer: async () => fixture() };
  };
  try {
    const load = createMeshLoader();
    const update = async rev => {
      const source = { name: 'A / B', mesh_rev: rev };
      await load({ objects: [source, { instance_source: source.name }] });
      return source.render_mesh;
    };
    const [a, b] = await Promise.all([update('1'), update('1')]);
    assert.equal(a, b);
    assert.equal(await update('1'), a);
    assert.deepEqual(requests, ['/api/mesh/A%20%2F%20B/1.bin']);
    const c = await update('2');
    assert.notEqual(a, c);
    await load({ objects: [] });
    assert.notEqual(await update('2'), c);
    assert.equal(requests.length, 3);
  } finally {
    globalThis.fetch = original;
  }
});
