use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::{
    collections::BTreeSet,
    mem::{size_of, zeroed},
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE},
    Graphics::Gdi::*,
    System::{
        Diagnostics::ToolHelp::*,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::WindowsAndMessaging::*,
};

pub fn basename(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut chars = vec![0u16; 32768];
        let mut len = chars.len() as u32;
        let result = QueryFullProcessImageNameW(handle, 0, chars.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        (result != 0).then(|| String::from_utf16_lossy(&chars[..len as usize]))
    }
}

pub fn running_apps() -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return paths;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut entry);
        while more != 0 {
            if let Some(path) = process_path(entry.th32ProcessID) {
                paths.insert(path);
            }
            more = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    paths
}

pub fn guard_foreground(allowed: &[String]) -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let path = process_path(pid)?;
        let name = basename(&path);
        let system_app = matches!(
            name.as_str(),
            "explorer"
                | "taskmgr"
                | "shellexperiencehost"
                | "startmenuexperiencehost"
                | "searchhost"
                | "textinputhost"
                | "lockapp"
                | "logonui"
                | "consent"
                | "osk"
                | "magnify"
                | "narrator"
                | "applicationframehost"
                | "systemsettings"
        ) && Path::new(&path)
            .starts_with(std::env::var_os("WINDIR").unwrap_or_default());
        if system_app
            || allowed
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(&path))
        {
            return None;
        }
        (ShowWindowAsync(window, SW_MINIMIZE) != 0).then_some(name)
    }
}

pub fn desktop_capture() -> Result<RgbaImage> {
    unsafe {
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        ensure!(
            width > 0 && height > 0 && i64::from(width) * i64::from(height) <= 80_000_000,
            "屏幕尺寸超出截图范围"
        );
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let desktop: HWND = null_mut();
        let source = GetDC(desktop);
        ensure!(!source.is_null(), "无法读取桌面");
        let target = CreateCompatibleDC(source);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bytes = null_mut();
        let bitmap = CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bytes, null_mut(), 0);
        let pixels = if !target.is_null() && !bitmap.is_null() && !bytes.is_null() {
            let previous = SelectObject(target, bitmap);
            let ok = BitBlt(
                target,
                0,
                0,
                width,
                height,
                source,
                left,
                top,
                SRCCOPY | CAPTUREBLT,
            );
            let buffer = (ok != 0).then(|| {
                let mut pixels = std::slice::from_raw_parts(
                    bytes.cast::<u8>(),
                    width as usize * height as usize * 4,
                )
                .to_vec();
                for rgba in pixels.as_chunks_mut::<4>().0 {
                    rgba.swap(0, 2);
                    rgba[3] = 255;
                }
                pixels
            });
            SelectObject(target, previous);
            buffer
        } else {
            None
        };
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !target.is_null() {
            DeleteDC(target);
        }
        ReleaseDC(desktop, source);
        RgbaImage::from_raw(width as u32, height as u32, pixels.context("屏幕截图失败")?)
            .context("无法构建截图")
    }
}

fn product_name(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let file = wide(path);
    // Query pointers reference the version buffer, which stays alive through string conversion.
    unsafe {
        let size = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
        if size == 0 || size > 2_000_000 {
            return None;
        }
        let mut buf = vec![0u32; size.div_ceil(4) as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut ptr = null_mut();
        let mut len = 0;
        let data = buf.as_ptr().cast();
        if VerQueryValueW(
            data,
            wide(r"\VarFileInfo\Translation").as_ptr(),
            &mut ptr,
            &mut len,
        ) == 0
            || len < 4
            || ptr.is_null()
        {
            return None;
        }
        let pair = ptr.cast::<[u16; 2]>().read_unaligned();
        for field in ["ProductName", "FileDescription"] {
            let key = wide(&format!(
                r"\StringFileInfo\{:04x}{:04x}\{field}",
                pair[0], pair[1]
            ));
            if VerQueryValueW(data, key.as_ptr(), &mut ptr, &mut len) != 0
                && !ptr.is_null()
                && len > 1
                && len < 1024
            {
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                    ptr.cast::<u16>(),
                    len as usize - 1,
                ));
                if !name.trim().is_empty() {
                    return Some(name.trim().chars().take(60).collect());
                }
            }
        }
    }
    None
}
pub fn app_description(path: &str) -> String {
    let name = basename(path);
    let hint = match name.as_str() {
        "msedge" | "chrome" | "firefox" | "brave" => "网页浏览器",
        "code" => "VS Code 代码编辑器",
        "wps" | "winword" => "文档编辑",
        "et" | "excel" => "电子表格",
        "wpp" | "powerpnt" => "演示文稿",
        "acrord32" | "acrobat" => "PDF 阅读器",
        "node" => "JavaScript 运行环境",
        "node_repl" => "Node 交互环境",
        "chatgpt" => "AI 助手",
        "codex" => "编程助手",
        "codex-code-mode-host" => "Codex 代码执行组件",
        "codex-computer-use-swift" => "Codex 电脑操作组件",
        "coretelemetryplugin" => "遥测组件",
        "messagingplugin" => "消息组件",
        "defendersessionhelper" => "Defender 会话组件",
        "uv" => "Python 环境管理",
        "python" | "pythonw" => "Python 运行环境",
        "explorer" => "Windows 资源管理器",
        "msedgewebview2" => "嵌入式网页组件",
        "wechat" | "weixin" => "微信",
        "notepad" => "记事本",
        _ => "",
    };
    match (product_name(path), hint) {
        (Some(product), "") => product,
        (Some(product), _) => format!("{product} · {hint}"),
        (None, "") => "未提供产品信息 · 可自填备注".into(),
        _ => hint.into(),
    }
}
