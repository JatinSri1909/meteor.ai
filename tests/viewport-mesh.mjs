// Run with node --test tests/viewport-mesh.mjs. No bundler or browser required.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const source = await readFile(new URL('../web/features/viewport/mesh-cache.js', import.meta.url));
const { createMeshLoader, createProgressiveMeshLoader, decodeMesh } = await import('data:text/javascript;base64,' + source.toString('base64'));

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

test('progressive loading batches visible meshes and reuses unchanged revisions', async () => {
  const oldFetch = globalThis.fetch;
  const oldRAF = globalThis.requestAnimationFrame;
  const calls = [];
  globalThis.requestAnimationFrame = (callback) => setTimeout(callback, 0);
  globalThis.fetch = async (url, options) => {
    assert.equal(url, '/api/meshes');
    const paths = JSON.parse(options.body);
    calls.push(paths);
    const model = new Uint8Array(fixture());
    const output = new Uint8Array(paths.length * (model.length + 4));
    const view = new DataView(output.buffer);
    paths.forEach((_, i) => {
      const offset = i * (model.length + 4);
      view.setUint32(offset, model.length, true);
      output.set(model, offset + 4);
    });
    return new Response(output);
  };
  try {
    const load = createProgressiveMeshLoader();
    const newScene = () => ({
      objects: [
        ...Array.from({ length: 27 }, (_, i) => ({ name: `Box ${i}`, visible: true, mesh_rev: '1' })),
        { name: 'Unused', visible: false, mesh_rev: '2' },
        { name: 'Source', visible: false, mesh_rev: '3' },
        { name: 'Instance', visible: true, instance_source: 'Source' },
      ],
    });
    const first = newScene();
    await load(first, () => {});
    assert.deepEqual(calls.map(paths => paths.length), [24, 4]);
    assert.ok(first.objects[28].render_mesh);
    assert.equal(first.objects[27].render_mesh, undefined);
    const second = newScene();
    await load(second, () => {});
    assert.equal(calls.length, 2);
    assert.equal(first.objects[28].render_mesh, second.objects[28].render_mesh);
  } finally {
    globalThis.fetch = oldFetch;
    globalThis.requestAnimationFrame = oldRAF;
  }
});

test('hidden_procedural_prototype_is_loaded_by_viewport', async () => {
  const oldFetch = globalThis.fetch;
  const oldRAF = globalThis.requestAnimationFrame;
  const requested = [];
  globalThis.requestAnimationFrame = (callback) => setTimeout(callback, 0);
  globalThis.fetch = async (url, options) => {
    assert.equal(url, '/api/meshes');
    const paths = JSON.parse(options.body);
    requested.push(...paths);
    const model = new Uint8Array(fixture());
    const output = new Uint8Array(paths.length * (model.length + 4));
    const view = new DataView(output.buffer);
    paths.forEach((_, i) => {
      const offset = i * (model.length + 4);
      view.setUint32(offset, model.length, true);
      output.set(model, offset + 4);
    });
    return new Response(output);
  };
  try {
    const load = createProgressiveMeshLoader();
    const scene = {
      objects: [
        { name: 'HiddenTreeProto', visible: false, mesh_rev: '11' },
        { name: 'UnusedHidden', visible: false, mesh_rev: '12' },
        {
          name: 'ProceduralForest',
          visible: true,
          generated_instances: [
            { source: 'HiddenTreeProto', transform: [[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]] },
          ],
        },
      ],
    };
    await load(scene, () => {});
    assert.deepEqual(requested, ['HiddenTreeProto/11.bin']);
    assert.ok(scene.objects[0].render_mesh, 'Hidden procedural prototype must receive decoded render_mesh');
    assert.equal(scene.objects[1].render_mesh, undefined, 'Unreferenced hidden mesh must remain unloaded');
  } finally {
    globalThis.fetch = oldFetch;
    globalThis.requestAnimationFrame = oldRAF;
  }
});
