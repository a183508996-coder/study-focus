# Study Focus

Study Focus 是在 Windows 本机运行的学习计划工具。它支持分课计时、课间休息、软件和网页白名单、倒计时浮窗，以及截图与笔记资料库。桌面程序使用 Rust 和 egui，网页限制由 Edge / Chrome 扩展执行。

## 使用

1. 退出旧版，解压 Windows 发布包并打开 `Study Focus.exe`。程序会读取旧版预设、学习统计、资料库和配对码。Rust 版的计划与主题设置保存在新的数据文件里。
2. 在「学习计划」设置每节时长、课数、课间和白名单。非白名单软件会被最小化，保留原窗口和未保存内容。
3. 选「温和模式」可以直接暂停、结束或退出。「强制模式」会在每次开始前设置并确认本次计划的密码。暂停、提前结束和关闭窗口都要验证密码。正常完成会自动解除限制。重新打开程序时会恢复上次保存的未完成计划。
4. 在「设置与备份 → 外观」选择跟随系统、浅色或深色。主窗口、浮窗和编辑框使用同一主题。
5. 在「学习资料」搜索或按预设、类型、日期筛选截图和笔记。按 `Ctrl+Alt+S` 截图，或按 `Ctrl+Alt+N` 写笔记。可导出筛选结果或勾选项。Word 导出无需 Office，PDF 导出使用本机 Microsoft Edge。

强制模式是程序内的自控功能。系统任务管理器、强制结束进程、管理员操作和修改本地数据超出它的保护范围。请使用自己记得住的密码。学习安排保存的密码验证值使用 Argon2id 和每次独立的盐。

## 安装网页扩展

1. 打开 `edge://extensions` 或 `chrome://extensions`，开启开发人员模式。
2. 选择「加载解压缩的扩展」，并选择发布包的 `extension` 文件夹。已有旧版扩展时可以沿用；更新扩展时只保留一个启用的版本。
3. 在桌面应用「设置与备份」复制配对码，到扩展设置页保存并测试连接。
4. 把该浏览器的 exe 路径加入软件白名单，再添加需要使用的域名或网址。域名允许子域名，以斜杠结尾的网址允许该目录。

扩展限制普通窗口里的主页面。无痕窗口、内嵌浏览器与后台播放受各自的软件和浏览器行为影响。

## 本机数据

数据位于 `%LOCALAPPDATA%\StudyFocus`。其中包含预设、统计、截图、笔记、配对信息和运行中的计划。退出程序后复制完整目录即可备份。旧版和 Rust 版请不要同时运行。首次打开新版会读取旧文件，两个版本的新增统计和预设各自保存。

仓库仅包含源码、构建说明和运行资源。测试使用独立数据目录和合成资料。网页扩展与桌面程序通过 `127.0.0.1:17461` 交换计划状态。

## 从源码构建

适用于 Windows x64，需 Rust stable MSVC 工具链、Visual Studio C++ 构建工具及 Windows SDK。

```powershell
cargo test --locked --release
node --test extension/policy.test.js extension/background.test.js extension/popup.test.js extension/blocked.test.js
cargo build --locked --release
pwsh -File scripts/package.ps1
```

本机安装 Edge 后，可以用 `cargo test --locked --release native_pdf_export -- --ignored` 验证实际 PDF 导出。
独立试运行示例为 `target\release\study-focus.exe --demo --data-dir .\private\demo --port 17476`。演示模式会关闭程序和网页限制。
