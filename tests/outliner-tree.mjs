// Run with: node --test tests/outliner-tree.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const treeSource = await readFile(new URL('../web/features/outliner/tree.js', import.meta.url));
const logicSource = await readFile(new URL('../web/features/viewport/selection-logic.js', import.meta.url));
const {
  buildOutlinerTree,
  computeAncestorChain,
  flattenOutlinerTree,
  isDescendantOf,
} = await import('data:text/javascript;base64,' + treeSource.toString('base64'));
const {
  createSelectionTracker,
  resolveViewportPickTarget,
} = await import('data:text/javascript;base64,' + logicSource.toString('base64'));

const sampleObjects = [
  { name: 'OuterGroup', kind: 'empty', parent: null, visible: true },
  { name: 'InnerGroup', kind: 'empty', parent: 'OuterGroup', visible: true },
  { name: 'Cube', kind: 'mesh', parent: 'InnerGroup', visible: true },
  { name: 'Sphere', kind: 'mesh', parent: 'OuterGroup', visible: false },
  { name: 'SoloLight', kind: 'light', parent: null, visible: true },
];

test('buildOutlinerTree and flattenOutlinerTree respect collapse, visibility, and search filter', () => {
  const tree = buildOutlinerTree(sampleObjects);
  assert.deepEqual(tree.roots.map((o) => o.name), ['OuterGroup', 'SoloLight']);

  const expanded = flattenOutlinerTree(tree, {
    collapsedGroups: new Set(),
    selectedSet: new Set(['Cube']),
    activeObject: 'Cube',
  });
  assert.deepEqual(
    expanded.map((r) => [r.obj.name, r.depth, r.isSelected, r.isActive, r.effectivelyVisible]),
    [
      ['OuterGroup', 0, false, false, true],
      ['InnerGroup', 1, false, false, true],
      ['Cube', 2, true, true, true],
      ['Sphere', 1, false, false, false],
      ['SoloLight', 0, false, false, true],
    ]
  );

  // Collapsing OuterGroup hides descendants
  const collapsed = flattenOutlinerTree(tree, {
    collapsedGroups: new Set(['OuterGroup']),
  });
  assert.deepEqual(collapsed.map((r) => r.obj.name), ['OuterGroup', 'SoloLight']);

  // Search filter auto-expands matching branches
  const filtered = flattenOutlinerTree(tree, {
    collapsedGroups: new Set(['OuterGroup', 'InnerGroup']),
    filterText: 'cub',
  });
  assert.deepEqual(filtered.map((r) => r.obj.name), ['OuterGroup', 'InnerGroup', 'Cube']);

  assert.deepEqual(computeAncestorChain(sampleObjects, 'Cube'), ['OuterGroup', 'InnerGroup']);
  assert.equal(isDescendantOf(tree.byName, 'Cube', 'OuterGroup'), true);
  assert.equal(isDescendantOf(tree.byName, 'OuterGroup', 'Cube'), false);
});

test('resolveViewportPickTarget implements Figma group-first picking and level-by-level drill-down', () => {
  // Unselected -> single-click Cube picks OuterGroup
  assert.equal(
    resolveViewportPickTarget('Cube', { objects: sampleObjects, active_object: null }, { drill: false }),
    'OuterGroup'
  );

  // OuterGroup selected -> single-click Cube keeps OuterGroup; double-click drills to InnerGroup
  assert.equal(
    resolveViewportPickTarget('Cube', { objects: sampleObjects, active_object: 'OuterGroup' }, { drill: false }),
    'OuterGroup'
  );
  assert.equal(
    resolveViewportPickTarget('Cube', { objects: sampleObjects, active_object: 'OuterGroup' }, { drill: true }),
    'InnerGroup'
  );

  // InnerGroup selected -> double-click drills to Cube
  assert.equal(
    resolveViewportPickTarget('Cube', { objects: sampleObjects, active_object: 'InnerGroup' }, { drill: true }),
    'Cube'
  );

  // Sibling Sphere inside OuterGroup selected -> single-click Cube selects InnerGroup (direct child of OuterGroup)
  assert.equal(
    resolveViewportPickTarget('Cube', { objects: sampleObjects, active_object: 'Sphere' }, { drill: false }),
    'InnerGroup'
  );

  // Ungrouped object picks itself directly
  assert.equal(
    resolveViewportPickTarget('SoloLight', { objects: sampleObjects, active_object: 'Cube' }, { drill: false }),
    'SoloLight'
  );
});

test('createSelectionTracker reconciles WS-before-HTTP, HTTP-before-WS, and failed responses', () => {
  const base = { objects: sampleObjects, active_object: null, selected_objects: [] };

  // 1. WS confirmation arrives BEFORE HTTP response settles
  {
    const tracker = createSelectionTracker();
    const seq1 = tracker.begin('OuterGroup', ['OuterGroup']);
    assert.equal(tracker.effectiveState(base).active_object, 'OuterGroup');

    // WS sync arrives first
    const wsPayload = { ...base, active_object: 'OuterGroup', selected_objects: ['OuterGroup'] };
    tracker.onSceneSync(wsPayload);
    assert.ok(tracker.getPending()?.wsSynced);

    // Double-click arrives before HTTP settles, drilling into InnerGroup
    const target2 = resolveViewportPickTarget('Cube', tracker.effectiveState(wsPayload), { drill: true });
    assert.equal(target2, 'InnerGroup');
    const seq2 = tracker.begin('InnerGroup', ['InnerGroup']);

    // Stale seq1 HTTP settles -> must NOT clear seq2 pending state
    assert.equal(tracker.onHttpResult(seq1, true), false);
    assert.equal(tracker.getPending()?.active_object, 'InnerGroup');

    // seq2 WS + HTTP settle -> clears pending cleanly
    tracker.onSceneSync({ ...base, active_object: 'InnerGroup', selected_objects: ['InnerGroup'] });
    assert.equal(tracker.onHttpResult(seq2, true), false);
    assert.equal(tracker.getPending(), null);
  }

  // 2. HTTP settles BEFORE WS confirmation arrives
  {
    const tracker = createSelectionTracker();
    const seq1 = tracker.begin('OuterGroup', ['OuterGroup']);
    assert.equal(tracker.onHttpResult(seq1, true), false);
    // Pending must remain until WS confirms!
    assert.equal(tracker.effectiveState(base).active_object, 'OuterGroup');
    tracker.onSceneSync({ ...base, active_object: 'OuterGroup', selected_objects: ['OuterGroup'] });
    assert.equal(tracker.getPending(), null);
  }

  // 3. HTTP failure clears pending state immediately
  {
    const tracker = createSelectionTracker();
    const seq1 = tracker.begin('OuterGroup', ['OuterGroup']);
    assert.equal(tracker.onHttpResult(seq1, false), true);
    assert.equal(tracker.getPending(), null);
    assert.equal(tracker.effectiveState(base).active_object, null);
  }

  // 4. Secondary toggle & HTTP tool-result reconciliation
  {
    const tracker = createSelectionTracker();
    const seq = tracker.begin('A', ['A', 'C']);
    assert.equal(
      tracker.onHttpResult(seq, true, { active_object: 'A', selected_objects: ['C', 'A'] }, {
        ...base,
        active_object: 'A',
        selected_objects: ['A', 'C'],
      }),
      false
    );
    assert.equal(tracker.getPending(), null);
  }
});
