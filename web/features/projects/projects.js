import { showToolFeedback } from '../../shared/feedback.js';
import { captureProjectThumbnail } from '../viewport/engine.js';
import { appState } from '../../shared/state.js';
import { closeOtherMenus } from '../../shared/shell.js';

export function initProjects() {
  const menu = document.getElementById('project-menu');
  const dropdown = document.getElementById('project-dropdown');
  const dropdownStatus = document.getElementById('dropdown-project-status');
  const savedWrap = document.getElementById('dropdown-saved-wrap');
  const savedList = document.getElementById('dropdown-project-list');
  const profileProjectName = document.getElementById('profile-project-name');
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

  function renderSavedProjects() {
    if (!savedWrap || !savedList || !info) return;
    const projects = info.projects || [];
    savedWrap.hidden = projects.length === 0;
    savedList.replaceChildren(...projects.map((name) => {
      const row = document.createElement('div');
      row.className = 'menu-project-row';

      const openBtn = document.createElement('button');
      openBtn.type = 'button';
      openBtn.className = 'menu-item menu-project-open';
      openBtn.setAttribute('role', 'menuitem');
      openBtn.dataset.openProject = name;
      openBtn.textContent = name === info.active ? `✓ ${name}` : name;

      row.append(openBtn);
      if (name !== info.active) {
        const delBtn = document.createElement('button');
        delBtn.type = 'button';
        delBtn.className = 'menu-project-del';
        delBtn.dataset.deleteProject = name;
        delBtn.title = `Delete ${name}`;
        delBtn.setAttribute('aria-label', `Delete ${name}`);
        delBtn.textContent = '×';
        row.append(delBtn);
      }
      return row;
    }));
  }

  function populate(next) {
    info = next;
    const activeLabel = info.active || 'Untitled';
    const labelWithDirty = activeLabel + (info.dirty ? ' *' : '');
    if (dropdownStatus) {
      dropdownStatus.textContent = info.active
        ? `Active: ${labelWithDirty}`
        : `No active project${info.dirty ? ' (unsaved)' : ''}`;
    }
    if (profileProjectName) profileProjectName.textContent = labelWithDirty;
    document.title = info.active ? `${labelWithDirty} — Meteor Studio` : 'Meteor Studio';
    dropdown.querySelector('[data-menu-action="recover"]').hidden = !info.recovery;
    dropdown.querySelector('[data-menu-action="rename"]').disabled = !info.active;
    dropdown.querySelector('[data-menu-action="duplicate"]').disabled = !info.active;
    renderSavedProjects();
  }

  function setDropdownOpen(open) {
    if (open) closeOtherMenus(dropdown);
    dropdown.hidden = !open;
    menu.setAttribute('aria-expanded', String(open));
  }

  function visibleMenuItems() {
    return Array.from(dropdown.querySelectorAll('[role="menuitem"]')).filter(el => !el.hidden && !el.disabled);
  }

  menu.addEventListener('click', () => {
    const nextOpen = dropdown.hidden;
    setDropdownOpen(nextOpen);
    if (nextOpen) {
      request().then(populate).catch(error => showToolFeedback('error', error.message));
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

  async function runAction(action, { targetName, newName } = {}) {
    if (busy) return;
    busy = true;
    try {
      populate(await request());
      const discard = ['new', 'open', 'recover'].includes(action) && info.dirty;
      if (discard && !confirm('Discard unsaved changes?')) return;
      if (action === 'delete' && !confirm(`Delete "${targetName}"?`)) return;
      const thumbnail = ['save', 'save_as'].includes(action)
        ? await captureProjectThumbnail().catch(() => undefined) : undefined;
      populate(await request(action, {
        thumbnail,
        name: targetName,
        new_name: newName,
        discard,
        confirmed: action === 'delete',
      }));
      const messages = {
        new: `Created project "${targetName}"`,
        open: `Opened "${targetName}"`,
        save: `Saved "${info.active}"`,
        save_as: `Saved "${targetName}"`,
        rename: `Renamed to "${newName}"`,
        duplicate: `Duplicated as "${newName}"`,
        delete: `Deleted "${targetName}"`,
        recover: 'Recovered autosave',
      };
      if (messages[action]) showToolFeedback('success', messages[action]);
    } catch (error) {
      showToolFeedback('error', error.message);
    } finally {
      busy = false;
    }
  }

  function askName(promptLabel, defaultValue = '') {
    const entered = prompt(promptLabel, defaultValue);
    if (entered === null) return null;
    const trimmed = entered.trim();
    if (!trimmed) {
      showToolFeedback('error', 'Enter a valid project name.');
      return null;
    }
    return trimmed;
  }

  dropdown.addEventListener('click', async event => {
    const deleteTarget = event.target.closest('[data-delete-project]')?.dataset.deleteProject;
    if (deleteTarget) {
      setDropdownOpen(false);
      await runAction('delete', { targetName: deleteTarget });
      return;
    }

    const openTarget = event.target.closest('[data-open-project]')?.dataset.openProject;
    if (openTarget) {
      setDropdownOpen(false);
      await runAction('open', { targetName: openTarget });
      return;
    }

    const item = event.target.closest('[data-menu-action]');
    if (!item) return;
    const action = item.dataset.menuAction;
    setDropdownOpen(false);

    if (action === 'import') {
      openFile = true;
      fileInput.click();
    } else if (action === 'new') {
      const nextName = askName('New project name:');
      if (nextName) await runAction('new', { targetName: nextName });
    } else if (action === 'save') {
      if (info?.active) {
        await runAction('save');
      } else {
        const nextName = askName('Save project as:');
        if (nextName) await runAction('save_as', { targetName: nextName });
      }
    } else if (action === 'save_as') {
      const nextName = askName('Save project as:', info?.active ? `${info.active} Copy` : '');
      if (nextName) await runAction('save_as', { targetName: nextName });
    } else if (action === 'rename') {
      if (!info?.active) return;
      const nextName = askName(`Rename "${info.active}" to:`, info.active);
      if (nextName && nextName !== info.active) {
        await runAction('rename', { targetName: info.active, newName: nextName });
      }
    } else if (action === 'duplicate') {
      if (!info?.active) return;
      const nextName = askName(`Duplicate "${info.active}" as:`, `${info.active} Copy`);
      if (nextName) {
        await runAction('duplicate', { targetName: info.active, newName: nextName });
      }
    } else if (action === 'recover') {
      await runAction('recover');
    }
  });

  function uploadFile(file, endpoint) {
    return new Promise((resolve, reject) => {
      const request = new XMLHttpRequest();
      upload = request;
      request.open('POST', endpoint);
      request.setRequestHeader('Content-Type', 'application/octet-stream');
      request.responseType = 'json';
      const feedback = message => showToolFeedback('busy', message);
      function finishUpload() {
        cancel.hidden = true;
      }
      cancel.hidden = false;
      request.upload.onprogress = event => {
        if (event.lengthComputable) feedback(`Uploading ${Math.round(event.loaded / event.total * 100)}%`);
      };
      request.upload.onload = () => {
        finishUpload();
        feedback(`Processing ${file.name}…`);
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
      showToolFeedback('busy', `Opening ${file.name}…`);
      const result = await uploadFile(file, `/api/import?format=${format}&replace=${replace}&discard=${replace && info.dirty}`);
      if (!result.ok) throw new Error(result.error);
      populate(await request());
      showToolFeedback('success', result.data.text);
    } catch (error) {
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
      if (info?.active && !event.shiftKey) {
        runAction('save');
      } else {
        const nextName = askName('Save project as:', info?.active ? `${info.active} Copy` : '');
        if (nextName) runAction('save_as', { targetName: nextName });
      }
    }
  });
  let refreshing = false;
  async function refresh(action) {
    if (busy || refreshing || !dropdown.hidden) return;
    refreshing = true;
    try { populate(await request(action)); } catch { /* Retry on the next update. */ }
    finally { refreshing = false; }
  }
  setInterval(() => refresh('autosave'), 30000);
  setInterval(() => refresh(), 2500);
  request().then(populate).catch(error => showToolFeedback('error', error.message));
}
