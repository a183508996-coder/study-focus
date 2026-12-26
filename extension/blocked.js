import { allowedUrl } from './policy.js';
const address = new URLSearchParams(location.hash.slice(1)).get('url') || '';
document.querySelector('#address').textContent = address;
document.querySelector('#close').onclick = async () => { const tab = await chrome.tabs.getCurrent(); if (tab?.id != null) chrome.tabs.remove(tab.id); };
async function refresh(returnToPage = false) {
  const s = await chrome.runtime.sendMessage({ type: 'state' });
  document.querySelector('#goal').textContent = s.goal || '这段时间，留给你想完成的事。';
  const mayReturn = !s.active || allowedUrl(address, s.rules || []);
  const label = s.phase === 'break' ? '课间休息' : '学习';
  document.querySelector('#status').textContent = s.active
    ? s.openEnded ? `自由学习中 · 已专注 ${Math.floor(s.elapsedSeconds / 60)} 分钟。` : `${s.lessonIndex ? `第 ${s.lessonIndex}/${s.lessonCount} 节 · ` : ''}${label}剩余约 ${Math.ceil(s.remainingSeconds / 60)} 分钟。`
    : s.paused ? '学习已暂停，可以点击返回。' : s.phase === 'break' ? '现在是课间休息，可以点击返回。' : '限制已解除，可以点击返回。';
  if (returnToPage && mayReturn) {
    try { const u = new URL(address); if (['https:', 'http:'].includes(u.protocol)) location.replace(u.href); } catch { }
  }
}
document.querySelector('#retry').onclick = () => refresh(true);
void refresh(); setInterval(() => { void refresh(); }, 2000);
