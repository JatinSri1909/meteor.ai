/**
 * Shared layout shell: collapsible sidebars, accessible tablists, and animated glide pills.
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
  for (const sidebar of document.querySelectorAll('.sidebar')) {
    const toggle = sidebar.querySelector('.sidebar-toggle');
    const body = document.getElementById(toggle.getAttribute('aria-controls'));
    const tabs = sidebar.querySelector('.panel-tablist');
    const label = toggle.dataset.sidebarLabel;
    const storageKey = 'meteor.sidebar.' + body.id;

    function setCollapsed(collapsed) {
      if (collapsed && sidebar.contains(document.activeElement)) toggle.focus();
      sidebar.classList.toggle('is-collapsed', collapsed);
      sidebar.parentElement.classList.toggle(body.id + '-collapsed', collapsed);
      body.inert = collapsed;
      tabs.inert = collapsed;
      toggle.setAttribute('aria-expanded', String(!collapsed));
      const action = (collapsed ? 'Expand ' : 'Collapse ') + label;
      toggle.setAttribute('aria-label', action);
      toggle.title = action;
    }

    try {
      setCollapsed(localStorage.getItem(storageKey) === 'true');
    } catch {
      setCollapsed(false);
    }

    function toggleSidebar() {
      const collapsed = toggle.getAttribute('aria-expanded') === 'true';
      setCollapsed(collapsed);
      try {
        localStorage.setItem(storageKey, String(collapsed));
      } catch {
        // Keep the current layout for this session.
      }
    }

    toggle.addEventListener('click', toggleSidebar);
    sidebar.addEventListener('click', (event) => {
      if (!sidebar.classList.contains('is-collapsed')) return;
      if (event.target.closest('.sidebar-toggle')) return;
      toggleSidebar();
    });
  }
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
  initTablists();
  for (const tablist of document.querySelectorAll('[role="tablist"]')) {
    attachTabGlide(tablist, '[role="tab"][aria-selected="true"]');
  }
  for (const seg of document.querySelectorAll('.segmented')) {
    attachTabGlide(seg, '.seg-btn.active');
  }
}
