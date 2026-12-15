/**
 * Software quad-view render modal feature.
 */

import { appState } from '../../shared/state.js';

export function initQuadModal() {
  const quadButton = document.getElementById('btn-quad-snap');
  const quadDialog = document.getElementById('quad-modal');
  const closeQuadButton = document.getElementById('btn-close-modal');
  if (!quadButton || !quadDialog || !closeQuadButton) return;

  function closeQuadView() {
    quadDialog.classList.add('hidden');
    quadButton.focus();
  }

  quadButton.addEventListener('click', () => {
    document.getElementById('quad-img').src =
      `/api/render.png?view=quad&shading=${appState.currentShading}&t=${Date.now()}`;
    quadDialog.classList.remove('hidden');
    closeQuadButton.focus();
  });

  closeQuadButton.addEventListener('click', closeQuadView);
  quadDialog.addEventListener('click', (event) => {
    if (event.target === quadDialog) closeQuadView();
  });
  quadDialog.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeQuadView();
    if (event.key === 'Tab') event.preventDefault();
  });
}
