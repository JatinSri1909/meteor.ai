/**
 * Application entry point: boots shared services and registers feature modules.
 */

import { connectWS } from './shared/api.js';
import { emit } from './shared/events.js';
import { initShell } from './shared/shell.js';
import { initThemeToggle } from './features/theme/theme.js';
import { initOutliner } from './features/outliner/outliner.js';
import { initInspector } from './features/inspector/inspector.js';
import { initHistory } from './features/history/history.js';
import { initCommands } from './features/commands/commands.js';
import { initRenderPanel } from './features/render-fx/render-panel.js';
import { initTimeline } from './features/timeline/timeline.js';
import { initQuadModal } from './features/quad-view/quad-modal.js';
import { initEngine } from './features/viewport/engine.js';
import { hasHdrEnv } from './features/viewport/lighting.js';
import { rebuildThreeScene } from './features/viewport/scene-sync.js';
import { initInteractions, syncModeAndGizmoUI } from './features/viewport/interactions.js';

function syncScene(payload) {
  rebuildThreeScene(payload, { syncModeAndGizmoUI });
}

initShell();
initThemeToggle();
initEngine({ hasHdrEnv });
initOutliner();
initInspector();
initHistory();
initCommands();
initRenderPanel();
initTimeline();
initQuadModal();
initInteractions({ onShadingChange: syncScene });

connectWS({
  onSceneUpdate: (msg) => {
    syncScene(msg.scene);
    if (msg.tool_log) emit('tool_log:updated', msg.tool_log);
  },
});
