/**
 * Viewport tool-execution feedback banner in the bottom status bar.
 */

let feedbackSequence = 0;
let feedbackTimer = 0;

export function nextFeedbackSequence() {
  return ++feedbackSequence;
}

export function getFeedbackSequence() {
  return feedbackSequence;
}

export function getFeedbackState() {
  return document.getElementById('tool-feedback')?.dataset.state || '';
}

export function showToolFeedback(state, message) {
  const el = document.getElementById('tool-feedback');
  if (!el) return;
  clearTimeout(feedbackTimer);
  el.dataset.state = state;
  el.title = message;
  const text = document.createElement('span');
  text.textContent = message;
  el.replaceChildren(text);
  if (state !== 'busy') {
    feedbackTimer = setTimeout(() => {
      el.replaceChildren();
      el.removeAttribute('title');
    }, state === 'error' ? 7500 : 3000);
  }
}
