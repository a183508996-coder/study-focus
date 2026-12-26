use super::*;
use std::collections::{BTreeMap, HashMap};

struct DragShot {
    index: usize,
    number: usize,
    image: egui::TextureHandle,
}

#[derive(Default)]
pub(super) struct Albums {
    #[cfg(test)]
    targets: HashMap<usize, egui::Pos2>,
    pub(super) browse_all: bool,
    pub(super) map: bool,
    pub(super) filter: String,
    pub(super) delete_title: Option<String>,
    pub(super) topic: Option<String>,
    pub(super) associate: bool,
    create: Option<String>,
    exporting: bool,
    all_titles: bool,
    thumbnails: HashMap<String, Option<egui::TextureHandle>>,
    intro: Option<(String, String)>,
    remark: Option<(String, String)>,
    enlarged: Option<(String, egui::TextureHandle)>,
}

impl Albums {
    pub(super) fn modal(&self) -> bool {
        self.delete_title.is_some()
            || self.topic.is_some()
            || self.associate
            || self.create.is_some()
            || self.exporting
            || self.enlarged.is_some()
    }
}

impl App {
    pub(super) fn update_library(&mut self, modify: impl FnOnce(&mut Library)) -> bool {
        let mut next = self.io.library.clone();
        modify(&mut next);
        match next.save(&self.io.folder.join("materials")) {
            Ok(()) => {
                self.io.library = next;
                true
            }
            Err(error) => {
                self.toast = format!("保存失败：{error:#}");
                false
            }
        }
    }

    pub(super) fn select_album(&mut self, title: String) {
        if self.flush_remarks()
            && self.update_library(|lib| {
                lib.titles.entry(title.clone()).or_default();
                lib.current_title = title;
            })
        {
            self.albums.filter.clear();
            self.albums.thumbnails.clear();
        }
    }

    pub(super) fn flush_remarks(&mut self) -> bool {
        if let Some((title, text)) = self.albums.intro.clone() {
            if !self.update_library(|lib| {
                lib.titles.insert(title, text);
            }) {
                return false;
            }
            self.albums.intro = None;
        }
        if let Some((id, text)) = self.albums.remark.clone() {
            if !self.update_library(|lib| {
                if let Some(n) = lib.notes.iter_mut().find(|n| n.id == id) {
                    n.body = text;
                    n.updated_at = Local::now();
                }
            }) {
                return false;
            }
            self.albums.remark = None;
        }
        true
    }

    pub(super) fn library(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let mut all = self.albums.browse_all;
            if ui
                .selectable_label(!all && !self.albums.map, "截图与笔记")
                .clicked()
                && self.flush_remarks()
            {
                all = false;
                self.albums.map = false;
                self.albums.filter.clear();
            }
            if ui
                .selectable_label(!all && self.albums.map, "思维导图")
                .clicked()
                && self.flush_remarks()
            {
                all = false;
                self.albums.map = true;
            }
            ui.selectable_value(&mut all, true, "全部资料与回收站");
            if all != self.albums.browse_all && self.flush_remarks() {
                self.albums.browse_all = all;
            }
        });
        ui.separator();
        if self.albums.browse_all {
            let mut restore = None;
            for (i, t) in self.io.library.removed.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("已删除标题 · {} · {} 条资料", t.title, t.ids.len()));
                    if ui.button("恢复整组").clicked() {
                        restore = Some(i)
                    }
                });
            }
            if let Some(i) = restore
                && self.update_library(|l| l.restore_title(i))
            {
                self.albums.filter.clear();
                self.albums.browse_all = false;
                self.toast = "已恢复标题及资料".into();
            }
            self.all_materials(ui);
            return;
        }
        let mut counts = BTreeMap::<String, usize>::new();
        for note in &self.io.library.notes {
            if !note.is_deleted {
                *counts.entry(note.title.clone()).or_default() += 1;
            }
        }
        let titles: Vec<_> = self.io.library.titles.keys().cloned().collect();
        let current = self.io.library.current_title.clone();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(192., 0.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("我的标题");
                        if ui.button("＋ 新建").clicked() {
                            self.albums.create = Some(String::new());
                        }
                    });
                    ScrollArea::vertical()
                        .id_salt("title-list")
                        .max_height(480.)
                        .show(ui, |ui| {
                            for title in titles {
                                let count = counts.get(&title).copied().unwrap_or_default();
                                let label = format!("{title}  ·  {count} 条");
                                if ui
                                    .add_sized(
                                        [185., 38.],
                                        Button::selectable(title == current, label).wrap(),
                                    )
                                    .clicked()
                                {
                                    self.select_album(title);
                                }
                            }
                        });
                },
            );
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                let title = self.io.library.current_title.clone();
                if title.is_empty() {
                    ui.heading("收集学习截图");
                    ui.label("第一张截图保存时可以直接新建标题。");
                } else {
                    ui.heading(&title);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!(
                        "{} 条资料",
                        counts.get(&title).copied().unwrap_or_default()
                    ));
                    if !title.is_empty() && ui.button("删除标题").clicked() && self.flush_remarks()
                    {
                        self.albums.delete_title = Some(title.clone());
                    }
                    if ui
                        .add_enabled(self.can_capture(), Button::new("导入图片"))
                        .clicked()
                    {
                        self.import_picture(ui.ctx());
                    }
                    if ui
                        .add_enabled(!title.is_empty() && !self.busy, Button::new("导出整组…"))
                        .clicked()
                        && self.flush_remarks()
                    {
                        self.albums.exporting = true;
                        self.albums.all_titles = false;
                    }
                });
                if title.is_empty() {
                    return;
                }
                if !self.albums.map {
                    ui.weak("单击查看大图，拖动截图调整顺序");
                }
                ui.label("标题备注");
                let mut intro = self
                    .albums
                    .intro
                    .as_ref()
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| self.io.library.titles[&title].clone());
                let response = ui.add(
                    TextEdit::multiline(&mut intro)
                        .desired_width(f32::INFINITY)
                        .desired_rows(2)
                        .char_limit(200000)
                        .hint_text("给这组截图写个总结，离开输入框自动保存"),
                );
                if response.changed() {
                    self.albums.intro = Some((title.clone(), intro));
                }
                if response.lost_focus() {
                    self.flush_remarks();
                }
                ui.separator();
                if self.albums.map {
                    self.draw_map(ui, &title);
                }
                let filter = self.albums.filter.clone();
                let mut ordered = self.io.library.album_indices(&title, false);
                ordered.retain(|&i| filter.is_empty() || self.io.library.notes[i].topic == filter);
                let text: Vec<_> = self
                    .io
                    .library
                    .notes
                    .iter()
                    .filter(|n| {
                        !n.is_deleted
                            && n.title == title
                            && n.image_file.is_none()
                            && (filter.is_empty() || n.topic == filter)
                    })
                    .cloned()
                    .collect();
                if !text.is_empty() {
                    ScrollArea::vertical()
                        .id_salt(("text", &title))
                        .max_height(175.)
                        .show(ui, |ui| {
                            for n in text {
                                ui.push_id(&n.id, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.strong("文字笔记");
                                        ui.weak(n.created_at.format("%m-%d %H:%M").to_string());
                                        if !n.topic.is_empty() {
                                            ui.label(&n.topic);
                                        }
                                        if ui.small_button("编辑").clicked() && self.flush_remarks()
                                        {
                                            self.set_draft(ui.ctx(), n.clone(), None);
                                        }
                                        if ui.small_button("删除").clicked() && self.flush_remarks()
                                        {
                                            self.update_library(|l| {
                                                if let Some(item) =
                                                    l.notes.iter_mut().find(|item| item.id == n.id)
                                                {
                                                    item.is_deleted = true
                                                }
                                            });
                                        }
                                    });
                                    ui.label(&n.body);
                                    ui.separator();
                                });
                            }
                        });
                }
                let columns = if ui.available_width() > 540. { 2 } else { 1 };
                let rows = (ordered.len() + 1).div_ceil(columns);
                ScrollArea::vertical()
                    .id_salt(("album", title, filter))
                    .max_height((ui.available_height() - 10.).max(330.))
                    .show_rows(ui, 305., rows, |ui, range| {
                        if let Some(drag) = egui::DragAndDrop::payload::<DragShot>(ui.ctx())
                            && let Some(pos) = ui.ctx().pointer_hover_pos()
                            && ui.clip_rect().contains(pos)
                        {
                            let bounds = ui.clip_rect();
                            let speed = (28. - (pos.y - bounds.top())).max(0.)
                                - (28. - (bounds.bottom() - pos.y)).max(0.);
                            if speed != 0. {
                                ui.scroll_with_delta_animation(
                                    egui::vec2(0., speed * 0.5),
                                    egui::style::ScrollAnimation::none(),
                                );
                                ui.ctx().request_repaint();
                            }
                            let size = drag.image.size_vec2();
                            let rect =
                                egui::Rect::from_center_size(pos, size * (112. / size.max_elem()));
                            ui.ctx()
                                .layer_painter(egui::LayerId::new(
                                    egui::Order::Tooltip,
                                    ui.id().with("moving"),
                                ))
                                .image(
                                    drag.image.id(),
                                    rect,
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                    Color32::from_white_alpha(165),
                                );
                        }
                        for row in range {
                            ui.columns(columns, |cells| {
                                for (column, cell) in cells.iter_mut().enumerate() {
                                    let i = row * columns + column;
                                    if i == ordered.len() {
                                        if cell
                                            .add_sized(
                                                [cell.available_width(), 150.],
                                                Button::new("＋ 继续添加截图"),
                                            )
                                            .clicked()
                                        {
                                            self.capture(cell.ctx());
                                        }
                                    } else if let Some(&index) = ordered.get(i) {
                                        cell.push_id(
                                            self.io.library.notes[index].id.clone(),
                                            |cell| {
                                                cell.set_min_height(305.);
                                                self.shot_card(cell, index, i + 1);
                                            },
                                        );
                                    }
                                }
                            });
                        }
                    });
            });
        });
    }

    fn shot_card(&mut self, ui: &mut Ui, index: usize, number: usize) {
        let n = &self.io.library.notes[index].clone();
        let file = n.image_file.as_ref().unwrap();
        if self.albums.thumbnails.len() > 48 {
            self.albums.thumbnails.clear();
        }
        let dir = self.io.folder.join("materials");
        let preview = self
            .albums
            .thumbnails
            .entry(file.clone())
            .or_insert_with(|| {
                let bytes = n.image(&dir).ok()??;
                let img = materials::decode_image(&bytes).ok()?;
                let scale = (640.0 / img.width() as f32)
                    .min(360.0 / img.height() as f32)
                    .min(1.0);
                let thumb = image::imageops::thumbnail(
                    &img,
                    (img.width() as f32 * scale).ceil() as u32,
                    (img.height() as f32 * scale).ceil() as u32,
                );
                Some(texture(ui.ctx(), file, &thumb))
            })
            .clone();
        let card = egui::Frame::group(ui.style())
            .fill(ui.visuals().window_fill)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 145.),
                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |ui| {
                        if let Some(handle) = preview {
                            let size = handle.size_vec2();
                            let scale = (ui.available_width() / size.x).min(145. / size.y);
                            let response = ui.add(
                                egui::Image::new(&handle)
                                    .fit_to_exact_size(size * scale)
                                    .sense(egui::Sense::click_and_drag()),
                            );
                            #[cfg(test)]
                            self.albums.targets.insert(index, response.rect.center());
                            response.dnd_set_drag_payload(DragShot {
                                index,
                                number,
                                image: handle,
                            });
                            if response.clicked() {
                                let result = n.image(&dir).and_then(|data| {
                                    materials::decode_image(&data.context("截图缺失")?)
                                });
                                if let Some(image) = self.report(result) {
                                    self.albums.enlarged =
                                        Some((n.title.clone(), texture(ui.ctx(), "large", &image)));
                                }
                            }
                        } else {
                            ui.label("截图缺失或无法读取");
                        }
                    },
                );
                ui.weak(format!(
                    "截图 {number}  ·  {}   {:.16}",
                    n.created_at.format("%m-%d %H:%M"),
                    n.topic
                ));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.spacing_mut().button_padding.x = 7.;
                    if ui.small_button("编辑").clicked()
                        && self.flush_remarks()
                        && let Some(saved) = self
                            .io
                            .library
                            .notes
                            .iter()
                            .find(|saved| saved.id == n.id)
                            .cloned()
                    {
                        self.set_draft(ui.ctx(), saved, None);
                    }
                    if ui
                        .small_button("删除")
                        .on_hover_text("将截图和备注移到回收站")
                        .clicked()
                        && self.flush_remarks()
                        && self.update_library(|lib| {
                            let shot = &mut lib.notes[index];
                            shot.is_deleted = true;
                            shot.updated_at = Local::now();
                        })
                    {
                        self.chosen.remove(&n.id);
                        self.toast = "已移到回收站，可在「全部资料与回收站」中恢复。".into();
                    }
                });
                let mut text = self
                    .albums
                    .remark
                    .as_ref()
                    .filter(|(id, _)| id == &n.id)
                    .map(|(_, text)| text.clone())
                    .unwrap_or_else(|| n.body.clone());
                let field = ScrollArea::vertical()
                    .id_salt(("remark-scroll", &n.id))
                    .max_height(70.)
                    .show(ui, |ui| {
                        ui.add_sized(
                            [ui.available_width(), 70.],
                            TextEdit::multiline(&mut text)
                                .id_salt(("remark", &n.id))
                                .char_limit(200000)
                                .hint_text("＋ 添加备注"),
                        )
                    })
                    .inner;
                if field.changed() {
                    if self
                        .albums
                        .remark
                        .as_ref()
                        .is_some_and(|(id, _)| id != &n.id)
                        && !self.flush_remarks()
                    {
                        return;
                    }
                    self.albums.remark = Some((n.id.clone(), text));
                }
                if field.lost_focus() {
                    self.flush_remarks();
                }
            })
            .response;
        if let Some(drag) = card.dnd_hover_payload::<DragShot>()
            && drag.index != index
        {
            let color = ui.visuals().selection.stroke.color;
            ui.painter()
                .rect_stroke(card.rect, 5., (2., color), egui::StrokeKind::Inside);
            let x = if drag.number < number {
                card.rect.right() - 3.
            } else {
                card.rect.left() + 3.
            };
            ui.painter()
                .vline(x, card.rect.y_range().shrink(6.), (4., color));
            if card.dnd_release_payload::<DragShot>().is_some()
                && self.flush_remarks()
                && self.update_library(|lib| lib.move_shot(drag.index, index))
            {
                self.toast = format!("已将截图 {} 移到第 {number} 张。", drag.number);
                ui.ctx().request_repaint();
            }
        }
    }

    pub(super) fn album_dialogs(&mut self, ctx: &egui::Context) {
        self.map_dialogs(ctx);
        if let Some(mut name) = self.albums.create.take() {
            let modal = egui::Modal::new("create-title".into()).show(ctx, |ui| {
                ui.heading("新建标题");
                ui.add(
                    TextEdit::singleline(&mut name)
                        .char_limit(160)
                        .hint_text("例如：增长率与增长量"),
                );
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            !name.trim().is_empty()
                                && !self.io.library.titles.contains_key(name.trim()),
                            Button::new("创建并打开"),
                        )
                        .clicked()
                    {
                        self.select_album(name.trim().to_owned());
                        ui.close();
                    }
                });
            });
            if !modal.should_close() {
                self.albums.create = Some(name);
            }
        }
        if let Some((title, image)) = &self.albums.enlarged {
            let modal = egui::Modal::new("full-image".into()).show(ctx, |ui| {
                ui.set_width(ctx.content_rect().width() * 0.82);
                ui.heading(title);
                fit_image(ui, image, ctx.content_rect().height() * 0.72);
                if ui.button("关闭").clicked() {
                    ui.close();
                }
            });
            if modal.should_close() {
                self.albums.enlarged = None;
            }
        }
        if self.albums.exporting {
            let mut format = None;
            let modal = egui::Modal::new("album-export".into()).show(ctx, |ui| {
                ui.heading("按标题导出");
                ui.radio_value(
                    &mut self.albums.all_titles,
                    false,
                    "当前标题下的截图、备注与文字笔记",
                );
                ui.radio_value(&mut self.albums.all_titles, true, "所有资料，按标题分章节");
                let scope =
                    (!self.albums.all_titles).then_some(self.io.library.current_title.as_str());
                let count = self.io.library.shots(scope).count();
                let texts = self
                    .io
                    .library
                    .notes
                    .iter()
                    .filter(|n| {
                        !n.is_deleted
                            && n.image_file.is_none()
                            && scope.is_none_or(|s| s == n.title)
                    })
                    .count();
                ui.label(format!(
                    "{count} 张截图 · {texts} 篇笔记，包含标题和逐图备注"
                ));
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    if ui.button("导出 Word").clicked() {
                        format = Some(false);
                    }
                    if ui.button("导出 PDF").clicked() {
                        format = Some(true);
                    }
                });
            });
            if modal.should_close() {
                self.albums.exporting = false;
            }
            if let Some(pdf) = format {
                self.albums.exporting = false;
                let library = self.io.library.clone();
                let scope = (!self.albums.all_titles).then(|| library.current_title.clone());
                let dir = self.io.folder.join("materials");
                self.worker(ctx, move || {
                    let ext = if pdf { "pdf" } else { "docx" };
                    let name = scope
                        .as_deref()
                        .unwrap_or("全部学习截图")
                        .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter(ext, &[ext])
                        .set_file_name(format!("{name}.{ext}"))
                        .save_file()
                    else {
                        return Ok(FileResult::Cancelled);
                    };
                    library.export_titles(scope.as_deref(), &dir, &path, pdf)?;
                    Ok(FileResult::Finished("截图与备注已按标题导出。".into()))
                });
            }
        }
    }

    pub(super) fn picture_editor(&mut self, ctx: &egui::Context, mut draft: Draft) {
        let mut save = false;
        let mut more = false;
        let mut cancel = false;
        egui::Modal::new("picture-editor".into()).show(ctx, |ui| {
            ui.set_width(440.);
            ui.heading("添加截图");
            ui.label("保存到标题");
            egui::ComboBox::from_id_salt("target-title")
                .width(430.)
                .selected_text(if draft.new_title {
                    "＋ 新建标题"
                } else {
                    &draft.note.title
                })
                .show_ui(ui, |ui| {
                    for title in self.io.library.titles.keys() {
                        if ui
                            .selectable_label(!draft.new_title && title == &draft.note.title, title)
                            .clicked()
                        {
                            draft.new_title = false;
                            if draft.note.title != *title {
                                draft.note.topic.clear();
                            }
                            draft.note.title = title.clone();
                        }
                    }
                    if ui
                        .selectable_label(draft.new_title, "＋ 新建标题")
                        .clicked()
                        && !draft.new_title
                    {
                        draft.new_title = true;
                        draft.note.title.clear();
                        draft.note.topic.clear();
                    }
                });
            if draft.new_title {
                ui.add(
                    TextEdit::singleline(&mut draft.note.title)
                        .char_limit(160)
                        .hint_text("输入新标题")
                        .desired_width(f32::INFINITY),
                );
            }
            if let Some(image) = &draft.preview {
                fit_image(
                    ui,
                    image,
                    (ctx.content_rect().height() - 440.).clamp(75., 210.),
                );
            }
            self.topic_picker(ui, &mut draft.note);
            ui.label("这张截图的备注（选填）");
            ui.add(
                TextEdit::multiline(&mut draft.note.body)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .char_limit(200000)
                    .hint_text("记录重点，或稍后补充"),
            );
            if !draft.error.is_empty() {
                ui.label(&draft.error);
            }
            ui.horizontal(|ui| {
                cancel = ui.button("取消").clicked();
                more = ui.button("保存并继续截图").clicked();
                save = ui.button("保存截图").clicked();
            });
        });
        if cancel {
            return;
        }
        if save || more {
            match self.save_note(&draft) {
                Ok(()) => {
                    if more {
                        self.capture(ctx);
                    }
                    return;
                }
                Err(error) => draft.error = format!("{error:#}"),
            }
        }
        self.draft = Some(draft);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_capture_and_inline_edits_survive_reopening() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("materials");
        fs::create_dir_all(dir.join("images"))?;
        let io = AppData::open(temp.path().to_owned(), 0, true)?;
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, io, fs::File::create(temp.path().join("test.lock"))?);
        for index in 0..3 {
            app.set_draft(&ctx, app.note_context(), Some(RgbaImage::new(320, 120)));
            let mut draft = app.draft.take().unwrap();
            if index == 0 {
                assert!(draft.new_title);
                draft.note.title = "学习重点".into();
            } else {
                assert_eq!(draft.note.title, "学习重点");
                assert!(draft.note.body.is_empty());
            }
            app.save_note(&draft)?;
        }
        let id = app.io.library.notes[1].id.clone();
        app.albums.intro = Some(("学习重点".into(), "课堂总结".into()));
        app.albums.remark = Some((id, "第二张批注".into()));
        app.select_album("另一节课".into());
        app.select_album("学习重点".into());
        let library = Library::load(&dir)?;
        assert_eq!(library.titles["学习重点"], "课堂总结");
        assert_eq!(library.notes[1].body, "第二张批注");
        assert_eq!(library.shots(Some("学习重点")).count(), 3);
        assert_eq!(library.shots(Some("另一节课")).count(), 0);
        for width in [740., 1050.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 650.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ScrollArea::vertical().show(ui, |ui| app.library(ui));
                });
            });
            assert!(!output.shapes.is_empty());
            assert!(app.albums.thumbnails.values().all(Option::is_some));
            assert!(app.albums.thumbnails.len() >= 2);
        }
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1050., 1050.),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ScrollArea::vertical().show(ui, |ui| app.library(ui));
                });
            });
            app.albums.targets.clone()
        };
        frame(vec![]);
        let targets = frame(vec![]);
        let original = library.album_indices("学习重点", false);
        let start = targets[&original[0]];
        let end = targets[&original[2]];
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        use egui::Event::PointerMoved;
        frame(vec![PointerMoved(start)]);
        frame(vec![button(start, true)]);
        frame(vec![PointerMoved(start + egui::vec2(20., 0.))]);
        assert!(egui::DragAndDrop::payload::<DragShot>(&ctx).is_some());
        frame(vec![PointerMoved(end)]);
        frame(vec![button(end, false)]);
        let saved = Library::load(&dir)?;
        assert_eq!(
            saved.album_indices("学习重点", false),
            [original[1], original[2], original[0]]
        );
        assert_eq!(saved.notes[1].body, "第二张批注");
        assert!(app.albums.enlarged.is_none());
        Ok(())
    }
}
