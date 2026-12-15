/**
 * Lightweight pub/sub event bus for decoupled feature communication.
 */

const listeners = new Map();

export function on(event, handler) {
  let set = listeners.get(event);
  if (!set) {
    set = new Set();
    listeners.set(event, set);
  }
  set.add(handler);
  return () => set.delete(handler);
}

export function emit(event, detail) {
  const set = listeners.get(event);
  if (!set) return;
  for (const handler of set) {
    handler(detail);
  }
}
