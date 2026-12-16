import { on } from '../../shared/events.js';
import { snapViewportToCameraObject } from './camera.js';
import { appState } from '../../shared/state.js';
import { setViewportOverlays, transformControls } from './engine.js';

export function initViewMode(syncScene) {
  const button = document.getElementById('view-mode');
  const label = button.querySelector('span');
  const cameras = document.getElementById('view-camera');
  let cameraKey;
  on('scene:updated', payload => {
    const names = payload.objects.filter(object => object.camera).map(object => object.name);
    const key = JSON.stringify(names);
    if (key === cameraKey) return;
    cameraKey = key;
    cameras.replaceChildren(new Option('Scene cameras', ''), ...names.map(name => new Option(name)));
    cameras.disabled = !names.length;
  });
  cameras.addEventListener('change', () => {
    if (cameras.value) snapViewportToCameraObject(cameras.value);
  });
  document.getElementById('view-fullscreen').addEventListener('click', async () => {
    if (document.fullscreenElement) await document.exitFullscreen();
    else if (document.fullscreenEnabled) await document.documentElement.requestFullscreen();
  });
  function toggle() {
    if (appState.gizmoDragging) return;
    appState.viewMode = !appState.viewMode;
    document.body.classList.toggle('model-view', appState.viewMode);
    label.textContent = appState.viewMode ? 'Exit view' : 'View';
    button.setAttribute('aria-pressed', String(appState.viewMode));
    setViewportOverlays(!appState.viewMode);
    transformControls.enabled = !appState.viewMode;
    if (appState.latestState) syncScene(appState.latestState);
  }
  button.addEventListener('click', toggle);
  window.addEventListener('keydown', event => {
    if (event.target.matches?.('input, select, textarea, [contenteditable]') ||
        document.querySelector('dialog[open]') || event.repeat || event.ctrlKey ||
        event.altKey || event.metaKey) return;
    if (event.key.toLowerCase() === 'v' || (event.key === 'Escape' && appState.viewMode)) toggle();
  });
}
