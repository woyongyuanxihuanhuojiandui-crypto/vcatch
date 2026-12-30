use crate::platform;
use crate::smartnaming;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_MAX_CONCURRENT: u32 = 10;
pub const MIN_CONCURRENT: u32 = 1;
pub const MAX_CONCURRENT: u32 = 20;
const MAX_HISTORY: usize = 500;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn clamp_concurrent(n: u32) -> u32 {
    n.clamp(MIN_CONCURRENT, MAX_CONCURRENT)
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VCATCH_DATA_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return PathBuf::from(local).join("vcatch-ytdlp");
        }
    }
    PathBuf::from(".")
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data.json".to_string());
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn read_json_or_default<T>(path: &Path) -> T
where
    T: for<'de> Deserialize<'de> + Default,
{
    let Ok(bytes) = fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn default_max_concurrent() -> u32 {
    DEFAULT_MAX_CONCURRENT
}
fn default_quality() -> String {
    "best".to_string()
}
fn default_theme() -> String {
    "system".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: u32,
    pub download_dir: String,
    pub download_subdir: String,
    pub prefer_mkv: bool,
    #[serde(default = "default_quality")]
    pub preferred_quality: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    pub blocked_domains: Vec<String>,
    #[serde(default = "default_true")]
    pub show_notification: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            download_dir: String::new(),
            download_subdir: String::new(),
            prefer_mkv: false,
            preferred_quality: default_quality(),
            theme: default_theme(),
            blocked_domains: Vec::new(),
            show_notification: true,
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.max_concurrent = clamp_concurrent(self.max_concurrent);
        self.download_dir = self.download_dir.trim().to_string();
        self.download_subdir = self.download_subdir.trim().to_string();
        if self.preferred_quality.trim().is_empty() {
            self.preferred_quality = default_quality();
        }
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = default_theme();
        }
        self.blocked_domains = self
            .blocked_domains
            .iter()
            .map(|d| d.trim().trim_start_matches('.').to_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
    }

    pub fn merge_patch(&mut self, patch: &Value) {
        let Some(obj) = patch.as_object() else {
            return;
        };
        if let Some(v) = obj.get("max_concurrent") {
            if let Some(n) = v.as_i64() {
                self.max_concurrent = clamp_concurrent(n.clamp(MIN_CONCURRENT as i64, MAX_CONCURRENT as i64) as u32);
            }
        }
        if let Some(v) = obj.get("download_dir").and_then(Value::as_str) {
            self.download_dir = v.to_string();
        }
        if let Some(v) = obj.get("download_subdir").and_then(Value::as_str) {
            self.download_subdir = v.to_string();
        }
        if let Some(v) = obj.get("prefer_mkv").and_then(Value::as_bool) {
            self.prefer_mkv = v;
        }
        if let Some(v) = obj.get("preferred_quality").and_then(Value::as_str) {
            self.preferred_quality = v.to_string();
        }
        if let Some(v) = obj.get("theme").and_then(Value::as_str) {
            self.theme = v.to_string();
        }
        if let Some(arr) = obj.get("blocked_domains").and_then(Value::as_array) {
            self.blocked_domains = arr
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect();
        }
        if let Some(v) = obj.get("show_notification").and_then(Value::as_bool) {
            self.show_notification = v;
        }
        self.normalize();
    }

    pub fn base_downloads_dir(&self) -> PathBuf {
        if !self.download_dir.trim().is_empty() {
            return PathBuf::from(self.download_dir.trim());
        }
        platform::downloads_dir().unwrap_or_else(|_| {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("Downloads"))
                .unwrap_or_else(|| PathBuf::from("."))
        })
    }

    pub fn effective_downloads_dir(&self) -> PathBuf {
        let base = self.base_downloads_dir();
        let sub = smartnaming::sanitize_subdir(&self.download_subdir);
        if sub.as_os_str().is_empty() {
            base
        } else {
            base.join(sub)
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct HistoryItem {
    pub path: String,
    pub title: String,
    pub url: String,
    pub page_url: String,
    pub host: String,
    pub quality: String,
    pub ext: String,
    pub size_bytes: Option<u64>,
    pub completed_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NamingRule {
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub domain: String,
    pub regex: Option<String>,
    pub template: String,
    pub subdir: Option<String>,
}

impl Default for NamingRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            domain: String::new(),
            regex: None,
            template: "{title} [{id}]".to_string(),
            subdir: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    pub settings: Settings,
    pub history: Vec<HistoryItem>,
    pub rules: Vec<NamingRule>,
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let mut settings: Settings = read_json_or_default(&dir.join("settings.json"));
        settings.normalize();
        let history: Vec<HistoryItem> = read_json_or_default(&dir.join("history.json"));
        let rules: Vec<NamingRule> = read_json_or_default(&dir.join("rules.json"));
        Self {
            dir,
            settings,
            history,
            rules,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn save_settings(&self) -> io::Result<()> {
        atomic_write_json(&self.dir.join("settings.json"), &self.settings)
    }

    pub fn save_history(&self) -> io::Result<()> {
        atomic_write_json(&self.dir.join("history.json"), &self.history)
    }

    pub fn save_rules(&self) -> io::Result<()> {
        atomic_write_json(&self.dir.join("rules.json"), &self.rules)
    }

    pub fn append_history(&mut self, item: HistoryItem) -> io::Result<()> {
        self.history.retain(|h| h.path != item.path);
        self.history.insert(0, item);
        self.history.truncate(MAX_HISTORY);
        self.save_history()
    }

    pub fn remove_history_by_path(&mut self, path: &str) -> io::Result<bool> {
        let before = self.history.len();
        self.history.retain(|h| h.path != path);
        let changed = self.history.len() != before;
        if changed {
            self.save_history()?;
        }
        Ok(changed)
    }

    pub fn clear_history(&mut self) -> io::Result<()> {
        self.history.clear();
        self.save_history()
    }

    pub fn prune_missing_history(&mut self) -> io::Result<Vec<String>> {
        let mut missing = Vec::new();
        self.history.retain(|h| {
            if h.path.is_empty() || !Path::new(&h.path).exists() {
                missing.push(h.path.clone());
                false
            } else {
                true
            }
        });
        if !missing.is_empty() {
            self.save_history()?;
        }
        Ok(missing)
    }
}
