import { allowedUrl } from './policy.js';
const browser = navigator.userAgent.includes('Edg/') ? 'msedge' : 'chrome';
let pending;
let latest = null;
let fetched = 0;
async function state(force = false) {
  if (!force && latest && Date.now() - fetched < 800) return latest;
  if (pending) return pending;
  pending = (async () => {
    try {
      const { token } = await chrome.storage.local.get('token');
      if (!token) throw Error('请先设置配对码');
      const response = await fetch('http://127.0.0.1:17461/v1/state?browser=' + browser, {
        headers: { Authorization: 'Bearer ' + token }, signal: AbortSignal.timeout(2000), cache: 'no-store'
      });
      if (!response.ok) throw Error('连接失败，请检查桌面程序和配对码');
      latest = await response.json(); fetched = Date.now();
      await chrome.action.setBadgeText({ text: latest.active ? '学习' : '就绪' });
      await chrome.action.setBadgeBackgroundColor({ color: '#16786e' });
      return latest;
    } catch (error) {
      latest = null; fetched = 0;
      await chrome.action.setBadgeText({ text: '离线' });
      return { active: false, error: error.message };
    } finally { pending = null; }
  })();
  return pending;
}
const redirecting = new Set();
async function check(tabId) {
  if (redirecting.has(tabId)) return;
  redirecting.add(tabId);
  try {
    const s = await state();
    if (!s.active) return;
    const tab = await chrome.tabs.get(tabId);
    if (!tab.url || allowedUrl(tab.url, s.rules || [])) return;
    // Re-read the tab after asynchronous work so a stale event cannot replace a newer allowed page.
    const current = await chrome.tabs.get(tabId);
    if (current.url !== tab.url) return;
    const destination = chrome.runtime.getURL('blocked.html') + '#url=' + encodeURIComponent(tab.url);
    await chrome.tabs.update(tabId, { url: destination });
  } catch { /* Closed tabs are normal. */ }
  finally { redirecting.delete(tabId); }
}
async function sweep() {
  const s = await state(true);
  if (s.active) for (const tab of await chrome.tabs.query({})) if (tab.id != null) await check(tab.id);
}
chrome.webNavigation.onCommitted.addListener(d => { if (d.frameId === 0) void check(d.tabId); });
chrome.webNavigation.onHistoryStateUpdated.addListener(d => { if (d.frameId === 0) void check(d.tabId); });
chrome.webNavigation.onReferenceFragmentUpdated.addListener(d => { if (d.frameId === 0) void check(d.tabId); });
chrome.tabs.onActivated.addListener(d => { void check(d.tabId); });
chrome.tabs.onUpdated.addListener((id, change) => { if (change.url || change.status === 'complete') void check(id); });
chrome.alarms.onAlarm.addListener(() => { void sweep(); });
chrome.runtime.onInstalled.addListener(() => { chrome.runtime.openOptionsPage(); void sweep(); });
chrome.runtime.onStartup.addListener(() => { void sweep(); });
chrome.action.onClicked.addListener(() => chrome.runtime.openOptionsPage());
chrome.storage.onChanged.addListener(() => { latest = null; void sweep(); });
chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (message.type === 'state') { state(true).then(reply); return true; }
});
chrome.alarms.create('sync', { periodInMinutes: 0.5 });
// Best effort short polling while the worker is awake. Alarms and navigation events wake it again.
setInterval(() => { void sweep(); }, 1500);
void sweep();
