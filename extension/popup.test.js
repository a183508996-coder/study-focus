import test from 'node:test';
import assert from 'node:assert/strict';
test('popup shows lesson, phase, pause, countdown and offline state', async () => {
  const nodes = new Map();
  const node = selector => { if (!nodes.has(selector)) nodes.set(selector, {}); return nodes.get(selector); };
  let response = { active: true, presetName: '阅读', goal: '第 3 章', phase: 'study', lessonIndex: 2, lessonCount: 4, remainingSeconds: 3661, progress: 0.25 };
  let refresh;
  const oldInterval = globalThis.setInterval;
  globalThis.setInterval = fn => { refresh = fn; return 0; };
  globalThis.document = { querySelector: node };
  let settingsOpened = false;
  globalThis.chrome = { runtime: { sendMessage: async () => response, openOptionsPage: () => { settingsOpened = true; } } };
  const settle = async () => { for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve)); };
  try {
    await import('./popup.js'); await settle();
    assert.equal(node('#timer').textContent, '61:01');
    assert.equal(node('#phase').textContent, '第 2/4 节 · 学习');
    assert.equal(node('#progress').value, 0.25);
    assert.equal(node('#preset').textContent, '阅读');
    response = { ...response, phase: 'break', paused: true, active: false, remainingSeconds: 9 };
    refresh(); await settle();
    assert.equal(node('#phase').textContent, '第 2/4 节 · 课间休息 · 已暂停');
    assert.equal(node('#timer').textContent, '00:09');
    response = {phase:'study',openEnded:true,elapsedSeconds:125};
    refresh();await settle();
    assert.equal(node('#phase').textContent,'自由学习 · 正计时');
    assert.equal(node('#timer').textContent,'02:05');
    assert.equal(node('#progress').hidden,true);
    response = { error: '连接失败' }; refresh(); await settle();
    assert.equal(node('#phase').textContent, '连接失败');
    assert.equal(node('#timer').textContent, '00:00');
    node('#settings').onclick(); assert.equal(settingsOpened, true);
  } finally { globalThis.setInterval = oldInterval; delete globalThis.document; delete globalThis.chrome; }
});
