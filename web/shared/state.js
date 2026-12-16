/**
 * Shared application state and CSS design-token helper.
 */

export const appState = {
  latestState: null,
  interactionMode: 'object', // 'object' | 'edit' | 'sculpt'
  editSelectMode: 'vertex',  // 'vertex' | 'edge' | 'face'
  gizmoMode: 'translate',    // 'translate' | 'rotate' | 'scale' | 'off'
  gizmoDragging: false,
  boxSelectMode: false,
  currentShading: 'solid',
  sceneFilterText: '',
  collapsedGroups: new Set(),
  lastOutlinerSelectionAnchor: null,
  fx: {
    lighting: false,
    shadows: true,
    ao: 0.0,
    bloom: 0.0,
    pixel_size: 0,
    exposure: 1.08,
  },
};

export function colorToken(name) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}
