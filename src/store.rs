use crate::analyzer::DeepAnalysis;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeepIndexCache {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub by_path: HashMap<String, DeepAnalysis>,
}

impl DeepIndexCache {
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => {
                let parsed: Self = serde_json::from_str(&raw).unwrap_or_default();
                if parsed.version == 3 {
                    parsed
                } else {
                    Self {
                        version: 3,
                        by_path: HashMap::new(),
                    }
                }
            }
            Err(_) => Self {
                version: 3,
                by_path: HashMap::new(),
            },
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Không tạo được thư mục config: {e}"))?;
        }
        let mut copy = self.clone();
        copy.version = 3;
        let json = serde_json::to_string(&copy)
            .map_err(|e| format!("Lỗi serialize deep index: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("Lỗi ghi deep index tạm: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Lỗi lưu deep index: {e}"))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectMeta {
    #[serde(default)]
    pub pinned: bool,
    /// "active" | "paused" | "archive" | "" (auto)
    #[serde(default)]
    pub status: Option<String>,
    /// "work-ops" | "products" | "research-re" | "experiments" | "other"
    #[serde(default)]
    pub category: Option<String>,
    /// Tên dự án lớn / hệ sinh thái do người dùng chỉ định ("-" để tách khỏi nhóm tự động)
    #[serde(default)]
    pub suite: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub open_count: u32,
    #[serde(default)]
    pub last_opened: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SizeCacheEntry {
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub computed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRecord {
    pub original_path: String,
    pub archived_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedState {
    #[serde(default)]
    pub version: u32,
    /// Keyed by project name (or relative key) so metadata survives archive/restore moves!
    #[serde(default)]
    pub meta_by_name: HashMap<String, ProjectMeta>,
    /// Keyed by absolute path
    #[serde(default)]
    pub size_cache: HashMap<String, SizeCacheEntry>,
    /// Keyed by archived absolute path -> original absolute path
    #[serde(default)]
    pub archive_history: HashMap<String, ArchiveRecord>,
    /// Tên Dự án lớn đang đặt làm Trọng tâm (vd: "Hệ sinh thái My Shop")
    #[serde(default)]
    pub focus_suite: Option<String>,
}

impl PersistedState {
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self {
                version: 1,
                ..Default::default()
            },
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Không tạo được thư mục config: {e}"))?;
        }
        let mut copy = self.clone();
        copy.version = 1;
        let json = serde_json::to_string_pretty(&copy)
            .map_err(|e| format!("Lỗi serialize state: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("Lỗi ghi state tạm: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Lỗi lưu state: {e}"))?;
        Ok(())
    }

    pub fn record_open(&mut self, name: &str) {
        let entry = self.meta_by_name.entry(name.to_string()).or_default();
        entry.open_count = entry.open_count.saturating_add(1);
        entry.last_opened = Some(Utc::now().timestamp());
    }
}
