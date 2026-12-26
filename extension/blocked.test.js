import test from 'node:test';
import assert from 'node:assert/strict';
test('block page distinguishes study, break and pause; return requires released policy', async () => {
  const nodes = new Map();
  const node = selector => { if (!nodes.has(selector)) nodes.set(selector, {}); return nodes.get(selector); };
  const oldInterval = globalThis.setInterval;
  globalThis.setInterval = () => 0;
  globalThis.document = { querySelector: node };
  const original = 'https://other.test/lesson';
  const navigations = [];
  globalThis.location = { hash: '#url=' + encodeURIComponent(original), replace: address => navigations.push(address) };
  let response = { active: true, phase: 'study', remainingSeconds: 60, lessonIndex: 1, lessonCount: 2, rules: ['allowed.test'], goal: '学习' };
  let closed = false;
  globalThis.chrome = { runtime: { sendMessage: async () => response }, tabs: { getCurrent: async () => ({ id: 7 }), remove: () => { closed = true; } } };
  const settle = async () => { for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve)); };
  try {
    await import('./blocked.js'); await settle();
    assert.match(node('#status').textContent, /第 1\/2 节/);
    await node('#retry').onclick(); assert.equal(navigations.length, 0);
    response = {...response,openEnded:true,elapsedSeconds:130};
    await node('#retry').onclick();assert.match(node('#status').textContent,/已专注 2 分钟/);
    response = { ...response, openEnded:false, active: false, phase: 'break' };
    await node('#retry').onclick();
    assert.equal(navigations.at(-1), original);
    assert.match(node('#status').textContent, /课间休息/);
    response = { ...response, phase: 'study', paused: true };
    await node('#retry').onclick(); assert.match(node('#status').textContent, /已暂停/);
    await node('#close').onclick(); assert.equal(closed, true);
  } finally { globalThis.setInterval = oldInterval; delete globalThis.document; delete globalThis.chrome; delete globalThis.location; }
});
