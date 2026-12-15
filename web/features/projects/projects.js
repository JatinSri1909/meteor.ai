import { showToolFeedback } from '../../shared/feedback.js';
import { captureProjectThumbnail } from '../viewport/engine.js';
import { appState } from '../../shared/state.js';

export function initProjects() {
  const dialog = document.getElementById('project-dialog');
  const menu = document.getElementById('project-menu');
  const dropdown = document.getElementById('project-dropdown');
  const headerProjectName = document.getElementById('header-project-name');
  const list = document.getElementById('project-list');
  const search = document.getElementById('project-search');
  const sort = document.getElementById('project-sort');
  const scope = document.getElementById('project-scope');
  let selected;
  const name = document.getElementById('project-name');
  const status = document.getElementById('project-status');
  const fileInput = document.getElementById('model-file');
  const cancel = document.getElementById('cancel-import');
  let upload;
  cancel.addEventListener('click', () => upload?.abort());
  let info;
  let busy = false;
  let openFile = false;

  async function request(action, args = {}) {
    const response = await fetch('/api/projects', action ? {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, ...args }),
    } : undefined);
    const result = await response.json();
    if (!result.ok) throw new Error(result.error);
    return result.data;
  }

  function populate(next) {
    info = next;
    const activeLabel = info.active || 'Untitled';
    headerProjectName.textContent = activeLabel + (info.dirty ? ' *' : '');
    headerProjectName.title = info.active
      ? `${info.active}${info.dirty ? ' (unsaved changes)' : ''}`
      : `Untitled${info.dirty ? ' (unsaved changes)' : ''}`;
    headerProjectName.classList.toggle('is-unnamed', !info.active);
    status.textContent = info.active ? `${info.active}${info.dirty ? ' has unsaved changes' : ''}` : 'No active project';
    if (!info.projects.includes(selected)) selected = info.active;
    if (dialog.open) renderProjects();
    dropdown.querySelector('[data-menu-action="recover"]').hidden = !info.recovery;
    dialog.querySelector('[data-project="recover"]').hidden = !info.recovery;
    dialog.querySelector('[data-project="save"]').disabled = !info.active;
  }

  function renderProjects() {
    if (!info) return;
    const filter = search.value.trim().toLocaleLowerCase();
    const recentOrder = new Map(info.recent.map((name, index) => [name, index]));
    const projects = (info.metadata || []).filter(project =>
      (scope.value === 'all' || recentOrder.has(project.name)) &&
      project.name.toLocaleLowerCase().includes(filter));
    projects.sort((a, b) => {
      if (sort.value === 'recent') {
        const order = (recentOrder.get(a.name) ?? Infinity) - (recentOrder.get(b.name) ?? Infinity);
        if (order) return order;
      }
      if (sort.value === 'modified') return (b.modified || 0) - (a.modified || 0);
      return a.name.localeCompare(b.name);
    });
    list.replaceChildren(...projects.map(project => {
      const card = document.createElement('button');
      card.type = 'button';
      card.className = 'project-card';
      card.setAttribute('aria-pressed', String(project.name === selected));
      const preview = document.createElement('span');
      preview.className = 'project-preview';
      if (project.thumbnail) {
        const image = document.createElement('img');
        image.loading = 'lazy';
        image.alt = '';
        image.src = project.thumbnail;
        image.addEventListener('error', () => image.remove());
        preview.append(image);
      }
      const title = document.createElement('strong');
      title.textContent = project.name;
      const date = document.createElement('small');
      date.textContent = project.modified ? new Date(project.modified).toLocaleDateString() : '';
      card.append(preview, title, date);
      card.addEventListener('click', () => {
        selected = project.name;
        for (const sibling of list.children) sibling.setAttribute('aria-pressed', String(sibling === card));
      });
      card.addEventListener('dblclick', () => runAction('open'));
      return card;
    }));
  }
  search.addEventListener('input', renderProjects);
  sort.addEventListener('change', renderProjects);
  scope.addEventListener('change', renderProjects);

  function setDropdownOpen(open) {
    dropdown.hidden = !open;
    menu.setAttribute('aria-expanded', String(open));
  }

  function visibleMenuItems() {
    return Array.from(dropdown.querySelectorAll('[role="menuitem"]')).filter(el => !el.hidden && !el.disabled);
  }

  async function openDialog({ focusName = false, presetName } = {}) {
    setDropdownOpen(false);
    if (presetName !== undefined) name.value = presetName;
    dialog.showModal();
    if (focusName) {
      name.focus();
      name.select();
    }
    try { populate(await request()); } catch (error) { status.textContent = error.message; }
  }

  menu.addEventListener('click', () => {
    const nextOpen = dropdown.hidden;
    setDropdownOpen(nextOpen);
    if (nextOpen) {
      request().then(populate).catch(error => { status.textContent = error.message; });
    }
  });

  menu.addEventListener('keydown', event => {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (dropdown.hidden) setDropdownOpen(true);
      visibleMenuItems()[0]?.focus();
    }
  });

  dropdown.addEventListener('keydown', event => {
    const items = visibleMenuItems();
    const index = items.indexOf(document.activeElement);
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      items[(index + 1) % items.length]?.focus();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      items[(index - 1 + items.length) % items.length]?.focus();
    }
  });

  document.addEventListener('pointerdown', event => {
    if (!dropdown.hidden && !event.target.closest('.project-menu-wrap')) {
      setDropdownOpen(false);
    }
  });

  dropdown.addEventListener('click', async event => {
    const item = event.target.closest('[data-menu-action]');
    if (!item) return;
    const action = item.dataset.menuAction;
    setDropdownOpen(false);
    if (action === 'import') {
      openFile = true;
      fileInput.click();
    } else if (action === 'save') {
      if (info?.active) await runAction('save');
      else await openDialog({ focusName: true, presetName: '' });
    } else if (action === 'recover') {
      await runAction('recover');
    } else if (action === 'new' || action === 'save_as') {
      await openDialog({ focusName: true, presetName: '' });
    } else if (action === 'rename' || action === 'duplicate') {
      await openDialog({ focusName: true, presetName: info?.active || '' });
    } else if (action === 'open' || action === 'browse') {
      await openDialog();
    }
  });

  async function runAction(action) {
    if (busy) return;
    if (action === 'close') return dialog.close();
    if (action === 'import') {
      openFile = true;
      fileInput.click();
      return;
    }
    busy = true;
    try {
      populate(await request());
      if (['open', 'rename', 'duplicate', 'delete'].includes(action) && !selected) throw new Error('Select a saved project.');
      const discard = ['new', 'open', 'recover'].includes(action) && info.dirty;
      if (discard && !confirm('Discard unsaved changes?')) return;
      if (action === 'delete' && !confirm(`Delete "${selected}"?`)) return;
      const thumbnail = ['save', 'save_as'].includes(action)
        ? await captureProjectThumbnail().catch(() => undefined) : undefined;
      populate(await request(action, {
        thumbnail,
        name: ['new', 'save_as'].includes(action) ? name.value : selected,
        new_name: name.value,
        discard,
        confirmed: action === 'delete',
      }));
      if (['new', 'open', 'recover', 'save', 'save_as'].includes(action)) dialog.close();
    } catch (error) {
      status.textContent = error.message;
    } finally {
      busy = false;
    }
  }

  document.getElementById('project-actions').addEventListener('click', event => {
    const action = event.target.closest('[data-project]')?.dataset.project;
    if (action === 'cancel_upload') upload?.abort();
    else if (action) runAction(action);
  });

  function uploadFile(file, endpoint) {
    return new Promise((resolve, reject) => {
      const request = new XMLHttpRequest();
      upload = request;
      request.open('POST', endpoint);
      request.setRequestHeader('Content-Type', 'application/octet-stream');
      request.responseType = 'json';
      const feedback = message => {
        showToolFeedback('busy', message);
        if (dialog.open) status.textContent = message;
      };
      function finishUpload() {
        cancel.hidden = true;
        dialog.querySelector('[data-project="cancel_upload"]').hidden = true;
      }
      cancel.hidden = dialog.open;
      dialog.querySelector('[data-project="cancel_upload"]').hidden = !dialog.open;
      request.upload.onprogress = event => {
        if (event.lengthComputable) feedback(`Uploading ${Math.round(event.loaded / event.total * 100)}%`);
      };
      request.upload.onload = () => {
        finishUpload();
        feedback(`Processing ${file.name}?`);
      };
      request.onload = () => {
        finishUpload();
        resolve(request.response || { ok: false, error: 'Invalid response from Meteor.' });
      };
      request.onabort = () => {
        finishUpload();
        reject(new Error('Upload cancelled.'));
      };
      request.onerror = () => {
        finishUpload();
        reject(new Error('Could not upload the file.'));
      };
      request.send(file);
    });
  }

  async function importFile(file, asProject = false) {
    if (!file || busy || appState.viewMode) return;
    if (file.size > 256 * 1024 * 1024) {
      showToolFeedback('error', 'Choose a file no larger than 256 MiB.');
      return;
    }
    const format = file.name.split('.').pop().toLowerCase();
    if (!['obj', 'glb', 'json'].includes(format)) {
      showToolFeedback('error', 'Choose an OBJ, GLB, or Meteor JSON file.');
      return;
    }
    busy = true;
    try {
      info = await request();
      const replace = format === 'json' || asProject;
      if (replace && info.dirty && !confirm('Discard unsaved changes?')) return;
      showToolFeedback('busy', `Opening ${file.name}?`);
      if (dialog.open) status.textContent = `Opening ${file.name}?`;
      const result = await uploadFile(file, `/api/import?format=${format}&replace=${replace}&discard=${replace && info.dirty}`);
      if (!result.ok) throw new Error(result.error);
      populate(await request());
      if (dialog.open) dialog.close();
      showToolFeedback('success', result.data.text);
    } catch (error) {
      if (dialog.open) status.textContent = error.message;
      showToolFeedback('error', error.message);
    } finally {
      busy = false;
    }
  }

  document.getElementById('import-model').addEventListener('click', () => {
    openFile = false;
    fileInput.click();
  });
  fileInput.addEventListener('change', () => {
    importFile(fileInput.files[0], openFile);
    fileInput.value = '';
  });
  const stage = document.querySelector('.viewport-stage');
  stage.addEventListener('dragover', event => {
    if (event.dataTransfer.types.includes('Files')) event.preventDefault();
  });
  stage.addEventListener('drop', event => {
    if (!event.dataTransfer.files.length) return;
    event.preventDefault();
    importFile(event.dataTransfer.files[0]);
  });
  window.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !dropdown.hidden) {
      event.stopPropagation();
      setDropdownOpen(false);
      menu.focus();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's' && !appState.viewMode) {
      event.preventDefault();
      if (info?.active && !event.shiftKey) runAction('save');
      else if (!dialog.open) openDialog({ focusName: true, presetName: '' });
    }
  });
  let refreshing = false;
  async function refresh(action) {
    if (busy || refreshing || dialog.open) return;
    refreshing = true;
    try { populate(await request(action)); } catch { /* Retry on the next update. */ }
    finally { refreshing = false; }
  }
  setInterval(() => refresh('autosave'), 30000);
  setInterval(() => refresh(), 2500);
  request().then(next => {
    populate(next);
    if (!next.has_scene && !dialog.open) { dialog.showModal(); renderProjects(); }
  }).catch(error => { status.textContent = error.message; });
}
