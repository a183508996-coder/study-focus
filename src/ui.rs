mod albums;
use crate::{
    bridge::Bridge,
    materials::{self, Library, Note},
    platform,
    study::{self, Action, Phase, Profile, State, Theme},
};
use anyhow::{Context, Result, ensure};
use chrono::{Duration as Days, Local, NaiveDate};
use eframe::egui::{self, Button, Color32, RichText, ScrollArea, TextEdit, Ui};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const TICK: Duration = Duration::from_millis(200);
const CHECKPOINT: Duration = Duration::from_secs(10);

pub struct AppData {
    folder: PathBuf,
    state: State,
    library: Library,
    token: String,
    bridge: Bridge,
    demo: bool,
}

impl AppData {
    pub fn open(folder: PathBuf, port: u16, demo: bool) -> Result<Self> {
        let state = State::load(
            &folder.join("study-data-rust-v3.json"),
            &folder.join("study-data-v2.json"),
        )?;
        let library = Library::load(&folder.join("materials"))?;
        let token_path = folder.join("pairing-token.txt");
        let token = if token_path.try_exists()? {
            fs::read_to_string(&token_path)?
                .trim_start_matches('\u{feff}')
                .trim()
                .to_owned()
        } else {
            let token = format!("{}{}", study::id(), study::id());
            study::atomic_write(&token_path, token.as_bytes())?;
            token
        };
        ensure!(
            token.len() >= 16
                && token.len() <= 256
                && token.bytes().all(|byte| byte.is_ascii_graphic()),
            "配对码文件无效"
        );
        let bridge = Bridge::bind(port, token.clone())?;
        Ok(Self {
            folder,
            state,
            library,
            token,
            bridge,
            demo,
        })
    }

    fn save(&self, state: &State) -> Result<()> {
        study::save_json(&self.folder.join("study-data-rust-v3.json"), state)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Plan,
    Materials,
    History,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    All,
    Text,
    Image,
    Trash,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Period {
    All,
    Today,
    Week,
    Month,
}

impl Period {
    fn contains(self, date: NaiveDate) -> bool {
        let today = Local::now().date_naive();
        match self {
            Self::All => true,
            Self::Today => date == today,
            Self::Week => date >= today - Days::days(6) && date <= today,
            Self::Month => date >= today - Days::days(29) && date <= today,
        }
    }
}

struct Draft {
    new_title: bool,
    note: Note,
    tags: String,
    image: Option<RgbaImage>,
    preview: Option<egui::TextureHandle>,
    error: String,
}

struct Capture {
    frame: RgbaImage,
    texture: egui::TextureHandle,
    first: Option<egui::Pos2>,
    note: Note,
}

enum Prompt {
    Start {
        password: Zeroizing<String>,
        confirmation: Zeroizing<String>,
        error: String,
    },
    Authorize {
        action: Action,
        password: Zeroizing<String>,
        error: String,
    },
    DeletePreset,
}

enum FileResult {
    App(PathBuf),
    ImportPresets(Vec<Profile>),
    OpenImage(Note, RgbaImage),
    Capture(Note, RgbaImage),
    Finished(String),
    Cancelled,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PresetPack {
    version: u32,
    profiles: Vec<Profile>,
}

struct Guard {
    policy: Arc<Mutex<Option<Vec<String>>>>,
    receiver: mpsc::Receiver<String>,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
}

impl Guard {
    fn new(demo: bool, ctx: egui::Context) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        let policy: Arc<Mutex<Option<Vec<String>>>> = Arc::new(Mutex::new(None));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        if !demo {
            let (rules, stop) = (policy.clone(), shutdown.clone());
            thread::spawn(move || {
                let mut previous: Option<(String, Instant)> = None;
                while !stop.load(Ordering::Relaxed) {
                    if let Some(paths) = rules.lock().unwrap().clone()
                        && let Some(name) = platform::guard_foreground(&paths)
                    {
                        let report = previous.as_ref().is_none_or(|(last, date)| {
                            *last != name || date.elapsed().as_secs() >= 2
                        });
                        if report {
                            previous = Some((name.clone(), Instant::now()));
                            if sender.send(name).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    }
                    thread::sleep(TICK);
                }
            });
        }
        Self {
            policy,
            receiver,
            shutdown,
        }
    }

    fn publish(&self, apps: Option<Vec<String>>) {
        *self.policy.lock().unwrap() = apps;
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub struct App {
    albums: albums::Albums,
    io: AppData,
    _lock: fs::File,
    guard: Guard,
    _hotkeys: Option<GlobalHotKeyManager>,
    hotkey_status: String,
    tab: Tab,
    profile: Profile,
    app_text: String,
    site_text: String,
    url_to_test: String,
    dirty: bool,
    apps: Vec<String>,
    show_running: bool,
    toast: String,
    prompt: Option<Prompt>,
    next_password_attempt: Instant,
    close_allowed: bool,
    show_token: bool,
    last_tick: Instant,
    saved_at: Instant,
    history_profile: String,
    history_period: Period,
    query: String,
    material_profile: String,
    material_kind: Kind,
    date_from: String,
    date_to: String,
    chosen: HashSet<String>,
    current_note: Option<String>,
    export_selected: bool,
    draft: Option<Draft>,
    image_preview: Option<(String, egui::TextureHandle)>,
    capture: Option<Capture>,
    capturing: bool,
    busy: bool,
    sender: mpsc::Sender<Result<FileResult>>,
    receiver: mpsc::Receiver<Result<FileResult>>,
}

impl App {
    pub fn new(ctx: &egui::Context, io: AppData, lock: fs::File) -> Self {
        install_style(ctx);
        apply_theme(ctx, io.state.theme);
        let profile = io
            .state
            .profiles
            .iter()
            .find(|item| item.id == io.state.selected_profile_id)
            .cloned()
            .unwrap_or_default();
        let toast = if io.state.session.is_some() {
            "已恢复上次保存的计划进度。".into()
        } else {
            String::new()
        };
        let now = Instant::now();
        let (sender, receiver) = mpsc::channel();
        let mut hotkey_status = String::new();
        let hotkeys = if io.demo {
            None
        } else {
            match GlobalHotKeyManager::new() {
                Ok(manager) => {
                    if manager.register(note_hotkey()).is_err() {
                        hotkey_status.push_str("写笔记快捷键不可用。");
                    }
                    if manager.register(capture_hotkey()).is_err() {
                        hotkey_status.push_str("区域截图快捷键不可用。");
                    }
                    Some(manager)
                }
                Err(_) => {
                    hotkey_status.push_str("全局快捷键不可用，可通过按钮操作。");
                    None
                }
            }
        };
        let guard = Guard::new(io.demo, ctx.clone());
        let app = Self {
            albums: Default::default(),
            io,
            _lock: lock,
            guard,
            _hotkeys: hotkeys,
            hotkey_status,
            tab: Tab::Plan,
            app_text: profile.apps.join("\n"),
            site_text: profile.sites.join("\n"),
            profile,
            url_to_test: String::new(),
            dirty: false,
            apps: vec![],
            show_running: false,
            toast,
            prompt: None,
            next_password_attempt: now,
            close_allowed: false,
            show_token: false,
            last_tick: now,
            saved_at: now,
            history_profile: String::new(),
            history_period: Period::All,
            query: String::new(),
            material_profile: String::new(),
            material_kind: Kind::All,
            date_from: String::new(),
            date_to: String::new(),
            chosen: HashSet::new(),
            current_note: None,
            export_selected: false,
            draft: None,
            image_preview: None,
            capture: None,
            capturing: false,
            busy: false,
            sender,
            receiver,
        };
        app.publish();
        app
    }

    fn publish(&self) {
        let data = if let Some(session) = &self.io.state.session {
            self.guard
                .publish(session.active().then(|| session.profile.apps.clone()));
            json!({
                "active":session.active() && !self.io.demo,
                "phase":if session.phase == Phase::Study { "study" } else { "break" },
                "paused":session.paused, "lessonIndex":session.lesson,
                "lessonCount":session.profile.lesson_count, "remainingSeconds":session.remaining.ceil(),
                "goal":session.profile.goal, "presetName":session.profile.name,
                "rules":session.profile.sites, "progress":session.progress() * 100.0
            })
        } else {
            self.guard.publish(None);
            json!({"active":false,"phase":"idle","paused":false,"lessonIndex":0,
                "lessonCount":self.profile.lesson_count,"remainingSeconds":0,"goal":self.profile.goal,
                "presetName":self.profile.name,"progress":0,"rules":[]})
        };
        self.io.bridge.publish(data);
    }

    fn transaction(&mut self, change: impl FnOnce(&mut State)) -> Result<()> {
        let mut next = self.io.state.clone();
        change(&mut next);
        self.io.save(&next)?;
        self.io.state = next;
        self.saved_at = Instant::now();
        self.publish();
        Ok(())
    }

    fn report<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(result) => Some(result),
            Err(error) => {
                self.toast = format!("{error:#}");
                None
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        let mut completed = false;
        let mut transition = false;
        if let Some(session) = &mut self.io.state.session {
            while let Ok(app) = self.guard.receiver.try_recv() {
                session.record.distractions += 1;
                self.toast = format!("已最小化 {app}，请回到学习。");
            }
            let (phase, lesson, sound) = (session.phase, session.lesson, session.profile.sound);
            // A long interruption usually means Windows slept. Keep the saved lesson position.
            if elapsed < 30.0 {
                completed = session.advance(elapsed);
            }
            transition = completed || phase != session.phase || lesson != session.lesson;
            if transition && sound {
                session.profile.tone.play(session.profile.volume);
            }
        }
        if completed {
            self.io.state.finish("Completed");
            self.prompt = None;
            self.toast = "学习安排已完成，统计已更新。".into();
        }
        if transition || (self.io.state.session.is_some() && self.saved_at.elapsed() >= CHECKPOINT)
        {
            let result = self.io.save(&self.io.state);
            self.saved_at = now;
            self.report(result);
        }
        self.publish();
    }

    fn request_action(&mut self, action: Action, ctx: &egui::Context) {
        if self.prompt.is_some() {
            return;
        }
        let needs_password = self.io.state.session.as_ref().is_some_and(|session| {
            session.strict() && (action != Action::Pause || !session.paused)
        });
        if needs_password {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.prompt = Some(Prompt::Authorize {
                action,
                password: Zeroizing::new(String::new()),
                error: String::new(),
            });
        } else {
            let result = self.perform_action(action, None, ctx);
            self.report(result);
        }
    }

    fn perform_action(
        &mut self,
        action: Action,
        password: Option<&str>,
        ctx: &egui::Context,
    ) -> Result<()> {
        if let Some(session) = &self.io.state.session {
            session.authorize(action, password)?;
            self.transaction(|state| match action {
                Action::Pause => {
                    if let Some(session) = &mut state.session {
                        session.paused = !session.paused;
                    }
                }
                Action::Stop | Action::Exit => state.finish("Stopped"),
            })?;
            self.last_tick = Instant::now();
        }
        if action == Action::Exit {
            self.close_allowed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Ok(())
    }

    fn valid_draft(&self) -> Result<Profile> {
        let mut profile = self.profile.clone();
        profile.name = profile.name.trim().to_owned();
        profile.apps = lines(&self.app_text);
        profile.sites = lines(&self.site_text)
            .iter()
            .map(|site| study::normalize_site(site))
            .collect::<Result<_>>()?;
        profile.validate()?;
        Ok(profile)
    }

    fn preflight(&self, profile: &Profile) -> Result<()> {
        for path in &profile.apps {
            ensure!(
                Path::new(path).is_file(),
                "有白名单软件已移动或删除，请检查路径：{path}"
            );
        }
        if !profile.sites.is_empty() && !self.io.demo {
            let browsers: Vec<_> = profile
                .apps
                .iter()
                .map(|path| platform::basename(path))
                .filter(|name| matches!(name.as_str(), "chrome" | "msedge"))
                .collect();
            ensure!(
                !browsers.is_empty(),
                "配置了网页白名单，请加入 Edge 或 Chrome 的 exe"
            );
            ensure!(
                browsers
                    .iter()
                    .all(|browser| self.io.bridge.connected(browser)),
                "白名单中的浏览器尚未配对，请检查扩展"
            );
        }
        Ok(())
    }

    fn start(&mut self, password: Option<&str>) -> Result<()> {
        ensure!(self.io.state.session.is_none(), "已有计划正在运行");
        let profile = self.valid_draft()?;
        self.preflight(&profile)?;
        let session = study::Session::new(profile, password)?;
        self.transaction(|state| state.session = Some(session))?;
        self.last_tick = Instant::now();
        self.toast = "学习安排已开始。".into();
        Ok(())
    }

    fn start_clicked(&mut self) {
        let validation = self
            .valid_draft()
            .and_then(|profile| self.preflight(&profile));
        if self.report(validation).is_none() {
            return;
        }
        if self.io.state.strict_preference {
            self.prompt = Some(Prompt::Start {
                password: Zeroizing::new(String::new()),
                confirmation: Zeroizing::new(String::new()),
                error: String::new(),
            });
        } else {
            let result = self.start(None);
            self.report(result);
        }
    }

    fn load_profile(&mut self, profile: Profile) {
        self.app_text = profile.apps.join("\n");
        self.site_text = profile.sites.join("\n");
        self.profile = profile;
        self.dirty = false;
    }

    fn select_profile(&mut self, id: &str) {
        if self.dirty {
            self.toast = "请先保存当前预设，或点击「还原未保存修改」。".into();
            return;
        }
        if let Some(profile) = self
            .io
            .state
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
        {
            let result = self.transaction(|state| state.selected_profile_id = profile.id.clone());
            if self.report(result).is_some() {
                self.load_profile(profile);
            }
        }
    }

    fn save_profile(&mut self, as_new: bool) -> Result<()> {
        let mut profile = self.valid_draft()?;
        if as_new {
            profile.id = study::id();
        }
        self.transaction(|state| {
            if let Some(old) = state.profiles.iter_mut().find(|old| old.id == profile.id) {
                *old = profile.clone();
            } else {
                state.profiles.push(profile.clone());
            }
            state.selected_profile_id = profile.id.clone();
        })?;
        self.load_profile(profile);
        self.toast = "预设已保存。".into();
        Ok(())
    }

    fn worker(
        &mut self,
        ctx: &egui::Context,
        task: impl FnOnce() -> Result<FileResult> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let ctx = ctx.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("后台操作失败")));
            let _ = sender.send(result);
            ctx.request_repaint();
        });
    }

    fn handle_worker(&mut self, ctx: &egui::Context) {
        let Ok(result) = self.receiver.try_recv() else {
            return;
        };
        self.busy = false;
        if self.capturing {
            self.capturing = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        match self.report(result) {
            Some(FileResult::App(path)) => self.add_app(&path.to_string_lossy()),
            Some(FileResult::ImportPresets(profiles)) => {
                let count = profiles.len();
                let result = self.transaction(|state| state.profiles.extend(profiles));
                if self.report(result).is_some() {
                    self.toast = format!("已导入 {count} 个预设。");
                }
            }
            Some(FileResult::OpenImage(note, photo)) => self.set_draft(ctx, note, Some(photo)),
            Some(FileResult::Capture(note, frame)) => {
                let texture = texture(ctx, "capture", &frame);
                self.capture = Some(Capture {
                    frame,
                    texture,
                    first: None,
                    note,
                });
            }
            Some(FileResult::Finished(message)) => self.toast = message,
            _ => {}
        }
    }

    fn note_context(&self) -> Note {
        Note::new(&self.profile, self.io.state.session.as_ref())
    }

    fn can_capture(&self) -> bool {
        !self.albums.modal()
            && !self.busy
            && self.prompt.is_none()
            && self.draft.is_none()
            && self.capture.is_none()
    }

    fn write_note(&mut self, ctx: &egui::Context) {
        if self.can_capture() && self.flush_remarks() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.set_draft(ctx, self.note_context(), None);
        }
    }

    fn capture(&mut self, ctx: &egui::Context) {
        if !self.can_capture() {
            return;
        }
        if !self.flush_remarks() {
            return;
        }
        self.capturing = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        ctx.send_viewport_cmd_to(float_id(), egui::ViewportCommand::Visible(false));
        let note = self.note_context();
        self.worker(ctx, move || {
            thread::sleep(Duration::from_millis(400));
            Ok(FileResult::Capture(note, platform::desktop_capture()?))
        });
    }

    fn set_draft(&mut self, ctx: &egui::Context, mut note: Note, image: Option<RgbaImage>) {
        self.tab = Tab::Materials;
        let preview = image
            .as_ref()
            .map(|image| texture(ctx, "note-editor", image));
        if image.is_some() {
            note.title = self.io.library.current_title.clone();
        }
        let tags = note.tags.join(", ");
        self.draft = Some(Draft {
            new_title: note.title.is_empty(),
            note,
            tags,
            image,
            preview,
            error: String::new(),
        });
    }

    fn add_app(&mut self, path: &str) {
        if !self
            .app_text
            .lines()
            .any(|line| line.eq_ignore_ascii_case(path))
        {
            self.app_text = format!("{}\n{path}", self.app_text.trim())
                .trim()
                .to_owned();
            self.dirty = true;
        }
    }
}

fn note_hotkey() -> HotKey {
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyN)
}
fn capture_hotkey() -> HotKey {
    HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyS)
}
fn float_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("study-timer")
}

fn lines(value: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && seen.insert(*line))
        .map(str::to_owned)
        .collect()
}

fn texture(ctx: &egui::Context, name: &str, image: &RgbaImage) -> egui::TextureHandle {
    // Downscale only the UI preview. Cropping and file export retain source pixels.
    let preview = if image.width().max(image.height()) > 3072 {
        let factor = 3072.0 / image.width().max(image.height()) as f32;
        Some(image::imageops::resize(
            image,
            (image.width() as f32 * factor).ceil() as u32,
            (image.height() as f32 * factor).ceil() as u32,
            image::imageops::FilterType::Triangle,
        ))
    } else {
        None
    };
    let image = preview.as_ref().unwrap_or(image);
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
}

fn install_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()));
    for font in ["msyh.ttc", "msjh.ttc", "simsun.ttc"] {
        if let Ok(bytes) = fs::read(windows.join("Fonts").join(font)) {
            fonts
                .font_data
                .insert(font.into(), egui::FontData::from_owned(bytes).into());
            for fallbacks in fonts.families.values_mut() {
                fallbacks.push(font.into());
            }
        }
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(9.0, 8.0);
        style.spacing.button_padding = egui::vec2(13.0, 7.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(25.0));
    });
    for (theme, background, surface, input, text, muted, accent) in [
        (
            egui::Theme::Light,
            [242, 246, 250],
            [255, 255, 255],
            [255, 255, 255],
            [24, 42, 56],
            [71, 93, 108],
            [163, 223, 217],
        ),
        (
            egui::Theme::Dark,
            [20, 27, 35],
            [28, 38, 48],
            [17, 24, 32],
            [231, 239, 245],
            [164, 187, 202],
            [24, 119, 122],
        ),
    ] {
        let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
        ctx.style_mut_of(theme, |style| {
            let visuals = &mut style.visuals;
            visuals.panel_fill = rgb(background);
            visuals.window_fill = rgb(surface);
            visuals.extreme_bg_color = rgb(input);
            visuals.override_text_color = Some(rgb(text));
            visuals.weak_text_color = Some(rgb(muted));
            visuals.selection.bg_fill = rgb(accent);
            visuals.selection.stroke.color = rgb(text);
            for widget in [
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
            ] {
                widget.corner_radius = egui::CornerRadius::same(6);
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(TICK);
        self.tick();
        self.handle_worker(ctx);
        if ctx.input(|input| input.viewport().close_requested()) && !self.close_allowed {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.busy || self.draft.is_some() || self.capture.is_some() {
                self.toast = "请先完成当前操作。".into();
            } else {
                if self.flush_remarks() {
                    self.request_action(Action::Exit, ctx);
                }
            }
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed && event.id == note_hotkey().id() {
                self.write_note(ctx);
            }
            if event.state == HotKeyState::Pressed && event.id == capture_hotkey().id() {
                self.capture(ctx);
            }
        }
        if self.capture.is_some() {
            self.draw_crop(ctx);
            return;
        }
        self.floating(ctx);
        egui::TopBottomPanel::top("main-header").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new("Study Focus").strong());
                ui.weak(env!("CARGO_PKG_VERSION"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("写笔记").on_hover_text("Ctrl+Alt+N").clicked() {
                        self.write_note(ctx);
                    }
                    if ui.button("区域截图").on_hover_text("Ctrl+Alt+S").clicked() {
                        self.capture(ctx);
                    }
                });
            });
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                for (tab, name) in [
                    (Tab::Plan, "学习计划"),
                    (Tab::Materials, "学习资料"),
                    (Tab::History, "学习统计"),
                    (Tab::Settings, "设置与备份"),
                ] {
                    ui.selectable_value(&mut self.tab, tab, name);
                }
            });
            ui.add_space(5.0);
        });
        egui::TopBottomPanel::bottom("main-status").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.weak(if self.io.demo {
                    "演示模式"
                } else {
                    "数据保存在本机"
                });
                if self.busy {
                    ui.spinner();
                }
                if !self.toast.is_empty() {
                    ui.label(&self.toast);
                }
            });
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(16))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt("page-scroll")
                    .show(ui, |ui| match self.tab {
                        Tab::Plan => self.plan(ui),
                        Tab::Materials => self.library(ui),
                        Tab::History => self.history(ui),
                        Tab::Settings => self.settings(ui),
                    });
            });
        if self.tab != Tab::Materials {
            self.flush_remarks();
        }
        self.show_prompt(ctx);
        self.note_editor(ctx);
        self.album_dialogs(ctx);
    }
}

impl App {
    fn plan(&mut self, ui: &mut Ui) {
        let running = self.io.state.session.is_some();
        let ctx = ui.ctx().clone();
        egui::Frame::group(ui.style())
            .fill(ui.visuals().window_fill)
            .inner_margin(18)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if let Some(session) = &self.io.state.session {
                    let paused = session.paused;
                    let may_skip = session.phase == Phase::Rest && !paused;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(time_text(session.remaining))
                                .monospace()
                                .size(44.0)
                                .strong(),
                        );
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&session.profile.goal).size(19.0));
                            ui.weak(session_label(session));
                        });
                    });
                    ui.add(
                        egui::ProgressBar::new(session.progress() as f32)
                            .desired_width(ui.available_width())
                            .show_percentage(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(if paused { "继续学习" } else { "暂停" })
                            .clicked()
                        {
                            self.request_action(Action::Pause, &ctx);
                        }
                        if ui.button("结束本次计划").clicked() {
                            self.request_action(Action::Stop, &ctx);
                        }
                        if may_skip && ui.button("结束休息").clicked() {
                            let result = self.transaction(|state| {
                                if let Some(session) = &mut state.session {
                                    session.skip_rest();
                                }
                            });
                            self.report(result);
                        }
                    });
                    if self.io.state.session.as_ref().is_some_and(|session| {
                        session.active()
                            && !session.profile.sites.is_empty()
                            && session
                                .profile
                                .apps
                                .iter()
                                .map(|app| platform::basename(app))
                                .any(|browser| {
                                    matches!(browser.as_str(), "chrome" | "msedge")
                                        && !self.io.bridge.connected(&browser)
                                })
                    }) {
                        ui.label("浏览器扩展已离线，网页限制可能暂时失效。");
                    }
                } else {
                    ui.heading("准备开始");
                    ui.label(&self.profile.goal);
                    ui.horizontal_wrapped(|ui| {
                        let mut strict = self.io.state.strict_preference;
                        ui.selectable_value(&mut strict, false, "温和模式");
                        ui.selectable_value(&mut strict, true, "强制模式");
                        if strict != self.io.state.strict_preference {
                            let result = self.transaction(|state| state.strict_preference = strict);
                            self.report(result);
                        }
                        if ui.button(RichText::new("开始学习").strong()).clicked() {
                            self.start_clicked();
                        }
                    });
                    if self.io.state.strict_preference {
                        ui.weak("开始时为本次计划设置密码。暂停、提前结束和退出需要验证密码。");
                    }
                }
            });
        ui.add_space(8.0);
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut selection = self.io.state.selected_profile_id.clone();
                profile_combo(
                    ui,
                    "plan-profile",
                    &mut selection,
                    &self.io.state.profiles,
                    false,
                );
                if selection != self.io.state.selected_profile_id {
                    self.select_profile(&selection);
                }
                if ui.button("新建预设").clicked() && !self.dirty {
                    self.load_profile(Profile::default());
                    self.dirty = true;
                }
                if ui.button("保存").clicked() {
                    let result = self.save_profile(false);
                    self.report(result);
                }
                if ui.button("另存为新预设").clicked() {
                    let result = self.save_profile(true);
                    self.report(result);
                }
                if self.dirty && ui.button("还原未保存修改").clicked() {
                    let id = self.io.state.selected_profile_id.clone();
                    self.dirty = false;
                    self.select_profile(&id);
                }
                if ui
                    .add_enabled(
                        self.io.state.profiles.len() > 1 && !self.dirty,
                        Button::new("删除预设"),
                    )
                    .clicked()
                {
                    self.prompt = Some(Prompt::DeletePreset);
                }
            });
            ui.columns(2, |columns| {
                let ui = &mut columns[0];
                ui.label("预设名称");
                self.dirty |= ui.text_edit_singleline(&mut self.profile.name).changed();
                ui.label("学习目标");
                self.dirty |= ui
                    .add(TextEdit::multiline(&mut self.profile.goal).desired_rows(2))
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    ui.label("每节分钟");
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.profile.lesson_minutes).range(1..=240))
                        .changed();
                    ui.label("课数");
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.profile.lesson_count).range(1..=12))
                        .changed();
                    ui.label("课间分钟");
                    self.dirty |= ui
                        .add(egui::DragValue::new(&mut self.profile.break_minutes).range(0..=60))
                        .changed();
                });
                self.dirty |= ui
                    .checkbox(&mut self.profile.free_break, "课间休息自由使用电脑")
                    .changed();
                self.dirty |= ui
                    .checkbox(&mut self.profile.sound, "阶段切换提示音")
                    .changed();
                ui.add_enabled_ui(self.profile.sound, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt("reminder-tone")
                            .selected_text(self.profile.tone.label())
                            .show_ui(ui, |ui| {
                                for tone in crate::sound::Tone::ALL {
                                    self.dirty |= ui
                                        .selectable_value(
                                            &mut self.profile.tone,
                                            tone,
                                            tone.label(),
                                        )
                                        .changed();
                                }
                            });
                        if ui
                            .add_enabled(self.profile.volume > 0, Button::new("试听"))
                            .clicked()
                        {
                            self.profile.tone.play(self.profile.volume);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("音量");
                        self.dirty |= ui
                            .add(egui::Slider::new(&mut self.profile.volume, 0..=100).suffix("%"))
                            .changed();
                    });
                });
                ui.separator();
                ui.label("软件白名单 · 每行一个 exe 路径");
                self.dirty |= ui
                    .add(
                        TextEdit::multiline(&mut self.app_text)
                            .desired_width(f32::INFINITY)
                            .desired_rows(4),
                    )
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!self.busy, Button::new("添加软件"))
                        .clicked()
                    {
                        self.worker(&ctx, || {
                            Ok(rfd::FileDialog::new()
                                .add_filter("Windows 程序", &["exe"])
                                .pick_file()
                                .map_or(FileResult::Cancelled, FileResult::App))
                        });
                    }
                    if ui.button("查找正在运行的程序").clicked() {
                        self.apps = platform::running_apps().into_iter().collect();
                        self.show_running = true;
                    }
                });
                let ui = &mut columns[1];
                ui.label("网页白名单 · 每行一个域名或网址");
                self.dirty |= ui
                    .add(
                        TextEdit::multiline(&mut self.site_text)
                            .desired_width(f32::INFINITY)
                            .desired_rows(9),
                    )
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.url_to_test)
                            .hint_text("输入要测试的网址")
                            .desired_width(230.0),
                    );
                    if ui.button("测试规则").clicked() {
                        let result = self
                            .valid_draft()
                            .map(|profile| study::allowed_site(&self.url_to_test, &profile.sites));
                        if let Some(allowed) = self.report(result) {
                            self.toast = if allowed {
                                "此网址允许访问。"
                            } else {
                                "此网址会被拦回。"
                            }
                            .into();
                        }
                    }
                });
                if ui.button("开始前检查").clicked() {
                    let result = self
                        .valid_draft()
                        .and_then(|profile| self.preflight(&profile));
                    if self.report(result).is_some() {
                        self.toast = "开始前检查通过。".into();
                    }
                }
            });
        });
        if self.show_running {
            let mut open = self.show_running;
            let mut added = None;
            egui::Window::new("添加正在运行的软件")
                .open(&mut open)
                .show(&ctx, |ui| {
                    ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        for path in &self.apps {
                            if ui
                                .button(platform::basename(path))
                                .on_hover_text(path)
                                .clicked()
                            {
                                added = Some(path.clone());
                            }
                        }
                    });
                });
            self.show_running = open && added.is_none();
            if let Some(path) = added {
                self.add_app(&path);
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.heading("外观");
        let mut theme = self.io.state.theme;
        ui.horizontal_wrapped(|ui| {
            for (value, label) in [
                (Theme::System, "跟随系统"),
                (Theme::Light, "浅色"),
                (Theme::Dark, "深色"),
            ] {
                ui.selectable_value(&mut theme, value, label);
            }
        });
        if theme != self.io.state.theme {
            let result = self.transaction(|state| state.theme = theme);
            if self.report(result).is_some() {
                apply_theme(&ctx, theme);
            }
        }
        let mut floating = self.io.state.show_floating;
        let mut topmost = self.io.state.floating_topmost;
        let change = ui.checkbox(&mut floating, "显示倒计时浮窗").changed()
            | ui.checkbox(&mut topmost, "浮窗置顶").changed();
        if change {
            let result = self.transaction(|state| {
                state.show_floating = floating;
                state.floating_topmost = topmost;
            });
            self.report(result);
        }
        ui.separator();
        ui.heading("浏览器扩展");
        for (browser, label) in [("msedge", "Microsoft Edge"), ("chrome", "Google Chrome")] {
            ui.label(format!(
                "{label} · {}",
                if self.io.bridge.connected(browser) {
                    "已连接"
                } else {
                    "未连接"
                }
            ));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("复制配对码").clicked() {
                ctx.copy_text(self.io.token.clone());
                self.toast = "配对码已复制。".into();
            }
            ui.checkbox(&mut self.show_token, "显示配对码");
        });
        if self.show_token {
            ui.monospace(&self.io.token);
        }
        ui.separator();
        ui.heading("MCP 学习助手");
        ui.label("将配置粘贴到支持 MCP 的客户端。客户端可以查询备注、按编号读取截图、生成复习提示词和导出文档。");
        ui.horizontal_wrapped(|ui| {
            let title = &self.io.library.current_title;
            for (label, scoped) in [("复制当前标题配置", true), ("复制全部截图配置", false)]
            {
                if ui
                    .add_enabled(!scoped || !title.is_empty(), Button::new(label))
                    .clicked()
                    && let Ok(exe) = std::env::current_exe()
                {
                    let args = if scoped {
                        vec!["--mcp", "--title", title.as_str()]
                    } else {
                        vec!["--mcp"]
                    };
                    let config = json!({"mcpServers":{"study-focus":{"command":exe,"args":args}}});
                    ctx.copy_text(config.to_string());
                    self.toast = "已复制 MCP 配置。".into();
                }
            }
        });
        if !self.io.library.current_title.is_empty() {
            ui.weak(format!("当前标题 · {}", self.io.library.current_title));
        }
        ui.separator();
        ui.heading("预设备份");
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.busy, Button::new("导出全部预设"))
                .clicked()
            {
                let profiles = self.io.state.profiles.clone();
                self.worker(&ctx, move || {
                    let Some(path) = rfd::FileDialog::new()
                        .set_file_name("study-presets.json")
                        .add_filter("JSON", &["json"])
                        .save_file()
                    else {
                        return Ok(FileResult::Cancelled);
                    };
                    study::atomic_write(
                        &path,
                        &serde_json::to_vec_pretty(&PresetPack {
                            version: 1,
                            profiles,
                        })?,
                    )?;
                    Ok(FileResult::Finished("预设已导出。".into()))
                });
            }
            if ui
                .add_enabled(
                    !self.busy && self.io.state.session.is_none(),
                    Button::new("导入预设"),
                )
                .clicked()
            {
                self.worker(&ctx, || {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("JSON", &["json"])
                        .pick_file()
                    else {
                        return Ok(FileResult::Cancelled);
                    };
                    ensure!(fs::metadata(&path)?.len() <= 10_000_000, "预设文件过大");
                    let pack: PresetPack = serde_json::from_slice(&fs::read(path)?)?;
                    ensure!(
                        pack.version == 1 && pack.profiles.len() <= 200,
                        "不支持的预设文件"
                    );
                    let mut profiles = pack.profiles;
                    for profile in &mut profiles {
                        profile.validate()?;
                        profile.id = study::id();
                    }
                    Ok(FileResult::ImportPresets(profiles))
                });
            }
        });
        ui.weak(format!("数据目录  {}", self.io.folder.display()));
        if !self.hotkey_status.is_empty() {
            ui.label(&self.hotkey_status);
        }
    }

    fn show_prompt(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("plan-confirmation")).show(ctx, |ui| {
            ui.set_min_width(340.0);
            let ready = Instant::now() >= self.next_password_attempt;
            match &mut prompt {
                Prompt::Start {
                    password,
                    confirmation,
                    error,
                } => {
                    ui.heading("设置本次计划密码");
                    ui.label("开始后，暂停、提前结束或退出程序需输入此密码。");
                    password_field(ui, password, "计划密码", "new-password");
                    submit |= password_field(ui, confirmation, "再次输入", "new-confirmation");
                    if !error.is_empty() {
                        ui.label(error.as_str());
                    }
                    submit |= ui.button("开始强制模式").clicked();
                }
                Prompt::Authorize {
                    action,
                    password,
                    error,
                } => {
                    ui.heading(match action {
                        Action::Pause => "验证密码后暂停",
                        Action::Stop => "验证密码后结束",
                        Action::Exit => "验证密码后退出",
                    });
                    submit |=
                        password_field(ui, password, "输入本次计划密码", "authorize-password")
                            && ready;
                    if !error.is_empty() {
                        ui.label(error.as_str());
                    }
                    submit |= ui.add_enabled(ready, Button::new("确认")).clicked();
                }
                Prompt::DeletePreset => {
                    ui.heading("删除当前预设？");
                    ui.label("该预设的统计和学习资料会保留。");
                    submit = ui.button("删除预设").clicked();
                }
            }
            cancel = ui.button("取消").clicked();
        });
        if cancel || modal.should_close() {
            return;
        }
        if submit {
            let result = match &mut prompt {
                Prompt::Start {
                    password,
                    confirmation,
                    error,
                } => {
                    let result = if password.as_str() == confirmation.as_str() {
                        self.start(Some(password.as_str()))
                    } else {
                        Err(anyhow::anyhow!("两次输入的密码不一致"))
                    };
                    if let Err(message) = &result {
                        *error = format!("{message:#}");
                    }
                    result
                }
                Prompt::Authorize {
                    action,
                    password,
                    error,
                } => {
                    let result = self.perform_action(*action, Some(password.as_str()), ctx);
                    if let Err(message) = &result {
                        *error = format!("{message:#}");
                        self.next_password_attempt = Instant::now() + Duration::from_secs(2);
                        *password = Zeroizing::new(String::new());
                    }
                    result
                }
                Prompt::DeletePreset => {
                    let id = self.profile.id.clone();
                    let result = self.transaction(|state| {
                        state.profiles.retain(|profile| profile.id != id);
                        state.selected_profile_id = state.profiles[0].id.clone();
                    });
                    if result.is_ok() {
                        self.load_profile(self.io.state.profiles[0].clone());
                    }
                    if let Err(error) = &result {
                        self.toast = format!("{error:#}");
                    }
                    result
                }
            };
            if result.is_ok() {
                return;
            }
        }
        self.prompt = Some(prompt);
    }

    fn floating(&mut self, ctx: &egui::Context) {
        if self.capturing || self.capture.is_some() || !self.io.state.show_floating {
            return;
        }
        let Some(session) = &self.io.state.session else {
            return;
        };
        let label = session_label(session);
        let clock = time_text(session.remaining);
        let paused = session.paused;
        let progress = session.progress();
        let mut builder = egui::ViewportBuilder::default()
            .with_title("Study Focus · 倒计时")
            .with_inner_size([340.0, 175.0])
            .with_resizable(false)
            .with_window_level(if self.io.state.floating_topmost {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            });
        if let (Some(x), Some(y)) = (self.io.state.floating_left, self.io.state.floating_top) {
            // Position applies at creation only. Moving the viewport must not snap it back.
            if !ctx.input(|input| input.raw.viewports.contains_key(&float_id())) {
                builder = builder.with_position([x, y]);
            }
        }
        let (action, close, position) =
            ctx.show_viewport_immediate(float_id(), builder, |float, class| {
                if class == egui::ViewportClass::Embedded {
                    return (None, false, None);
                }
                float.request_repaint_after(TICK);
                let mut action = None;
                egui::CentralPanel::default().show(float, |ui| {
                    ui.weak(&label);
                    ui.label(RichText::new(&clock).monospace().size(33.0).strong());
                    ui.add(egui::ProgressBar::new(progress as f32));
                    ui.horizontal(|ui| {
                        for (name, key) in [
                            (if paused { "继续" } else { "暂停" }, 1),
                            ("主窗口", 2),
                            ("截图", 3),
                            ("笔记", 4),
                        ] {
                            if ui.button(name).clicked() {
                                action = Some(key);
                            }
                        }
                    });
                });
                let close = float.input(|input| input.viewport().close_requested());
                let position =
                    float.input(|input| input.viewport().outer_rect.map(|rect| rect.min));
                (action, close, position)
            });
        if let Some(position) = position.filter(|position| position.is_finite()) {
            self.io.state.floating_left = Some(position.x);
            self.io.state.floating_top = Some(position.y);
        }
        if close {
            let result = self.transaction(|state| state.show_floating = false);
            self.report(result);
        }
        match action {
            Some(1) => self.request_action(Action::Pause, ctx),
            Some(2) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            Some(3) => self.capture(ctx),
            Some(4) => self.write_note(ctx),
            _ => {}
        }
    }
}

fn profile_combo(ui: &mut Ui, key: &str, selected: &mut String, profiles: &[Profile], all: bool) {
    let label = profiles
        .iter()
        .find(|profile| profile.id == *selected)
        .map(|profile| profile.name.as_str())
        .unwrap_or(if all { "全部预设" } else { "选择预设" });
    egui::ComboBox::from_id_salt(key)
        .selected_text(label)
        .show_ui(ui, |ui| {
            if all {
                ui.selectable_value(selected, String::new(), "全部预设");
            }
            for profile in profiles {
                ui.selectable_value(selected, profile.id.clone(), &profile.name);
            }
        });
}

fn password_field(ui: &mut Ui, value: &mut String, hint: &str, id: &str) -> bool {
    let response = ui.add(
        TextEdit::singleline(value)
            .id_salt(id)
            .password(true)
            .hint_text(hint)
            .char_limit(128)
            .desired_width(320.0),
    );
    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

fn time_text(seconds: f64) -> String {
    let seconds = seconds.ceil().max(0.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn session_label(session: &study::Session) -> String {
    format!(
        "{} · 第 {}/{} 节 · {}{} · {}",
        session.profile.name,
        session.lesson,
        session.profile.lesson_count,
        if session.phase == Phase::Rest {
            "休息"
        } else {
            "学习"
        },
        if session.paused {
            "（已暂停）"
        } else {
            ""
        },
        if session.strict() {
            "强制模式"
        } else {
            "温和模式"
        },
    )
}

impl App {
    fn history(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.heading("学习统计");
        ui.horizontal_wrapped(|ui| {
            profile_combo(
                ui,
                "history-profile",
                &mut self.history_profile,
                &self.io.state.profiles,
                true,
            );
            for (period, label) in [
                (Period::All, "全部"),
                (Period::Today, "今天"),
                (Period::Week, "近 7 天"),
                (Period::Month, "近 30 天"),
            ] {
                ui.selectable_value(&mut self.history_period, period, label);
            }
        });
        let records: Vec<_> = self
            .io
            .state
            .history
            .iter()
            .rev()
            .filter(|record| {
                (self.history_profile.is_empty() || record.profile_id == self.history_profile)
                    && self.history_period.contains(record.started_at.date_naive())
            })
            .collect();
        let focus: f64 = records.iter().map(|record| record.focus_seconds).sum();
        let rest: f64 = records.iter().map(|record| record.break_seconds).sum();
        let lessons: u32 = records.iter().map(|record| record.completed_lessons).sum();
        let distractions: u32 = records.iter().map(|record| record.distractions).sum();
        ui.label(
            RichText::new(format!(
                "学习 {:.1} 分钟　休息 {:.1} 分钟　完成 {lessons} 节",
                focus / 60.0,
                rest / 60.0
            ))
            .size(18.0),
        );
        ui.weak(format!(
            "{} 次学习安排 · {} 次分心提醒",
            records.len(),
            distractions
        ));
        let today = Local::now().date_naive();
        let totals: Vec<_> = (0..7)
            .rev()
            .map(|days| {
                let date = today - Days::days(days);
                let minutes: f64 = records
                    .iter()
                    .filter(|record| record.started_at.date_naive() == date)
                    .map(|record| record.focus_seconds / 60.0)
                    .sum();
                (date, minutes)
            })
            .collect();
        let maximum = totals
            .iter()
            .map(|(_, minutes)| *minutes)
            .fold(1.0, f64::max);
        egui::Grid::new("week-chart").show(ui, |ui| {
            for (date, minutes) in totals {
                ui.label(date.format("%m-%d").to_string());
                ui.add(
                    egui::ProgressBar::new((minutes / maximum) as f32)
                        .desired_width(200.0)
                        .text(format!("{minutes:.1} 分钟")),
                );
                ui.end_row();
            }
        });
        if ui
            .add_enabled(
                !self.busy && !records.is_empty(),
                Button::new("导出当前统计 CSV"),
            )
            .clicked()
        {
            let records = records
                .iter()
                .map(|record| {
                    let mut record = (*record).clone();
                    if let Some(profile) = self
                        .io
                        .state
                        .profiles
                        .iter()
                        .find(|profile| profile.id == record.profile_id)
                    {
                        record.profile_name = profile.name.clone();
                    }
                    record
                })
                .collect::<Vec<_>>();
            self.worker(&ctx, move || history_csv(records));
            return;
        }
        ui.separator();
        for record in records.into_iter().take(100) {
            let name = self
                .io
                .state
                .profiles
                .iter()
                .find(|profile| profile.id == record.profile_id)
                .map(|profile| &profile.name)
                .unwrap_or(&record.profile_name);
            let status = match record.status.as_str() {
                "Completed" => "已完成",
                "Stopped" => "已结束",
                "Interrupted" => "中断",
                _ => "进行中",
            };
            ui.label(format!(
                "{}  ·  {name}  ·  {:.1} 分钟  ·  {}/{} 节  ·  {status}",
                record.started_at.format("%Y-%m-%d %H:%M"),
                record.focus_seconds / 60.0,
                record.completed_lessons,
                record.planned_lessons
            ));
            if !record.goal.is_empty() {
                ui.weak(&record.goal);
            }
        }
    }

    fn filtered_note_ids(&self) -> Vec<String> {
        let from = parse_date(&self.date_from).ok().flatten();
        let to = parse_date(&self.date_to).ok().flatten();
        let mut notes: Vec<_> = self
            .io
            .library
            .notes
            .iter()
            .filter(|note| {
                note.is_deleted == (self.material_kind == Kind::Trash)
                    && (self.material_profile.is_empty()
                        || note.profile_id == self.material_profile)
                    && (self.material_kind != Kind::Text || note.image_file.is_none())
                    && (self.material_kind != Kind::Image || note.image_file.is_some())
                    && from.is_none_or(|date| date <= note.created_at.date_naive())
                    && to.is_none_or(|date| date >= note.created_at.date_naive())
                    && note.matches(&self.query, &self.io.state.profiles)
            })
            .collect();
        notes.sort_by_key(|note| std::cmp::Reverse(note.created_at));
        notes.into_iter().map(|note| note.id.clone()).collect()
    }

    fn import_picture(&mut self, ctx: &egui::Context) {
        let note = self.note_context();
        self.worker(ctx, move || {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("图片", &["png", "jpg", "jpeg", "webp", "bmp"])
                .pick_file()
            else {
                return Ok(FileResult::Cancelled);
            };
            Ok(FileResult::OpenImage(note, materials::import_image(&path)?))
        });
    }
    fn all_materials(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            if ui.button("写笔记").clicked() {
                self.write_note(&ctx);
            }
            if ui.button("区域截图").clicked() {
                self.capture(&ctx);
            }
            if ui
                .add_enabled(self.can_capture(), Button::new("导入图片"))
                .clicked()
            {
                self.import_picture(&ctx);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("搜索标题、正文、标签")
                    .desired_width(210.0),
            );
            let mut profiles = self.io.state.profiles.clone();
            for note in &self.io.library.notes {
                if !note.profile_id.is_empty()
                    && !profiles.iter().any(|profile| profile.id == note.profile_id)
                {
                    profiles.push(Profile {
                        id: note.profile_id.clone(),
                        name: note.profile_name.clone(),
                        ..Default::default()
                    });
                }
            }
            profile_combo(
                ui,
                "library-profile",
                &mut self.material_profile,
                &profiles,
                true,
            );
            egui::ComboBox::from_id_salt("kind")
                .selected_text(match self.material_kind {
                    Kind::All => "全部资料",
                    Kind::Text => "仅笔记",
                    Kind::Image => "含截图",
                    Kind::Trash => "回收站",
                })
                .show_ui(ui, |ui| {
                    for (kind, label) in [
                        (Kind::All, "全部资料"),
                        (Kind::Text, "仅笔记"),
                        (Kind::Image, "含截图"),
                        (Kind::Trash, "回收站"),
                    ] {
                        ui.selectable_value(&mut self.material_kind, kind, label);
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("日期");
            ui.add(
                TextEdit::singleline(&mut self.date_from)
                    .hint_text("起始 YYYY-MM-DD")
                    .desired_width(140.0),
            );
            ui.add(
                TextEdit::singleline(&mut self.date_to)
                    .hint_text("结束 YYYY-MM-DD")
                    .desired_width(140.0),
            );
            if ui.button("清除筛选").clicked() {
                self.query.clear();
                self.material_profile.clear();
                self.material_kind = Kind::All;
                self.date_from.clear();
                self.date_to.clear();
            }
        });
        let valid_dates = match (parse_date(&self.date_from), parse_date(&self.date_to)) {
            (Ok(Some(from)), Ok(Some(to))) => from <= to,
            (Ok(_), Ok(_)) => true,
            _ => false,
        };
        if !valid_dates {
            ui.label("请填写有效的日期范围。");
        }
        let ids = if valid_dates {
            self.filtered_note_ids()
        } else {
            vec![]
        };
        let keys: HashSet<_> = ids.iter().collect();
        let mut notes: Vec<_> = self
            .io
            .library
            .notes
            .iter()
            .filter(|note| keys.contains(&note.id))
            .collect();
        notes.sort_by_key(|note| std::cmp::Reverse(note.created_at));
        // Release the library borrow before rendering controls that can edit it.
        let notes: Vec<_> = notes.into_iter().cloned().collect();
        ui.weak(format!("{} 条资料", notes.len()));
        ui.columns(2, |columns| {
            let ui = &mut columns[0];
            ScrollArea::vertical()
                .id_salt("note-list")
                .max_height(370.0)
                .show(ui, |ui| {
                    for note in &notes {
                        ui.horizontal(|ui| {
                            let mut checked = self.chosen.contains(&note.id);
                            if ui
                                .checkbox(&mut checked, "")
                                .on_hover_text("选中用于导出")
                                .changed()
                            {
                                if checked {
                                    self.chosen.insert(note.id.clone());
                                } else {
                                    self.chosen.remove(&note.id);
                                }
                            }
                            let label = format!(
                                "{}  {}",
                                if note.image_file.is_some() {
                                    "截图"
                                } else {
                                    "笔记"
                                },
                                note.title
                            );
                            if ui
                                .selectable_label(
                                    self.current_note.as_ref() == Some(&note.id),
                                    label,
                                )
                                .clicked()
                            {
                                self.current_note = Some(note.id.clone());
                                self.image_preview = None;
                            }
                        });
                    }
                    if notes.is_empty() {
                        ui.weak("没有匹配的资料。");
                    }
                });
            if let Some(note) = self
                .current_note
                .as_ref()
                .and_then(|id| notes.iter().find(|note| &note.id == id))
            {
                self.note_preview(&mut columns[1], note);
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.export_selected, false, "导出筛选结果");
            ui.selectable_value(&mut self.export_selected, true, "只导出勾选资料");
            let allowed = !notes.is_empty() && self.material_kind != Kind::Trash && !self.busy;
            let word = ui.add_enabled(allowed, Button::new("导出 Word")).clicked();
            let pdf = ui.add_enabled(allowed, Button::new("导出 PDF")).clicked();
            if word || pdf {
                let notes: Vec<_> = notes
                    .into_iter()
                    .filter(|note| !self.export_selected || self.chosen.contains(&note.id))
                    .collect();
                if notes.is_empty() {
                    self.toast = "请勾选要导出的资料。".into();
                } else {
                    let dir = self.io.folder.join("materials");
                    let profiles = self.io.state.profiles.clone();
                    self.worker(&ctx, move || {
                        let ext = if pdf { "pdf" } else { "docx" };
                        let Some(path) = rfd::FileDialog::new()
                            .add_filter(ext, &[ext])
                            .set_file_name(format!("学习资料.{ext}"))
                            .save_file()
                        else {
                            return Ok(FileResult::Cancelled);
                        };
                        materials::export(notes, &profiles, &dir, &path, pdf)?;
                        Ok(FileResult::Finished(format!(
                            "已保存 {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )))
                    });
                }
            }
        });
    }

    fn note_preview(&mut self, ui: &mut Ui, note: &Note) {
        ui.label(RichText::new(&note.title).strong().size(20.0));
        ui.weak(format!(
            "{} · {}",
            note.label(&self.io.state.profiles),
            note.created_at.format("%Y-%m-%d %H:%M")
        ));
        if let Some(lesson) = note.lesson {
            ui.weak(format!("第 {lesson} 节"));
        }
        if !note.tags.is_empty() {
            ui.weak(format!("#{}", note.tags.join(" #")));
        }
        let mut edit = false;
        ui.horizontal_wrapped(|ui| {
            if !note.is_deleted && ui.button("编辑").clicked() {
                edit = true;
            }
            let label = if note.is_deleted {
                "恢复资料"
            } else {
                "移到回收站"
            };
            if ui.button(label).clicked() {
                let mut next = self.io.library.clone();
                if let Some(saved) = next.notes.iter_mut().find(|saved| saved.id == note.id) {
                    saved.is_deleted = !saved.is_deleted;
                    if !saved.is_deleted && saved.image_file.is_some() {
                        next.titles.entry(saved.title.clone()).or_default();
                        if next.current_title.is_empty() {
                            next.current_title = saved.title.clone();
                        }
                    }
                    saved.updated_at = Local::now();
                }
                let result = next.save(&self.io.folder.join("materials"));
                if self.report(result).is_some() {
                    self.io.library = next;
                }
            }
        });
        if edit && self.can_capture() {
            self.set_draft(ui.ctx(), note.clone(), None);
        }
        if !note.source_url.is_empty() {
            if study::http_url(&note.source_url).is_ok() {
                ui.hyperlink_to("打开来源链接", &note.source_url);
            } else {
                ui.label(&note.source_url);
            }
        }
        if note.image_file.is_some()
            && self
                .image_preview
                .as_ref()
                .is_none_or(|(id, _)| *id != note.id)
            && ui.button("加载截图预览").clicked()
        {
            let result = note
                .image(&self.io.folder.join("materials"))
                .and_then(|bytes| materials::decode_image(&bytes.context("找不到截图")?));
            if let Some(image) = self.report(result) {
                self.image_preview = Some((
                    note.id.clone(),
                    texture(ui.ctx(), "material-preview", &image),
                ));
            }
        }
        ScrollArea::vertical()
            .id_salt("note-preview")
            .max_height(285.0)
            .show(ui, |ui| {
                if let Some((id, image)) = &self.image_preview
                    && *id == note.id
                {
                    fit_image(ui, image, 260.0);
                }
                if !note.body.is_empty() {
                    ui.label(&note.body);
                }
            });
    }

    fn note_editor(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.draft.take() else {
            return;
        };
        if draft.image.is_some() {
            self.picture_editor(ctx, draft);
            return;
        }
        let mut save = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("note-editor")).show(ctx, |ui| {
            ui.set_min_width(480.0);
            ui.heading(if draft.image.is_some() {
                "保存截图与备注"
            } else {
                "学习笔记"
            });
            ScrollArea::vertical().max_height(445.0).show(ui, |ui| {
                ui.label("标题");
                ui.add(
                    TextEdit::singleline(&mut draft.note.title)
                        .char_limit(160)
                        .desired_width(470.0),
                );
                let before = draft.note.profile_id.clone();
                profile_combo(
                    ui,
                    "note-profile",
                    &mut draft.note.profile_id,
                    &self.io.state.profiles,
                    false,
                );
                if before != draft.note.profile_id
                    && let Some(profile) = self
                        .io
                        .state
                        .profiles
                        .iter()
                        .find(|profile| profile.id == draft.note.profile_id)
                {
                    draft.note.profile_name = profile.name.clone();
                    draft.note.session_id = None;
                    draft.note.lesson = None;
                }
                ui.label("标签（逗号分隔）");
                ui.add(TextEdit::singleline(&mut draft.tags).desired_width(470.0));
                ui.label("笔记正文");
                ui.add(
                    TextEdit::multiline(&mut draft.note.body)
                        .desired_width(470.0)
                        .desired_rows(6),
                );
                ui.label("来源链接（可选）");
                ui.add(TextEdit::singleline(&mut draft.note.source_url).desired_width(470.0));
                if let Some(preview) = &draft.preview {
                    fit_image(ui, preview, 205.0);
                }
            });
            ui.horizontal(|ui| {
                save = ui.button("保存资料").clicked();
                cancel = ui.button("放弃编辑").clicked();
            });
            if !draft.error.is_empty() {
                ui.label(&draft.error);
            }
        });
        if cancel {
            return;
        }
        if save {
            match self.save_note(&draft) {
                Ok(()) => return,
                Err(error) => draft.error = format!("{error:#}"),
            }
        }
        self.draft = Some(draft);
    }

    fn save_note(&mut self, draft: &Draft) -> Result<()> {
        let dir = self.io.folder.join("materials");
        let mut note = draft.note.clone();
        note.title = note.title.trim().to_owned();
        note.source_url = note.source_url.trim().to_owned();
        let mut unique = HashSet::new();
        note.tags = draft
            .tags
            .split([',', '，', '、'])
            .map(str::trim)
            .filter(|tag| !tag.is_empty() && unique.insert(tag.to_lowercase()))
            .map(str::to_owned)
            .collect();
        note.updated_at = Local::now();
        note.validate()?;
        let new_image = draft
            .image
            .as_ref()
            .map(|image| materials::persist_image(&dir, image))
            .transpose()?;
        if let Some(image) = &new_image {
            note.image_file = Some(image.clone());
        }
        let mut next = self.io.library.clone();
        if let Some(old) = next.notes.iter_mut().find(|old| old.id == note.id) {
            if old.title != note.title {
                note.album_position = None;
            }
            *old = note.clone();
        } else {
            ensure!(next.notes.len() < 20_000, "资料数量已达上限");
            next.notes.push(note.clone());
        }
        if note.image_file.is_some() {
            next.titles.entry(note.title.clone()).or_default();
            next.current_title = note.title.clone();
        }
        if let Err(error) = next.save(&dir) {
            if let Some(image) = new_image {
                let _ = fs::remove_file(dir.join("images").join(image));
            }
            return Err(error);
        }
        self.albums.browse_all = note.image_file.is_none();
        self.current_note = Some(note.id);
        self.image_preview = None;
        self.io.library = next;
        self.toast = "资料已保存。".into();
        Ok(())
    }

    fn draw_crop(&mut self, ctx: &egui::Context) {
        let Some(mut capture) = self.capture.take() else {
            return;
        };
        let mut cancel = ctx.input(|input| input.key_pressed(egui::Key::Escape));
        let mut crop = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("拖动选择截图区域");
                if ui.button("取消").clicked() {
                    cancel = true;
                }
            });
            let space = ui.available_size();
            let size = capture.texture.size_vec2();
            let factor = (space.x / size.x).min(space.y / size.y).max(0.01);
            let response = ui.add(
                egui::Image::new(&capture.texture)
                    .fit_to_exact_size(size * factor)
                    .sense(egui::Sense::drag())
                    .maintain_aspect_ratio(true),
            );
            let position = ui.input(|input| input.pointer.interact_pos());
            if response.drag_started() {
                capture.first = ui.input(|input| input.pointer.press_origin());
            }
            if let (Some(first), Some(position)) = (capture.first, position) {
                let visible = egui::Rect::from_two_pos(first, position).intersect(response.rect);
                ui.painter().rect_stroke(
                    visible,
                    0.0,
                    egui::Stroke::new(2.0_f32, Color32::from_rgb(73, 193, 255)),
                    egui::StrokeKind::Inside,
                );
                if response.drag_stopped() {
                    crop = crop_rect(
                        response.rect,
                        visible,
                        capture.frame.width(),
                        capture.frame.height(),
                    );
                    capture.first = None;
                }
            }
        });
        if cancel {
            return;
        }
        if let Some((x, y, width, height)) = crop {
            let cropped = image::imageops::crop_imm(&capture.frame, x, y, width, height).to_image();
            self.set_draft(ctx, capture.note, Some(cropped));
        } else {
            self.capture = Some(capture);
        }
    }
}

fn crop_rect(
    bounds: egui::Rect,
    selection: egui::Rect,
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    let selection = selection.intersect(bounds);
    if !selection.is_positive() || !bounds.is_positive() {
        return None;
    }
    let map = |point: egui::Pos2| {
        let x = ((point.x - bounds.min.x) / bounds.width() * width as f32).clamp(0.0, width as f32);
        let y =
            ((point.y - bounds.min.y) / bounds.height() * height as f32).clamp(0.0, height as f32);
        (x, y)
    };
    let (x, y) = map(selection.min);
    let (right, bottom) = map(selection.max);
    let (x, y) = (x.floor() as u32, y.floor() as u32);
    let (right, bottom) = (right.ceil() as u32, bottom.ceil() as u32);
    (right > x && bottom > y).then(|| (x, y, right - x, bottom - y))
}

fn parse_date(value: &str) -> Result<Option<NaiveDate>> {
    if value.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")?))
    }
}

fn fit_image(ui: &mut Ui, image: &egui::TextureHandle, max_height: f32) {
    let size = image.size_vec2();
    let factor = (ui.available_width() / size.x)
        .min(max_height / size.y)
        .min(1.0);
    ui.add(egui::Image::new(image).fit_to_exact_size(size * factor));
}

fn csv_text(value: &str) -> String {
    if value.trim_start().starts_with(['=', '+', '-', '@']) || value.starts_with(['\t', '\r', '\n'])
    {
        format!("'{value}")
    } else {
        value.to_owned()
    }
}

fn history_csv(records: Vec<study::Record>) -> Result<FileResult> {
    let Some(path) = rfd::FileDialog::new()
        .set_file_name("学习统计.csv")
        .add_filter("CSV", &["csv"])
        .save_file()
    else {
        return Ok(FileResult::Cancelled);
    };
    let mut writer = csv::Writer::from_writer(vec![0xef, 0xbb, 0xbf]);
    writer.write_record([
        "开始时间",
        "学习预设",
        "目标",
        "学习分钟",
        "休息分钟",
        "完成课节",
        "计划课节",
        "分心提醒",
        "状态",
    ])?;
    for record in records {
        writer.write_record([
            record.started_at.format("%Y-%m-%d %H:%M:%S").to_string(),
            csv_text(&record.profile_name),
            csv_text(&record.goal),
            format!("{:.2}", record.focus_seconds / 60.0),
            format!("{:.2}", record.break_seconds / 60.0),
            record.completed_lessons.to_string(),
            record.planned_lessons.to_string(),
            record.distractions.to_string(),
            csv_text(&record.status),
        ])?;
    }
    study::atomic_write(&path, &writer.into_inner()?)?;
    Ok(FileResult::Finished("学习统计已导出。".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_window_action_gate_protects_strict_session() -> Result<()> {
        let temp = tempfile::tempdir()?;
        fs::create_dir_all(temp.path().join("materials/images"))?;
        let config = AppData::open(temp.path().to_owned(), 0, true)?;
        let lock = fs::File::create(temp.path().join("test.lock"))?;
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, config, lock);
        let password = "synthetic-ui-test-42";
        app.start(Some(password))?;
        for action in [Action::Pause, Action::Stop, Action::Exit] {
            app.request_action(action, &ctx);
            assert!(
                matches!(app.prompt.take(), Some(Prompt::Authorize { action: requested, .. }) if requested == action)
            );
            assert!(app.perform_action(action, Some("wrong"), &ctx).is_err());
            assert!(app.io.state.session.as_ref().unwrap().active());
            assert!(!app.close_allowed);
        }
        app.perform_action(Action::Pause, Some(password), &ctx)?;
        assert!(app.io.state.session.as_ref().unwrap().paused);
        app.request_action(Action::Pause, &ctx);
        assert!(app.io.state.session.as_ref().unwrap().active());
        app.perform_action(Action::Stop, Some(password), &ctx)?;
        assert!(app.io.state.session.is_none());
        assert_eq!(app.io.state.history[0].status, "Stopped");
        Ok(())
    }

    #[test]
    fn system_theme_and_explicit_overrides_resolve_correctly() {
        let ctx = egui::Context::default();
        for (choice, system, expected) in [
            (Theme::System, egui::Theme::Dark, egui::Theme::Dark),
            (Theme::System, egui::Theme::Light, egui::Theme::Light),
            (Theme::Light, egui::Theme::Dark, egui::Theme::Light),
            (Theme::Dark, egui::Theme::Light, egui::Theme::Dark),
        ] {
            apply_theme(&ctx, choice);
            let _ = ctx.run(
                egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(ctx.theme(), expected);
                },
            );
        }
    }

    #[test]
    fn reversed_drag_clips_to_physical_screenshot_pixels() {
        let bounds = egui::Rect::from_min_max(egui::pos2(40.0, 50.0), egui::pos2(540.0, 300.0));
        let selection = egui::Rect::from_two_pos(egui::pos2(140.0, 125.0), egui::pos2(20.0, 25.0));
        assert_eq!(
            crop_rect(bounds, selection, 2000, 1000),
            Some((0, 0, 400, 300))
        );
        let outside = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(10.0, 10.0));
        assert_eq!(crop_rect(bounds, outside, 2000, 1000), None);
    }
}
