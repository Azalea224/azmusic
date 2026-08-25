/**
 * Sleep Timer Plugin - Pauses playback after a chosen number of minutes.
 * Electron: Pure DOM manipulation, no backend calls. Works in the YTM webview.
 * The button shows a live countdown while a timer is armed; click to change or cancel.
 */
(function() {
  'use strict';
  if (window.__ytmSleepTimerLoaded) return;
  window.__ytmSleepTimerLoaded = true;

  const MENU_OPTIONS = [
    { label: 'Off', minutes: 0 },
    { label: '15 minutes', minutes: 15 },
    { label: '30 minutes', minutes: 30 },
    { label: '45 minutes', minutes: 45 },
    { label: '60 minutes', minutes: 60 },
  ];

  let endsAt = null;
  let button = null;
  let menu = null;

  function queryInTree(root, selector) {
    if (!root) return null;
    const q = (el, sel) => (el.__shady_native_querySelector || el.querySelector)?.call(el, sel);
    let found = q(root, selector);
    if (found) return found;
    const sr = root.shadowRoot || root._shadowRoot;
    if (sr) {
      found = q(sr, selector);
      if (found) return found;
    }
    return null;
  }

  function getVideo() {
    return document.querySelector('video') || queryInTree(document.body, 'video');
  }

  function findRightControls() {
    const bar = document.querySelector('ytmusic-player-bar');
    if (!bar) return null;
    const sr = bar.shadowRoot || bar._shadowRoot;
    if (sr) {
      const rc = sr.querySelector('.right-controls-buttons') || sr.querySelector('.right-controls');
      if (rc) return rc;
      const vol = sr.querySelector('volume-bar') || sr.querySelector('#volume-slider') ||
        sr.querySelector('tp-yt-paper-slider');
      if (vol && vol.parentElement) return vol.parentElement;
    }
    const rc2 = bar.querySelector('.right-controls-buttons') || bar.querySelector('.right-controls');
    if (rc2) return rc2;
    const vol2 = bar.querySelector('volume-bar') || bar.querySelector('#volume-slider');
    if (vol2 && vol2.parentElement) return vol2.parentElement;
    return bar;
  }

  function formatRemaining(ms) {
    const totalSec = Math.ceil(ms / 1000);
    const m = Math.floor(totalSec / 60);
    const s = totalSec % 60;
    return m + ':' + String(s).padStart(2, '0');
  }

  function updateButton() {
    if (!button) return;
    if (endsAt) {
      button.textContent = formatRemaining(Math.max(0, endsAt - Date.now()));
      button.title = 'Sleep timer armed - click to change or cancel';
      button.style.borderColor = 'var(--ytm-accent, rgba(255,255,255,0.7))';
    } else {
      button.textContent = 'Sleep';
      button.title = 'Sleep timer';
      button.style.borderColor = 'rgba(255,255,255,0.3)';
    }
  }

  function closeMenu() {
    if (menu) menu.style.display = 'none';
  }

  function setTimer(minutes) {
    endsAt = minutes > 0 ? Date.now() + minutes * 60000 : null;
    updateButton();
  }

  function tick() {
    if (!endsAt) return;
    if (Date.now() >= endsAt) {
      endsAt = null;
      const v = getVideo();
      if (v && !v.paused) v.pause();
    }
    updateButton();
  }

  function injectStyles() {
    if (document.getElementById('ytm-sleep-timer-styles')) return;
    const style = document.createElement('style');
    style.id = 'ytm-sleep-timer-styles';
    style.textContent =
      '#ytm-sleep-timer-menu button { display:block;width:100%;background:transparent;border:none;color:#fff;' +
      'font-size:12px;text-align:left;padding:6px 10px;border-radius:4px;cursor:pointer;white-space:nowrap; }' +
      '#ytm-sleep-timer-menu button:hover { background:rgba(255,255,255,0.12); }';
    document.head.appendChild(style);
  }

  function createWidget() {
    const container = document.createElement('div');
    container.id = 'ytm-sleep-timer-container';
    container.style.cssText = 'position:relative;display:flex;align-items:center;margin-right:8px;pointer-events:auto;';

    button = document.createElement('button');
    button.id = 'ytm-sleep-timer-btn';
    button.type = 'button';
    button.style.cssText = 'background:transparent;border:1px solid rgba(255,255,255,0.3);border-radius:4px;color:inherit;font-size:12px;padding:2px 6px;cursor:pointer;min-width:44px;';

    menu = document.createElement('div');
    menu.id = 'ytm-sleep-timer-menu';
    menu.style.cssText = 'display:none;position:absolute;bottom:calc(100% + 8px);right:0;background:#212121;border:1px solid rgba(255,255,255,0.15);border-radius:8px;padding:4px;box-shadow:0 4px 16px rgba(0,0,0,0.5);z-index:10000;';

    for (const opt of MENU_OPTIONS) {
      const item = document.createElement('button');
      item.type = 'button';
      item.textContent = opt.label;
      item.addEventListener('click', (e) => {
        e.stopPropagation();
        setTimer(opt.minutes);
        closeMenu();
      });
      menu.appendChild(item);
    }

    button.addEventListener('click', (e) => {
      e.stopPropagation();
      menu.style.display = menu.style.display === 'none' ? 'block' : 'none';
    });
    container.addEventListener('mousedown', (e) => e.stopPropagation());

    container.appendChild(button);
    container.appendChild(menu);
    return container;
  }

  function injectWidget() {
    if (document.getElementById('ytm-sleep-timer-container')) return true;
    const rc = findRightControls();
    if (!rc || !document.head) return false;
    injectStyles();
    rc.insertBefore(createWidget(), rc.firstChild);
    document.addEventListener('click', closeMenu, true);
    updateButton();
    setInterval(tick, 1000);
    return true;
  }

  function init() {
    if (!document.location.hostname.includes('music.youtube.com')) return;
    try {
      if (!injectWidget()) {
        const observer = new MutationObserver(() => {
          if (injectWidget()) observer.disconnect();
        });
        observer.observe(document.body, { childList: true, subtree: true });
        setTimeout(() => { if (injectWidget()) observer.disconnect(); }, 1500);
        setTimeout(() => { if (injectWidget()) observer.disconnect(); }, 4000);
      }
    } catch (e) {}
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => setTimeout(init, 1000));
  } else {
    setTimeout(init, 1000);
  }
})();
