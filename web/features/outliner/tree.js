/**
 * Pure hierarchical outliner tree helpers (shared by UI and Node tests).
 */

export function buildOutlinerTree(objects = []) {
  const byName = new Map();
  const childrenMap = new Map();
  for (const obj of objects) {
    byName.set(obj.name, obj);
    childrenMap.set(obj.name, []);
  }
  const roots = [];
  for (const obj of objects) {
    const parentName = obj.parent;
    if (parentName && parentName !== obj.name && byName.has(parentName)) {
      childrenMap.get(parentName).push(obj);
    } else {
      roots.push(obj);
    }
  }
  return { byName, childrenMap, roots };
}

export function computeAncestorChain(objects = [], name) {
  if (!name) return [];
  const byName = new Map(objects.map((o) => [o.name, o]));
  const chain = [];
  const visited = new Set();
  let curr = byName.get(name)?.parent;
  while (curr && byName.has(curr) && !visited.has(curr)) {
    visited.add(curr);
    chain.push(curr);
    curr = byName.get(curr)?.parent;
  }
  return chain.reverse();
}

export function isDescendantOf(byName, candidate, potentialAncestor) {
  if (!candidate || !potentialAncestor || candidate === potentialAncestor) return false;
  const visited = new Set();
  let curr = byName.get(candidate)?.parent;
  while (curr && !visited.has(curr)) {
    if (curr === potentialAncestor) return true;
    visited.add(curr);
    curr = byName.get(curr)?.parent;
  }
  return false;
}

export function flattenOutlinerTree(
  tree,
  { collapsedGroups = new Set(), filterText = '', selectedSet = new Set(), activeObject = null } = {}
) {
  const query = (filterText || '').trim().toLowerCase();
  const matching = new Set();

  if (query) {
    const visitMatch = (obj, visited) => {
      if (visited.has(obj.name)) return false;
      visited.add(obj.name);
      const selfMatches = obj.name.toLowerCase().includes(query);
      let childMatches = false;
      for (const ch of tree.childrenMap.get(obj.name) || []) {
        if (visitMatch(ch, visited)) childMatches = true;
      }
      if (selfMatches || childMatches) {
        matching.add(obj.name);
        return true;
      }
      return false;
    };
    const visited = new Set();
    for (const root of tree.roots) {
      visitMatch(root, visited);
    }
  }

  const rows = [];
  const visited = new Set();
  const walk = (obj, depth, parentVisible) => {
    if (visited.has(obj.name)) return;
    if (query && !matching.has(obj.name)) return;
    visited.add(obj.name);

    const children = tree.childrenMap.get(obj.name) || [];
    const hasChildren = children.length > 0;
    const isGroup = obj.kind === 'empty' || hasChildren;
    const isCollapsed = !query && collapsedGroups.has(obj.name);
    const effectivelyVisible = parentVisible && obj.visible !== false;
    const isActive = obj.name === activeObject;
    const isSelected = isActive || selectedSet.has(obj.name);

    rows.push({
      obj,
      depth,
      hasChildren,
      isGroup,
      isCollapsed,
      isSelected,
      isActive,
      effectivelyVisible,
    });

    if (!isCollapsed) {
      for (const ch of children) {
        walk(ch, depth + 1, effectivelyVisible);
      }
    }
  };

  for (const root of tree.roots) {
    walk(root, 0, true);
  }
  return rows;
}
