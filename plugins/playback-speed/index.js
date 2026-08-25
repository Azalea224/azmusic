/**
 * Playback Speed Plugin - Cycles the video playback rate from the player bar.
 * Electron: Pure DOM manipulation, no backend calls. Works in the YTM webview.
 * YTM resets the rate on every track change, so the chosen speed is re-applied
 * on an interval and persisted to localStorage.
 */
(function() {
  'use strict';
  if (window.__ytmPlaybackSpeedLoaded) return;
  window.__ytmPlaybackSpeedLoaded = true;

  const SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2];
  const STORAGE_KEY = 'ytm-playback-speed';

  let desired = 1;
  try {
    const saved = parseFloat(localStorage.getItem(STORAGE_KEY));
    if (Number.isFinite(saved) && SPEEDS.indexOf(saved) !== -1) desired = saved;
  } catch (e) {}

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

  function applySpeed() {
    const v = getVideo();
    if (!v) return;
    try { v.preservesPitch = true; } catch (e) {}
    if (Math.abs(v.playbackRate - desired) > 0.001) v.playbackRate = desired;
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

  function createButton() {
    const btn = document.createElement('button');
    btn.id = 'ytm-playback-speed-btn';
    btn.type = 'button';
    btn.textContent = desired + '×';
    btn.title = 'Playback speed (click to cycle)';
    btn.style.cssText = 'background:transparent;border:1px solid rgba(255,255,255,0.3);border-radius:4px;color:inherit;font-size:12px;padding:2px 6px;margin-right:8px;cursor:pointer;min-width:40px;pointer-events:auto;';
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      const i = SPEEDS.indexOf(desired);
      desired = SPEEDS[(i + 1) % SPEEDS.length];
      try { localStorage.setItem(STORAGE_KEY, String(desired)); } catch (err) {}
      btn.textContent = desired + '×';
      applySpeed();
    });
    btn.addEventListener('mousedown', (e) => e.stopPropagation());
    return btn;
  }

  function injectButton() {
    if (document.getElementById('ytm-playback-speed-btn')) return true;
    const rc = findRightControls();
    if (!rc) return false;
    rc.insertBefore(createButton(), rc.firstChild);
    applySpeed();
    setInterval(applySpeed, 1000);
    return true;
  }

  function init() {
    if (!document.location.hostname.includes('music.youtube.com')) return;
    try {
      if (!injectButton()) {
        const observer = new MutationObserver(() => {
          if (injectButton()) observer.disconnect();
        });
        observer.observe(document.body, { childList: true, subtree: true });
        setTimeout(() => { if (injectButton()) observer.disconnect(); }, 1500);
        setTimeout(() => { if (injectButton()) observer.disconnect(); }, 4000);
      }
    } catch (e) {}
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => setTimeout(init, 1000));
  } else {
    setTimeout(init, 1000);
  }
})();
