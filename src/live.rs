use crate::config::AppConfig;
use crate::inventory::inventory;
use crate::scanner::ProjectEntry;
use chrono::Utc;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResult {
    pub url: String,
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u32,
    pub checked_at: i64,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcess {
    pub pid: u32,
    pub command: String,
    pub port: u16,
    pub bind_addr: String,
    pub cwd: String,
    pub project_name: Option<String>,
    pub project_path: Option<String>,
    pub local_url: String,
}

/// Kiểm tra song song HTTP/HTTPS status + độ trễ (ms) cho toàn bộ URL triển khai
pub fn probe_urls_parallel(urls: Vec<String>) -> HashMap<String, HealthResult> {
    let unique: Vec<String> = urls
        .into_iter()
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let now = Utc::now().timestamp();
    unique
        .into_par_iter()
        .map(|url| {
            let res = probe_single_url(&url, now);
            (url, res)
        })
        .collect()
}

fn probe_single_url(url: &str, now: i64) -> HealthResult {
    let out = Command::new("curl")
        .args([
            "-sS",
            "-o",
            "/dev/null",
            "-L",
            "--max-redirs",
            "3",
            "--connect-timeout",
            "3",
            "--max-time",
            "5",
            "-w",
            "%{http_code} %{time_total}",
            url,
        ])
        .output();

    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            let parts: Vec<&str> = stdout.trim().split_whitespace().collect();
            let code = parts.first().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
            let latency_ms = parts
                .get(1)
                .and_then(|s| s.parse::<f64>().ok())
                .map(|sec| (sec * 1000.0).round() as u32)
                .unwrap_or(0);

            // 200..499 means server is reachable & responding (e.g. 401/403 on auth-gated admin panels is still UP!)
            let ok = (200..500).contains(&code);
            let note = if code == 0 {
                let stderr = String::from_utf8_lossy(&o.stderr);
                if stderr.contains("timed out") || stderr.contains("Timeout") {
                    "Timeout".to_string()
                } else if stderr.contains("Could not resolve") {
                    "DNS lỗi".to_string()
                } else if stderr.contains("Connection refused") {
                    "Từ chối kết nối".to_string()
                } else {
                    "Không kết nối được".to_string()
                }
            } else if code >= 500 {
                format!("HTTP {code} (Lỗi server)")
            } else if code == 401 || code == 403 {
                format!("HTTP {code} (Có xác thực)")
            } else {
                format!("HTTP {code}")
            };

            HealthResult {
                url: url.to_string(),
                ok,
                status_code: code,
                latency_ms,
                checked_at: now,
                note,
            }
        }
        Err(e) => HealthResult {
            url: url.to_string(),
            ok: false,
            status_code: 0,
            latency_ms: 0,
            checked_at: now,
            note: format!("Lỗi curl: {e}"),
        },
    }
}

/// Quét các tiến trình đang mở cổng TCP LISTEN trên máy Mac và ghép về đúng dự án trong ~/Desktop/projects
pub fn scan_local_running_servers(cfg: &AppConfig, projects: &[ProjectEntry]) -> Vec<RunningProcess> {
    let self_pid = std::process::id();
    let Ok(out) = Command::new("lsof")
        .args(["-iTCP", "-sTCP:LISTEN", "-P", "-n", "-Fn", "-Fc", "-Fp"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    // Parse lsof -F output: p<pid>, c<cmd>, n<addr:port>
    let mut raw_listeners: Vec<(u32, String, String, u16)> = Vec::new();
    let mut cur_pid: u32 = 0;
    let mut cur_cmd = String::new();
    let mut seen_pid_port: HashSet<(u32, u16)> = HashSet::new();

    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(p) = line.strip_prefix('p') {
            cur_pid = p.parse().unwrap_or(0);
            cur_cmd.clear();
        } else if let Some(c) = line.strip_prefix('c') {
            cur_cmd = c.to_string();
        } else if let Some(n) = line.strip_prefix('n') {
            if cur_pid == 0 || cur_pid == self_pid {
                continue;
            }
            if let Some((addr, port_str)) = n.rsplit_once(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    if seen_pid_port.insert((cur_pid, port)) {
                        raw_listeners.push((cur_pid, cur_cmd.clone(), addr.to_string(), port));
                    }
                }
            }
        }
    }

    if raw_listeners.is_empty() {
        return Vec::new();
    }

    // Batch lookup CWD for all unique listening PIDs in a single lsof call!
    let unique_pids: Vec<String> = raw_listeners
        .iter()
        .map(|(pid, _, _, _)| pid.to_string())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let pid_arg = unique_pids.join(",");

    let mut pid_to_cwd: HashMap<u32, String> = HashMap::new();
    if let Ok(cwd_out) = Command::new("lsof")
        .args(["-a", "-p", &pid_arg, "-d", "cwd", "-Fn"])
        .output()
    {
        if cwd_out.status.success() {
            let mut p_id = 0u32;
            for line in String::from_utf8_lossy(&cwd_out.stdout).lines() {
                if let Some(p) = line.strip_prefix('p') {
                    p_id = p.parse().unwrap_or(0);
                } else if let Some(n) = line.strip_prefix('n') {
                    if p_id > 0 {
                        pid_to_cwd.insert(p_id, n.to_string());
                    }
                }
            }
        }
    }

    let root_canon = std::fs::canonicalize(&cfg.projects_root)
        .unwrap_or_else(|_| cfg.projects_root.clone());
    let root_str = root_canon.to_string_lossy().to_string();

    let mut results = Vec::new();
    for (pid, command, bind_addr, port) in raw_listeners {
        let cwd = pid_to_cwd.get(&pid).cloned().unwrap_or_default();
        if cwd.is_empty() || !cwd.starts_with(&root_str) || cwd == root_str {
            continue;
        }
        // Bỏ qua tiến trình nội bộ của AI CLI / IDE (agy, claude, codex, phiên bản nhị phân dạng 2.1.x...)
        if is_agent_or_ide_process(&command) {
            continue;
        }
        // Match longest project path prefix
        let matched = projects
            .iter()
            .filter(|p| p.kind == "dir" && cwd.starts_with(&p.path))
            .max_by_key(|p| p.path.len());
        if matched.is_none() {
            continue;
        }

        results.push(RunningProcess {
            pid,
            command,
            port,
            bind_addr,
            cwd,
            project_name: matched.map(|m| m.name.clone()),
            project_path: matched.map(|m| m.path.clone()),
            local_url: format!("http://127.0.0.1:{port}"),
        });
    }

    results.sort_by_key(|r| r.port);
    results
}

fn is_agent_or_ide_process(command: &str) -> bool {
    let lc = command.trim().to_ascii_lowercase();
    if matches!(
        lc.as_str(),
        "agy" | "claude" | "codex" | "cursor" | "code" | "windsurf" | "zed" | "antigravity" | "projhub"
    ) {
        return true;
    }
    // Claude Code binary trên macOS đôi khi hiển thị tên tiến trình là số phiên bản như "2.1.348"
    let bytes = lc.as_bytes();
    !bytes.is_empty() && bytes.iter().all(|b| b.is_ascii_digit() || *b == b'.')
}

/// Dừng an toàn một dev server cục bộ (CHỈ cho phép nếu PID có CWD nằm trong ~/Desktop/projects và không phải projhub)
pub fn stop_local_project_pid(cfg: &AppConfig, pid: u32) -> Result<String, String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Từ chối dừng tiến trình hệ thống hoặc chính ProjHub.".to_string());
    }
    let out = Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .output()
        .map_err(|e| format!("Không kiểm tra được CWD tiến trình: {e}"))?;
    let mut cwd = String::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(n) = line.strip_prefix('n') {
            cwd = n.to_string();
        }
    }
    let root_canon = std::fs::canonicalize(&cfg.projects_root)
        .unwrap_or_else(|_| cfg.projects_root.clone());
    if cwd.is_empty() || !Path::new(&cwd).starts_with(&root_canon) || Path::new(&cwd) == root_canon {
        return Err("Tiến trình này không chạy từ một thư mục dự án con — từ chối dừng.".to_string());
    }
    if let Ok(comm_out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
    {
        let comm = String::from_utf8_lossy(&comm_out.stdout);
        let base = Path::new(comm.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(comm.trim());
        if is_agent_or_ide_process(base) {
            return Err("Từ chối dừng tiến trình AI CLI / IDE.".to_string());
        }
    }
    let status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .map_err(|e| format!("Không gửi được SIGTERM: {e}"))?;
    if status.success() {
        Ok(format!("Đã gửi tín hiệu dừng (SIGTERM) tới PID {pid}"))
    } else {
        Err(format!("Không thể dừng PID {pid} (có thể tiến trình đã thoát)"))
    }
}

// =========================================================================
// V4.1: CROSS-PROJECT CODE/NOTES SEARCH, SSH VPS TELEMETRY & GIT CONTROLS
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeSearchHit {
    pub project_name: String,
    pub project_path: String,
    pub rel_file: String,
    pub abs_file: String,
    pub line_no: usize,
    pub snippet: String,
    pub is_note: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeSearchResult {
    pub query: String,
    pub elapsed_ms: u64,
    pub total_hits: usize,
    pub hits: Vec<CodeSearchHit>,
}

/// Tìm kiếm chuỗi song song xuyên suốt mã nguồn + ghi chú của tất cả dự án + ~/brain (<250ms)
pub fn search_code_parallel(cfg: &AppConfig, projects: &[ProjectEntry], raw_query: &str) -> CodeSearchResult {
    let start = std::time::Instant::now();
    let q = raw_query.trim();
    if q.len() < 2 {
        return CodeSearchResult {
            query: q.to_string(),
            elapsed_ms: 0,
            total_hits: 0,
            hits: Vec::new(),
        };
    }
    let needle_lower = q.to_lowercase();

    let dir_projects: Vec<(String, String)> = projects
        .iter()
        .filter(|p| p.kind == "dir" && !p.is_archived)
        .map(|p| (p.name.clone(), p.path.clone()))
        .collect();

    let mut all_hits: Vec<CodeSearchHit> = dir_projects
        .into_par_iter()
        .flat_map(|(proj_name, proj_path)| search_single_project(&proj_name, &proj_path, &needle_lower))
        .collect();

    // Also search ~/brain/projects/*.md
    let brain_projs = cfg.brain_dir.join("projects");
    if let Ok(rd) = std::fs::read_dir(&brain_projs) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("md") {
                let fname = e.file_name().to_string_lossy().to_string();
                search_file_lines(
                    "~/brain",
                    &cfg.brain_dir.to_string_lossy(),
                    &format!("projects/{fname}"),
                    &p,
                    &needle_lower,
                    true,
                    &mut all_hits,
                    3,
                );
            }
        }
    }

    // Prioritize notes/configs first, then shorter rel paths
    all_hits.sort_by(|a, b| {
        b.is_note
            .cmp(&a.is_note)
            .then_with(|| a.project_name.cmp(&b.project_name))
            .then_with(|| a.rel_file.len().cmp(&b.rel_file.len()))
    });
    let total_hits = all_hits.len();
    all_hits.truncate(45);

    CodeSearchResult {
        query: q.to_string(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        total_hits,
        hits: all_hits,
    }
}

fn search_single_project(proj_name: &str, proj_path: &str, needle_lower: &str) -> Vec<CodeSearchHit> {
    let root = Path::new(proj_path);
    let mut hits = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    let mut files_scanned = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || files_scanned > 260 || hits.len() >= 4 {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            if files_scanned > 260 || hits.len() >= 4 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            let Ok(md) = entry.metadata() else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                if is_skipped_search_dir(&name) {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if md.is_file() && md.len() <= 256 * 1024 && is_searchable_text_file(&name) {
                files_scanned += 1;
                let rel = path
                    .strip_prefix(root)
                    .map(|r| r.to_string_lossy().to_string())
                    .unwrap_or_else(|_| name.clone());
                let lower = name.to_lowercase();
                let is_note = lower.ends_with(".md") || lower.ends_with(".txt") || lower == ".projhub.json";
                search_file_lines(proj_name, proj_path, &rel, &path, needle_lower, is_note, &mut hits, 2);
            }
        }
    }
    hits
}

fn search_file_lines(
    proj_name: &str,
    proj_path: &str,
    rel_file: &str,
    abs_path: &Path,
    needle_lower: &str,
    is_note: bool,
    out: &mut Vec<CodeSearchHit>,
    max_per_file: usize,
) {
    let Ok(bytes) = std::fs::read(abs_path) else {
        return;
    };
    // Skip binary files quickly
    if bytes.iter().take(512).any(|&b| b == 0) {
        return;
    }
    let text = String::from_utf8_lossy(&bytes);
    if !text.to_lowercase().contains(needle_lower) {
        return;
    }
    let mut found = 0usize;
    for (idx, line) in text.lines().enumerate() {
        if line.to_lowercase().contains(needle_lower) {
            let trimmed = line.trim();
            let snippet: String = trimmed.chars().take(150).collect();
            out.push(CodeSearchHit {
                project_name: proj_name.to_string(),
                project_path: proj_path.to_string(),
                rel_file: rel_file.to_string(),
                abs_file: abs_path.to_string_lossy().to_string(),
                line_no: idx + 1,
                snippet,
                is_note,
            });
            found += 1;
            if found >= max_per_file {
                break;
            }
        }
    }
}

fn is_skipped_search_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "node_modules"
            | "target"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | ".venv"
            | "venv"
            | "__pycache__"
            | "Pods"
            | "DerivedData"
            | ".gradle"
            | "bin"
            | "obj"
            | "vendor"
            | ".idea"
            | ".cache"
            | "coverage"
            | "_archive"
    )
}

fn is_searchable_text_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    if matches!(
        lower.as_str(),
        "dockerfile" | "makefile" | "procfile" | ".projhub.json" | ".env.example"
    ) {
        return true;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    matches!(
        ext,
        "md" | "txt"
            | "rs"
            | "go"
            | "py"
            | "js"
            | "ts"
            | "jsx"
            | "tsx"
            | "swift"
            | "kt"
            | "java"
            | "cs"
            | "c"
            | "cpp"
            | "h"
            | "sh"
            | "zsh"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "sql"
            | "html"
            | "css"
            | "conf"
            | "ini"
            | "service"
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpsTelemetry {
    pub id: String,
    pub label: String,
    pub ssh_target: String,
    pub role: String,
    pub ok: bool,
    pub disk_pct: u8,
    pub disk_text: String,
    pub ram_pct: u8,
    pub ram_text: String,
    pub load_1m: String,
    pub uptime: String,
    pub pm2_online: String,
    pub checked_at: i64,
    pub error: Option<String>,
}

/// Kiểm tra chỉ-đọc song song RAM, Ổ đĩa (/), Load, Uptime, PM2 trên các VPS & Homelab Linux qua SSH key có sẵn
pub fn probe_vps_telemetry_parallel() -> Vec<VpsTelemetry> {
    let targets = &inventory().telemetry_targets;
    let now = Utc::now().timestamp();
    let remote_cmd = "DISK=$(df -h / | awk 'NR==2 {print $5\"|\"$3\"/\"$2}'); RAM=$(free -m | awk 'NR==2 {printf \"%d|%d/%dMB\", ($3*100)/$2, $3, $2}'); LOAD=$(awk '{print $1}' /proc/loadavg); UP=$(uptime -p 2>/dev/null | sed 's/^up //'); PM2=$(command -v pm2 >/dev/null 2>&1 && pm2 jlist 2>/dev/null | grep -o '\"status\":\"online\"' | wc -l || echo '-'); echo \"${DISK}###${RAM}###${LOAD}###${UP}###${PM2}\"";

    targets
        .par_iter()
        .map(|t| {
            let (id, label, ssh_target, role) = (
                t.id.as_str(),
                t.label.as_str(),
                t.ssh_target.as_str(),
                t.role.as_str(),
            );
            let out = Command::new("ssh")
                .args([
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=3",
                    "-o",
                    "ServerAliveInterval=2",
                    "-o",
                    "ServerAliveCountMax=1",
                    "-o",
                    "StrictHostKeyChecking=accept-new",
                    ssh_target,
                    remote_cmd,
                ])
                .output();

            match out {
                Ok(o) if o.status.success() => {
                    let line = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    let parts: Vec<&str> = line.split("###").collect();
                    let (disk_pct, disk_text) = parts
                        .first()
                        .and_then(|s| s.split_once('|'))
                        .map(|(p, t)| (p.trim_end_matches('%').parse::<u8>().unwrap_or(0), t.to_string()))
                        .unwrap_or((0, "-".to_string()));
                    let (ram_pct, ram_text) = parts
                        .get(1)
                        .and_then(|s| s.split_once('|'))
                        .map(|(p, t)| (p.parse::<u8>().unwrap_or(0), t.to_string()))
                        .unwrap_or((0, "-".to_string()));
                    let load_1m = parts.get(2).map(|s| s.trim().to_string()).unwrap_or_else(|| "-".into());
                    let uptime = parts.get(3).map(|s| s.trim().to_string()).unwrap_or_else(|| "-".into());
                    let pm2_online = parts.get(4).map(|s| s.trim().to_string()).unwrap_or_else(|| "-".into());

                    VpsTelemetry {
                        id: id.into(),
                        label: label.into(),
                        ssh_target: ssh_target.into(),
                        role: role.into(),
                        ok: true,
                        disk_pct,
                        disk_text,
                        ram_pct,
                        ram_text,
                        load_1m,
                        uptime,
                        pm2_online,
                        checked_at: now,
                        error: None,
                    }
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr);
                    let short = if err.contains("timed out") || err.contains("No route") {
                        "Timeout / Không tới được mạng"
                    } else if err.contains("Permission denied") {
                        "Từ chối SSH key"
                    } else {
                        "Không kết nối được SSH"
                    };
                    VpsTelemetry {
                        id: id.into(),
                        label: label.into(),
                        ssh_target: ssh_target.into(),
                        role: role.into(),
                        ok: false,
                        disk_pct: 0,
                        disk_text: "-".into(),
                        ram_pct: 0,
                        ram_text: "-".into(),
                        load_1m: "-".into(),
                        uptime: "-".into(),
                        pm2_online: "-".into(),
                        checked_at: now,
                        error: Some(short.into()),
                    }
                }
                Err(e) => VpsTelemetry {
                    id: id.into(),
                    label: label.into(),
                    ssh_target: ssh_target.into(),
                    role: role.into(),
                    ok: false,
                    disk_pct: 0,
                    disk_text: "-".into(),
                    ram_pct: 0,
                    ram_text: "-".into(),
                    load_1m: "-".into(),
                    uptime: "-".into(),
                    pm2_online: "-".into(),
                    checked_at: now,
                    error: Some(format!("Lỗi ssh: {e}")),
                },
            }
        })
        .collect()
}

/// Chuyển nhánh Git an toàn: TỪ CHỐI nếu repo đang có thay đổi chưa commit (tránh mất code)
pub fn git_checkout_branch_safe(cfg: &AppConfig, repo_path: &Path, branch: &str) -> Result<String, String> {
    if !cfg.is_within_projects_root(repo_path) {
        return Err("Repo nằm ngoài ~/Desktop/projects.".to_string());
    }
    let clean_branch = branch.trim();
    if clean_branch.is_empty()
        || clean_branch.starts_with('-')
        || clean_branch.contains("..")
        || clean_branch.contains(' ')
    {
        return Err("Tên nhánh không hợp lệ.".to_string());
    }
    let abs = repo_path.to_string_lossy().to_string();
    let status = Command::new("git")
        .args(["-C", &abs, "status", "--porcelain"])
        .output()
        .map_err(|e| format!("Không kiểm tra được git status: {e}"))?;
    if !String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        return Err("Repo đang có tệp chưa commit — hãy commit hoặc stash trước khi chuyển nhánh.".to_string());
    }
    let out = Command::new("git")
        .args(["-C", &abs, "checkout", clean_branch])
        .output()
        .map_err(|e| format!("Không chạy được git checkout: {e}"))?;
    if out.status.success() {
        Ok(format!("Đã chuyển sang nhánh {clean_branch}"))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!("Không chuyển được nhánh: {err}"))
    }
}

/// Chạy git fetch --all --prune trên 1 repo trong ~/Desktop/projects
pub fn git_fetch_prune(cfg: &AppConfig, repo_path: &Path) -> Result<String, String> {
    if !cfg.is_within_projects_root(repo_path) {
        return Err("Repo nằm ngoài ~/Desktop/projects.".to_string());
    }
    let abs = repo_path.to_string_lossy().to_string();
    let out = Command::new("git")
        .args(["-C", &abs, "fetch", "--all", "--prune"])
        .output()
        .map_err(|e| format!("Không chạy được git fetch: {e}"))?;
    if out.status.success() {
        Ok("Đã đồng bộ git fetch --all --prune".to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!("git fetch lỗi: {err}"))
    }
}

// =========================================================================
// V6.1: LIVE ACTIVE AI AGENT SESSIONS MONITOR (Claude / Codex / Antigravity)
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveAgentSession {
    pub pid: u32,
    pub agent: String, // "Claude Code" | "Codex" | "Antigravity"
    pub elapsed: String,
    pub cwd: String,
    pub project_name: Option<String>,
    pub sub_repo: Option<String>,
    pub project_path: Option<String>,
}

/// Quét các phiên AI Agent (Claude Code, Codex, Antigravity) đang chạy sống trên Mac và ghép về đúng dự án / sub-repo
pub fn scan_active_ai_agents(cfg: &AppConfig, projects: &[ProjectEntry]) -> Vec<ActiveAgentSession> {
    let Ok(out) = Command::new("ps")
        .args(["-eo", "pid=,etime=,comm="])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let mut raw: Vec<(u32, String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let mut parts = t.split_whitespace();
        let Some(pid_s) = parts.next() else { continue };
        let Some(etime) = parts.next() else { continue };
        let Some(comm_raw) = parts.next() else { continue };
        let Ok(pid) = pid_s.parse::<u32>() else { continue };
        let base = Path::new(comm_raw)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(comm_raw)
            .to_ascii_lowercase();

        let agent = if base == "claude" || is_semver_binary(&base) {
            "Claude Code"
        } else if base == "codex" {
            "Codex"
        } else if base == "agy" {
            "Antigravity"
        } else {
            continue;
        };
        raw.push((pid, etime.to_string(), agent.to_string()));
    }

    if raw.is_empty() {
        return Vec::new();
    }

    let pid_arg = raw
        .iter()
        .map(|(p, _, _)| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let mut pid_to_cwd: HashMap<u32, String> = HashMap::new();
    if let Ok(cwd_out) = Command::new("lsof")
        .args(["-a", "-p", &pid_arg, "-d", "cwd", "-Fn"])
        .output()
    {
        if cwd_out.status.success() {
            let mut cur_pid = 0u32;
            for line in String::from_utf8_lossy(&cwd_out.stdout).lines() {
                if let Some(p) = line.strip_prefix('p') {
                    cur_pid = p.parse().unwrap_or(0);
                } else if let Some(n) = line.strip_prefix('n') {
                    if cur_pid > 0 {
                        pid_to_cwd.insert(cur_pid, n.to_string());
                    }
                }
            }
        }
    }

    let root_canon = std::fs::canonicalize(&cfg.projects_root)
        .unwrap_or_else(|_| cfg.projects_root.clone());
    let root_str = root_canon.to_string_lossy().to_string();

    // Deduplicate by (agent, cwd) so multi-process helpers of the same session appear cleanly once
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut sessions = Vec::new();

    for (pid, elapsed, agent) in raw {
        let cwd = pid_to_cwd.get(&pid).cloned().unwrap_or_default();
        if cwd.is_empty() || !cwd.starts_with(&root_str) {
            continue;
        }
        if !seen.insert((agent.clone(), cwd.clone())) {
            continue;
        }
        let matched = projects
            .iter()
            .filter(|p| p.kind == "dir" && (cwd == p.path || cwd.starts_with(&format!("{}/", p.path))))
            .max_by_key(|p| p.path.len());

        let sub_repo = matched.and_then(|m| {
            cwd.strip_prefix(&m.path)
                .map(|rest| rest.trim_start_matches('/'))
                .filter(|s| !s.is_empty())
                .map(|s| s.split('/').next().unwrap_or(s).to_string())
        });

        sessions.push(ActiveAgentSession {
            pid,
            agent,
            elapsed,
            cwd,
            project_name: matched.map(|m| m.name.clone()),
            sub_repo,
            project_path: matched.map(|m| m.path.clone()),
        });
    }

    sessions.sort_by(|a, b| a.project_name.cmp(&b.project_name).then_with(|| a.agent.cmp(&b.agent)));
    sessions
}

fn is_semver_binary(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 3
        && b.contains(&b'.')
        && b.iter().all(|c| c.is_ascii_digit() || *c == b'.')
}
