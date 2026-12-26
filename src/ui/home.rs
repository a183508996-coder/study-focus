use super::*;
#[derive(Default)]
pub(super) struct Home {
    pub(super) panel: Option<usize>,
    filter: String,
    pub(super) memo: Option<(String, String)>,
    pub(super) last_shot: Option<(String, Instant)>,
}

impl App {
    fn time_controls(&mut self, ui: &mut Ui) {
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
    }
    fn session_actions(&mut self, ui: &mut Ui, paused: bool, may_skip: bool) {
        let ctx = ui.ctx().clone();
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
    }
    fn preset_controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.dirty, Button::new("新建预设"))
                .on_disabled_hover_text("先保存或还原当前修改")
                .clicked()
            {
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
    }
    fn edit_panel(&mut self, ui: &mut Ui, page: usize) {
        let ctx = ui.ctx().clone();
        match page {
            0 => {
                ui.label("预设名称");
                self.dirty |= ui.text_edit_singleline(&mut self.profile.name).changed();
                ui.label("学习目标");
                self.dirty |= ui
                    .add(
                        TextEdit::multiline(&mut self.profile.goal)
                            .desired_width(f32::INFINITY)
                            .desired_rows(2),
                    )
                    .changed();
                self.preset_controls(ui);
            }
            1 => {
                ui.collapsing("手动编辑软件路径（每行一个 exe）", |ui| {
                    self.dirty |= ui
                        .add(
                            TextEdit::multiline(&mut self.app_text)
                                .desired_width(f32::INFINITY)
                                .desired_rows(4),
                        )
                        .changed();
                });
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
                    if ui
                        .add_enabled(!self.busy, Button::new("查找正在运行的程序"))
                        .clicked()
                    {
                        self.worker(&ctx, || {
                            Ok(FileResult::Running(
                                platform::running_apps()
                                    .into_iter()
                                    .map(|path| {
                                        let name = platform::app_description(&path);
                                        (path, name)
                                    })
                                    .collect(),
                            ))
                        });
                    }
                });

                for path in lines(&self.app_text) {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(platform::basename(&path)).on_hover_text(&path);
                        if let Some(memo) = self.io.state.app_notes.get(&path) {
                            ui.label(memo);
                        } else if let Some((_, info)) = self.apps.iter().find(|(p, _)| p == &path) {
                            ui.weak(info);
                        }
                        if ui.small_button("备注").clicked() {
                            self.home.memo = Some((
                                path.clone(),
                                self.io
                                    .state
                                    .app_notes
                                    .get(&path)
                                    .cloned()
                                    .unwrap_or_default(),
                            ))
                        }
                        if ui.small_button("移除").clicked() {
                            self.app_text = lines(&self.app_text)
                                .into_iter()
                                .filter(|p| p != &path)
                                .collect::<Vec<_>>()
                                .join("\n");
                            self.dirty = true
                        }
                    });
                }
            }
            2 => {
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
            }
            _ => {
                let mut strict = self.io.state.strict_preference;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut strict, false, "温和模式");
                    ui.selectable_value(&mut strict, true, "强制模式");
                });
                if strict != self.io.state.strict_preference {
                    let r = self.transaction(|s| s.strict_preference = strict);
                    self.report(r);
                }
                if strict {
                    ui.label(
                        "暂停、结束和退出都需输入本次密码。自由学习没有自动结束时间，请牢记密码。",
                    );
                }
                ui.separator();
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
            }
        }
    }

    pub(super) fn navigation(&mut self, ctx: &egui::Context) {
        let wide = ctx.content_rect().width() > 900.;
        let tabs = [
            (Tab::Plan, "学习计划"),
            (Tab::Materials, "学习资料"),
            (Tab::History, "学习统计"),
            (Tab::Settings, "设置与备份"),
        ];
        if wide {
            egui::SidePanel::left("nav")
                .resizable(false)
                .exact_width(158.)
                .frame(
                    egui::Frame::new()
                        .fill(ctx.style().visuals.window_fill)
                        .inner_margin(12),
                )
                .show(ctx, |ui| {
                    ui.add_space(12.);
                    ui.horizontal(|ui| {
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(25., 25.), egui::Sense::hover());
                        let center = r.center();
                        ui.painter().circle_filled(center, 12., accent(ui));
                        let pen = (1.8, ui.visuals().window_fill);
                        ui.painter().line_segment(
                            [center - egui::vec2(6., 0.), center + egui::vec2(-1., 5.)],
                            pen,
                        );
                        ui.painter().line_segment(
                            [center + egui::vec2(-1., 5.), center + egui::vec2(6., -5.)],
                            pen,
                        );
                        ui.label(RichText::new("Study Focus").size(19.).strong());
                    });
                    ui.add_space(23.);
                    for (tab, name) in tabs {
                        if ui
                            .add_sized(
                                [ui.available_width(), 44.],
                                Button::selectable(self.tab == tab, RichText::new(name).size(16.)),
                            )
                            .clicked()
                        {
                            self.tab = tab
                        }
                    }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        ui.weak(format!("Study Focus   {}", env!("CARGO_PKG_VERSION")));
                    });
                });
        }
        egui::TopBottomPanel::top("sun-header")
            .frame(egui::Frame::new().inner_margin(14))
            .show(ctx, |ui| {
                if !wide {
                    ui.horizontal(|ui| {
                        ui.strong("Study Focus");
                        for (tab, name) in tabs {
                            ui.selectable_value(&mut self.tab, tab, name);
                        }
                    });
                }
                ui.horizontal(|ui| {
                    ui.heading(tabs[self.tab as usize].1);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("思维导图").clicked() && self.flush_remarks() {
                            self.tab = Tab::Materials;
                            self.albums.browse_all = false;
                            self.albums.map = true;
                            self.albums.filter.clear();
                        }
                        if ui.button("记笔记").on_hover_text("Ctrl+Alt+N").clicked() {
                            self.write_note(ctx);
                        }
                        if ui.add(primary("截图    Ctrl + Alt + S")).clicked() {
                            self.capture(ctx);
                        }
                    });
                });
                if let Some((id, when)) = self.home.last_shot.clone() {
                    if when.elapsed().as_secs() > 12 {
                        self.home.last_shot = None;
                    } else if let Some(n) = self
                        .io
                        .library
                        .notes
                        .iter()
                        .find(|n| n.id == id && !n.is_deleted)
                        .cloned()
                    {
                        let n_title = n.title.clone();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("已保存到「{}」", n.title));
                            if ui.button("备注 / 换标题").clicked() && self.flush_remarks() {
                                self.set_draft(ctx, n, None);
                                self.home.last_shot = None;
                            }
                            if ui.button("撤销截图").clicked()
                                && self.flush_remarks()
                                && self.update_library(|lib| {
                                    if let Some(n) = lib.notes.iter_mut().find(|n| n.id == id) {
                                        n.is_deleted = true
                                    }
                                })
                            {
                                self.home.last_shot = None;
                                self.toast = "截图已移入回收站".into();
                            }
                            if ui.button("查看").clicked() {
                                self.tab = Tab::Materials;
                                self.albums.browse_all = false;
                                self.albums.map = false;
                                self.select_album(n_title);
                            }
                        });
                    }
                }
            });
    }

    pub(super) fn plan(&mut self, ui: &mut Ui) {
        let running = self.io.state.session.is_some();
        let profile = self
            .io
            .state
            .session
            .as_ref()
            .map(|s| &s.profile)
            .unwrap_or(&self.profile)
            .clone();
        let dark = ui.visuals().dark_mode;
        let sky = if dark {
            Color32::from_rgb(34, 62, 83)
        } else {
            Color32::from_rgb(213, 240, 255)
        };
        egui::Frame::new()
            .fill(sky)
            .corner_radius(22)
            .inner_margin(21)
            .show(ui, |ui| {
                let width = ui.available_width();
                ui.set_min_size(egui::vec2(width, 122.));
                let origin = ui.min_rect().right_bottom();
                landscape(ui, origin);
                ui.set_max_width(width * 0.61);
                ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let mut id = self.io.state.selected_profile_id.clone();
                        profile_combo(ui, "plan-profile", &mut id, &self.io.state.profiles, false);
                        if id != self.io.state.selected_profile_id {
                            self.select_profile(&id);
                        }
                        if ui.button("管理预设").clicked() {
                            self.home.panel = Some(0)
                        }
                        if self.dirty && ui.button("保存修改").clicked() {
                            let r = self.save_profile(false);
                            self.report(r);
                        }
                    });
                });
                ui.add_space(5.);
                ui.heading(
                    RichText::new(if profile.goal.is_empty() {
                        &profile.name
                    } else {
                        &profile.goal
                    })
                    .strong(),
                );
                ui.label(if profile.open_ended {
                    "自由学习 · 手动结束".into()
                } else {
                    format!(
                        "每节 {} 分钟   ·   共 {} 节   ·   课间 {} 分钟",
                        profile.lesson_minutes, profile.lesson_count, profile.break_minutes
                    )
                });
            });
        ui.add_space(10.);
        ui.columns(2, |cols| {
            card(&mut cols[0], |ui| {
                if let Some(s) = &self.io.state.session {
                    let (paused, skip) = (s.paused, s.phase == Phase::Rest && !s.paused);
                    ui.label(session_label(s));
                    ui.add_space(26.);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(time_text(s.clock()))
                                .monospace()
                                .size(57.)
                                .strong(),
                        );
                    });
                    if !s.profile.open_ended {
                        ui.add(egui::ProgressBar::new(s.progress() as f32).show_percentage());
                    }
                    ui.add_space(25.);
                    self.session_actions(ui, paused, skip);
                } else {
                    ui.horizontal(|ui| {
                        for (free, label) in [(false, "定时课程"), (true, "自由学习")] {
                            if ui
                                .add_sized(
                                    [
                                        (ui.available_width() - 9.) / if free { 1. } else { 2. },
                                        38.,
                                    ],
                                    Button::selectable(self.profile.open_ended == free, label),
                                )
                                .clicked()
                            {
                                self.dirty |= self.profile.open_ended != free;
                                self.profile.open_ended = free;
                            }
                        }
                    });
                    let free = self.profile.open_ended;
                    ui.add_space(if free { 25. } else { 6. });
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(time_text(if free {
                                0.
                            } else {
                                self.profile.lesson_minutes as f64 * 60.
                            }))
                            .monospace()
                            .size(52.)
                            .strong(),
                        );
                        if free {
                            ui.weak("从零开始正计时，随时结束");
                        }
                    });
                    if !free {
                        self.time_controls(ui)
                    } else {
                        ui.add_space(26.);
                    }
                    if self.io.state.strict_preference && free {
                        ui.label("强制模式 · 结束需要密码，无自动结束时间");
                    }
                    if ui
                        .add_sized([ui.available_width(), 46.], primary("开始学习"))
                        .clicked()
                    {
                        self.start_clicked()
                    }
                }
            });
            card(&mut cols[1], |ui| {
                ui.heading(RichText::new("本次学习范围").size(19.).strong());
                ui.add_space(6.);
                let apps = if running {
                    profile.apps.clone()
                } else {
                    lines(&self.app_text)
                };
                let sites = if running {
                    profile.sites.len()
                } else {
                    lines(&self.site_text).len()
                };
                let app_info = apps
                    .iter()
                    .take(2)
                    .map(|p| {
                        self.io
                            .state
                            .app_notes
                            .get(p)
                            .cloned()
                            .unwrap_or_else(|| platform::basename(p))
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                let rows = [
                    ("允许的软件", format!("{} 个   {}", apps.len(), app_info)),
                    ("允许的网页", format!("{sites} 条规则")),
                    (
                        "专注设置",
                        format!(
                            "{}  ·  {}",
                            if self.io.state.strict_preference {
                                "强制模式"
                            } else {
                                "温和模式"
                            },
                            if profile.sound {
                                profile.tone.label()
                            } else {
                                "静音"
                            }
                        ),
                    ),
                ];
                for (i, (title, value)) in rows.into_iter().enumerate() {
                    let c = [
                        accent(ui),
                        Color32::from_rgb(146, 117, 216),
                        Color32::from_rgb(225, 152, 50),
                    ][i];
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").size(24.).color(c));
                        if ui
                            .add_enabled(
                                !running,
                                Button::new(format!("{title}    ›"))
                                    .min_size(egui::vec2(122., 36.)),
                            )
                            .clicked()
                        {
                            self.home.panel = Some(i + 1)
                        }
                        ui.add(egui::Label::new(RichText::new(value).weak()).truncate());
                    });
                    ui.add_space(4.);
                    if i < 2 {
                        ui.separator();
                    }
                }
                if running {
                    ui.weak("本次计划结束后可修改");
                }
            });
        });
        let today = Local::now().date_naive();
        let mins = self
            .io
            .state
            .history
            .iter()
            .chain(self.io.state.session.iter().map(|s| &s.record))
            .filter(|r| r.started_at.date_naive() == today)
            .map(|r| r.focus_seconds / 60.)
            .sum::<f64>();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("今日已学 {:.0} 分钟", mins.abs()));
            let mut enabled = self.io.state.show_floating;
            if ui.checkbox(&mut enabled, "学习时显示计时浮窗").changed() {
                let r = self.transaction(|s| s.show_floating = enabled);
                self.report(r);
            }
            if !running && ui.button("开始前检查").clicked() {
                let r = self.valid_draft().and_then(|p| self.preflight(&p));
                if self.report(r).is_some() {
                    self.toast = "检查通过".into();
                }
            }
        });
    }

    pub(super) fn home_dialogs(&mut self, ctx: &egui::Context) {
        if self.prompt.is_some() || self.draft.is_some() {
            return;
        }
        if let Some((path, mut text)) = self.home.memo.take() {
            let res = egui::Modal::new("appmemo".into()).show(ctx, |ui| {
                ui.set_width(430.);
                ui.heading(platform::basename(&path));
                ui.label(platform::app_description(&path));
                ui.weak(&path);
                ui.add(
                    TextEdit::singleline(&mut text)
                        .hint_text("自定义备注，例如：上网课")
                        .char_limit(80)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    if ui.add(primary("保存备注")).clicked() {
                        let r = self.transaction(|s| {
                            if text.trim().is_empty() {
                                s.app_notes.remove(&path);
                            } else {
                                s.app_notes.insert(path.clone(), text.trim().into());
                            }
                        });
                        if self.report(r).is_some() {
                            ui.close();
                        }
                    }
                });
            });
            if !res.should_close() {
                self.home.memo = Some((path, text))
            }
            return;
        }
        if self.show_running {
            let res = egui::Modal::new("running".into()).show(ctx, |ui| {
                ui.set_width(610.);
                ui.heading("添加正在运行的软件");
                ui.add(
                    TextEdit::singleline(&mut self.home.filter)
                        .hint_text("搜索进程、用途或备注")
                        .desired_width(f32::INFINITY),
                );
                let key = self.home.filter.trim().to_lowercase();
                let mut add = None;
                ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.59)
                    .show(ui, |ui| {
                        for (path, info) in &self.apps {
                            let memo = self
                                .io
                                .state
                                .app_notes
                                .get(path)
                                .cloned()
                                .unwrap_or_default();
                            let name = platform::basename(path);
                            if !format!("{name} {info} {memo}")
                                .to_lowercase()
                                .contains(&key)
                            {
                                continue;
                            }
                            ui.push_id(path, |ui| {
                                ui.horizontal(|ui| {
                                    if ui.button("添加").clicked() {
                                        add = Some(path.clone());
                                    }
                                    if ui.button("备注").clicked() {
                                        self.home.memo = Some((path.clone(), memo.clone()))
                                    }
                                    ui.vertical(|ui| {
                                        ui.strong(format!("{name}   {memo}")).on_hover_text(path);
                                        ui.weak(info).on_hover_text(path);
                                    });
                                });
                            });
                            ui.separator();
                        }
                    });
                if let Some(path) = add {
                    self.add_app(&path);
                    ui.close();
                }
                if ui.button("返回").clicked() {
                    ui.close();
                }
            });
            self.show_running = !res.should_close();
            return;
        }
        if let Some(page) = self.home.panel {
            let res = egui::Modal::new("homepanel".into()).show(ctx, |ui| {
                ui.set_width(560.);
                ui.heading(["管理预设", "允许的软件", "允许的网页", "专注设置"][page]);
                ScrollArea::vertical()
                    .id_salt(page)
                    .max_height(ctx.content_rect().height() * 0.66)
                    .show(ui, |ui| self.edit_panel(ui, page));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("返回").clicked() {
                        ui.close()
                    }
                    if page != 0 && ui.add(primary("保存到预设")).clicked() {
                        let r = self.save_profile(false);
                        if self.report(r).is_some() {
                            ui.close()
                        }
                    }
                });
                if !self.toast.is_empty() {
                    ui.weak(&self.toast);
                }
            });
            if res.should_close() {
                self.home.panel = None
            }
        }
    }
}
pub(super) fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(7, 120, 104))
        .corner_radius(11)
}
fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(119, 226, 190)
    } else {
        Color32::from_rgb(7, 123, 109)
    }
}
fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .inner_margin(18)
        .corner_radius(20)
        .show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), 276.));
            add(ui);
        });
}
fn landscape(ui: &Ui, end: egui::Pos2) {
    let p = ui.painter();
    let pt = |x: f32, y: f32| end + egui::vec2(x, y);
    let color = Color32::from_rgb;
    let center = pt(-98., -77.);
    for i in 0..10 {
        let a = egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 10.);
        p.line_segment(
            [center + a * 39., center + a * 45.],
            (3., color(247, 171, 57)),
        );
    }
    p.circle_filled(center, 33., color(255, 207, 82));
    for x in [-9., 9.] {
        p.circle_filled(center + egui::vec2(x, -4.), 2.6, color(85, 66, 41));
    }
    p.add(egui::Shape::line(
        (-5..=5)
            .map(|i| center + egui::vec2(i as f32, 7. - (i * i) as f32 * 0.16))
            .collect(),
        (2., color(85, 66, 41)),
    ));
    for (x, y) in [(-217., -91.), (-20., -99.)] {
        for (dx, r) in [(-14., 9.), (0., 15.), (14., 9.)] {
            p.circle_filled(pt(x + dx, y - r * 0.5), r, Color32::WHITE);
        }
    }
    for (x, y, w, h, c) in [
        (-158.0_f32, 21., 128., 68., color(115, 195, 180)),
        (-28., 21., 145., 80., color(64, 168, 134)),
        (-158.0_f32, 21., 183., 43., color(24, 130, 115)),
    ] {
        let left = (x - w).max(-ui.available_width() * 0.45);
        let right = (x + w).min(21.);
        let points = (0..=48)
            .map(|i| {
                let u = left + (right - left) * i as f32 / 48.;
                pt(u, y - h * (1. - ((u - x) / w).powi(2)).max(0.).sqrt())
            })
            .chain(if right < 20. {
                vec![pt(right, y), pt(left, y)]
            } else {
                vec![
                    pt(right, y - 18.),
                    pt(right - 1., y - 12.),
                    pt(right - 5., y - 6.),
                    pt(right - 12., y - 1.),
                    pt(right - 18., y),
                    pt(left, y),
                ]
            })
            .collect();
        p.add(egui::Shape::convex_polygon(points, c, egui::Stroke::NONE));
    }
    for (x, y, h) in [
        (-198., -20., 30.),
        (-179., -20., 43.),
        (-32., -39., 40.),
        (-14., -39., 26.),
    ] {
        p.add(egui::Shape::convex_polygon(
            vec![pt(x - 10., y), pt(x, y - h), pt(x + 10., y)],
            color(16, 99, 90),
            egui::Stroke::NONE,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sunny_home_map_and_capture() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        fs::create_dir_all(root.join("materials/images"))?;
        let ctx = egui::Context::default();
        let io = AppData::open(root.into(), 0, true)?;
        let mut app = App::new(&ctx, io, fs::File::create(root.join("test.lock"))?);
        app.accept_crop(&ctx, app.note_context(), RgbaImage::new(200, 90));
        let mut first = app.draft.take().unwrap();
        first.note.title = "第一讲".into();
        first.note.topic = "复习".into();
        app.save_note(&first)?;
        app.tab = Tab::Materials;
        app.albums.map = true;
        app.albums.filter = "复习".into();
        app.accept_crop(&ctx, app.note_context(), RgbaImage::new(200, 90));
        assert!(app.draft.is_none() && app.home.last_shot.is_some());
        let lib = Library::load(&root.join("materials"))?;
        assert_eq!(lib.notes.len(), 2);
        assert_eq!(lib.notes[1].topic, "复习");
        for w in [740., 1050., 1450.] {
            for tab in [Tab::Plan, Tab::Materials, Tab::History, Tab::Settings] {
                app.tab = tab;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, 760.),
                    )),
                    ..Default::default()
                };
                let output = ctx.run(input, |ctx| {
                    app.navigation(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| match tab {
                        Tab::Plan => app.plan(ui),
                        Tab::Materials => app.library(ui),
                        Tab::History => app.history(ui),
                        Tab::Settings => app.settings(ui),
                    });
                });
                assert!(!output.shapes.is_empty());
            }
        }
        Ok(())
    }
}
