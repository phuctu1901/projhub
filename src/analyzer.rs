use crate::config::fold_vi;
use crate::inventory::inventory;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfraNodeDef {
    pub id: String,
    pub label: String,
    pub kind: String, // "vps" | "homelab" | "workstation"
    pub matchers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GitBranchInfo {
    pub name: String,
    pub is_current: bool,
    pub commit_ts: i64,
    pub days_old: i64,
    pub track: String,
    pub last_msg: String,
    pub is_merged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GitWorktreeInfo {
    pub path: String,
    pub branch: String,
    pub head_short: String,
    pub is_main: bool,
    pub is_prunable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GitRepoInfo {
    pub rel_path: String,
    pub abs_path: String,
    pub branch: String,
    pub remote_url: Option<String>,
    pub web_url: Option<String>,
    pub dirty_count: u32,
    pub ahead: u32,
    pub behind: u32,
    pub last_commit_hash: Option<String>,
    pub last_commit_ts: Option<i64>,
    pub last_commit_msg: Option<String>,
    pub last_commit_author: Option<String>,
    pub commits_30d: u32,
    #[serde(default)]
    pub branches: Vec<GitBranchInfo>,
    #[serde(default)]
    pub worktrees: Vec<GitWorktreeInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceItem {
    pub rel_path: String,
    pub abs_path: String,
    pub size_bytes: u64,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelatedProjectLink {
    pub name: String,
    pub path: String,
    pub reason: String, // "direct_ref" | "shared_host" | "shared_domain" | "shared_org"
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeepAnalysis {
    pub analyzed_at: i64,
    pub root_mtime_secs: i64,
    pub last_source_mtime: i64,
    pub last_touched_secs: i64,
    pub total_files: u32,
    pub code_files: u32,
    pub total_size_bytes: u64,
    pub reclaimable_bytes: u64,
    pub git_repos: Vec<GitRepoInfo>,
    pub outbound_hosts: Vec<String>,
    pub outbound_services: Vec<String>,
    pub domains: Vec<String>,
    pub ports: Vec<u16>,
    pub databases: Vec<ResourceItem>,
    pub docs: Vec<ResourceItem>,
    pub configs: Vec<ResourceItem>,
    pub env_keys: Vec<String>,
    pub reclaimable_dirs: Vec<ResourceItem>,
    pub direct_project_refs: Vec<String>,
    #[serde(default)]
    pub related_projects: Vec<RelatedProjectLink>,
}

/// Danh sách hạ tầng đã biết: kho dữ liệu riêng của người dùng + các Host trong ~/.ssh/config
pub fn load_known_infra(brain_dir: &Path) -> Vec<InfraNodeDef> {
    let mut nodes: Vec<InfraNodeDef> = inventory().infra_nodes.clone();

    // Also harvest SSH host aliases & HostNames from ~/.ssh/config dynamically
    if let Some(home) = dirs::home_dir() {
        if let Ok(cfg) = fs::read_to_string(home.join(".ssh").join("config")) {
            let mut cur_host: Option<String> = None;
            let mut cur_ip: Option<String> = None;
            let flush = |h: Option<String>, ip: Option<String>, list: &mut Vec<InfraNodeDef>| {
                let Some(alias) = h else { return };
                if alias.contains('*') || alias.len() < 3 {
                    return;
                }
                let lower_a = alias.to_lowercase();
                if list.iter().any(|n| {
                    n.matchers.iter().any(|m| m.eq_ignore_ascii_case(&lower_a))
                        || ip.as_ref().map(|x| n.matchers.iter().any(|m| m == x)).unwrap_or(false)
                }) {
                    return;
                }
                let mut m = vec![format!("ssh {lower_a}")];
                let label = if let Some(addr) = ip {
                    m.push(addr.clone());
                    format!("SSH {alias} ({addr})")
                } else {
                    format!("SSH {alias}")
                };
                list.push(InfraNodeDef {
                    id: format!("ssh-{lower_a}"),
                    label,
                    kind: "vps".into(),
                    matchers: m,
                });
            };
            for line in cfg.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                let parts: Vec<&str> = t.split_whitespace().collect();
                if parts.len() >= 2 && parts[0].eq_ignore_ascii_case("Host") {
                    flush(cur_host.take(), cur_ip.take(), &mut nodes);
                    cur_host = Some(parts[1].to_string());
                } else if parts.len() >= 2 && parts[0].eq_ignore_ascii_case("HostName") {
                    cur_ip = Some(parts[1].to_string());
                }
            }
            flush(cur_host, cur_ip, &mut nodes);
        }
    }

    let _ = brain_dir;
    nodes
}

const RECLAIMABLE_DIR_NAMES: &[&str] = &[
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".nuxt",
    "dist",
    "build",
    ".gradle",
    "pods",
    "deriveddata",
    ".turbo",
    ".parcel-cache",
    "bin",
    "obj",
];

fn is_reclaimable_dir(name: &str, parent_has_project_manifest: bool) -> bool {
    let lower = name.to_lowercase();
    if matches!(lower.as_str(), "bin" | "obj") {
        return parent_has_project_manifest;
    }
    RECLAIMABLE_DIR_NAMES.contains(&lower.as_str())
}

fn is_code_ext(ext: &str) -> bool {
    matches!(
        ext,
        "rs" | "go" | "js" | "jsx" | "ts" | "tsx" | "py" | "swift" | "kt" | "java" | "cs" | "c"
            | "cpp" | "h" | "hpp" | "sh" | "zsh" | "ps1" | "html" | "css" | "scss" | "vue"
            | "svelte" | "sql" | "dart" | "rb" | "php"
    )
}

fn is_scannable_text_file(name: &str, ext: &str) -> bool {
    let lower = name.to_lowercase();
    if lower == "dockerfile"
        || lower == "makefile"
        || lower == "justfile"
        || lower.starts_with(".env")
        || lower.starts_with("docker-compose")
        || lower.starts_with("ecosystem.config")
    {
        return true;
    }
    matches!(
        ext,
        "rs" | "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "py" | "swift" | "kt" | "cs"
            | "sh" | "ps1" | "toml" | "yaml" | "yml" | "json" | "conf" | "service" | "plist"
            | "md" | "env" | "ini" | "cfg" | "gradle"
    )
}

fn is_config_file(name: &str, ext: &str) -> bool {
    let lower = name.to_lowercase();
    lower == "dockerfile"
        || lower.starts_with("docker-compose")
        || lower.starts_with(".env")
        || lower.starts_with("ecosystem.config")
        || lower == "cargo.toml"
        || lower == "go.mod"
        || lower == "package.json"
        || lower == "pyproject.toml"
        || lower == "requirements.txt"
        || lower == "manifest.json"
        || matches!(ext, "conf" | "service" | "plist")
}

/// Chạy Deep Analysis cho 1 dự án: đệ quy an toàn, đo dung lượng thật + cache tái sinh, đa repo Git, tài nguyên, outbound calls
pub fn analyze_project_deep(
    project_path: &Path,
    project_name: &str,
    root_mtime_secs: i64,
    brain_md_path: Option<&Path>,
    known_infra: &[InfraNodeDef],
    all_project_names: &HashSet<String>,
) -> DeepAnalysis {
    let now = Utc::now().timestamp();
    let mut out = DeepAnalysis {
        analyzed_at: now,
        root_mtime_secs,
        last_source_mtime: 0,
        last_touched_secs: 0,
        ..Default::default()
    };

    if !project_path.exists() {
        return out;
    }

    if !project_path.is_dir() {
        let sz = fs::symlink_metadata(project_path).map(|m| m.len()).unwrap_or(0);
        out.total_files = 1;
        out.total_size_bytes = sz;
        return out;
    }

    let mut git_repo_paths: Vec<(PathBuf, String)> = Vec::new();
    let mut text_scan_queue: Vec<(PathBuf, bool)> = Vec::new(); // (path, is_env)
    let mut databases: Vec<ResourceItem> = Vec::new();
    let mut docs: Vec<ResourceItem> = Vec::new();
    let mut configs: Vec<ResourceItem> = Vec::new();
    let mut reclaimable_dirs: Vec<ResourceItem> = Vec::new();

    // Check top-level .git
    if project_path.join(".git").exists() {
        git_repo_paths.push((project_path.to_path_buf(), ".".to_string()));
    }

    // Iterative walk (prunes heavy build dirs, measures their sizes cleanly)
    struct Frame {
        dir: PathBuf,
        depth: usize,
    }
    let mut stack = vec![Frame {
        dir: project_path.to_path_buf(),
        depth: 0,
    }];
    let mut visited_dirs: usize = 0;

    while let Some(frame) = stack.pop() {
        visited_dirs += 1;
        if visited_dirs > 25_000 {
            break;
        }
        let Ok(rd) = fs::read_dir(&frame.dir) else {
            continue;
        };

        // Check if current dir has .csproj/.sln for bin/obj heuristic
        let mut entries = Vec::new();
        let mut has_dotnet_manifest = false;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if lower.ends_with(".csproj") || lower.ends_with(".sln") {
                has_dotnet_manifest = true;
            }
            entries.push((e.path(), name, lower));
        }

        for (p, name, lower) in entries {
            let Ok(md) = fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }

            if md.is_dir() {
                if lower == ".git" {
                    // Add size of .git without recursing into text scan
                    out.total_size_bytes = out.total_size_bytes.saturating_add(fast_dir_bytes(&p));
                    continue;
                }
                if name.starts_with('.') && lower != ".venv" && lower != ".next" && lower != ".nuxt" && lower != ".gradle" {
                    out.total_size_bytes = out.total_size_bytes.saturating_add(fast_dir_bytes(&p));
                    continue;
                }

                // Detect nested git repos up to depth 3
                if frame.depth < 3 && p.join(".git").exists() {
                    let rel = p
                        .strip_prefix(project_path)
                        .map(|r| r.to_string_lossy().to_string())
                        .unwrap_or_else(|_| name.clone());
                    git_repo_paths.push((p.clone(), rel));
                }

                // Heavy regenerable dirs: measure size and prune!
                if is_reclaimable_dir(&name, has_dotnet_manifest) {
                    let sz = fast_dir_bytes(&p);
                    out.total_size_bytes = out.total_size_bytes.saturating_add(sz);
                    out.reclaimable_bytes = out.reclaimable_bytes.saturating_add(sz);
                    if sz >= 1_048_576 {
                        // Track reclaimable dirs >= 1 MB
                        let rel = p
                            .strip_prefix(project_path)
                            .map(|r| r.to_string_lossy().to_string())
                            .unwrap_or_else(|_| name.clone());
                        reclaimable_dirs.push(ResourceItem {
                            rel_path: rel,
                            abs_path: p.to_string_lossy().to_string(),
                            size_bytes: sz,
                            kind: lower.clone(),
                        });
                    }
                    continue;
                }

                if frame.depth < 7 {
                    stack.push(Frame {
                        dir: p,
                        depth: frame.depth + 1,
                    });
                } else {
                    out.total_size_bytes = out.total_size_bytes.saturating_add(fast_dir_bytes(&p));
                }
                continue;
            }

            // Regular file
            let fsize = md.len();
            out.total_files = out.total_files.saturating_add(1);
            out.total_size_bytes = out.total_size_bytes.saturating_add(fsize);

            if lower == ".ds_store" || lower == ".projhub.json" || lower == "projhub.json" {
                continue;
            }

            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();

            if is_code_ext(&ext) {
                out.code_files = out.code_files.saturating_add(1);
            }

            // Real last-touched source mtime (skip noisy lock/log files)
            if !matches!(ext.as_str(), "log" | "tmp" | "bak" | "pyc") {
                if let Ok(modified) = md.modified() {
                    if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                        let secs = dur.as_secs() as i64;
                        if secs > out.last_source_mtime && secs <= now + 86_400 {
                            out.last_source_mtime = secs;
                        }
                    }
                }
            }

            let rel = p
                .strip_prefix(project_path)
                .map(|r| r.to_string_lossy().to_string())
                .unwrap_or_else(|_| name.clone());

            // Classify resources
            if matches!(ext.as_str(), "db" | "sqlite" | "sqlite3" | "sql" | "duckdb")
                && !lower.ends_with("-shm")
                && !lower.ends_with("-wal")
                && databases.len() < 25
            {
                databases.push(ResourceItem {
                    rel_path: rel.clone(),
                    abs_path: p.to_string_lossy().to_string(),
                    size_bytes: fsize,
                    kind: ext.clone(),
                });
            } else if matches!(ext.as_str(), "docx" | "pdf" | "pptx" | "xlsx")
                && frame.depth <= 3
                && docs.len() < 25
            {
                docs.push(ResourceItem {
                    rel_path: rel.clone(),
                    abs_path: p.to_string_lossy().to_string(),
                    size_bytes: fsize,
                    kind: ext.clone(),
                });
            } else if is_config_file(&name, &ext) && frame.depth <= 3 && configs.len() < 30 {
                configs.push(ResourceItem {
                    rel_path: rel.clone(),
                    abs_path: p.to_string_lossy().to_string(),
                    size_bytes: fsize,
                    kind: if lower.starts_with(".env") {
                        "env".to_string()
                    } else {
                        ext.clone()
                    },
                });
            }

            // Queue high-signal text files for dependency/infra scanning (bounded for speed)
            if fsize > 0
                && fsize <= 220_000
                && frame.depth <= 4
                && text_scan_queue.len() < 95
                && is_scannable_text_file(&name, &ext)
                && !lower.ends_with(".min.js")
                && !lower.ends_with(".lock")
                && lower != "package-lock.json"
            {
                let is_env = lower.starts_with(".env");
                text_scan_queue.push((p, is_env));
            }
        }
    }

    // Sort resource lists by size descending
    databases.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    docs.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    reclaimable_dirs.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    reclaimable_dirs.truncate(15);

    out.databases = databases;
    out.docs = docs;
    out.configs = configs;
    out.reclaimable_dirs = reclaimable_dirs;

    // Inspect all discovered Git repos (deep!)
    git_repo_paths.sort_by(|a, b| a.1.cmp(&b.1));
    git_repo_paths.dedup_by(|a, b| a.0 == b.0);
    for (repo_path, rel_path) in git_repo_paths.into_iter().take(12) {
        let info = inspect_git_repo_deep(&repo_path, &rel_path);
        if let Some(ts) = info.last_commit_ts {
            if ts > out.last_touched_secs && ts <= now + 86_400 {
                out.last_touched_secs = ts;
            }
        }
        out.git_repos.push(info);
    }
    if out.last_source_mtime > out.last_touched_secs {
        out.last_touched_secs = out.last_source_mtime;
    }
    if out.last_touched_secs == 0 {
        out.last_touched_secs = root_mtime_secs;
    }

    // Scan queued text files + brain note for hosts, external services, domains, ports, env keys & cross-project refs
    let mut hosts_set: BTreeSet<String> = BTreeSet::new();
    let mut services_set: BTreeSet<String> = BTreeSet::new();
    let mut domains_set: BTreeSet<String> = BTreeSet::new();
    let mut ports_set: BTreeSet<u16> = BTreeSet::new();
    let mut env_keys_set: BTreeSet<String> = BTreeSet::new();
    let mut direct_refs_set: BTreeSet<String> = BTreeSet::new();

    // Sort queue so high-priority config/docs files are scanned first
    text_scan_queue.sort_by_key(|(p, is_env)| {
        let n = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        if *is_env || n.starts_with("docker-compose") || n == "package.json" || n == "cargo.toml" || n == "go.mod" {
            0
        } else if n.ends_with(".md") || n.ends_with(".sh") || n.ends_with(".conf") {
            1
        } else {
            2
        }
    });

    for (file_path, is_env) in text_scan_queue {
        let Ok(content) = fs::read_to_string(&file_path) else {
            continue;
        };
        if is_env {
            extract_env_keys(&content, &mut env_keys_set);
        }
        scan_text_signals(
            &content,
            project_name,
            known_infra,
            all_project_names,
            &mut hosts_set,
            &mut services_set,
            &mut domains_set,
            &mut ports_set,
            &mut direct_refs_set,
        );
    }

    // Also scan linked ~/brain/projects/<slug>.md so brain knowledge enriches calls/hosts/services!
    if let Some(bp) = brain_md_path {
        if let Ok(content) = fs::read_to_string(bp) {
            scan_text_signals(
                &content,
                project_name,
                known_infra,
                all_project_names,
                &mut hosts_set,
                &mut services_set,
                &mut domains_set,
                &mut ports_set,
                &mut direct_refs_set,
            );
        }
    }

    // Add SQLite service tag automatically if project contains .db/.sqlite files
    if !out.databases.is_empty() {
        services_set.insert("SQLite / CSDL cục bộ".to_string());
    }

    out.outbound_hosts = hosts_set.into_iter().collect();
    out.outbound_services = services_set.into_iter().collect();
    out.domains = domains_set.into_iter().take(16).collect();
    out.ports = ports_set.into_iter().take(14).collect();
    out.env_keys = env_keys_set.into_iter().take(40).collect();
    out.direct_project_refs = direct_refs_set.into_iter().take(20).collect();

    out
}

fn fast_dir_bytes(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack = vec![path.to_path_buf()];
    let mut visited: usize = 0;
    while let Some(dir) = stack.pop() {
        visited += 1;
        if visited > 60_000 {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                stack.push(e.path());
            } else {
                total = total.saturating_add(md.len());
            }
        }
    }
    total
}

fn extract_env_keys(content: &str, keys: &mut BTreeSet<String>) {
    for line in content.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let cleaned = t.strip_prefix("export ").unwrap_or(t);
        if let Some((k, _)) = cleaned.split_once('=') {
            let key = k.trim();
            if !key.is_empty()
                && key.len() <= 48
                && key
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && key.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
            {
                keys.insert(key.to_string());
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_text_signals(
    content: &str,
    self_name: &str,
    known_infra: &[InfraNodeDef],
    all_project_names: &HashSet<String>,
    hosts_set: &mut BTreeSet<String>,
    services_set: &mut BTreeSet<String>,
    domains_set: &mut BTreeSet<String>,
    ports_set: &mut BTreeSet<u16>,
    direct_refs_set: &mut BTreeSet<String>,
) {
    let lower = content.to_lowercase();

    // 1. Match known VPS / Homelab / Workstation hosts
    for node in known_infra {
        if node.matchers.iter().any(|m| lower.contains(&m.to_lowercase())) {
            hosts_set.insert(node.label.clone());
        }
    }

    // 2. Match External APIs & Backend Services
    let service_rules: &[(&str, &[&str])] = &[
        ("Telegram Bot API", &["api.telegram.org", "node-telegram-bot-api", "telebot", "telegram_bot_token", "aiogram", "pyrogram", "telethon", "grammy"]),
        ("Ollama / Local LLM", &["11434", "ollama", "qwen3.5", "llama-server", "open-webui"]),
        ("OpenAI / Anthropic / Gemini / DeepSeek", &["api.openai.com", "api.anthropic.com", "generativelanguage.googleapis.com", "api.deepseek.com", "openrouter.ai", "api.z.ai"]),
        ("Zalo / Zalo Web", &["chat.zalo.me", "zaloapp.com", "zdn.vn", "zalo.me"]),
        ("Facebook / Graph API", &["graph.facebook.com", "www.facebook.com", "m.facebook.com"]),
        ("Cloudflare / Tunnel", &["cloudflared", "cloudflare.com", "cf-connecting-ip", "workers.dev"]),
        ("PostgreSQL", &["postgres://", "postgresql://", "psycopg", "pg_pool", "sqlx::postgres"]),
        ("MySQL / MariaDB", &["mysql://", "mariadb", "pymysql", "mysql2"]),
        ("Redis", &["redis://", "ioredis", "redis.createclient"]),
        ("MongoDB", &["mongodb://", "mongodb+srv://", "mongoose"]),
        ("Docker / Compose", &["docker-compose", "dockerfile", "container_name:"]),
        ("Playwright / Browser Automation", &["playwright", "puppeteer", "selenium", "chromedriver"]),
        ("PM2 / Systemd", &["pm2 restart", "ecosystem.config", "systemctl ", "systemd"]),
        ("Supabase / Firebase", &["supabase.co", "firebaseio.com", "firebaseapp.com"]),
        ("OCR / Vision AI", &["surya", "tesseract", "paddleocr", "dots.ocr", "mlx_vlm", "vllm"]),
        ("BLE / USB / Hardware", &["corebluetooth", "bleak", "libusb", "iokit", "scsi", "esp32"]),
    ];
    for (label, needles) in service_rules {
        if needles.iter().any(|n| lower.contains(n)) {
            services_set.insert((*label).to_string());
        }
    }

    // 3. Extract meaningful HTTP/HTTPS domains & ports (skip generic CDNs/boilerplate)
    let mut rest = content;
    let mut url_hits = 0usize;
    while url_hits < 60 {
        let next_https = rest.find("https://");
        let next_http = rest.find("http://");
        let Some((pos, scheme_len)) = (match (next_https, next_http) {
            (Some(a), Some(b)) => {
                if a < b { Some((a, 8)) } else { Some((b, 7)) }
            }
            (Some(a), None) => Some((a, 8)),
            (None, Some(b)) => Some((b, 7)),
            (None, None) => None,
        }) else {
            break;
        };
        url_hits += 1;
        let after = &rest[pos + scheme_len..];
        let host_port: String = after
            .chars()
            .take_while(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_')
            })
            .collect();
        rest = after;

        if host_port.is_empty() || host_port.len() > 80 {
            continue;
        }
        let (host, port_opt) = match host_port.split_once(':') {
            Some((h, p)) => (h.to_lowercase(), p.parse::<u16>().ok()),
            None => (host_port.to_lowercase(), None),
        };
        if let Some(port) = port_opt {
            if port >= 80 && port != 443 {
                ports_set.insert(port);
            }
        }
        if !host.is_empty()
            && host.contains('.')
            && !is_noisy_domain(&host)
            && !host.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            domains_set.insert(host);
        }
    }

    // 4. Extract explicit Desktop/projects/<other> references
    let self_lower = self_name.to_lowercase();
    let needle = "Desktop/projects/";
    let mut r2 = content;
    while let Some(idx) = r2.find(needle) {
        let after = &r2[idx + needle.len()..];
        let seg: String = after
            .chars()
            .take_while(|c| {
                !matches!(
                    c,
                    '/' | ' ' | '`' | ')' | ']' | '"' | '\'' | ',' | ';' | ':' | '*' | '\t' | '\n'
                )
            })
            .collect();
        r2 = after;
        let seg_lower = seg.to_lowercase();
        if !seg_lower.is_empty()
            && seg_lower != self_lower
            && all_project_names.contains(&seg_lower)
        {
            direct_refs_set.insert(seg);
        }
    }
}

fn is_noisy_domain(host: &str) -> bool {
    let noisy = [
        "github.com",
        "raw.githubusercontent.com",
        "npmjs.org",
        "registry.npmjs.org",
        "pypi.org",
        "crates.io",
        "w3.org",
        "example.com",
        "localhost",
        "schemas.microsoft.com",
        "schemas.openxmlformats.org",
        "fonts.googleapis.com",
        "fonts.gstatic.com",
        "cdn.jsdelivr.net",
        "unpkg.com",
        "cdnjs.cloudflare.com",
        "apple.com",
        "developer.apple.com",
        "google.com",
        "stackoverflow.com",
        "mozilla.org",
        "creativecommons.org",
        "apache.org",
        "opensource.org",
        "shields.io",
        "img.shields.io",
        "ipinfo.io",
        "t.me",
        "telegram.me",
    ];
    noisy.iter().any(|n| host == *n || host.ends_with(&format!(".{n}")))
}

pub fn inspect_git_repo_deep(git_root: &Path, rel_path: &str) -> GitRepoInfo {
    let abs_path = git_root.to_string_lossy().to_string();

    // Branch from .git/HEAD
    let branch = fs::read_to_string(git_root.join(".git").join("HEAD"))
        .ok()
        .map(|raw| {
            let t = raw.trim();
            if let Some(r) = t.strip_prefix("ref: refs/heads/") {
                r.to_string()
            } else {
                t.chars().take(8).collect()
            }
        })
        .unwrap_or_else(|| "HEAD".to_string());

    // Remote origin URL + GitHub/GitLab Web URL
    let remote_url = fs::read_to_string(git_root.join(".git").join("config"))
        .ok()
        .and_then(|cfg| parse_git_origin(&cfg));
    let web_url = remote_url.as_deref().and_then(remote_to_web_url);

    // 1 single fast git command: status --porcelain=v2 --branch (gives dirty + ahead/behind together!)
    let mut dirty_count = 0u32;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    if let Ok(out) = Command::new("git")
        .args(["-C", &abs_path, "status", "--porcelain=v2", "--branch"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some(ab) = line.strip_prefix("# branch.ab ") {
                    for part in ab.split_whitespace() {
                        if let Some(a) = part.strip_prefix('+') {
                            ahead = a.parse().unwrap_or(0);
                        } else if let Some(b) = part.strip_prefix('-') {
                            behind = b.parse().unwrap_or(0);
                        }
                    }
                } else if !line.starts_with('#') && !line.trim().is_empty() {
                    dirty_count = dirty_count.saturating_add(1);
                }
            }
        }
    }

    // Last commit metadata
    let mut last_commit_hash = None;
    let mut last_commit_ts = None;
    let mut last_commit_author = None;
    let mut last_commit_msg = None;
    if let Ok(out) = Command::new("git")
        .args(["-C", &abs_path, "log", "-1", "--format=%h%x1f%ct%x1f%an%x1f%s"])
        .output()
    {
        if out.status.success() {
            let line = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = line.trim().split('\x1f').collect();
            if parts.len() >= 4 {
                last_commit_hash = Some(parts[0].to_string());
                last_commit_ts = parts[1].parse::<i64>().ok();
                last_commit_author = Some(parts[2].to_string());
                last_commit_msg = Some(parts[3].chars().take(120).collect());
            }
        }
    }

    // Commit count in last 30 days
    let commits_30d = Command::new("git")
        .args(["-C", &abs_path, "rev-list", "--count", "--since=30 days ago", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
        .unwrap_or(0);

    // Local branches (sorted by newest commit, up to 40) + merged status
    let now_ts = Utc::now().timestamp();
    let merged_set: HashSet<String> = Command::new("git")
        .args(["-C", &abs_path, "branch", "--merged", "HEAD", "--format=%(refname:short)"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let mut branches: Vec<GitBranchInfo> = Vec::new();
    if let Ok(out) = Command::new("git")
        .args([
            "-C",
            &abs_path,
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(HEAD)%1f%(refname:short)%1f%(committerdate:unix)%1f%(upstream:track,nobracket)%1f%(subject)",
            "refs/heads",
        ])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines().take(40) {
                let parts: Vec<&str> = line.split('\x1f').collect();
                if parts.len() >= 5 {
                    let is_current = parts[0].trim() == "*";
                    let bname = parts[1].trim().to_string();
                    let commit_ts = parts[2].trim().parse::<i64>().unwrap_or(0);
                    let days_old = if commit_ts > 0 {
                        (now_ts - commit_ts).max(0) / 86_400
                    } else {
                        0
                    };
                    let track = parts[3].trim().to_string();
                    let last_msg: String = parts[4].trim().chars().take(100).collect();
                    let is_merged = !is_current && merged_set.contains(&bname);
                    branches.push(GitBranchInfo {
                        name: bname,
                        is_current,
                        commit_ts,
                        days_old,
                        track,
                        last_msg,
                        is_merged,
                    });
                }
            }
        }
    }

    // Linked git worktrees
    let worktrees = parse_git_worktrees(&abs_path);

    GitRepoInfo {
        rel_path: rel_path.to_string(),
        abs_path,
        branch,
        remote_url,
        web_url,
        dirty_count,
        ahead,
        behind,
        last_commit_hash,
        last_commit_ts,
        last_commit_msg,
        last_commit_author,
        commits_30d,
        branches,
        worktrees,
    }
}

fn parse_git_worktrees(abs_path: &str) -> Vec<GitWorktreeInfo> {
    let Ok(out) = Command::new("git")
        .args(["-C", abs_path, "worktree", "list", "--porcelain"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let mut res = Vec::new();
    let mut cur_path = String::new();
    let mut cur_branch = String::new();
    let mut cur_head = String::new();
    let mut cur_prunable = false;

    let flush = |res: &mut Vec<GitWorktreeInfo>,
                 path: &mut String,
                 branch: &mut String,
                 head: &mut String,
                 prunable: &mut bool| {
        if !path.is_empty() {
            let is_main = res.is_empty();
            res.push(GitWorktreeInfo {
                path: std::mem::take(path),
                branch: if branch.is_empty() {
                    "(detached)".to_string()
                } else {
                    std::mem::take(branch)
                },
                head_short: std::mem::take(head),
                is_main,
                is_prunable: *prunable,
            });
            *prunable = false;
        }
    };

    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let t = line.trim();
        if t.is_empty() {
            flush(&mut res, &mut cur_path, &mut cur_branch, &mut cur_head, &mut cur_prunable);
        } else if let Some(p) = t.strip_prefix("worktree ") {
            cur_path = p.trim().to_string();
        } else if let Some(h) = t.strip_prefix("HEAD ") {
            cur_head = h.trim().chars().take(8).collect();
        } else if let Some(b) = t.strip_prefix("branch refs/heads/") {
            cur_branch = b.trim().to_string();
        } else if t.starts_with("prunable") {
            cur_prunable = true;
        }
    }
    flush(&mut res, &mut cur_path, &mut cur_branch, &mut cur_head, &mut cur_prunable);
    res
}

fn parse_git_origin(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_origin = t == "[remote \"origin\"]";
            continue;
        }
        if in_origin {
            if let Some(rest) = t.strip_prefix("url") {
                if let Some(val) = rest.trim().strip_prefix('=') {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

pub fn remote_to_web_url(remote: &str) -> Option<String> {
    let r = remote.trim();
    if r.starts_with("https://") || r.starts_with("http://") {
        return Some(r.trim_end_matches(".git").to_string());
    }
    if let Some(rest) = r.strip_prefix("git@") {
        if let Some((host, path)) = rest.split_once(':') {
            return Some(format!("https://{}/{}", host, path.trim_end_matches(".git")));
        }
    }
    if let Some(rest) = r.strip_prefix("ssh://git@") {
        return Some(format!("https://{}", rest.trim_end_matches(".git")));
    }
    None
}

/// Xây đồ thị quan hệ chéo giữa toàn bộ dự án (gọi trực tiếp + dùng chung VPS/domain/GitHub org)
pub fn build_cross_project_relations(projects: &mut [crate::scanner::ProjectEntry]) {
    let name_to_path: HashMap<String, (String, String)> = projects
        .iter()
        .map(|p| (p.name.to_lowercase(), (p.name.clone(), p.path.clone())))
        .collect();

    // Reverse index: host -> vec<(name, path)>
    let mut host_to_projects: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut org_to_projects: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();

    for p in projects.iter() {
        if let Some(deep) = &p.deep {
            for h in &deep.outbound_hosts {
                host_to_projects
                    .entry(h.clone())
                    .or_default()
                    .push((p.name.clone(), p.path.clone()));
            }
            for repo in &deep.git_repos {
                if let Some(web) = &repo.web_url {
                    if let Some(org) = extract_github_org(web) {
                        org_to_projects
                            .entry(org)
                            .or_default()
                            .push((p.name.clone(), p.path.clone()));
                    }
                }
            }
        }
    }

    for p in projects.iter_mut() {
        let self_lower = p.name.to_lowercase();
        let mut links: Vec<RelatedProjectLink> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        if let Some(deep) = &p.deep {
            // 1. Direct path references
            for r in &deep.direct_project_refs {
                if let Some((orig_name, path)) = name_to_path.get(&r.to_lowercase()) {
                    if seen.insert(orig_name.to_lowercase()) {
                        links.push(RelatedProjectLink {
                            name: orig_name.clone(),
                            path: path.clone(),
                            reason: "direct_ref".into(),
                            detail: "Tham chiếu trực tiếp đường dẫn".into(),
                        });
                    }
                }
            }
            // 2. Shared VPS / Homelab hosts
            for h in &deep.outbound_hosts {
                if let Some(peers) = host_to_projects.get(h) {
                    for (peer_name, peer_path) in peers {
                        let pl = peer_name.to_lowercase();
                        if pl == self_lower || !seen.insert(pl) {
                            continue;
                        }
                        links.push(RelatedProjectLink {
                            name: peer_name.clone(),
                            path: peer_path.clone(),
                            reason: "shared_host".into(),
                            detail: format!("Cùng gọi {h}"),
                        });
                        if links.len() >= 14 {
                            break;
                        }
                    }
                }
            }
            // 3. Shared GitHub org (non-personal or specific orgs)
            for repo in &deep.git_repos {
                if let Some(web) = &repo.web_url {
                    if let Some(org) = extract_github_org(web) {
                        if let Some(peers) = org_to_projects.get(&org) {
                            if peers.len() <= 10 {
                                for (peer_name, peer_path) in peers {
                                    let pl = peer_name.to_lowercase();
                                    if pl == self_lower || !seen.insert(pl) {
                                        continue;
                                    }
                                    links.push(RelatedProjectLink {
                                        name: peer_name.clone(),
                                        path: peer_path.clone(),
                                        reason: "shared_org".into(),
                                        detail: format!("Cùng GitHub org: {org}"),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(deep) = &mut p.deep {
            deep.related_projects = links;
            // Enrich search_blob with deep signals so user can search by IP, host, domain, port, service, commit, org!
            let mut extra = Vec::new();
            extra.extend(deep.outbound_hosts.iter().cloned());
            extra.extend(deep.outbound_services.iter().cloned());
            extra.extend(deep.domains.iter().cloned());
            for port in &deep.ports {
                extra.push(port.to_string());
            }
            for repo in &deep.git_repos {
                if let Some(u) = &repo.web_url {
                    extra.push(u.clone());
                }
                if let Some(m) = &repo.last_commit_msg {
                    extra.push(m.clone());
                }
                for br in &repo.branches {
                    extra.push(br.name.clone());
                    if !br.last_msg.is_empty() {
                        extra.push(br.last_msg.clone());
                    }
                }
            }
            for db in &deep.databases {
                extra.push(db.rel_path.clone());
            }
            if !extra.is_empty() {
                p.search_blob.push(' ');
                p.search_blob.push_str(&fold_vi(&extra.join(" ")));
            }
        }
    }
}

fn extract_github_org(web_url: &str) -> Option<String> {
    let rest = web_url
        .strip_prefix("https://github.com/")
        .or_else(|| web_url.strip_prefix("http://github.com/"))?;
    let org = rest.split('/').next()?.trim();
    if org.len() >= 2 {
        Some(org.to_string())
    } else {
        None
    }
}
