use super::*;

impl App {
    pub(super) fn title_picker(&self, ui: &mut Ui, n: &mut Note) {
        egui::ComboBox::from_id_salt("note-title")
            .selected_text("选择已有标题")
            .show_ui(ui, |ui| {
                for t in self.io.library.titles.keys() {
                    if ui.selectable_value(&mut n.title, t.clone(), t).changed() {
                        n.topic.clear()
                    }
                }
            });
    }
    pub(super) fn topic_picker(&self, ui: &mut Ui, n: &mut Note) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("note-topic")
                .selected_text("关联知识点")
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut n.topic, String::new(), "暂不关联");
                    for t in self
                        .io
                        .library
                        .topics
                        .get(n.title.trim())
                        .into_iter()
                        .flatten()
                    {
                        ui.selectable_value(&mut n.topic, t.clone(), t);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut n.topic)
                    .char_limit(48)
                    .desired_width(220.)
                    .hint_text("选择或填写新知识点"),
            );
        });
    }
    pub(super) fn draw_map(&mut self, ui: &mut Ui, title: &str) {
        let nodes = self
            .io
            .library
            .topics
            .get(title)
            .cloned()
            .unwrap_or_default();
        let mut counts = std::collections::HashMap::new();
        for n in &self.io.library.notes {
            if n.is_deleted || n.title != title {
                continue;
            }
            let pair = counts.entry(n.topic.clone()).or_insert((0, 0));
            if n.image_file.is_some() {
                pair.0 += 1
            } else {
                pair.1 += 1
            }
        }
        let mut next = None;
        ScrollArea::vertical()
            .id_salt(("mind", title))
            .max_height(235.)
            .show(ui, |ui| {
                let n = nodes.len() + 1;
                let (r, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), n as f32 * 48. + 8.),
                    egui::Sense::hover(),
                );
                let mid = r.center().y;
                let left = r.left() + r.width() * 0.29;
                let joint = left + 25.;
                let stroke = (2., ui.visuals().weak_text_color());
                ui.painter().hline(left..=joint, mid, stroke);
                ui.painter()
                    .vline(joint, (r.top() + 28.)..=(r.bottom() - 28.), stroke);
                let root = egui::Rect::from_min_max(
                    egui::pos2(r.left(), mid - 22.),
                    egui::pos2(left, mid + 22.),
                );
                if ui
                    .put(
                        root,
                        Button::new(format!("全部 · {title}"))
                            .truncate()
                            .fill(ui.visuals().selection.bg_fill),
                    )
                    .on_hover_text(title)
                    .clicked()
                {
                    next = Some(String::new())
                }
                for i in 0..n {
                    let y = r.top() + 28. + 48. * i as f32;
                    let x = joint + 26.;
                    ui.painter().hline(joint..=x, y, stroke);
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(x, y - 18.),
                        egui::vec2((r.right() - x) * 0.58, 36.),
                    );
                    if let Some(node) = nodes.get(i) {
                        let c = [
                            Color32::from_rgb(28, 151, 124),
                            Color32::from_rgb(152, 112, 211),
                            Color32::from_rgb(222, 149, 45),
                        ][i % 3];
                        let mut b = Button::new(node)
                            .truncate()
                            .fill(c.gamma_multiply(0.22))
                            .corner_radius(12);
                        if *node == self.albums.filter {
                            b = b.stroke((2., c))
                        }
                        if ui.put(rect, b).on_hover_text(node).clicked() {
                            next = Some(node.clone())
                        }
                        let (shots, notes) = counts.get(node).copied().unwrap_or_default();
                        ui.painter().text(
                            egui::pos2(rect.right() + 7., y),
                            egui::Align2::LEFT_CENTER,
                            format!("{shots} 图 · {notes} 笔记"),
                            egui::FontId::proportional(13.),
                            ui.visuals().text_color(),
                        );
                    } else if ui.put(rect, Button::new("＋ 新增知识点")).clicked() {
                        self.albums.topic = Some(String::new());
                    }
                }
            });
        if let Some(next) = next
            && self.flush_remarks()
        {
            self.albums.filter = next
        }
        ui.horizontal_wrapped(|ui| {
            if self.albums.filter.is_empty() {
                ui.weak("点击知识点查看资料，点击标题查看全部。");
            } else {
                ui.strong(&self.albums.filter);
                if ui.button("关联已有资料").clicked() && self.flush_remarks() {
                    self.albums.associate = true
                }
                if ui.button("显示全部").clicked() && self.flush_remarks() {
                    self.albums.filter.clear();
                }
            }
        });
    }

    pub(super) fn map_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(title) = self.albums.delete_title.take() {
            let modal = egui::Modal::new("trash-title".into()).show(ctx, |ui| {
                ui.heading("删除标题？");
                ui.set_max_width(460.);
                ui.label(format!(
                    "「{title}」的截图、笔记、标题备注和导图会一起移入回收站，可整组恢复。"
                ));
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    if ui.button("移入回收站").clicked()
                        && self.update_library(|l| l.trash_title(&title))
                    {
                        self.albums.filter.clear();
                        self.chosen.clear();
                        self.current_note = None;
                        self.toast = "已删除，可在全部资料与回收站中恢复。".into();
                        ui.close();
                    }
                });
            });
            if !modal.should_close() {
                self.albums.delete_title = Some(title)
            }
        }
        if let Some(mut text) = self.albums.topic.take() {
            let title = self.io.library.current_title.clone();
            let modal = egui::Modal::new("new-point".into()).show(ctx, |ui| {
                ui.heading("新增知识点");
                ui.add(
                    TextEdit::singleline(&mut text)
                        .hint_text("例如：价值规律")
                        .char_limit(48),
                );
                let point = text.trim().to_owned();
                if ui
                    .add_enabled(!point.is_empty(), Button::new("添加并选中"))
                    .clicked()
                    && self.flush_remarks()
                    && self.update_library(|l| {
                        let list = l.topics.entry(title).or_default();
                        if !list.contains(&point) {
                            list.push(point.clone())
                        }
                    })
                {
                    self.albums.filter = point;
                    ui.close();
                }
                if ui.button("取消").clicked() {
                    ui.close();
                }
            });
            if !modal.should_close() {
                self.albums.topic = Some(text)
            }
        }
        if self.albums.associate {
            let mut choice = None;
            let modal = egui::Modal::new("link-point".into()).show(ctx, |ui| {
                ui.set_width(470.);
                ui.heading("关联已有资料");
                ui.label(format!("选择一条资料移到「{}」", self.albums.filter));
                ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                    for (i, n) in self.io.library.notes.iter().enumerate().filter(|(_, n)| {
                        !n.is_deleted
                            && n.title == self.io.library.current_title
                            && n.topic != self.albums.filter
                    }) {
                        if ui
                            .button(format!(
                                "{}  {}   {:.36}   {:.20}",
                                if n.image_file.is_some() {
                                    "截图"
                                } else {
                                    "笔记"
                                },
                                n.created_at.format("%m-%d %H:%M:%S"),
                                n.body,
                                n.topic
                            ))
                            .clicked()
                        {
                            choice = Some(i);
                            ui.close();
                        }
                    }
                });
                if ui.button("返回").clicked() {
                    ui.close();
                }
            });
            if let Some(i) = choice {
                let topic = self.albums.filter.clone();
                self.update_library(|l| {
                    l.notes[i].topic = topic;
                    l.notes[i].updated_at = Local::now();
                });
            }
            if modal.should_close() {
                self.albums.associate = false
            }
        }
    }
}
