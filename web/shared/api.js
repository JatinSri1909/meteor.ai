import { createProgressiveMeshLoader } from '../features/viewport/mesh-cache.js';
/**
 * HTTP API client and WebSocket live-sync connection.
 */

import {
  getFeedbackSequence,
  getFeedbackState,
  nextFeedbackSequence,
  showToolFeedback,
} from './feedback.js';

export async function callTool(name, args = {}, { quiet = false } = {}) {
  const isPlaybackFrame = name === 'animation_ops' && args.operation === 'set_frame';
  const sequence = isPlaybackFrame || quiet ? null : nextFeedbackSequence();
  if (sequence !== null) {
    showToolFeedback('busy', `Running ${name.replaceAll('_', ' ')}…`);
  }
  let result;
  try {
    const response = await fetch('/api/tool', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name, arguments: args }),
    });
    result = await response.json();
  } catch {
    result = { ok: false, error: 'Could not reach Meteor. Check the connection and try again.' };
  }
  if (sequence !== null && sequence === getFeedbackSequence()) {
    showToolFeedback(
      result.ok ? 'success' : 'error',
      result.ok ? result.text || 'Done' : result.error || 'The tool could not finish.'
    );
  } else if (isPlaybackFrame && !result.ok && getFeedbackState() !== 'busy') {
    showToolFeedback('error', result.error || 'Could not change the frame.');
  }
  return result;
}

export async function fetchRenderPng(args) {
  const response = await fetch('/api/render.png', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(args),
  });
  if (!response.ok) {
    const error = await response.json().catch(() => ({}));
    throw new Error(error.error || `Render request failed (${response.status})`);
  }
  return {
    blob: await response.blob(),
    backend: response.headers.get('X-Meteor-Render-Backend') || 'raster',
    fallback: response.headers.get('X-Meteor-Render-Fallback'),
  };
}

export async function fetchMediaCapabilities() {
  try {
    const res = await fetch('/api/media-capabilities');
    if (!res.ok) return { frames: true, sheet: true, gif: true, mp4: false };
    return await res.json();
  } catch {
    return { frames: true, sheet: true, gif: true, mp4: false };
  }
}

export async function fetchToolSchemas() {
  try {
    const res = await fetch('/api/tools');
    if (!res.ok) return [];
    const tools = await res.json();
    return Array.isArray(tools) ? tools : [];
  } catch {
    return [];
  }
}

export function connectWS({ onSceneUpdate }) {
  const badge = document.getElementById('ws-status');
  const label = badge?.querySelector('.live-text');
  const startBtn = document.getElementById('btn-start-mesh');
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${location.host}/ws?mesh=1`);

  let generation = 0;
  let initialMeshLoad = true;
  const loadMeshes = createProgressiveMeshLoader();
  ws.onopen = () => {
    if (label) label.textContent = 'Live';
    if (badge) badge.className = 'live-badge';
    if (startBtn) startBtn.disabled = false;
  };

  ws.onclose = () => {
    generation++;
    if (label) label.textContent = 'Offline';
    if (badge) badge.className = 'live-badge off';
    if (startBtn) startBtn.disabled = true;
    setTimeout(() => connectWS({ onSceneUpdate }), 1500);
  };

  ws.onmessage = async (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.type === 'scene_update') {
      const current = ++generation;
      const start = performance.now();
      if (initialMeshLoad) performance.mark('meteor-scene-metadata');
      try {
        await loadMeshes(msg.scene, () => {
          if (current === generation) onSceneUpdate(msg, true);
        });
      } catch (error) {
        if (current === generation) ws.close();
        return;
      }
      if (current === generation) {
        const uploaded = performance.now();
        onSceneUpdate(msg);
        if (initialMeshLoad && msg.scene.objects.some(object => object.render_mesh)) {
          initialMeshLoad = false;
          const processed = performance.now();
          performance.measure('meteor-mesh-transfer-and-decode', { start, end: uploaded });
          performance.measure('meteor-final-geometry', { start: uploaded, end: processed });
          performance.measure('meteor-initial-scene', { start, end: processed });
          requestAnimationFrame(() => requestAnimationFrame(() => {
            performance.measure('meteor-first-complete-frame', { start, end: performance.now() });
          }));
        }
      }
    }
  };
}
