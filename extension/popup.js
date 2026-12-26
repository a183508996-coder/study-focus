document.querySelector('#settings').onclick = () => chrome.runtime.openOptionsPage();
async function refresh() {
  try {
    const s = await chrome.runtime.sendMessage({ type: 'state' });
    document.querySelector('#preset').textContent = s.presetName || '';
    document.querySelector('#goal').textContent = s.goal || '';
    const seconds = Math.max(0, s.openEnded ? Math.floor(s.elapsedSeconds || 0) : Math.ceil(s.remainingSeconds || 0));
    document.querySelector('#timer').textContent = `${String(Math.floor(seconds / 60)).padStart(2, '0')}:${String(seconds % 60).padStart(2, '0')}`;
    document.querySelector('#progress').value = s.progress || 0;
    document.querySelector('#progress').hidden = !!s.openEnded;
    let phase = s.error || '尚未开始学习安排';
    if (s.openEnded) phase = '自由学习 · ' + (s.paused ? '已暂停' : '正计时');
    else if (s.phase === 'study' || s.phase === 'break') phase = `第 ${s.lessonIndex}/${s.lessonCount} 节 · ${s.phase === 'break' ? '课间休息' : '学习'}${s.paused ? ' · 已暂停' : ''}`;
    else if (s.phase === 'completed') phase = '本次安排已完成';
    else if (s.phase === 'stopped') phase = '本次安排已结束';
    else if (s.active) phase = '学习进行中';
    document.querySelector('#phase').textContent = phase;
  } catch { document.querySelector('#phase').textContent = '无法连接，请打开桌面程序并检查配对。'; }
}
void refresh(); setInterval(() => { void refresh(); }, 1000);
