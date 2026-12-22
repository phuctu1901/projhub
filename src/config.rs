use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub projects_root: PathBuf,
    pub brain_dir: PathBuf,
    pub state_file: PathBuf,
    pub deep_cache_file: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct FileConfig {
    projects_root: Option<PathBuf>,
    brain_dir: Option<PathBuf>,
}

impl AppConfig {
    pub fn load() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let config_dir = home.join(".config").join("projhub");
        let _ = fs::create_dir_all(&config_dir);

        let config_file = config_dir.join("config.json");
        let file_cfg: FileConfig = fs::read_to_string(&config_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let projects_root = env::var_os("PROJHUB_ROOT")
            .map(PathBuf::from)
            .or(file_cfg.projects_root)
            .unwrap_or_else(|| home.join("Desktop").join("projects"));

        let brain_dir = env::var_os("PROJHUB_BRAIN")
            .map(PathBuf::from)
            .or(file_cfg.brain_dir)
            .unwrap_or_else(|| home.join("brain"));

        let state_file = config_dir.join("state.json");
        let deep_cache_file = config_dir.join("deep-index.json");

        Self {
            projects_root,
            brain_dir,
            state_file,
            deep_cache_file,
        }
    }

    pub fn archive_root(&self) -> PathBuf {
        self.projects_root.join("_archive")
    }

    pub fn scratch_root(&self) -> PathBuf {
        self.projects_root.join("_scratch")
    }

    pub fn is_within_projects_root(&self, target: &Path) -> bool {
        let Ok(root) = fs::canonicalize(&self.projects_root) else {
            return false;
        };
        let Ok(canon) = fs::canonicalize(target) else {
            return false;
        };
        canon.starts_with(&root) && canon != root
    }
}

/// Gấp dấu tiếng Việt + chữ thường để tìm kiếm không phân biệt dấu (vd: "sao ke" khớp "sao kê").
pub fn fold_vi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = match ch {
            'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ'
            | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ'
            | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'a',
            'đ' | 'Đ' => 'd',
            'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' | 'É' | 'È'
            | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'e',
            'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' | 'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'i',
            'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ'
            | 'ờ' | 'ở' | 'ỡ' | 'ợ' | 'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ'
            | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'o',
            'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' | 'Ú' | 'Ù'
            | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'u',
            'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'y',
            other => other.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out
}

pub fn normalize_tokens(input: &str) -> Vec<String> {
    fold_vi(input)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|s| s.to_string())
        .collect()
}
