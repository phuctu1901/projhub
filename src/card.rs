use crate::brain::truncate_chars;
use crate::scanner::ProjectEntry;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardUrl {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardCall {
    pub target: String,
    #[serde(default)]
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardResource {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardDeployment {
    /// "production" | "staging" | "homelab" | "store" | "device" | "local"
    #[serde(default)]
    pub env: String,
    /// Máy chủ / nền tảng đích (vd: "VPS web (203.0.113.10)", "ai-ubuntu (192.0.2.20)")
    #[serde(default)]
    pub target: String,
    /// Tiến trình / dịch vụ / cổng (vd: "PM2 admin :3006", "systemd :8044")
    #[serde(default)]
    pub service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// "live" | "staging" | "stopped" | "pending" | "archived"
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardLastSession {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub next_steps: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectCard {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tagline: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub category: String,
    /// Tên dự án lớn / hệ sinh thái cha (vd: "Hệ sinh thái My Shop", "Công cụ nội bộ")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_note: Option<String>,
    #[serde(default)]
    pub stack: Vec<String>,
    #[serde(default)]
    pub urls: Vec<CardUrl>,
    #[serde(default)]
    pub deployments: Vec<CardDeployment>,
    #[serde(default)]
    pub calls: Vec<CardCall>,
    #[serde(default)]
    pub resources: Vec<CardResource>,
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
    #[serde(default)]
    pub key_files: Vec<String>,
    #[serde(default)]
    pub last_session: CardLastSession,
}

fn default_schema() -> u32 {
    1
}

pub fn load_project_card(project_dir: &Path) -> Option<ProjectCard> {
    if !project_dir.is_dir() {
        return None;
    }
    for name in [".projhub.json", "projhub.json"] {
        let p = project_dir.join(name);
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(card) = serde_json::from_str::<ProjectCard>(&raw) {
                    return Some(card);
                }
            }
        }
    }
    None
}

/// Lưu `.projhub.json` nguyên tử; mặc định thêm `.projhub.json` vào `.git/info/exclude` để KHÔNG làm bẩn `git status`
pub fn save_project_card(
    project_dir: &Path,
    card: &ProjectCard,
    exclude_from_git: bool,
) -> Result<PathBuf, String> {
    if !project_dir.is_dir() {
        return Err(format!("Không phải thư mục dự án: {}", project_dir.display()));
    }
    let path = project_dir.join(".projhub.json");
    let mut copy = card.clone();
    if copy.schema == 0 {
        copy.schema = 1;
    }
    let json = serde_json::to_string_pretty(&copy)
        .map_err(|e| format!("Lỗi serialize .projhub.json: {e}"))?;
    let tmp = project_dir.join(".projhub.json.tmp");
    fs::write(&tmp, format!("{json}\n"))
        .map_err(|e| format!("Không ghi được .projhub.json.tmp: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Không lưu được .projhub.json: {e}"))?;

    if exclude_from_git {
        ensure_git_info_exclude(project_dir, ".projhub.json");
    }

    Ok(path)
}

fn ensure_git_info_exclude(project_dir: &Path, pattern: &str) {
    let git_dir = project_dir.join(".git");
    if !git_dir.is_dir() {
        return;
    }
    let info_dir = git_dir.join("info");
    if fs::create_dir_all(&info_dir).is_err() {
        return;
    }
    let exclude_file = info_dir.join("exclude");
    let existing = fs::read_to_string(&exclude_file).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == pattern) {
        return;
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str("# ProjHub local AI project card (không làm bẩn git status)\n");
    updated.push_str(pattern);
    updated.push('\n');
    let _ = fs::write(&exclude_file, updated);
}

/// Sinh `.projhub.json` thông minh từ DeepAnalysis + ~/brain/projects/<slug>.md + package.json/Cargo.toml/go.mod
pub fn synthesize_card_from_project(entry: &ProjectEntry) -> ProjectCard {
    let dir = Path::new(&entry.path);
    let brain_md = entry
        .brain_path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok());

    let title = entry
        .brain_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| entry.name.clone());

    let tagline = if !entry.summary.trim().is_empty() {
        truncate_chars(entry.summary.trim(), 160)
    } else if !entry.tech_stack.is_empty() {
        format!("Dự án {} ({})", entry.tech_stack.join(" / "), entry.name)
    } else {
        format!("Thư mục dự án {}", entry.name)
    };

    // Detect runnable commands from manifests
    let commands = detect_project_commands(dir);

    // Extract URLs from deep domains + git web_urls
    let mut urls = Vec::new();
    if let Some(deep) = &entry.deep {
        for dom in deep.domains.iter().take(4) {
            if !dom.contains("localhost") && !dom.ends_with(".local") {
                urls.push(CardUrl {
                    label: dom.clone(),
                    url: format!("https://{dom}"),
                });
            }
        }
        for repo in deep.git_repos.iter().take(2) {
            if let Some(wu) = &repo.web_url {
                let lbl = if repo.rel_path == "." {
                    "GitHub Repo".to_string()
                } else {
                    format!("Git: {}", repo.rel_path)
                };
                urls.push(CardUrl {
                    label: lbl,
                    url: wu.clone(),
                });
            }
        }
    }

    // Build calls from outbound hosts + services
    let mut calls = Vec::new();
    if let Some(deep) = &entry.deep {
        for h in deep.outbound_hosts.iter().take(6) {
            calls.push(CardCall {
                target: h.clone(),
                role: "Máy chủ / VPS / Homelab phát hiện từ cấu hình & mã nguồn".to_string(),
                url: None,
            });
        }
        for s in deep.outbound_services.iter().take(6) {
            calls.push(CardCall {
                target: s.clone(),
                role: "Dịch vụ / API tích hợp".to_string(),
                url: None,
            });
        }
    }

    // Build resources from databases + docs + key configs
    let mut resources = Vec::new();
    if let Some(deep) = &entry.deep {
        for db in deep.databases.iter().take(4) {
            resources.push(CardResource {
                name: format!("CSDL ({})", db.kind),
                path: db.rel_path.clone(),
                note: None,
            });
        }
        for doc in deep.docs.iter().take(3) {
            resources.push(CardResource {
                name: format!("Tài liệu ({})", doc.kind),
                path: doc.rel_path.clone(),
                note: None,
            });
        }
        for cfg in deep
            .configs
            .iter()
            .filter(|c| c.kind == "env" || c.rel_path.contains("docker-compose") || c.rel_path.ends_with(".conf"))
            .take(3)
        {
            resources.push(CardResource {
                name: "Cấu hình".to_string(),
                path: cfg.rel_path.clone(),
                note: None,
            });
        }
    }

    // Key entry files
    let key_files = detect_key_files(dir);

    // Warnings extracted from ~/brain note (lines containing Bẫy / QUAN TRỌNG / TUYỆT ĐỐI / Lưu ý)
    let mut warnings = Vec::new();
    if let Some(bmd) = &brain_md {
        for line in bmd.lines() {
            let t = line.trim().trim_start_matches('-').trim_start_matches('*').trim();
            let low = t.to_lowercase();
            if (low.contains("quan trọng")
                || low.contains("tuyệt đối")
                || low.contains("bẫy")
                || low.contains("cảnh báo")
                || low.contains("không xóa")
                || low.contains("không xoá"))
                && t.len() >= 18
                && warnings.len() < 3
            {
                warnings.push(truncate_chars(&t.replace("**", "").replace('`', ""), 160));
            }
        }
    }

    // Build last_session from git commit or brain summary
    let last_date = chrono::DateTime::from_timestamp(entry.last_touched_secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());

    let last_summary = entry
        .deep
        .as_ref()
        .and_then(|d| d.git_repos.first())
        .and_then(|r| r.last_commit_msg.as_ref())
        .map(|m| format!("Commit gần nhất: {m}"))
        .unwrap_or_else(|| tagline.clone());

    let mut tags = entry.tags.clone();
    if tags.is_empty() {
        for t in entry.tech_stack.iter().take(3) {
            tags.push(t.to_lowercase().replace('/', "-"));
        }
    }

    ProjectCard {
        schema: 1,
        title,
        tagline,
        status: entry.status.clone(),
        category: entry.category.clone(),
        suite: entry.suite.clone(),
        tags,
        brain_note: entry.brain_slug.clone(),
        stack: entry.tech_stack.clone(),
        urls,
        deployments: Vec::new(),
        calls,
        resources,
        commands,
        key_files,
        last_session: CardLastSession {
            date: last_date,
            agent: "ProjHub Auto-Index".to_string(),
            summary: last_summary,
            next_steps: Vec::new(),
            warnings,
        },
    }
}

fn detect_project_commands(dir: &Path) -> BTreeMap<String, String> {
    let mut cmds = BTreeMap::new();

    if dir.join("Cargo.toml").is_file() {
        cmds.insert("build".into(), "cargo build --release".into());
        cmds.insert("run".into(), "cargo run".into());
        cmds.insert("test".into(), "cargo test".into());
    }
    if dir.join("go.mod").is_file() {
        cmds.insert("run".into(), "go run .".into());
        cmds.insert("build".into(), "go build ./...".into());
        cmds.insert("test".into(), "go test ./...".into());
    }
    if let Ok(raw) = fs::read_to_string(dir.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(scripts) = val.get("scripts").and_then(|s| s.as_object()) {
                for key in ["dev", "start", "build", "test"] {
                    if scripts.contains_key(key) {
                        cmds.insert(key.into(), format!("npm run {key}"));
                    }
                }
            }
        }
    }
    if dir.join("docker-compose.yml").is_file() || dir.join("docker-compose.yaml").is_file() {
        cmds.insert("docker".into(), "docker compose up -d".into());
    }
    if dir.join("justfile").is_file() {
        cmds.insert("just".into(), "just --list".into());
    }
    cmds
}

fn detect_key_files(dir: &Path) -> Vec<String> {
    let candidates = [
        "README.md",
        "CLAUDE.md",
        "AGENTS.md",
        "Cargo.toml",
        "go.mod",
        "package.json",
        "pyproject.toml",
        "docker-compose.yml",
        "Dockerfile",
        "main.go",
        "src/main.rs",
        "server.js",
        "app.py",
        "main.py",
    ];
    candidates
        .iter()
        .filter(|c| dir.join(c).is_file())
        .take(6)
        .map(|s| (*s).to_string())
        .collect()
}

pub fn schema_guide_text() -> &'static str {
    r#"{
  "schema": 1,
  "title": "Tên hiển thị dễ nhớ của dự án",
  "tagline": "Mô tả ngắn 1 câu để lướt phát hiểu ngay dự án làm gì",
  "status": "active | paused | archive",
  "category": "work-ops | products | research-re | experiments | other",
  "tags": ["tag1", "tag2"],
  "brain_note": "slug-trong-brain-projects (không .md)",
  "stack": ["Rust", "Go", "Node.js", "Swift"],
  "urls": [{ "label": "Web Admin", "url": "https://..." }],
  "deployments": [
    { "env": "production", "target": "VPS web (203.0.113.10)", "service": "PM2 :3006", "url": "https://...", "status": "live" }
  ],
  "calls": [{ "target": "VPS / API / DB", "role": "Vai trò kết nối" }],
  "resources": [{ "name": "Tên tài nguyên", "path": "đường/dẫn", "note": "Ghi chú" }],
  "commands": { "dev": "...", "build": "...", "deploy": "..." },
  "key_files": ["src/main.rs"],
  "last_session": {
    "date": "YYYY-MM-DD",
    "agent": "Claude Code | Codex | Antigravity",
    "summary": "Vừa làm xong việc gì quan trọng",
    "next_steps": ["Bước tiếp theo 1"],
    "warnings": ["Cảnh báo/bẫy không được chạm vào"]
  }
}"#
}
