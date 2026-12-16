/**
 * Pure viewport selection logic: Figma-style group-first picking, double-click drill-down,
 * and optimistic selection state reconciliation across WebSocket and HTTP arrival orders.
 */

export function resolveViewportPickTarget(hitName, payload, { drill = false } = {}) {
  if (!hitName || !payload?.objects?.length) return hitName;
  const byName = new Map(payload.objects.map((o) => [o.name, o]));
  if (!byName.has(hitName)) return hitName;

  const chain = [];
  const visited = new Set();
  let curr = hitName;
  while (curr && byName.has(curr) && !visited.has(curr)) {
    visited.add(curr);
    chain.push(curr);
    curr = byName.get(curr)?.parent;
  }
  chain.reverse();

  const active = payload.active_object;
  if (!active || !byName.has(active)) {
    return chain[0];
  }

  const activeIdx = chain.indexOf(active);
  if (activeIdx >= 0) {
    if (!drill) return active;
    return chain[Math.min(activeIdx + 1, chain.length - 1)];
  }

  const activeParent = byName.get(active)?.parent;
  if (activeParent) {
    const scopeIdx = chain.indexOf(activeParent);
    if (scopeIdx >= 0) {
      const step = drill ? 2 : 1;
      return chain[Math.min(scopeIdx + step, chain.length - 1)];
    }
  }

  return chain[0];
}

function sameSelection(a, b) {
  if ((a.active_object ?? null) !== (b.active_object ?? null)) return false;
  const sa = new Set(a.selected_objects || []);
  const sb = new Set(b.selected_objects || []);
  if (sa.size !== sb.size) return false;
  for (const item of sa) {
    if (!sb.has(item)) return false;
  }
  return true;
}

export function createSelectionTracker() {
  let seq = 0;
  let pending = null;

  return {
    effectiveState(latestState) {
      if (!pending || !latestState) return latestState;
      return {
        ...latestState,
        active_object: pending.active_object,
        selected_objects: pending.selected_objects,
      };
    },

    begin(activeObject, selectedObjects = activeObject ? [activeObject] : []) {
      const mySeq = ++seq;
      pending = {
        seq: mySeq,
        active_object: activeObject ?? null,
        selected_objects: [...selectedObjects],
        wsSynced: false,
        httpSettled: false,
      };
      return mySeq;
    },

    onSceneSync(payload) {
      if (!pending || !payload) return;
      if (sameSelection(pending, payload)) {
        pending.wsSynced = true;
        if (pending.httpSettled) {
          pending = null;
        }
      }
    },

    onHttpResult(mySeq, ok, data = null, latestState = null) {
      if (!pending || pending.seq !== mySeq) return false;
      if (!ok) {
        pending = null;
        return true;
      }
      if (data && data.active_object !== undefined) {
        pending.active_object = data.active_object ?? null;
        if (Array.isArray(data.selected_objects)) {
          pending.selected_objects = [...data.selected_objects];
        }
        if (latestState && sameSelection(pending, latestState)) {
          pending.wsSynced = true;
        }
      }
      pending.httpSettled = true;
      if (pending.wsSynced) {
        pending = null;
      }
      return false;
    },

    getPending() {
      return pending ? { ...pending } : null;
    },

    reset() {
      pending = null;
    },
  };
}
