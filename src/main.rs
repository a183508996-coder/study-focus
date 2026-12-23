#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod materials;
mod mcp;
mod platform;
#[cfg(test)]
mod regression;
mod sound;
mod study;
mod ui;

use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{fs, path::PathBuf};

fn main() {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--mcp") {
        if let Err(error) = mcp::run() {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = run() {
        rfd::MessageDialog::new()
            .set_title("Study Focus")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut directory = None;
    let mut port = 17461;
    let mut demo = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") => {
                directory = Some(PathBuf::from(args.next().context("缺少数据目录")?))
            }
            Some("--port") => {
                port = args
                    .next()
                    .and_then(|arg| arg.to_str()?.parse().ok())
                    .context("端口无效")?
            }
            Some("--demo") => demo = true,
            _ => anyhow::bail!("无效的启动参数"),
        }
    }
    ensure!(!demo || directory.is_some(), "演示模式需要指定独立数据目录");
    ensure!(port >= 1024, "连接端口无效");
    let directory = directory.unwrap_or(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("找不到 Windows 应用数据目录")?)
            .join("StudyFocus"),
    );
    fs::create_dir_all(directory.join("materials/images"))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join("study-focus.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("此数据目录已由另一个 Study Focus 窗口打开")?;
    let config = ui::AppData::open(directory, port, demo)?;
    let icon =
        image::load_from_memory(include_bytes!("../extension/icons/icon-128.png"))?.into_rgba8();
    let data = egui::IconData {
        width: icon.width(),
        height: icon.height(),
        rgba: icon.into_raw(),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1050.0, 760.0])
            .with_min_inner_size([740.0, 550.0])
            .with_icon(data),
        ..Default::default()
    };
    eframe::run_native(
        "Study Focus",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, config, lock)))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}
