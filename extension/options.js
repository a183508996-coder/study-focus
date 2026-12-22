const input = document.querySelector('#token');
input.value = (await chrome.storage.local.get('token')).token || '';
document.querySelector('#save').onclick = async () => {
  await chrome.storage.local.set({ token: input.value.trim() });
  const state = await chrome.runtime.sendMessage({ type: 'state' });
  document.querySelector('#status').textContent = state.error || '连接成功！回到桌面程序勾选浏览器，就可以开始学习。';
};
