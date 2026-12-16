/**
 * Scene outliner feature: hierarchical Figma-style tree, multi-select,
 * grouping/ungrouping, drag-and-drop reparenting, inline rename, and visibility toggles.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';
import { appState } from '../../shared/state.js';
import {
  buildOutlinerTree,
  computeAncestorChain,
  flattenOutlinerTree,
  isDescendantOf,
} from './tree.js';

const ICON_CUBE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/><polyline points="3.27 6.96 12 12.01 20.73 6.96"/><line x1="12" y1="22.08" x2="12" y2="12"/></svg>`;
const ICON_GROUP = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>`;
const ICON_LIGHT = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>`;
const ICON_CAMERA = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>`;
const ICON_ARMATURE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M8 8l8 8"/></svg>`;
const ICON_CURVE = `<svg class="outliner-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 18C8 6 16 18 20 6"/><circle cx="4" cy="18" r="1.5"/><circle cx="20" cy="6" r="1.5"/></svg>`;
const ICON_EYE_ON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>`;
const ICON_EYE_OFF = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg>`;
const ICON_CHEVRON = `<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><polyline points="6 9 12 15 18 9"/></svg>`;

function iconForKind(kind, isGroup) {
  if (kind === 'empty' || isGroup) return ICON_GROUP;
  if (kind === 'light') return ICON_LIGHT;
  if (kind === 'camera') return ICON_CAMERA;
  if (kind === 'armature') return ICON_ARMATURE;
  if (kind === 'curve') return ICON_CURVE;
  return ICON_CUBE;
}

const rowHeight = 29;
let lastWindowKey;
let lastSyncedSelectionKey = '';
let renamingObject = null;
let dragNames = null;
let contextMenuEl = null;

function closeContextMenu() {
  if (contextMenuEl) {
    contextMenuEl.remove();
    contextMenuEl = null;
  }
}

function getSelectedSet(payload) {
  const set = new Set(payload?.selected_objects || []);
  if (payload?.active_object) set.add(payload.active_object);
  return set;
}

function scrollActiveIntoView(list, rows, activeObject) {
  if (!activeObject) return;
  const idx = rows.findIndex((r) => r.obj.name === activeObject);
  if (idx < 0) return;
  const scroll = list.closest('.sidebar-body-inner');
  if (!scroll) return;

  const el = list.querySelector(`.outliner-item[data-object="${CSS.escape(activeObject)}"]`);
  if (el) {
    el.scrollIntoView({ block: 'nearest' });
    return;
  }
  const targetTop = idx * rowHeight;
  if (targetTop < scroll.scrollTop || targetTop + rowHeight > scroll.scrollTop + scroll.clientHeight) {
    scroll.scrollTop = Math.max(0, targetTop - scroll.clientHeight * 0.4);
  }
}

function startInlineRename(item, obj) {
  if (renamingObject === obj.name) return;
  renamingObject = obj.name;
  item.draggable = false;
  const nameSpan = item.querySelector('.outliner-name');
  if (!nameSpan) return;

  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'outliner-rename-input';
  input.value = obj.name;
  nameSpan.replaceWith(input);
  input.focus();
  input.select();

  let done = false;
  const finish = async (commit) => {
    if (done) return;
    done = true;
    renamingObject = null;
    const nextName = input.value.trim();
    lastWindowKey = undefined;
    if (commit && nextName && nextName !== obj.name) {
      await callTool('object_ops', {
        operation: 'rename',
        object: obj.name,
        new_name: nextName,
      });
    } else if (appState.latestState) {
      renderOutliner(appState.latestState);
    }
  };

  input.addEventListener('keydown', (e) => {
    e.stopPropagation();
    if (e.key === 'Enter') {
      e.preventDefault();
      finish(true);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      finish(false);
    }
  });
  input.addEventListener('blur', () => finish(true));
  input.addEventListener('click', (e) => e.stopPropagation());
  input.addEventListener('dblclick', (e) => e.stopPropagation());
}

function openContextMenu(x, y, row, payload) {
  closeContextMenu();
  const menu = document.createElement('div');
  menu.className = 'outliner-context-menu';
  menu.setAttribute('role', 'menu');
  menu.addEventListener('pointerdown', (e) => e.stopPropagation());

  const selected = getSelectedSet(payload);
  const targets = selected.has(row.obj.name) ? [...selected] : [row.obj.name];
  const canUngroup = row.hasChildren || row.obj.kind === 'empty';

  const items = [
    {
      label: 'Group',
      kbd: 'Ctrl+G',
      disabled: targets.length < 1,
      run: () => callTool('object_ops', { operation: 'group', objects: targets }),
    },
    {
      label: 'Ungroup',
      kbd: 'Ctrl+Shift+G',
      disabled: !canUngroup,
      run: () => callTool('object_ops', { operation: 'ungroup', object: row.obj.name }),
    },
    { sep: true },
    {
      label: 'Rename',
      kbd: 'F2',
      run: () => {
        const el = document.querySelector(`.outliner-item[data-object="${CSS.escape(row.obj.name)}"]`);
        if (el) startInlineRename(el, row.obj);
      },
    },
    {
      label: 'Duplicate',
      run: () => callTool('object_ops', { operation: 'duplicate', object: row.obj.name }),
    },
    {
      label: 'Delete',
      danger: true,
      run: () =>
        callTool('object_ops', {
          operation: 'delete',
          objects: targets,
          recursive: true,
        }),
    },
  ];

  for (const def of items) {
    if (def.sep) {
      const sep = document.createElement('div');
      sep.className = 'menu-sep';
      menu.append(sep);
      continue;
    }
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'menu-item' + (def.danger ? ' danger' : '');
    btn.disabled = Boolean(def.disabled);
    btn.innerHTML = `<span>${def.label}</span>${def.kbd ? `<kbd class="menu-kbd">${def.kbd}</kbd>` : ''}`;
    btn.addEventListener('click', () => {
      closeContextMenu();
      def.run();
    });
    menu.append(btn);
  }

  document.body.append(menu);
  const rect = menu.getBoundingClientRect();
  menu.style.left = `${Math.min(x, window.innerWidth - rect.width - 8)}px`;
  menu.style.top = `${Math.min(y, window.innerHeight - rect.height - 8)}px`;
  contextMenuEl = menu;
}

function clearDropIndicators(list) {
  list.querySelectorAll('.drop-before, .drop-after, .drop-inside').forEach((el) => {
    el.classList.remove('drop-before', 'drop-after', 'drop-inside');
  });
}

function renderOutliner(payload) {
  const list = document.getElementById('outliner-list');
  if (!list) return;
  if (renamingObject && list.querySelector('.outliner-rename-input')) return;

  const selectionKey = JSON.stringify([payload.active_object, payload.selected_objects || []]);
  const selectionChanged = selectionKey !== lastSyncedSelectionKey;
  if (selectionChanged) {
    lastSyncedSelectionKey = selectionKey;
    const selectedSet = getSelectedSet(payload);
    for (const name of selectedSet) {
      for (const anc of computeAncestorChain(payload.objects, name)) {
        appState.collapsedGroups.delete(anc);
      }
    }
  }

  const focused = document.activeElement?.closest('.outliner-item');
  const focusedName = focused?.dataset.object;
  const focusSelector = document.activeElement?.classList.contains('vis-btn')
    ? '.vis-btn'
    : document.activeElement?.classList.contains('outliner-chevron')
      ? '.outliner-chevron'
      : '.outliner-left';

  const countEl = document.getElementById('scene-object-count');
  if (countEl) {
    const selCount = (payload.selected_objects || []).length;
    countEl.textContent =
      selCount > 1
        ? `${selCount} / ${payload.objects.length.toLocaleString()} selected`
        : `${payload.objects.length.toLocaleString()} objects`;
  }

  const filter = appState.sceneFilterText;
  const selectedSet = getSelectedSet(payload);
  const tree = buildOutlinerTree(payload.objects);
  const rows = flattenOutlinerTree(tree, {
    collapsedGroups: appState.collapsedGroups,
    filterText: filter,
    selectedSet,
    activeObject: payload.active_object,
  });

  const scroll = list.closest('.sidebar-body-inner');
  const virtual = rows.length > 100 && !renamingObject;
  const offset = virtual ? Math.max(0, scroll.getBoundingClientRect().top - list.getBoundingClientRect().top) : 0;
  const first = virtual ? Math.max(0, Math.min(rows.length - 1, Math.floor(offset / rowHeight) - 8)) : 0;
  const end = virtual ? Math.min(rows.length, first + Math.ceil(scroll.clientHeight / rowHeight) + 18) : rows.length;
  const visibleRows = rows.slice(first, end);
  const key = JSON.stringify([
    first,
    end,
    rows.length,
    filter,
    renamingObject,
    visibleRows.map((r) => [
      r.obj.name,
      r.obj.kind,
      r.depth,
      r.hasChildren,
      r.isCollapsed,
      r.isActive,
      r.isSelected,
      r.obj.visible,
      r.effectivelyVisible,
    ]),
  ]);

  if (key === lastWindowKey) {
    if (selectionChanged && payload.active_object) {
      scrollActiveIntoView(list, rows, payload.active_object);
    }
    return;
  }
  lastWindowKey = key;
  list.replaceChildren();
  list.classList.toggle('virtualized', virtual);

  if (rows.length === 0) {
    const message = document.createElement('p');
    message.className = 'list-empty';
    message.textContent = filter ? 'No matching objects.' : 'No objects yet.';
    list.append(message);
    return;
  }

  function spacer(count) {
    const element = document.createElement('div');
    element.style.height = `${count * rowHeight}px`;
    element.setAttribute('aria-hidden', 'true');
    list.append(element);
  }

  if (virtual) spacer(first);

  for (const row of visibleRows) {
    const { obj, depth, hasChildren, isGroup, isCollapsed, isSelected, isActive, effectivelyVisible } = row;
    const item = document.createElement('div');
    item.className =
      'outliner-item' +
      (isActive ? ' active' : '') +
      (isSelected ? ' selected' : '') +
      (!effectivelyVisible ? ' is-hidden-inherited' : '');
    item.dataset.object = obj.name;
    item.style.setProperty('--depth', String(depth));
    item.draggable = renamingObject !== obj.name;

    const showChevron = hasChildren || obj.kind === 'empty';
    item.innerHTML = `
      <div class="outliner-row-indent">
        ${
          showChevron
            ? `<button type="button" class="outliner-chevron ${isCollapsed ? 'is-collapsed' : ''}" aria-label="${isCollapsed ? 'Expand' : 'Collapse'} ${obj.name}">${ICON_CHEVRON}</button>`
            : `<span class="outliner-chevron-spacer" aria-hidden="true"></span>`
        }
        <button type="button" class="outliner-left">
          ${iconForKind(obj.kind, hasChildren)}
          <span class="outliner-name"></span>
        </button>
      </div>
      <div class="outliner-actions">
        <button type="button" class="vis-btn ${obj.visible ? '' : 'is-hidden'}">
          ${obj.visible ? ICON_EYE_ON : ICON_EYE_OFF}
        </button>
      </div>
    `;
    item.querySelector('.outliner-name').textContent = obj.name;

    const chevron = item.querySelector('.outliner-chevron');
    chevron?.addEventListener('click', (e) => {
      e.stopPropagation();
      if (appState.collapsedGroups.has(obj.name)) {
        appState.collapsedGroups.delete(obj.name);
      } else {
        appState.collapsedGroups.add(obj.name);
      }
      lastWindowKey = undefined;
      renderOutliner(appState.latestState || payload);
    });

    const selectBtn = item.querySelector('.outliner-left');
    selectBtn.setAttribute('aria-current', isActive ? 'true' : 'false');
    selectBtn.title = `${obj.name} (${isGroup && obj.kind === 'empty' ? 'group' : obj.kind.replaceAll('_', ' ')})`;
    selectBtn.addEventListener('click', (e) => {
      closeContextMenu();
      if (e.shiftKey && appState.lastOutlinerSelectionAnchor) {
        const names = rows.map((r) => r.obj.name);
        const a = names.indexOf(appState.lastOutlinerSelectionAnchor);
        const b = names.indexOf(obj.name);
        if (a >= 0 && b >= 0) {
          const [lo, hi] = a <= b ? [a, b] : [b, a];
          const range = names.slice(lo, hi + 1);
          callTool('object_ops', {
            operation: 'select',
            objects: range,
            active: obj.name,
            action: 'set',
          });
          return;
        }
      }
      appState.lastOutlinerSelectionAnchor = obj.name;
      if (e.ctrlKey || e.metaKey) {
        callTool('object_ops', {
          operation: 'select',
          object: obj.name,
          action: 'toggle',
        });
      } else {
        callTool('object_ops', {
          operation: 'select',
          object: obj.name,
          action: 'set',
        });
      }
    });

    selectBtn.addEventListener('dblclick', (e) => {
      e.stopPropagation();
      startInlineRename(item, obj);
    });

    item.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      openContextMenu(e.clientX, e.clientY, row, payload);
    });

    const visBtn = item.querySelector('.vis-btn');
    visBtn.title = `${obj.visible ? 'Hide' : 'Show'} ${obj.name}`;
    visBtn.setAttribute('aria-label', visBtn.title);
    visBtn.addEventListener('click', (e) => {
      e.stopPropagation();
      callTool('object_transform', { object: obj.name, visible: !obj.visible });
    });

    // Drag & Drop reparenting / reordering
    item.addEventListener('dragstart', (e) => {
      if (renamingObject === obj.name) {
        e.preventDefault();
        return;
      }
      const sel = getSelectedSet(payload);
      dragNames = sel.has(obj.name) ? [...sel] : [obj.name];
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', obj.name);
      item.classList.add('is-dragging');
    });

    item.addEventListener('dragend', () => {
      dragNames = null;
      item.classList.remove('is-dragging');
      clearDropIndicators(list);
    });

    item.addEventListener('dragover', (e) => {
      if (!dragNames || dragNames.includes(obj.name)) return;
      if (dragNames.some((d) => isDescendantOf(tree.byName, obj.name, d))) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = 'move';
      const rect = item.getBoundingClientRect();
      const rel = (e.clientY - rect.top) / Math.max(rect.height, 1);
      clearDropIndicators(list);
      if (rel < 0.25) {
        item.classList.add('drop-before');
      } else if (rel > 0.75) {
        item.classList.add('drop-after');
      } else {
        item.classList.add('drop-inside');
      }
    });

    item.addEventListener('drop', (e) => {
      if (!dragNames || dragNames.includes(obj.name)) return;
      if (dragNames.some((d) => isDescendantOf(tree.byName, obj.name, d))) return;
      e.preventDefault();
      e.stopPropagation();
      const rect = item.getBoundingClientRect();
      const rel = (e.clientY - rect.top) / Math.max(rect.height, 1);
      clearDropIndicators(list);

      const moved = [...dragNames];
      dragNames = null;
      if (rel < 0.25) {
        callTool('object_ops', {
          operation: 'reorder',
          objects: moved,
          parent: obj.parent ?? null,
          before: obj.name,
          keep_transform: true,
        });
      } else if (rel > 0.75) {
        const siblings = obj.parent ? tree.childrenMap.get(obj.parent) || [] : tree.roots;
        const idx = siblings.findIndex((s) => s.name === obj.name);
        const afterSibling = idx >= 0 && idx + 1 < siblings.length ? siblings[idx + 1].name : null;
        callTool('object_ops', {
          operation: 'reorder',
          objects: moved,
          parent: obj.parent ?? null,
          before: afterSibling,
          keep_transform: true,
        });
      } else {
        appState.collapsedGroups.delete(obj.name);
        callTool('object_ops', {
          operation: 'reorder',
          objects: moved,
          parent: obj.name,
          before: null,
          keep_transform: true,
        });
      }
    });

    list.append(item);
    if (obj.name === focusedName) item.querySelector(focusSelector)?.focus({ preventScroll: true });
  }

  if (virtual) spacer(rows.length - end);
  if (selectionChanged && payload.active_object) {
    scrollActiveIntoView(list, rows, payload.active_object);
  }
}

export function initOutliner() {
  on('scene:updated', renderOutliner);
  const list = document.getElementById('outliner-list');
  const scroll = list.closest('.sidebar-body-inner');
  const refresh = () => {
    if (appState.latestState) renderOutliner(appState.latestState);
  };
  scroll.addEventListener('scroll', refresh, { passive: true });
  new ResizeObserver(refresh).observe(scroll);

  document.getElementById('scene-filter')?.addEventListener('input', (e) => {
    scroll.scrollTop = 0;
    appState.sceneFilterText = e.target.value.trim().toLowerCase();
    if (appState.latestState) renderOutliner(appState.latestState);
  });

  // Drop on empty list area moves dragged items to root level
  scroll.addEventListener('dragover', (e) => {
    if (!dragNames || e.target.closest('.outliner-item')) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'move';
    clearDropIndicators(list);
  });
  scroll.addEventListener('drop', (e) => {
    if (!dragNames || e.target.closest('.outliner-item')) return;
    e.preventDefault();
    const moved = [...dragNames];
    dragNames = null;
    clearDropIndicators(list);
    callTool('object_ops', {
      operation: 'reorder',
      objects: moved,
      parent: null,
      before: null,
      keep_transform: true,
    });
  });

  window.addEventListener('keydown', (e) => {
    if (e.key === 'F2') {
      const focusedItem = document.activeElement?.closest('.outliner-item');
      const targetName = focusedItem?.dataset.object || appState.latestState?.active_object;
      const obj = appState.latestState?.objects?.find((o) => o.name === targetName);
      const item = targetName
        ? list.querySelector(`.outliner-item[data-object="${CSS.escape(targetName)}"]`)
        : null;
      if (item && obj) {
        e.preventDefault();
        startInlineRename(item, obj);
      }
    } else if (e.key === 'Escape') {
      closeContextMenu();
    }
  });

  document.addEventListener('pointerdown', (e) => {
    if (contextMenuEl && !contextMenuEl.contains(e.target)) {
      closeContextMenu();
    }
  });
}
