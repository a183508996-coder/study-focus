use anyhow::{Context, Result, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};
use url::Url;
use uuid::Uuid;

pub fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub goal: String,
    #[serde(default)]
    pub open_ended: bool,
    pub lesson_minutes: u32,
    pub lesson_count: u32,
    pub break_minutes: u32,
    pub free_break: bool,
    pub sound: bool,
    #[serde(default)]
    pub tone: crate::sound::Tone,
    #[serde(default = "default_volume")]
    pub volume: u8,
    pub apps: Vec<String>,
    pub sites: Vec<String>,
}

fn default_volume() -> u8 {
    65
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: id(),
            name: "我的学习".into(),
            goal: "完成今天的学习任务".into(),
            open_ended: false,
            lesson_minutes: 45,
            lesson_count: 2,
            break_minutes: 10,
            free_break: true,
            sound: true,
            tone: Default::default(),
            volume: default_volume(),
            apps: vec![],
            sites: vec![],
        }
    }
}

impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=50).contains(&self.name.trim().chars().count()),
            "预设名称需要 1–50 个字"
        );
        ensure!(
            (1..=240).contains(&self.lesson_minutes),
            "每节需要 1–240 分钟"
        );
        ensure!((1..=12).contains(&self.lesson_count), "每次需要 1–12 节课");
        ensure!(self.break_minutes <= 60, "课间最多 60 分钟");
        ensure!(
            self.apps.len() <= 200 && self.sites.len() <= 500,
            "白名单超出数量限制"
        );
        for app in &self.apps {
            let path = Path::new(app);
            ensure!(
                path.is_absolute()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "软件白名单需要完整的 .exe 路径"
            );
        }
        for site in &self.sites {
            normalize_site(site)?;
        }
        Ok(())
    }
}

pub fn http_url(value: &str) -> Result<Url> {
    let mut url = Url::parse(value).context("请输入完整的 HTTP 或 HTTPS 网址")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "网址须为 HTTP 或 HTTPS，且不能包含账号或密码"
    );
    url.set_fragment(None);
    Ok(url)
}

pub fn normalize_site(value: &str) -> Result<String> {
    let value = value.trim();
    if value.contains("://") {
        return Ok(http_url(value)?.to_string());
    }
    ensure!(
        !value.is_empty() && !value.contains(['/', ':', '?', '#', '@', '\\', '%']),
        "请输入域名或完整网址"
    );
    Ok(http_url(&format!("https://{value}"))?
        .host_str()
        .context("域名无效")?
        .to_owned())
}

pub fn allowed_site(address: &str, rules: &[String]) -> bool {
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return true;
    }
    rules
        .iter()
        .filter_map(|rule| normalize_site(rule).ok())
        .any(|rule| {
            if let Ok(target) = Url::parse(&rule) {
                let path = if target.path().ends_with('/') {
                    url.path().starts_with(target.path())
                } else {
                    url.path() == target.path()
                };
                url.origin() == target.origin()
                    && path
                    && target
                        .query()
                        .is_none_or(|query| url.query() == Some(query))
            } else {
                url.host_str().is_some_and(|host| {
                    host == rule
                        || host
                            .strip_suffix(&rule)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
            }
        })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Record {
    pub id: String,
    pub profile_id: String,
    pub profile_name: String,
    pub goal: String,
    pub started_at: DateTime<Local>,
    pub updated_at: DateTime<Local>,
    pub focus_seconds: f64,
    pub break_seconds: f64,
    pub planned_lessons: u32,
    pub completed_lessons: u32,
    pub distractions: u32,
    pub status: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Study,
    Rest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pause,
    Stop,
    Exit,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub profile: Profile,
    pub record: Record,
    pub phase: Phase,
    pub lesson: u32,
    pub remaining: f64,
    pub paused: bool,
    password_hash: Option<String>,
}

impl Session {
    pub fn new(profile: Profile, password: Option<&str>) -> Result<Self> {
        profile.validate()?;
        let password_hash = password.map(hash_password).transpose()?;
        let now = Local::now();
        Ok(Self {
            remaining: if profile.open_ended {
                0.
            } else {
                f64::from(profile.lesson_minutes) * 60.0
            },
            record: Record {
                id: id(),
                profile_id: profile.id.clone(),
                profile_name: profile.name.clone(),
                goal: profile.goal.clone(),
                started_at: now,
                updated_at: now,
                focus_seconds: 0.0,
                break_seconds: 0.0,
                planned_lessons: if profile.open_ended {
                    0
                } else {
                    profile.lesson_count
                },
                completed_lessons: 0,
                distractions: 0,
                status: "Running".into(),
            },
            profile,
            phase: Phase::Study,
            lesson: 1,
            paused: false,
            password_hash,
        })
    }

    pub fn strict(&self) -> bool {
        self.password_hash.is_some()
    }

    pub fn active(&self) -> bool {
        !self.paused && (self.phase == Phase::Study || !self.profile.free_break)
    }

    pub fn clock(&self) -> f64 {
        if self.profile.open_ended {
            self.record.focus_seconds.floor()
        } else {
            self.remaining
        }
    }
    pub fn progress(&self) -> f64 {
        if self.profile.open_ended {
            return 0.;
        }
        (self.record.focus_seconds
            / (f64::from(self.profile.lesson_minutes * self.profile.lesson_count) * 60.0))
            .clamp(0.0, 1.0)
    }

    pub fn advance(&mut self, mut seconds: f64) -> bool {
        if self.paused || !seconds.is_finite() {
            return false;
        }
        if self.profile.open_ended {
            self.record.focus_seconds += seconds.max(0.);
            self.record.updated_at = Local::now();
            return false;
        }
        while seconds > 0.0 {
            let used = self.remaining.min(seconds);
            self.remaining -= used;
            seconds -= used;
            self.record.updated_at = Local::now();
            match self.phase {
                Phase::Study => self.record.focus_seconds += used,
                Phase::Rest => self.record.break_seconds += used,
            }
            if self.remaining > 0.0 {
                break;
            }
            if self.phase == Phase::Rest {
                self.skip_rest();
            } else {
                self.record.completed_lessons += 1;
                if self.lesson == self.profile.lesson_count {
                    self.record.status = "Completed".into();
                    return true;
                }
                self.phase = Phase::Rest;
                self.remaining = f64::from(self.profile.break_minutes) * 60.0;
                if self.remaining == 0.0 {
                    self.skip_rest();
                }
            }
        }
        false
    }

    pub fn skip_rest(&mut self) {
        if self.phase == Phase::Rest && !self.paused {
            self.lesson += 1;
            self.phase = Phase::Study;
            self.remaining = f64::from(self.profile.lesson_minutes) * 60.0;
        }
    }

    pub fn authorize(&self, action: Action, password: Option<&str>) -> Result<()> {
        let Some(hash) = &self.password_hash else {
            return Ok(());
        };
        if action == Action::Pause && self.paused {
            return Ok(());
        }
        let password = password
            .filter(|password| password.len() <= 256)
            .context("请输入本次计划的密码")?;
        let parsed =
            PasswordHash::new(hash).map_err(|_| anyhow::anyhow!("计划的密码记录无法读取"))?;
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .map_err(|_| anyhow::anyhow!("密码不正确"))
    }
}

fn hash_password(password: &str) -> Result<String> {
    ensure!(
        (4..=128).contains(&password.chars().count())
            && password.len() <= 256
            && !password.trim().is_empty(),
        "密码需为 4–128 个字符，UTF-8 长度最多 256 字节"
    );
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())
        .map_err(|_| anyhow::anyhow!("无法生成密码盐值"))?;
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| anyhow::anyhow!("无法生成密码校验值"))?
        .to_string())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct State {
    pub version: u32,
    pub selected_profile_id: String,
    pub profiles: Vec<Profile>,
    pub history: Vec<Record>,
    pub show_floating: bool,
    pub floating_topmost: bool,
    #[serde(default)]
    pub floating_left: Option<f32>,
    #[serde(default)]
    pub floating_top: Option<f32>,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub strict_preference: bool,
    #[serde(default)]
    pub app_notes: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub session: Option<Session>,
}

impl Default for State {
    fn default() -> Self {
        let profile = Profile::default();
        Self {
            version: 3,
            selected_profile_id: profile.id.clone(),
            profiles: vec![profile],
            history: vec![],
            show_floating: true,
            floating_topmost: true,
            floating_left: None,
            floating_top: None,
            theme: Theme::System,
            strict_preference: false,
            app_notes: Default::default(),
            session: None,
        }
    }
}

impl State {
    pub fn load(path: &Path, legacy: &Path) -> Result<Self> {
        let mut state = read_optional::<Self>(path)?
            .or(read_optional_if_absent(path, legacy)?)
            .unwrap_or_default();
        ensure!(matches!(state.version, 2 | 3), "不支持的学习数据版本");
        if state.version == 2 {
            for record in &mut state.history {
                if record.status == "Running" {
                    record.status = "Interrupted".into();
                }
            }
        }
        if state.profiles.is_empty() {
            state.profiles.push(Profile::default());
        }
        if !state
            .profiles
            .iter()
            .any(|profile| profile.id == state.selected_profile_id)
        {
            state.selected_profile_id = state.profiles[0].id.clone();
        }
        if let Some(session) = &state.session {
            session.profile.validate()?;
            ensure!(
                session.remaining.is_finite()
                    && if session.profile.open_ended {
                        session.remaining == 0. && session.phase == Phase::Study
                    } else {
                        session.remaining > 0.0
                    },
                "计划检查点无效"
            );
        }
        state.version = 3;
        Ok(state)
    }

    pub fn finish(&mut self, status: &str) {
        if let Some(mut session) = self.session.take() {
            session.record.updated_at = Local::now();
            session.record.status = status.into();
            self.history.push(session.record);
        }
    }
}

fn read_optional_if_absent<T: serde::de::DeserializeOwned>(
    path: &Path,
    legacy: &Path,
) -> Result<Option<T>> {
    if path.try_exists()? || backup_path(path).try_exists()? {
        Ok(None)
    } else {
        read_optional(legacy)
    }
}

fn backup_path(path: &Path) -> std::path::PathBuf {
    path.with_extension("json.bak")
}

pub fn read_optional<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let backup = backup_path(path);
    if !path.try_exists()? && !backup.try_exists()? {
        return Ok(None);
    }
    let load = |path: &Path| -> Result<T> { Ok(serde_json::from_slice(&fs::read(path)?)?) };
    load(path)
        .or_else(|_| load(&backup))
        .map(Some)
        .with_context(|| {
            format!(
                "数据和备份无法读取（{}）",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })
}

pub fn save_json<T: Serialize + serde::de::DeserializeOwned>(path: &Path, data: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(data)?;
    if let Ok(previous) = fs::read(path)
        && serde_json::from_slice::<T>(&previous).is_ok()
    {
        atomic_write(&backup_path(path), &previous)?;
    }
    atomic_write(path, &bytes)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|error| error.error)?;
    Ok(())
}

// Called under the application's exclusive data-directory lock, before the first write.
pub fn snapshot_legacy(root: &Path) -> Result<()> {
    let target = root.join("before-0.7.0");
    if target.exists() {
        return Ok(());
    }
    let files = [
        "study-data-rust-v3.json",
        "study-data-v2.json",
        "materials/materials-v1.json",
    ];
    if !files.iter().any(|n| root.join(n).exists()) {
        return Ok(());
    }
    let pending = tempfile::Builder::new()
        .prefix("backup-")
        .tempdir_in(root)?;
    let images = pending.path().join("materials/images");
    fs::create_dir_all(&images)?;
    for name in files {
        for suffix in ["", ".bak"] {
            let rel = format!("{name}{suffix}");
            if root.join(&rel).try_exists()? {
                fs::copy(root.join(&rel), pending.path().join(rel))?;
            }
        }
    }
    let dir = root.join("materials/images");
    if dir.try_exists()? {
        for item in fs::read_dir(dir)? {
            let item = item?;
            if item.file_type()?.is_file() {
                fs::copy(item.path(), images.join(item.file_name()))?;
            }
        }
    }
    fs::rename(pending.path(), &target).context("无法创建升级备份，原文件未修改")?;
    Ok(())
}
