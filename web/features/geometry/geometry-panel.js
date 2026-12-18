/**
 * Procedural Geometry Graph inspector, exposed parameter controls,
 * attribute/instance inspection, and baking UI.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';
import { appState } from '../../shared/state.js';

let latestPayload = null;
let selectedGraphName = '';
let graphEditorDirty = false;
let pendingCommitTimer = null;

function byId(id) {
  return document.getElementById(id);
}

function getActiveObject(payload) {
  if (!payload?.objects) return null;
  return payload.objects.find((o) => o.is_active) || null;
}

function renderParameterControls(activeObj, graphDef) {
  const container = byId('geo-params-list');
  if (!container) return;
  container.replaceChildren();
  const binding = activeObj?.geometry_graph;
  if (!activeObj || !binding || !graphDef || !Array.isArray(graphDef.parameters) || !graphDef.parameters.length) {
    const empty = document.createElement('div');
    empty.className = 'muted-text';
    empty.textContent = binding ? 'No exposed parameters.' : 'Bind a geometry graph to edit parameters.';
    container.appendChild(empty);
    return;
  }

  for (const param of graphDef.parameters) {
    const current = binding.parameters?.[param.id] ?? param.default;
    const row = document.createElement('label');
    row.className = 'fx-row';
    const labelSpan = document.createElement('span');
    labelSpan.textContent = `${param.label || param.id}${param.units ? ` (${param.units})` : ''}`;
    row.appendChild(labelSpan);

    const scheduleCommit = (nextVal) => {
      if (pendingCommitTimer) clearTimeout(pendingCommitTimer);
      pendingCommitTimer = setTimeout(async () => {
        const res = await callTool(
          'set_geometry_parameters',
          { object: activeObj.name, parameters: { [param.id]: nextVal } },
          { quiet: true }
        );
        const statusEl = byId('geo-status');
        if (statusEl) {
          statusEl.textContent = res?.ok ? `Updated ${param.id}` : res?.error || 'Parameter update failed.';
        }
      }, 120);
    };

    if (typeof param.default === 'boolean') {
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.checked = Boolean(current);
      cb.addEventListener('change', () => scheduleCommit(cb.checked));
      row.appendChild(cb);
    } else if (Array.isArray(param.default)) {
      const inp = document.createElement('input');
      inp.type = 'text';
      inp.value = (Array.isArray(current) ? current : param.default).join(', ');
      inp.addEventListener('change', () => {
        const nums = inp.value.split(',').map((s) => Number(s.trim()));
        if (nums.length === 3 && nums.every(Number.isFinite)) {
          scheduleCommit(nums);
        }
      });
      row.appendChild(inp);
    } else {
      const isInt = Number.isInteger(param.default);
      const inp = document.createElement('input');
      inp.type = 'number';
      inp.step = isInt ? '1' : 'any';
      if (param.min != null) inp.min = String(param.min);
      if (param.max != null) inp.max = String(param.max);
      inp.value = String(current);
      inp.addEventListener('change', () => {
        const num = isInt ? parseInt(inp.value, 10) : parseFloat(inp.value);
        if (Number.isFinite(num)) scheduleCommit(num);
      });
      row.appendChild(inp);
    }
    container.appendChild(row);
  }
}

function syncGeometryPanel(payload) {
  latestPayload = payload;
  const graphs = payload?.geometry_graphs || {};
  const graphNames = Object.keys(graphs).sort();
  const activeObj = getActiveObject(payload);
  const binding = activeObj?.geometry_graph || null;

  const sel = byId('geo-graph-select');
  if (sel) {
    const prev = binding?.graph || selectedGraphName || sel.value;
    sel.replaceChildren(new Option('(None)', ''));
    for (const name of graphNames) {
      sel.appendChild(new Option(name, name));
    }
    if (prev && graphNames.includes(prev)) {
      sel.value = prev;
      selectedGraphName = prev;
    } else {
      sel.value = '';
      selectedGraphName = '';
    }
  }

  const activeGraphDef = selectedGraphName ? graphs[selectedGraphName] : null;
  const jsonInput = byId('geo-graph-json');
  if (jsonInput && !graphEditorDirty) {
    jsonInput.value = activeGraphDef ? JSON.stringify(activeGraphDef, null, 2) : '';
  }

  renderParameterControls(activeObj, binding ? graphs[binding.graph] : null);

  const infoEl = byId('geo-inspect-info');
  if (infoEl) {
    if (!activeObj) {
      infoEl.textContent = '';
    } else if (!binding) {
      infoEl.textContent = 'No geometry graph bound to active object.';
    } else {
      if (activeObj.geometry_graph_error) {
        infoEl.textContent = `Graph error (${binding.graph}): ${activeObj.geometry_graph_error}`;
      } else {
        const instCount = activeObj.generated_instances?.length || 0;
        const roNote = appState.interactionMode === 'edit' ? ' · Generated geometry is read-only in Edit mode.' : '';
        infoEl.textContent = `Bound: ${binding.graph} (${instCount} live instance(s))${roNote}`;
      }
    }
  }

  const bakeMeshBtn = byId('btn-geo-bake-mesh');
  const bakeInstBtn = byId('btn-geo-bake-instances');
  const unbindBtn = byId('btn-geo-unbind');
  if (bakeMeshBtn) bakeMeshBtn.disabled = !binding;
  if (bakeInstBtn) bakeInstBtn.disabled = !binding || !(activeObj?.generated_instances?.length > 0);
  if (unbindBtn) unbindBtn.disabled = !binding;
}

export function initGeometryPanel() {
  on('scene:updated', syncGeometryPanel);

  const sel = byId('geo-graph-select');
  const jsonInput = byId('geo-graph-json');
  const statusEl = byId('geo-status');

  sel?.addEventListener('change', () => {
    selectedGraphName = sel.value;
    graphEditorDirty = false;
    const def = latestPayload?.geometry_graphs?.[selectedGraphName];
    if (jsonInput) jsonInput.value = def ? JSON.stringify(def, null, 2) : '';
  });

  jsonInput?.addEventListener('input', () => {
    graphEditorDirty = true;
  });

  byId('btn-geo-bind')?.addEventListener('click', async () => {
    const activeObj = getActiveObject(latestPayload);
    if (!activeObj) return;
    const graphName = sel?.value;
    if (!graphName) {
      if (statusEl) statusEl.textContent = 'Select a geometry graph to bind.';
      return;
    }
    const res = await callTool('bind_geometry_graph', { object: activeObj.name, graph: graphName });
    if (statusEl) statusEl.textContent = res?.ok ? `Bound '${graphName}' to '${activeObj.name}'.` : res?.error || 'Bind failed.';
  });

  byId('btn-geo-unbind')?.addEventListener('click', async () => {
    const activeObj = getActiveObject(latestPayload);
    if (!activeObj) return;
    const res = await callTool('bind_geometry_graph', { object: activeObj.name, graph: null });
    if (statusEl) statusEl.textContent = res?.ok ? `Unbound geometry graph from '${activeObj.name}'.` : res?.error || 'Unbind failed.';
  });

  byId('btn-geo-apply-json')?.addEventListener('click', async () => {
    const nameInput = byId('geo-graph-name');
    const name = (nameInput?.value || selectedGraphName || '').trim();
    if (!name) {
      if (statusEl) statusEl.textContent = 'Enter a graph name first.';
      return;
    }
    let parsed;
    try {
      parsed = JSON.parse(jsonInput?.value || '{}');
    } catch (err) {
      if (statusEl) statusEl.textContent = `Invalid JSON: ${err.message}`;
      return;
    }
    const res = await callTool('set_geometry_graph', { name, graph: parsed });
    if (res?.ok) {
      graphEditorDirty = false;
      selectedGraphName = name;
      if (statusEl) statusEl.textContent = `Saved graph '${name}' (rev ${res.data?.revision ?? 1}).`;
    } else if (statusEl) {
      statusEl.textContent = res?.error || 'Failed to save geometry graph.';
    }
  });

  byId('btn-geo-inspect')?.addEventListener('click', async () => {
    const activeObj = getActiveObject(latestPayload);
    const args = activeObj?.geometry_graph
      ? { object: activeObj.name }
      : selectedGraphName
        ? { graph: selectedGraphName }
        : null;
    if (!args) return;
    const res = await callTool('inspect_geometry_graph', args, { quiet: true });
    if (res?.ok && statusEl) {
      const d = res.data || {};
      const attrs = [...(d.vertex_attributes || []).map((a) => `v:${a}`), ...(d.face_attributes || []).map((a) => `f:${a}`)];
      statusEl.textContent = `${d.graph} r${d.revision}: ${d.vert_count}v/${d.face_count}f, ${d.instance_count} inst (realized ~${d.estimated_realized_verts}v/${d.estimated_realized_faces}f)${attrs.length ? ` · attrs [${attrs.join(', ')}]` : ''}`;
    } else if (statusEl) {
      statusEl.textContent = res?.error || 'Inspection failed.';
    }
  });

  byId('btn-geo-bake-mesh')?.addEventListener('click', async () => {
    const activeObj = getActiveObject(latestPayload);
    if (!activeObj) return;
    const res = await callTool('bake_geometry_graph', { object: activeObj.name, mode: 'mesh' });
    if (statusEl) statusEl.textContent = res?.ok ? `Baked mesh: ${(res.data?.created || []).join(', ')}` : res?.error || 'Bake failed.';
  });

  byId('btn-geo-bake-instances')?.addEventListener('click', async () => {
    const activeObj = getActiveObject(latestPayload);
    if (!activeObj) return;
    const res = await callTool('bake_geometry_graph', { object: activeObj.name, mode: 'instances' });
    if (statusEl) statusEl.textContent = res?.ok ? `Materialized ${(res.data?.created || []).length} instance(s).` : res?.error || 'Materialize failed.';
  });
}
