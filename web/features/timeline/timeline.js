/**
 * Animation timeline feature: sync, scrubbing, and playback loop.
 */

import { callTool } from '../../shared/api.js';
import { on } from '../../shared/events.js';

let clips = [];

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
  document.getElementById('timeline-bar').dataset.static = String(!anim.tracks?.length);
  animState.current_frame = anim.current_frame ?? 0;
  animState.frame_start = anim.frame_start ?? 0;
  animState.frame_end = anim.frame_end ?? 120;
  animState.fps = anim.fps ?? 24;
  const selector = document.getElementById('anim-clip');
  if (JSON.stringify(clips) !== JSON.stringify(anim.clips || [])) {
    clips = anim.clips || [];
    selector.replaceChildren(new Option('Full timeline', ''), ...clips.map((clip, index) => new Option(clip.name, String(index))));
    if (clips.length) selector.value = '0';
  }
  selector.hidden = !clips.length;
  const clip = selector.value === '' ? null : clips[Number(selector.value)];
  if (clip) {
    animState.frame_start = clip.start;
    animState.frame_end = clip.end;
  }

  const slider = document.getElementById('anim-frame-slider');
  const readout = document.getElementById('anim-frame-readout');
  const fpsBadge = document.getElementById('anim-fps-badge');
  if (slider && !slider.matches(':active')) {
    slider.min = String(animState.frame_start);
    slider.max = String(animState.frame_end);
    slider.value = String(animState.current_frame);
    const span = Math.max(1, animState.frame_end - animState.frame_start);
    const pct = Math.max(0, Math.min(100, ((animState.current_frame - animState.frame_start) / span) * 100));
    slider.style.setProperty('--progress', `${pct}%`);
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
  const clipSelector = document.getElementById('anim-clip');
  const speed = document.getElementById('anim-speed');
  const animLoop = document.getElementById('anim-loop');

  function stopPlayback() {
    animState.playing = false;
    if (animState.timer) {
      clearInterval(animState.timer);
      animState.timer = null;
    }
    if (animPlayBtn) {
      animPlayBtn.setAttribute('aria-label', 'Play animation');
      animPlayBtn.title = 'Play animation';
      animPlayBtn.classList.remove('playing');
    }
  }

  clipSelector.addEventListener('change', () => {
    stopPlayback();
    const clip = clips[Number(clipSelector.value)];
    if (clipSelector.value !== '' && clip) callTool('animation_ops', { operation: 'set_frame', frame: clip.start });
  });
  speed.addEventListener('change', stopPlayback);
  animPlayBtn?.addEventListener('click', () => {
    if (animState.playing) {
      stopPlayback();
      return;
    }
    animState.playing = true;
    animPlayBtn.setAttribute('aria-label', 'Pause animation');
    animPlayBtn.title = 'Pause animation';
    animPlayBtn.classList.add('playing');
    const started = performance.now();
    const current = animState.current_frame;
    const initial = current < animState.frame_start || current >= animState.frame_end
      ? animState.frame_start : current;
    const rate = Number(speed.value);
    const stepMs = Math.max(40, Math.round(1000 / Math.max(1, animState.fps || 24)));
    animState.timer = setInterval(async () => {
      if (animState.inFlight) return;
      animState.inFlight = true;
      try {
        const frames = (performance.now() - started) * animState.fps * rate / 1000;
        const length = Math.max(1, animState.frame_end - animState.frame_start);
        const next = animLoop.checked
          ? animState.frame_start + (initial - animState.frame_start + frames) % length
          : Math.min(animState.frame_end, initial + frames);
        if (!animLoop.checked && next === animState.frame_end) stopPlayback();
        if (next === animState.current_frame) return;
        animState.current_frame = next;
        await callTool('animation_ops', { operation: 'set_frame', frame: next });
      } finally {
        animState.inFlight = false;
      }
    }, stepMs);
  });

  if (animSlider) {
    let scrubTimer;
    let scrubInFlight = false;
    let requested;
    async function drainScrub() {
      scrubTimer = null;
      if (scrubInFlight || requested === undefined) return;
      const frame = requested;
      requested = undefined;
      scrubInFlight = true;
      try { await callTool('animation_ops', { operation: 'set_frame', frame }); }
      finally {
        scrubInFlight = false;
        if (requested !== undefined) drainScrub();
      }
    }
    function queueScrub(frame) {
      requested = frame;
      if (!scrubTimer) scrubTimer = setTimeout(drainScrub, 45);
    }
    animSlider.addEventListener('input', () => {
      stopPlayback();
      queueScrub(Number(animSlider.value));
      const f = parseFloat(animSlider.value) || 0;
      const span = Math.max(1, animState.frame_end - animState.frame_start);
      const pct = Math.max(0, Math.min(100, ((f - animState.frame_start) / span) * 100));
      animSlider.style.setProperty('--progress', `${pct}%`);
      const readout = document.getElementById('anim-frame-readout');
      if (readout) readout.textContent = `Frame ${Math.round(f)} / ${Math.round(animState.frame_end)}`;
    });
    animSlider.addEventListener('change', () => {
      stopPlayback();
      const f = parseFloat(animSlider.value) || 0;
      queueScrub(f);
    });
  }
}
