/**
 * Shared layout shell: floating panel toggling, accessible tablists, popovers, and animated glide pills.
 */

function attachTabGlide(container, activeSelector) {
  const glide = document.createElement('span');
  glide.className = 'tab-glide';
  glide.setAttribute('aria-hidden', 'true');
  container.prepend(glide);

  function sync(animate = true) {
    const active = container.querySelector(activeSelector);
    if (!active || active.offsetWidth === 0 || active.offsetHeight === 0) {
      glide.classList.remove('is-ready');
      return;
    }
    const instant = !animate || !glide.classList.contains('is-ready');
    if (instant) glide.style.transition = 'none';
    glide.style.width = active.offsetWidth + 'px';
    glide.style.height = active.offsetHeight + 'px';
    glide.style.transform = `translate3d(${active.offsetLeft}px, ${active.offsetTop}px, 0)`;
    if (instant) {
      requestAnimationFrame(() => {
        glide.style.transition = '';
        glide.classList.add('is-ready');
      });
    }
  }

  sync(false);
  new MutationObserver((records) => {
    if (records.every((r) => r.target === glide)) return;
    sync(true);
  }).observe(container, {
    attributes: true,
    attributeFilter: ['aria-selected', 'class'],
    subtree: true,
  });

  if (typeof ResizeObserver === 'function') {
    new ResizeObserver(() => sync(false)).observe(container);
  }
  document.fonts?.ready.then(() => sync(false));
}

function initSidebars() {
  const workspace = document.querySelector('.workspace');
  const toggleBtn = document.getElementById('btn-panels-toggle');
  const sidebars = Array.from(document.querySelectorAll('.sidebar'));
  const storageKey = 'meteor.panels.hidden';

  function setPanelsHidden(hidden) {
    workspace?.classList.toggle('panels-hidden', hidden);
    for (const sidebar of sidebars) {
      sidebar.inert = hidden;
    }
    if (toggleBtn) {
      toggleBtn.setAttribute('aria-pressed', String(!hidden));
      const label = hidden ? 'Show floating panels' : 'Hide floating panels';
      toggleBtn.title = label;
      toggleBtn.setAttribute('aria-label', label);
    }
  }

  try {
    setPanelsHidden(localStorage.getItem(storageKey) === 'true');
  } catch {
    setPanelsHidden(false);
  }

  toggleBtn?.addEventListener('click', () => {
    const nextHidden = !workspace?.classList.contains('panels-hidden');
    setPanelsHidden(nextHidden);
    try {
      localStorage.setItem(storageKey, String(nextHidden));
    } catch {
      // Keep the current layout for this session.
    }
  });
}

export function closeOtherMenus(keepMenu = null) {
  for (const menu of document.querySelectorAll('.menu-dropdown')) {
    if (menu === keepMenu) continue;
    menu.hidden = true;
    const triggerId = menu.getAttribute('aria-labelledby');
    const trigger = triggerId ? document.getElementById(triggerId) : null;
    trigger?.setAttribute('aria-expanded', 'false');
  }
}

function initHeaderPopovers() {
  const configs = [
    { triggerId: 'export-menu-btn', menuId: 'export-dropdown' },
    { triggerId: 'btn-profile-menu', menuId: 'profile-popover' },
  ];

  const entries = configs
    .map(({ triggerId, menuId }) => ({
      trigger: document.getElementById(triggerId),
      menu: document.getElementById(menuId),
    }))
    .filter((entry) => entry.trigger && entry.menu);

  for (const entry of entries) {
    entry.trigger.addEventListener('click', (event) => {
      event.stopPropagation();
      const willOpen = entry.menu.hidden;
      closeOtherMenus(willOpen ? entry.menu : null);
      entry.menu.hidden = !willOpen;
      entry.trigger.setAttribute('aria-expanded', String(willOpen));
    });
    entry.menu.addEventListener('click', (event) => {
      if (event.target.closest('a.menu-item, button.menu-item')) {
        closeOtherMenus();
      }
    });
  }

  document.addEventListener('pointerdown', (event) => {
    if (!event.target.closest('.menu-wrap')) closeOtherMenus();
  });
  window.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeOtherMenus();
  });
}

function initTablists() {
  for (const tablist of document.querySelectorAll('[role="tablist"]')) {
    const tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));

    function activate(tab) {
      for (const button of tabs) {
        const selected = button === tab;
        button.setAttribute('aria-selected', String(selected));
        button.tabIndex = selected ? 0 : -1;
        document.getElementById(button.getAttribute('aria-controls')).hidden = !selected;
      }
    }

    tablist.addEventListener('click', (event) => {
      const tab = event.target.closest('[role="tab"]');
      if (tab) activate(tab);
    });

    tablist.addEventListener('keydown', (event) => {
      const current = tabs.indexOf(event.target);
      if (current < 0) return;
      let next;
      if (event.key === 'ArrowRight') next = (current + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') next = (current + tabs.length - 1) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      else return;

      event.preventDefault();
      activate(tabs[next]);
      tabs[next].focus();
    });
  }
}

export function initShell() {
  initSidebars();
  initHeaderPopovers();
  initTablists();
  for (const tablist of document.querySelectorAll('[role="tablist"]')) {
    attachTabGlide(tablist, '[role="tab"][aria-selected="true"]');
  }
  for (const seg of document.querySelectorAll('.segmented')) {
    attachTabGlide(seg, '.seg-btn.active');
  }
}
