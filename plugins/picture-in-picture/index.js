/**
 * Picture in Picture Plugin - Toggles PiP for the YTM video element.
 * Electron: Pure DOM manipulation, no backend calls. Works in the YTM webview.
 * Not injected when the document does not support Picture in Picture.
 */
(function() {
  'use strict';
  if (window.__ytmPipLoaded) return;
  window.__ytmPipLoaded = true;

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

  function createButton() {
    const btn = document.createElement('button');
    btn.id = 'ytm-pip-btn';
    btn.type = 'button';
    btn.textContent = 'PiP';
    btn.title = 'Picture in Picture';
    btn.style.cssText = 'background:transparent;border:1px solid rgba(255,255,255,0.3);border-radius:4px;color:inherit;font-size:12px;padding:2px 6px;margin-right:8px;cursor:pointer;pointer-events:auto;';
    btn.addEventListener('click', (e) => {
      e.stopPropagation();
      if (document.pictureInPictureElement) {
        document.exitPictureInPicture().catch(() => {});
        return;
      }
      const v = getVideo();
      if (v) v.requestPictureInPicture().catch(() => {});
    });
    btn.addEventListener('mousedown', (e) => e.stopPropagation());
    return btn;
  }

  function injectButton() {
    if (!document.pictureInPictureEnabled) return true;
    if (document.getElementById('ytm-pip-btn')) return true;
    const rc = findRightControls();
    if (!rc) return false;
    const btn = createButton();
    rc.insertBefore(btn, rc.firstChild);
    setInterval(() => {
      const active = !!document.pictureInPictureElement;
      btn.style.borderColor = active ? 'var(--ytm-accent, rgba(255,255,255,0.7))' : 'rgba(255,255,255,0.3)';
    }, 1000);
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
