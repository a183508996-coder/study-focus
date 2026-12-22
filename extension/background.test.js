import test from 'node:test';
import assert from 'node:assert/strict';
test('background lifecycle: allowed page, blocked page, SPA, offline and session end', async () => {
  const callbacks = {};
  const event = name => ({ addListener(fn) { callbacks[name] = fn; } });
  let current = 'https://example.com/lesson';
  let response = { active: true, rules: ['example.com'], remainingSeconds: 60 };
  let offline = false;
  const redirects = [];
  const originalFetch = globalThis.fetch;
  const originalInterval = globalThis.setInterval;
  globalThis.setInterval = () => 0;
  globalThis.fetch = async (url, options) => {
    assert.equal(options.headers.Authorization, 'Bearer paired-test-token');
    assert.match(url, /^http:\/\/127\.0\.0\.1:17461\/v1\/state/);
    if (offline) throw Error('offline');
    return { ok: true, json: async () => response };
  };
  globalThis.chrome = {
    storage: { local: { get: async () => ({ token: 'paired-test-token' }) }, onChanged: event('changed') },
    action: { setBadgeText: async () => {}, setBadgeBackgroundColor: async () => {}, onClicked: event('clicked') },
    runtime: { getURL: name => 'chrome-extension://test/' + name, onInstalled: event('installed'), onStartup: event('startup'), onMessage: event('message') },
    tabs: { get: async () => ({ id: 1, url: current }), query: async () => [], update: async (id, data) => { redirects.push(data.url); }, onActivated: event('activated'), onUpdated: event('updated') },
    alarms: { create: () => {}, onAlarm: event('alarm') },
    webNavigation: { onCommitted: event('committed'), onHistoryStateUpdated: event('history'), onReferenceFragmentUpdated: event('fragment') }
  };
  const settle = async () => { for (let i = 0; i < 15; i++) await new Promise(resolve => setImmediate(resolve)); };
  try {
    await import('./background.js'); await settle();
    callbacks.committed({ tabId: 1, frameId: 0 }); await settle();
    assert.equal(redirects.length, 0, 'allowlisted page remains open');
    current = 'https://distraction.test/video';
    callbacks.committed({ tabId: 1, frameId: 0 }); await settle();
    assert.equal(redirects.length, 1, 'non-allowlisted page redirected');
    assert.ok(redirects[0].endsWith(encodeURIComponent(current)), 'return address preserved');
    callbacks.history({ tabId: 1, frameId: 0 }); await settle();
    assert.equal(redirects.length, 2, 'SPA history navigation checked');
    callbacks.committed({ tabId: 1, frameId: 4 }); await settle();
    assert.equal(redirects.length, 2, 'subresources do not replace top-level tab');
    offline = true; callbacks.changed(); await settle();
    callbacks.activated({ tabId: 1 }); await settle();
    assert.equal(redirects.length, 2, 'desktop offline releases restriction');
    offline = false; response = { active: false, rules: [] };
    callbacks.changed(); await settle(); callbacks.activated({ tabId: 1 }); await settle();
    assert.equal(redirects.length, 2, 'ending session releases restriction');
  } finally {
    globalThis.fetch = originalFetch; globalThis.setInterval = originalInterval; delete globalThis.chrome;
  }
});
