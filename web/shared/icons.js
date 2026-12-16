const paths = {
  group: '<rect x="3" y="3" width="18" height="18" rx="2"/><rect x="6.5" y="6.5" width="5" height="5" rx=".5"/><rect x="12.5" y="12.5" width="5" height="5" rx=".5"/>',
  ungroup: '<path d="M3 8V3h5m8 0h5v5m0 8v5h-5m-8 0H3v-5"/><rect x="6.5" y="6.5" width="5" height="5" rx=".5"/><rect x="12.5" y="12.5" width="5" height="5" rx=".5"/>',
  rename: '<path d="m4 16 11-11 4 4L8 20H4zM13 7l4 4"/>',
  duplicate: '<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 4H6a2 2 0 0 0-2 2v10"/>',
  delete: '<path d="M3 6h18M9 6V3h6v3M6 6l1 14h10l1-14M10 10v6m4-6v6"/>',
  select: '<path d="M4 3l7 17 2.5-7.5L21 10z"/>',
  transform: '<path d="M12 2v20M2 12h20M9 5l3-3 3 3m-6 14 3 3 3-3M5 9l-3 3 3 3m14-6 3 3-3 3"/>',
  undo: '<path d="M9 5l-5 5 5 5m-5-5h10a6 6 0 0 1 6 6v2"/>',
  redo: '<path d="m15 5 5 5-5 5m5-5H10a6 6 0 0 0-6 6v2"/>',
  sculpt: '<path d="m10 13 8-9a2 2 0 0 1 3 3l-9 8m-2-2a4 4 0 0 0-5 3c0 2-1 3-2 4 3 1 7 1 9-2a4 4 0 0 0 0-3z"/>',
  remesh: '<path d="M3 4h18v16H3zM3 12h18M9 4v16m6-16v16"/>',
  camera: '<path d="M4 7h4l2-3h4l2 3h4a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2z"/><circle cx="12" cy="13" r="3"/>',
  light: '<path d="M9 18v-2a6 6 0 1 1 6 0v2zM9 21h6M3 10H1m22 0h-2M5 4 3 2m16 2 2-2"/>',
  material: '<path d="m11 18 9-3V9l-9 3m0-3 5-3-3-4-4 3"/><rect x="4" y="4" width="7" height="17" rx="1.5"/><path d="M4 10h7m-7 5h7"/><circle cx="7.5" cy="18" r=".75" fill="currentColor" stroke="none"/>',
  animation: '<path d="m12 4 8 8-8 8-8-8zM2 12h2m16 0h2"/>',
  text: '<path d="M4 7V4h16v3M12 4v16m-4 0h8"/>',
  instance: '<path d="m8 3 5 5-5 5-5-5zM16 11l5 5-5 5-5-5zm-5 0 2 2"/>',
};

const primitivePaths = {
  cube: '<path d="m12 3 8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9"/>',
  uv_sphere: '<circle cx="12" cy="12" r="9"/><ellipse cx="12" cy="12" rx="4" ry="9"/><path d="M3 12h18"/>',
  icosphere: '<path d="m12 2 9 5v10l-9 5-9-5V7zM12 2 7 8l-4 9 9-2 9 2-4-9-5-6zM7 8h10m-10 0 5 7 5-7m-5 7v7"/>',
  cylinder: '<ellipse cx="12" cy="5.5" rx="7" ry="3"/><path d="M5 5.5v13c0 1.7 3.1 3 7 3s7-1.3 7-3v-13"/>',
  cone: '<ellipse cx="12" cy="18.5" rx="8" ry="3"/><path d="M4.6 17.4 12 3l7.4 14.4"/>',
  torus: '<ellipse cx="12" cy="12" rx="10" ry="8"/><ellipse cx="12" cy="12" rx="4.5" ry="3"/>',
  plane: '<path d="M7 6h14l-4 12H3z"/>',
  grid: '<path d="M3 3h18v18H3zM9 3v18m6-18v18M3 9h18M3 15h18"/>',
  circle: '<ellipse cx="12" cy="12" rx="9" ry="6"/>',
};
const meshPath = '<path d="m12 3 10 17H2zM7 11.5h10M7 11.5 12 20l5-8.5"/>';

function svg(path, className) {
  return `<svg class="${className}" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${path}</svg>`;
}

export function icon(name, className = '') {
  return svg(paths[name], className);
}

export function primitiveIcon(kind, className = '') {
  return svg(Object.hasOwn(primitivePaths, kind) ? primitivePaths[kind] : meshPath, className);
}
