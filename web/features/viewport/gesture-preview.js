import { decodeMesh } from './mesh-cache.js';
import { appState } from '../../shared/state.js';
import { previewGeometry } from './scene-sync.js';

export function geometryGesture(payload, name, tool, sync) {
  let latest;
  let timer;
  let pending = false;
  let done = false;
  let request;
  function schedule() {
    if (done || timer || pending || !latest) return;
    timer = setTimeout(send, 45);
  }
  async function send() {
    timer = null;
    const args = latest;
    latest = null;
    pending = true;
    request = new AbortController();
    try {
      const response = await fetch('/api/preview', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: tool, arguments: args }),
        signal: request.signal,
      });
      if (!response.ok) return;
      const mesh = decodeMesh(await response.arrayBuffer());
      if (!done && appState.latestState === payload) previewGeometry(payload, name, mesh, sync);
    } catch { /* The final modeling call reports authoritative errors. */ }
    finally {
      pending = false;
      schedule();
    }
  }
  return {
    update(args) { latest = args; schedule(); },
    stop() {
      done = true;
      clearTimeout(timer);
      request?.abort();
      if (appState.latestState) previewGeometry(appState.latestState, name, null, sync);
      return appState.latestState === payload;
    },
  };
}
