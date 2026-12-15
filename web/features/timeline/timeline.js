/**
 * Animation timeline feature: sync, scrubbing, and playback loop.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';

const animState = {
  current_frame: 0,
  frame_start: 0,
  frame_end: 120,
  fps: 24,
  playing: false,
  timer: null,
  inFlight: false,
};

function syncTimelineBar(payload) {
  const anim = payload.animation || {};
  animState.current_frame = anim.current_frame ?? 0;
  animState.frame_start = anim.frame_start ?? 0;
  animState.frame_end = anim.frame_end ?? 120;
  animState.fps = anim.fps ?? 24;

  const slider = document.getElementById('anim-frame-slider');
  const readout = document.getElementById('anim-frame-readout');
  const fpsBadge = document.getElementById('anim-fps-badge');
  if (slider) {
    slider.min = String(animState.frame_start);
    slider.max = String(animState.frame_end);
    slider.value = String(animState.current_frame);
  }
  if (readout) {
    readout.textContent = `Frame ${Math.round(animState.current_frame)} / ${Math.round(animState.frame_end)}`;
  }
  if (fpsBadge) {
    fpsBadge.textContent = `${Math.round(animState.fps)} fps`;
  }
}

export function initTimeline() {
  on('scene:updated', syncTimelineBar);

  const animPlayBtn = document.getElementById('anim-play-btn');
  const animSlider = document.getElementById('anim-frame-slider');

  function stopPlayback() {
    animState.playing = false;
    if (animState.timer) {
      clearInterval(animState.timer);
      animState.timer = null;
    }
    if (animPlayBtn) {
      animPlayBtn.textContent = '▶';
      animPlayBtn.setAttribute('aria-label', 'Play animation');
      animPlayBtn.classList.remove('playing');
    }
  }

  animPlayBtn?.addEventListener('click', () => {
    if (animState.playing) {
      stopPlayback();
      return;
    }
    animState.playing = true;
    animPlayBtn.textContent = '❚❚';
    animPlayBtn.setAttribute('aria-label', 'Pause animation');
    animPlayBtn.classList.add('playing');
    const stepMs = Math.max(40, Math.round(1000 / Math.max(1, animState.fps || 24)));
    animState.timer = setInterval(async () => {
      if (animState.inFlight) return;
      animState.inFlight = true;
      try {
        let next = Math.round(animState.current_frame) + 1;
        if (next > animState.frame_end) next = animState.frame_start;
        animState.current_frame = next;
        await callTool('animation_ops', { operation: 'set_frame', frame: next });
      } finally {
        animState.inFlight = false;
      }
    }, stepMs);
  });

  if (animSlider) {
    animSlider.addEventListener('input', () => {
      const f = parseFloat(animSlider.value) || 0;
      const readout = document.getElementById('anim-frame-readout');
      if (readout) readout.textContent = `Frame ${Math.round(f)} / ${Math.round(animState.frame_end)}`;
    });
    animSlider.addEventListener('change', () => {
      stopPlayback();
      const f = parseFloat(animSlider.value) || 0;
      callTool('animation_ops', { operation: 'set_frame', frame: f });
    });
  }
}
