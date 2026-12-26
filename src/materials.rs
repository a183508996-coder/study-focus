use crate::study::{Profile, Session, atomic_write, http_url, id, read_optional, save_json};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Local};
use docx_rs::{Docx, Hyperlink, HyperlinkType, Paragraph, Pic, Run, RunFonts};
use image::{ImageReader, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Cursor,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub profile_id: String,
    pub profile_name: String,
    pub session_id: Option<String>,
    pub lesson: Option<u32>,
    pub source_url: String,
    pub image_file: Option<String>,
    pub created_at: DateTime<Local>,
    pub updated_at: DateTime<Local>,
    pub is_deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_position: Option<usize>,
    #[serde(default)]
    pub topic: String,
}

impl Note {
    pub fn order_key(&self) -> (usize, DateTime<Local>) {
        (self.album_position.unwrap_or(usize::MAX), self.created_at)
    }

    pub fn new(profile: &Profile, session: Option<&Session>) -> Self {
        let profile = session.map(|current| &current.profile).unwrap_or(profile);
        let now = Local::now();
        Self {
            id: id(),
            title: String::new(),
            body: String::new(),
            tags: vec![],
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            session_id: session.map(|current| current.record.id.clone()),
            lesson: session
                .filter(|s| !s.profile.open_ended)
                .map(|current| current.lesson),
            source_url: String::new(),
            image_file: None,
            created_at: now,
            updated_at: now,
            is_deleted: false,
            album_position: None,
            topic: String::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.title.trim().is_empty() && self.title.chars().count() <= 160,
            "标题需要 1–160 个字"
        );
        ensure!(
            self.topic.chars().count() <= 48 && !self.topic.chars().any(char::is_control),
            "知识点最多 48 字"
        );
        ensure!(self.body.chars().count() <= 200_000, "正文最多 20 万字");
        ensure!(
            self.tags.len() <= 20 && self.tags.iter().all(|tag| tag.chars().count() <= 30),
            "最多 20 个标签，每个最多 30 个字"
        );
        ensure!(self.source_url.len() <= 8000, "来源链接太长");
        if !self.source_url.trim().is_empty() {
            http_url(self.source_url.trim())?;
        }
        for text in [
            self.title.as_str(),
            &self.body,
            &self.profile_name,
            &self.source_url,
        ]
        .into_iter()
        .chain(self.tags.iter().map(String::as_str))
        {
            ensure!(
                text.chars()
                    .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t')),
                "资料包含不支持的控制字符"
            );
        }
        if let Some(name) = &self.image_file {
            ensure!(valid_image_name(name), "截图文件名无效");
        }
        Ok(())
    }

    pub fn image(&self, dir: &Path) -> Result<Option<Vec<u8>>> {
        self.image_file
            .as_ref()
            .map(|name| {
                ensure!(valid_image_name(name), "截图文件名无效");
                let path = dir.join("images").join(name);
                ensure!(
                    fs::metadata(&path).context("找不到保存的截图")?.len() <= 35_000_000,
                    "截图文件超过 35 MB"
                );
                Ok(fs::read(path)?)
            })
            .transpose()
    }

    pub fn label<'a>(&'a self, profiles: &'a [Profile]) -> &'a str {
        profiles
            .iter()
            .find(|profile| profile.id == self.profile_id)
            .map(|profile| profile.name.as_str())
            .unwrap_or(&self.profile_name)
    }

    pub fn matches(&self, search: &str, profiles: &[Profile]) -> bool {
        let text = format!(
            "{} {} {} {} {} {}",
            self.title,
            self.body,
            self.tags.join(" "),
            self.profile_name,
            self.label(profiles),
            self.source_url
        )
        .to_lowercase();
        search
            .split_whitespace()
            .all(|word| text.contains(&word.to_lowercase()))
    }
}

fn valid_image_name(name: &str) -> bool {
    name.strip_suffix(".png")
        .is_some_and(|stem| stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Library {
    #[serde(default)]
    pub topics: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub removed: Vec<RemovedTitle>,
    pub version: u32,
    pub notes: Vec<Note>,
    #[serde(default)]
    pub titles: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub current_title: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RemovedTitle {
    pub title: String,
    pub summary: String,
    pub topics: Vec<String>,
    pub ids: Vec<String>,
}
impl Library {
    pub fn trash_title(&mut self, title: &str) {
        let Some(summary) = self.titles.remove(title) else {
            return;
        };
        let topics = self.topics.remove(title).unwrap_or_default();
        let ids = self
            .notes
            .iter_mut()
            .filter(|n| n.title == title && !n.is_deleted)
            .map(|n| {
                n.is_deleted = true;
                n.id.clone()
            })
            .collect();
        self.removed.push(RemovedTitle {
            title: title.into(),
            summary,
            topics,
            ids,
        });
        if self.current_title == title {
            self.current_title = self.titles.keys().next().cloned().unwrap_or_default()
        }
    }
    pub fn restore_title(&mut self, index: usize) {
        let old = self.removed.remove(index);
        let mut title = old.title.clone();
        let mut i = 1;
        while self.titles.contains_key(&title) {
            title = format!(
                "{}（恢复 {i}）",
                old.title.chars().take(142).collect::<String>()
            );
            i += 1;
        }
        let ids: std::collections::HashSet<_> = old.ids.into_iter().collect();
        for n in &mut self.notes {
            if n.is_deleted && ids.contains(&n.id) {
                n.title = title.clone();
                n.is_deleted = false;
            }
        }
        self.topics.insert(title.clone(), old.topics);
        self.titles.insert(title.clone(), old.summary);
        self.current_title = title;
    }
    pub fn register(&mut self, n: &Note) {
        self.titles.entry(n.title.clone()).or_default();
        if !n.topic.is_empty() {
            let list = self.topics.entry(n.title.clone()).or_default();
            if !list.contains(&n.topic) {
                list.push(n.topic.clone())
            }
        }
    }
    // Unsorted legacy shots and new captures follow any manually positioned shots.
    pub fn album_indices(&self, title: &str, include_deleted: bool) -> Vec<usize> {
        let mut indices: Vec<_> = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.title == title && n.image_file.is_some() && (include_deleted || !n.is_deleted)
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by_key(|&i| self.notes[i].order_key());
        indices
    }

    pub fn move_shot(&mut self, index: usize, target: usize) {
        let Some(note) = self.notes.get(index) else {
            return;
        };
        let mut order = self.album_indices(&note.title, true);
        // Leave slots for trashed screenshots so restoring one preserves its place.
        let mut visible: Vec<_> = order
            .iter()
            .copied()
            .filter(|&i| !self.notes[i].is_deleted)
            .collect();
        let position = |id| visible.iter().position(|&i| i == id);
        let (Some(from), Some(to)) = (position(index), position(target)) else {
            return;
        };
        if from == to {
            return;
        }
        visible.remove(from);
        visible.insert(to, index);
        for (slot, i) in order
            .iter_mut()
            .filter(|i| !self.notes[**i].is_deleted)
            .zip(visible)
        {
            *slot = i;
        }
        for (position, i) in order.into_iter().enumerate() {
            self.notes[i].album_position = Some(position);
        }
    }

    pub fn shots<'a>(&'a self, scope: Option<&'a str>) -> impl Iterator<Item = &'a Note> {
        self.notes.iter().filter(move |n| {
            !n.is_deleted && n.image_file.is_some() && scope.is_none_or(|title| n.title == title)
        })
    }

    fn grouped_entries(&self, scope: Option<&str>, dir: &Path) -> Result<Vec<Entry>> {
        let mut notes: Vec<_> = self
            .notes
            .iter()
            .filter(|n| !n.is_deleted && scope.is_none_or(|s| s == n.title))
            .collect();
        notes.sort_by_key(|n| (&n.title, n.image_file.is_none(), n.order_key()));
        ensure!(notes.len() <= 1000, "单次最多导出 1000 条资料，请分批导出");
        let mut total = 0;
        let mut entries = Vec::new();
        let mut cursor = notes.into_iter().peekable();
        for (title, intro) in &self.titles {
            if scope.is_some_and(|s| s != title) {
                continue;
            }
            let mut number = 0;
            while let Some(note) = cursor.next_if(|note| note.title == *title) {
                note.validate()?;
                let image = note.image(dir)?;
                total += image.as_ref().map_or(0, Vec::len);
                ensure!(total <= 160_000_000, "截图合计超过 160 MB，请分批导出");
                number += 1;
                let mut note = note.clone();
                note.title = if image.is_some() {
                    format!("截图 {number}")
                } else {
                    "文字笔记".into()
                };
                if !note.topic.is_empty() {
                    note.title.push_str(&format!(" · {}", note.topic))
                }
                entries.push(Entry {
                    note,
                    group: title.clone(),
                    image,
                    intro: if number == 1 {
                        intro.clone()
                    } else {
                        String::new()
                    },
                });
            }
            if number == 0 && !intro.trim().is_empty() {
                entries.push(Entry {
                    note: Note::new(&Profile::default(), None),
                    group: title.clone(),
                    image: None,
                    intro: intro.clone(),
                });
            }
        }
        ensure!(
            cursor.next().is_none(),
            "截图标题索引缺失，请重新打开资料库"
        );
        ensure!(!entries.is_empty(), "该范围内没有截图或备注");
        Ok(entries)
    }

    pub fn export_titles(
        &self,
        scope: Option<&str>,
        dir: &Path,
        out: &Path,
        as_pdf: bool,
    ) -> Result<()> {
        let entries = self.grouped_entries(scope, dir)?;
        if as_pdf {
            pdf(&entries, out)
        } else {
            word(&entries, out)
        }
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let mut library = read_optional::<Self>(&dir.join("materials-v1.json"))?.unwrap_or(Self {
            version: 1,
            topics: Default::default(),
            removed: vec![],
            notes: vec![],
            titles: Default::default(),
            current_title: String::new(),
        });
        ensure!(
            library.version == 1 && library.notes.len() <= 20_000,
            "不支持的资料库版本或数量"
        );

        for note in &library.notes {
            if !note.is_deleted {
                library.titles.entry(note.title.clone()).or_default();
            }
        }
        if !library.titles.contains_key(&library.current_title) {
            library.current_title = library
                .notes
                .iter()
                .filter(|n| n.image_file.is_some() && !n.is_deleted)
                .max_by_key(|n| n.created_at)
                .map(|n| n.title.clone())
                .or_else(|| library.titles.keys().next().cloned())
                .unwrap_or_default();
        }
        Ok(library)
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        save_json(&dir.join("materials-v1.json"), self)
    }
}

pub fn decode_image(bytes: &[u8]) -> Result<RgbaImage> {
    ensure!(bytes.len() <= 35_000_000, "图片超过 35 MB");
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16000);
    limits.max_image_height = Some(16000);
    limits.max_alloc = Some(320_000_000);
    reader.limits(limits);
    let img = reader.decode()?.into_rgba8();
    ensure!(
        u64::from(img.width()) * u64::from(img.height()) <= 80_000_000,
        "图片像素过多"
    );
    Ok(img)
}

pub fn import_image(path: &Path) -> Result<RgbaImage> {
    ensure!(fs::metadata(path)?.len() <= 35_000_000, "图片超过 35 MB");
    decode_image(&fs::read(path)?)
}

pub fn persist_image(dir: &Path, image: &RgbaImage) -> Result<String> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png)?;
    ensure!(out.get_ref().len() <= 35_000_000, "PNG 截图超过 35 MB");
    let name = format!("{}.png", id());
    atomic_write(&dir.join("images").join(&name), out.get_ref())?;
    Ok(name)
}

struct Entry {
    note: Note,
    group: String,
    image: Option<Vec<u8>>,
    intro: String,
}

fn collect(notes: Vec<Note>, profiles: &[Profile], dir: &Path) -> Result<Vec<Entry>> {
    ensure!(
        !notes.is_empty() && notes.len() <= 1000,
        "每次可导出 1–1000 条资料"
    );
    let mut total = 0;
    let mut entries = vec![];
    for note in notes.into_iter().filter(|note| !note.is_deleted) {
        note.validate()?;
        let group = format!(
            "{} · {}",
            note.label(profiles),
            note.created_at.format("%Y-%m-%d")
        );
        let image = note.image(dir)?;
        total += image.as_ref().map_or(0, Vec::len);
        ensure!(total <= 160_000_000, "截图合计超过 160 MB，请分批导出");
        entries.push(Entry {
            note,
            group,
            image,
            intro: String::new(),
        });
    }
    ensure!(!entries.is_empty(), "没有可导出的资料");
    entries.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(a.note.created_at.cmp(&b.note.created_at))
    });
    Ok(entries)
}

fn metadata(note: &Note) -> String {
    let mut text = note.created_at.format("%Y-%m-%d %H:%M").to_string();
    if let Some(lesson) = note.lesson {
        text.push_str(&format!(" · 第 {lesson} 节"));
    }
    if !note.tags.is_empty() {
        text.push_str(&format!(" · #{}", note.tags.join(" #")));
    }
    text
}

fn word_line(text: &str, size: usize, heading: bool) -> Paragraph {
    let fonts = RunFonts::new()
        .ascii("Calibri")
        .east_asia("Microsoft YaHei");
    let run = Run::new().fonts(fonts).size(size).add_text(text);
    if heading {
        Paragraph::new().keep_next(true).add_run(run.bold())
    } else {
        Paragraph::new().add_run(run)
    }
}

fn word(entries: &[Entry], out: &Path) -> Result<()> {
    let staged = tempfile::NamedTempFile::new_in(out.parent().context("导出位置无效")?)?;
    let mut doc =
        Docx::new()
            .page_size(12240, 15840)
            .add_paragraph(word_line("学习资料", 44, true));
    doc = doc.add_paragraph(word_line("目录", 28, true));
    let mut previous = "";
    for entry in entries {
        if previous != entry.group {
            doc = doc.add_paragraph(word_line(&entry.group, 22, false));
            previous = &entry.group;
        }
    }
    previous = "";
    for entry in entries {
        let note = &entry.note;
        if previous != entry.group {
            doc = doc.add_paragraph(word_line(&entry.group, 32, true));
            for line in entry.intro.lines() {
                doc = doc.add_paragraph(word_line(line, 22, false));
            }
            previous = &entry.group;
        }
        if note.title.is_empty() {
            continue;
        }
        doc = doc.add_paragraph(word_line(&note.title, 27, true));
        doc = doc.add_paragraph(word_line(&metadata(note), 20, false));
        if !note.source_url.trim().is_empty() {
            let target = http_url(note.source_url.trim())?;
            doc = doc.add_paragraph(
                Paragraph::new().add_hyperlink(
                    Hyperlink::new(target.as_str(), HyperlinkType::External)
                        .add_run(Run::new().add_text(note.source_url.trim())),
                ),
            );
        }
        if let Some(bytes) = &entry.image {
            let picture = decode_image(bytes)?;
            let scale = (570.0 / f64::from(picture.width()))
                .min(620.0 / f64::from(picture.height()))
                .min(1.0);
            let emu =
                |dimension: u32| (f64::from(dimension) * scale * 9525.0).round().max(1.0) as u32;
            let image = Pic::new(bytes).size(emu(picture.width()), emu(picture.height()));
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_image(image)));
        }
        for line in note.body.lines() {
            doc = doc.add_paragraph(word_line(line, 22, false));
        }
    }
    doc.build().pack(staged.as_file())?;
    staged.as_file().sync_all()?;
    staged.persist(out).map_err(|error| error.error)?;
    Ok(())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn pdf_html(entries: &[Entry]) -> Result<String> {
    let mut html = String::from(concat!(
        "<!doctype html><html lang='zh'><meta charset='utf-8'>",
        "<meta http-equiv='Content-Security-Policy' content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">",
        "<title>学习资料</title><style>@page{size:A4;margin:22mm}",
        "body{font:11pt/1.55 'Microsoft YaHei',sans-serif;color:#18222b}",
        "h1,h2,h3{break-after:avoid;margin-bottom:6pt} h2{border-bottom:1px solid #a5b1b9}",
        "p{white-space:pre-wrap;overflow-wrap:anywhere} small{color:#465b65} ",
        "img{display:block;max-width:100%;max-height:165mm;object-fit:contain;break-inside:avoid;margin:8pt 0}",
        "</style><h1>学习资料</h1><h2>目录</h2><ul>",
    ));
    let mut previous = "";
    for entry in entries {
        if previous != entry.group {
            html.push_str(&format!("<li>{}</li>", escape(&entry.group)));
            previous = &entry.group;
        }
    }
    html.push_str("</ul>");
    previous = "";
    for entry in entries {
        if previous != entry.group {
            html.push_str(&format!(
                "<h2>{}</h2><p>{}</p>",
                escape(&entry.group),
                escape(&entry.intro)
            ));
            previous = &entry.group;
        }
        let note = &entry.note;
        if note.title.is_empty() {
            continue;
        }
        html.push_str(&format!(
            "<h3>{}</h3><small>{}</small>",
            escape(&note.title),
            escape(&metadata(note))
        ));
        if !note.source_url.trim().is_empty() {
            let target = http_url(note.source_url.trim())?;
            html.push_str(&format!(
                "<p><a href=\"{}\">{}</a></p>",
                escape(target.as_str()),
                escape(note.source_url.trim())
            ));
        }
        if let Some(image) = &entry.image {
            decode_image(image)?;
            html.push_str(&format!(
                "<img alt='学习截图' src='data:image/png;base64,{}'>",
                STANDARD.encode(image)
            ));
        }
        html.push_str(&format!("<p>{}</p>", escape(&note.body)));
    }
    html.push_str("</html>");
    Ok(html)
}

fn edge_path() -> Result<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("Microsoft/Edge/Application/msedge.exe"))
        .find(|path| path.is_file())
        .context("PDF 导出需要安装 Microsoft Edge")
}

fn pdf(entries: &[Entry], out: &Path) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let html = temp.path().join("materials.html");
    let pdf = temp.path().join("materials.pdf");
    fs::write(&html, pdf_html(entries)?)?;
    let input =
        url::Url::from_file_path(&html).map_err(|_| anyhow::anyhow!("无法准备临时 PDF 文件"))?;
    let mut child = Command::new(edge_path()?)
        .arg("--headless=new")
        .arg("--disable-background-networking")
        .arg("--disable-extensions")
        .arg("--no-first-run")
        .arg("--no-pdf-header-footer")
        .arg("--host-resolver-rules=MAP * ~NOTFOUND")
        .arg(format!(
            "--user-data-dir={}",
            temp.path().join("edge").display()
        ))
        .arg(format!("--print-to-pdf={}", pdf.display()))
        .arg(input.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()?;
    let start = Instant::now();
    loop {
        // Edge may hand off to a separate child and exit before that child writes the PDF.
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "Edge PDF 导出失败");
        }
        if let Ok(bytes) = fs::read(&pdf)
            && bytes.starts_with(b"%PDF-")
            && bytes
                .windows(5)
                .rev()
                .take(1024)
                .any(|part| part == b"%%EOF")
        {
            return atomic_write(out, &bytes);
        }
        if start.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("PDF 导出超时");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn export(
    notes: Vec<Note>,
    profiles: &[Profile],
    dir: &Path,
    out: &Path,
    as_pdf: bool,
) -> Result<()> {
    let entries = collect(notes, profiles, dir)?;
    if as_pdf {
        pdf(&entries, out)
    } else {
        word(&entries, out)
    }
}
