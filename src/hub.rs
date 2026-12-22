use crate::analyzer::remote_to_web_url;
use crate::brain::truncate_chars;
use crate::card::{load_project_card, save_project_card, ProjectCard};
use crate::scanner::ProjectEntry;
use chrono::Local;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const HUB_DIR_NAME: &str = ".projhub-hub";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusMessage {
    pub id: String,
    pub ts: String,
    pub from_agent: String,
    #[serde(default)]
    pub from_repo: String,
    /// Target sub-repo name, or "all" for broadcast across all agents in the mega-project
    #[serde(default = "default_all")]
    pub to_repo: String,
    /// "handoff" | "request" | "blocker" | "decision" | "sync" | "done"
    #[serde(default = "default_kind")]
    pub kind: String,
    /// "open" | "ack" | "resolved"
    #[serde(default = "default_open")]
    pub status: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack_at: Option<String>,
}

fn default_all() -> String {
    "all".to_string()
}
fn default_kind() -> String {
    "handoff".to_string()
}
fn default_open() -> String {
    "open".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubRepoNode {
    pub name: String,
    pub abs_path: String,
    pub rel_path: String,
    pub is_git: bool,
    pub branch: String,
    pub branch_count: usize,
    pub dirty_count: u32,
    pub ahead: u32,
    pub behind: u32,
    pub web_url: Option<String>,
    pub last_commit_hash: Option<String>,
    pub last_commit_date: Option<String>,
    pub last_commit_msg: Option<String>,
    pub has_link: bool,
    pub has_card: bool,
    pub open_inbox_count: usize,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MegaHubView {
    pub mega_name: String,
    pub mega_path: String,
    pub hub_dir: String,
    pub initialized: bool,
    pub sub_repos: Vec<SubRepoNode>,
    pub messages: Vec<BusMessage>,
    pub open_messages_count: usize,
    pub decisions_markdown: String,
    pub decisions_count: usize,
}

/// Kiểm tra nhanh thư mục có phải Mega-Project (có .projhub-hub/ hoặc chứa >= 2 repo con)
pub fn detect_sub_repos(mega_dir: &Path) -> Vec<SubRepoNode> {
    let Ok(rd) = fs::read_dir(mega_dir) else {
        return Vec::new();
    };

    // Map symlink aliases pointing to sibling dirs (e.g. app-desktop -> app-desktop-macos)
    let mut alias_map: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut real_dirs: Vec<(String, PathBuf)> = Vec::new();

    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build" || name == "dist" {
            continue;
        }
        let path = entry.path();
        let Ok(sym_md) = fs::symlink_metadata(&path) else { continue };
        if sym_md.file_type().is_symlink() {
            if let Ok(target) = fs::canonicalize(&path) {
                alias_map.entry(target).or_default().push(name);
            }
            continue;
        }
        if sym_md.is_dir() {
            real_dirs.push((name, path));
        }
    }

    let mut nodes: Vec<SubRepoNode> = Vec::new();
    for (name, path) in real_dirs {
        let is_git = path.join(".git").exists();
        // Include every child git repo, OR child dirs with code/package/card manifests
        let is_sub_project = is_git
            || path.join(".projhub.json").is_file()
            || path.join("package.json").is_file()
            || path.join("Cargo.toml").is_file()
            || path.join("go.mod").is_file()
            || path.join("Package.swift").is_file()
            || path.join("pyproject.toml").is_file()
            || path.join("CMakeLists.txt").is_file()
            || path.join("build.gradle").is_file()
            || path.join("build.gradle.kts").is_file();
        if !is_sub_project {
            continue;
        }

        let abs_str = path.to_string_lossy().to_string();
        let mut branch = String::new();
        let mut branch_count = 0usize;
        let mut dirty_count = 0u32;
        let mut ahead = 0u32;
        let mut behind = 0u32;
        let mut web_url = None;
        let mut last_commit_hash = None;
        let mut last_commit_date = None;
        let mut last_commit_msg = None;

        if is_git {
            if let Ok(out) = Command::new("git")
                .args(["-C", &abs_str, "status", "--porcelain=v2", "--branch"])
                .output()
            {
                if out.status.success() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if let Some(h) = line.strip_prefix("# branch.head ") {
                            branch = h.trim().to_string();
                        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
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

            branch_count = Command::new("git")
                .args(["-C", &abs_str, "for-each-ref", "--format=%(refname:short)", "refs/heads"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.trim().is_empty()).count())
                .unwrap_or(1)
                .max(1);

            if let Ok(out) = Command::new("git")
                .args(["-C", &abs_str, "remote", "get-url", "origin"])
                .output()
            {
                if out.status.success() {
                    let rem = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    web_url = remote_to_web_url(&rem);
                }
            }

            if let Ok(out) = Command::new("git")
                .args(["-C", &abs_str, "log", "-1", "--format=%h%x1f%cs%x1f%s"])
                .output()
            {
                if out.status.success() {
                    let line = String::from_utf8_lossy(&out.stdout);
                    let parts: Vec<&str> = line.trim().split('\x1f').collect();
                    if parts.len() >= 3 {
                        last_commit_hash = Some(parts[0].to_string());
                        last_commit_date = Some(parts[1].to_string());
                        last_commit_msg = Some(truncate_chars(parts[2], 110));
                    }
                }
            }
        }

        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let aliases = alias_map.get(&canon).cloned().unwrap_or_default();

        nodes.push(SubRepoNode {
            rel_path: name.clone(),
            name,
            abs_path: abs_str,
            is_git,
            branch,
            branch_count,
            dirty_count,
            ahead,
            behind,
            web_url,
            last_commit_hash,
            last_commit_date,
            last_commit_msg,
            has_link: path.join(".projhub-link.md").is_file(),
            has_card: path.join(".projhub.json").is_file(),
            open_inbox_count: 0,
            aliases,
        });
    }

    nodes.sort_by(|a, b| {
        b.is_git
            .cmp(&a.is_git)
            .then_with(|| b.last_commit_date.cmp(&a.last_commit_date))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    nodes
}

pub fn load_bus_messages(mega_dir: &Path) -> Vec<BusMessage> {
    let bus_path = mega_dir.join(HUB_DIR_NAME).join("BUS.jsonl");
    let Ok(raw) = fs::read_to_string(&bus_path) else {
        return Vec::new();
    };
    let mut msgs: Vec<BusMessage> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<BusMessage>(l).ok())
        .collect();
    msgs.reverse(); // Newest first
    msgs
}

pub fn save_bus_messages(mega_dir: &Path, msgs_newest_first: &[BusMessage]) -> Result<(), String> {
    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    fs::create_dir_all(&hub_dir).map_err(|e| format!("Không tạo được .projhub-hub: {e}"))?;
    let bus_path = hub_dir.join("BUS.jsonl");
    let mut lines = Vec::with_capacity(msgs_newest_first.len());
    for m in msgs_newest_first.iter().rev() {
        let j = serde_json::to_string(m).map_err(|e| format!("Lỗi serialize bus message: {e}"))?;
        lines.push(j);
    }
    let body = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    let tmp = bus_path.with_extension("jsonl.tmp");
    fs::write(&tmp, body).map_err(|e| format!("Không ghi được BUS.jsonl tạm: {e}"))?;
    fs::rename(&tmp, &bus_path).map_err(|e| format!("Không lưu được BUS.jsonl: {e}"))?;
    Ok(())
}

pub fn inspect_mega_hub(mega_dir: &Path) -> MegaHubView {
    let mega_name = mega_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mega-project")
        .to_string();
    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    let initialized = hub_dir.is_dir();

    let mut sub_repos = detect_sub_repos(mega_dir);
    let messages = load_bus_messages(mega_dir);
    let open_messages_count = messages.iter().filter(|m| m.status == "open").count();

    for sr in &mut sub_repos {
        let sl = sr.name.to_lowercase();
        sr.open_inbox_count = messages
            .iter()
            .filter(|m| {
                m.status == "open"
                    && (m.to_repo.eq_ignore_ascii_case("all")
                        || m.to_repo.to_lowercase() == sl
                        || sr.aliases.iter().any(|a| a.to_lowercase() == m.to_repo.to_lowercase()))
            })
            .count();
    }

    let decisions_markdown = fs::read_to_string(hub_dir.join("DECISIONS.md")).unwrap_or_default();
    let decisions_count = decisions_markdown
        .lines()
        .filter(|l| l.trim().starts_with("## "))
        .count();

    MegaHubView {
        mega_name,
        mega_path: mega_dir.to_string_lossy().to_string(),
        hub_dir: hub_dir.to_string_lossy().to_string(),
        initialized,
        sub_repos,
        messages,
        open_messages_count,
        decisions_markdown,
        decisions_count,
    }
}

/// Khởi tạo & tự động liên kết toàn bộ sub-repo trong 1 dự án lớn vào .projhub-hub/ (ZERO làm bẩn git status)
pub fn init_and_link_mega_hub(
    mega_dir: &Path,
    suite_name: Option<&str>,
    _projects: &[ProjectEntry],
) -> Result<MegaHubView, String> {
    if !mega_dir.is_dir() {
        return Err(format!("Thư mục không tồn tại: {}", mega_dir.display()));
    }
    let mega_name = mega_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mega-project");
    let suite_label = suite_name
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(mega_name);

    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    fs::create_dir_all(&hub_dir).map_err(|e| format!("Không tạo được .projhub-hub: {e}"))?;
    ensure_git_exclude(mega_dir, ".projhub-hub/");

    let bus_path = hub_dir.join("BUS.jsonl");
    if !bus_path.exists() {
        fs::write(&bus_path, "").map_err(|e| format!("Không tạo được BUS.jsonl: {e}"))?;
    }

    let dec_path = hub_dir.join("DECISIONS.md");
    if !dec_path.exists() {
        let init_dec = format!(
            "# Quyết định & Chuẩn chung — {suite_label}\n\n\
            > Tệp dùng chung cho toàn bộ các repo con và mọi AI Agent (Claude Code, Codex, Antigravity).\n\
            > Mọi thay đổi định dạng tệp, API, quy ước UI hoặc giới hạn kỹ thuật xuyên nền tảng phải ghi tại đây.\n"
        );
        fs::write(&dec_path, init_dec).map_err(|e| format!("Không tạo được DECISIONS.md: {e}"))?;
    }

    // Link every child sub-repo cleanly via .projhub-link.md + .projhub.json (both git-excluded!)
    let sub_repos = detect_sub_repos(mega_dir);
    for sr in &sub_repos {
        let sub_path = Path::new(&sr.abs_path);
        let link_md = format!(
            "# Liên kết Dự án lớn — {suite_label}\n\n\
            - **Module hiện tại**: `{sub_name}`\n\
            - **Hub dùng chung**: `../{HUB_DIR_NAME}/HUB.md`\n\
            - **Quyết định & Chuẩn chung**: `../{HUB_DIR_NAME}/DECISIONS.md`\n\
            - **Kênh liên lạc giữa các Agent (Bus)**: `../{HUB_DIR_NAME}/BUS.jsonl`\n\n\
            ## Quy ước phối hợp cho AI Agent khi mở `{sub_name}`\n\
            1. Đọc `../{HUB_DIR_NAME}/HUB.md` và `../{HUB_DIR_NAME}/DECISIONS.md` trước khi sửa hợp đồng dùng chung.\n\
            2. Kiểm tra tin nhắn gửi tới module này: `projhub bus inbox {mega_name} --for {sub_name}`\n\
            3. Khi đổi định dạng/API/quy tắc ảnh hưởng repo anh em, gửi ngay lên Bus:\n\
               `projhub bus post {mega_name} --from \"<Agent>/{sub_name}\" --to \"<repo-đích|all>\" --kind request --title \"...\" --body \"...\"`\n\
            4. Khi xử lý xong một yêu cầu từ Agent khác, đánh dấu hoàn tất:\n\
               `projhub bus ack {mega_name} <msg-id> --by \"<Agent>/{sub_name}\" --status resolved --note \"...\"`\n",
            sub_name = sr.name,
        );
        let _ = fs::write(sub_path.join(".projhub-link.md"), link_md);
        ensure_git_exclude(sub_path, ".projhub-link.md");
        ensure_git_exclude(sub_path, ".projhub.json");

        // Ensure sub-repo has .projhub.json tagged with suite_label (preserving existing card fields!)
        let mut card = load_project_card(sub_path).unwrap_or_else(|| ProjectCard {
            schema: 1,
            title: sr.name.clone(),
            tagline: format!("Module con thuộc {suite_label}"),
            status: "active".to_string(),
            category: "products".to_string(),
            suite: Some(suite_label.to_string()),
            ..Default::default()
        });
        if card.suite.is_none() {
            card.suite = Some(suite_label.to_string());
        }
        let _ = save_project_card(sub_path, &card, true);
    }

    // Regenerate living HUB.md snapshot
    sync_hub_markdown(mega_dir, Some(suite_label))?;
    Ok(inspect_mega_hub(mega_dir))
}

/// Tạo lại tệp `.projhub-hub/HUB.md` luôn phản ánh trạng thái sống của toàn bộ sub-repo + Agent Bus + Decisions
pub fn sync_hub_markdown(mega_dir: &Path, suite_name: Option<&str>) -> Result<PathBuf, String> {
    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    fs::create_dir_all(&hub_dir).map_err(|e| format!("Không tạo được .projhub-hub: {e}"))?;
    let view = inspect_mega_hub(mega_dir);
    let label = suite_name
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(&view.mega_name);
    let now = Local::now().format("%Y-%m-%d %H:%M").to_string();

    let mut md = String::new();
    md.push_str(&format!("# Mega-Project Hub: {label}\n\n"));
    md.push_str(&format!(
        "- **Thư mục gốc**: `{}`\n- **Cập nhật lúc**: {now}\n- **Tổng module con**: {} | **Tin nhắn Agent đang mở**: {} | **Quyết định chung**: {}\n\n",
        view.mega_path,
        view.sub_repos.len(),
        view.open_messages_count,
        view.decisions_count
    ));

    md.push_str("## 1. Trạng thái toàn bộ Module / Sub-Repo\n\n");
    md.push_str("| Module | Nhánh (Tổng) | Trạng thái Git | Commit gần nhất | Inbox mở |\n");
    md.push_str("|---|---|---|---|---|\n");
    for sr in &view.sub_repos {
        let br = if sr.is_git {
            format!("`{}` ({})", sr.branch, sr.branch_count)
        } else {
            "-".to_string()
        };
        let mut st_parts = Vec::new();
        if sr.dirty_count > 0 {
            st_parts.push(format!("*{} dirty", sr.dirty_count));
        }
        if sr.ahead > 0 {
            st_parts.push(format!("+{} ahead", sr.ahead));
        }
        if sr.behind > 0 {
            st_parts.push(format!("-{} behind", sr.behind));
        }
        let git_st = if !sr.is_git {
            "Non-git".to_string()
        } else if st_parts.is_empty() {
            "Sạch".to_string()
        } else {
            st_parts.join(" ")
        };
        let commit = match (&sr.last_commit_date, &sr.last_commit_msg) {
            (Some(d), Some(m)) => format!("{d}: {}", m.replace('|', "/")),
            _ => "-".to_string(),
        };
        let alias_txt = if sr.aliases.is_empty() {
            String::new()
        } else {
            format!(" (alias: {})", sr.aliases.join(", "))
        };
        md.push_str(&format!(
            "| `{}`{} | {} | {} | {} | {} |\n",
            sr.name, alias_txt, br, git_st, commit, sr.open_inbox_count
        ));
    }

    md.push_str("\n## 2. Kênh Liên lạc giữa các Agent (Open Bus Messages)\n\n");
    let open_msgs: Vec<&BusMessage> = view.messages.iter().filter(|m| m.status == "open").collect();
    if open_msgs.is_empty() {
        md.push_str("_Không có tin nhắn/yêu cầu nào đang chờ xử lý._\n");
    } else {
        for m in open_msgs.iter().take(15) {
            md.push_str(&format!(
                "- **[{} · {}]** `{}` -> `{}` ({}): **{}**",
                m.id,
                m.kind.to_uppercase(),
                m.from_agent,
                m.to_repo,
                m.ts,
                m.title
            ));
            if !m.body.is_empty() {
                md.push_str(&format!(" — {}", m.body));
            }
            md.push('\n');
        }
    }

    md.push_str("\n## 3. Quyết định & Chuẩn chung\n\n");
    md.push_str("Xem chi tiết tại `DECISIONS.md` trong cùng thư mục `.projhub-hub/`.\n\n");
    md.push_str("## 4. Lệnh phối hợp nhanh cho AI Agent\n\n");
    md.push_str(&format!(
        "- Đọc hộp thư cho module hiện tại: `projhub bus inbox {} --for <tên-module>`\n",
        view.mega_name
    ));
    md.push_str(&format!(
        "- Gửi tin nhắn / yêu cầu sang Agent khác: `projhub bus post {} --from \"<Agent>/<module>\" --to \"<module-đích|all>\" --kind request --title \"...\" --body \"...\"`\n",
        view.mega_name
    ));
    md.push_str(&format!(
        "- Xác nhận đã xử lý xong: `projhub bus ack {} <id> --by \"<Agent>/<module>\" --status resolved --note \"...\"`\n",
        view.mega_name
    ));

    let hub_md_path = hub_dir.join("HUB.md");
    let tmp = hub_md_path.with_extension("md.tmp");
    fs::write(&tmp, md).map_err(|e| format!("Không ghi được HUB.md tạm: {e}"))?;
    fs::rename(&tmp, &hub_md_path).map_err(|e| format!("Không lưu được HUB.md: {e}"))?;
    Ok(hub_md_path)
}

#[allow(clippy::too_many_arguments)]
pub fn post_bus_message(
    mega_dir: &Path,
    from_agent: &str,
    from_repo: &str,
    to_repo: &str,
    kind: &str,
    title: &str,
    body: &str,
    files: Vec<String>,
) -> Result<BusMessage, String> {
    let t = title.trim();
    if t.is_empty() {
        return Err("Tiêu đề tin nhắn Agent không được để trống.".to_string());
    }
    let rand_hex: u16 = rand::thread_rng().gen();
    let id = format!("m-{}-{:04x}", Local::now().format("%m%d-%H%M"), rand_hex);
    let msg = BusMessage {
        id,
        ts: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        from_agent: if from_agent.trim().is_empty() {
            "Chủ dự án".to_string()
        } else {
            from_agent.trim().to_string()
        },
        from_repo: from_repo.trim().to_string(),
        to_repo: if to_repo.trim().is_empty() {
            "all".to_string()
        } else {
            to_repo.trim().to_string()
        },
        kind: if kind.trim().is_empty() {
            "handoff".to_string()
        } else {
            kind.trim().to_lowercase()
        },
        status: "open".to_string(),
        title: t.to_string(),
        body: body.trim().to_string(),
        files: files
            .into_iter()
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
            .collect(),
        ack_by: None,
        ack_note: None,
        ack_at: None,
    };

    let mut msgs = load_bus_messages(mega_dir);
    msgs.insert(0, msg.clone());
    save_bus_messages(mega_dir, &msgs)?;
    let _ = sync_hub_markdown(mega_dir, None);
    Ok(msg)
}

pub fn update_bus_message_status(
    mega_dir: &Path,
    msg_id: &str,
    status: &str,
    by: &str,
    note: &str,
) -> Result<BusMessage, String> {
    let mut msgs = load_bus_messages(mega_dir);
    let target = msgs
        .iter_mut()
        .find(|m| m.id == msg_id.trim())
        .ok_or_else(|| format!("Không tìm thấy tin nhắn mã {msg_id}"))?;
    let st = match status.trim().to_lowercase().as_str() {
        "ack" | "acknowledged" => "ack",
        "resolved" | "done" | "closed" => "resolved",
        "open" | "reopen" => "open",
        _ => "resolved",
    };
    target.status = st.to_string();
    if !by.trim().is_empty() {
        target.ack_by = Some(by.trim().to_string());
    }
    if !note.trim().is_empty() {
        target.ack_note = Some(note.trim().to_string());
    }
    target.ack_at = Some(Local::now().format("%Y-%m-%d %H:%M").to_string());
    let updated = target.clone();
    save_bus_messages(mega_dir, &msgs)?;
    let _ = sync_hub_markdown(mega_dir, None);
    Ok(updated)
}

pub fn append_hub_decision(
    mega_dir: &Path,
    title: &str,
    scope: &str,
    body: &str,
    author: &str,
) -> Result<(), String> {
    let t = title.trim();
    if t.is_empty() {
        return Err("Tiêu đề quyết định không được để trống.".to_string());
    }
    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    fs::create_dir_all(&hub_dir).map_err(|e| format!("Không tạo được .projhub-hub: {e}"))?;
    let dec_path = hub_dir.join("DECISIONS.md");
    let mut existing = fs::read_to_string(&dec_path).unwrap_or_else(|_| {
        "# Quyết định & Chuẩn chung\n\n".to_string()
    });
    if !existing.ends_with('\n') {
        existing.push('\n');
    }
    let date = Local::now().format("%Y-%m-%d").to_string();
    let sc = if scope.trim().is_empty() { "Toàn dự án" } else { scope.trim() };
    let au = if author.trim().is_empty() { "Chủ dự án" } else { author.trim() };
    existing.push_str(&format!(
        "\n## {date} — {t}\n- **Phạm vi**: `{sc}` · **Người chốt**: {au}\n- **Nội dung**: {}\n",
        if body.trim().is_empty() { t } else { body.trim() }
    ));
    let tmp = dec_path.with_extension("md.tmp");
    fs::write(&tmp, existing).map_err(|e| format!("Không ghi được DECISIONS.md tạm: {e}"))?;
    fs::rename(&tmp, &dec_path).map_err(|e| format!("Không lưu được DECISIONS.md: {e}"))?;
    let _ = sync_hub_markdown(mega_dir, None);
    Ok(())
}

/// Tìm thư mục gốc của Mega-Project từ tên dự án hoặc từ thư mục con (dùng cho CLI `projhub bus`)
pub fn resolve_mega_dir(projects_root: &Path, target: Option<&str>) -> Result<PathBuf, String> {
    if let Some(arg) = target.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let as_path = PathBuf::from(arg);
        if as_path.is_dir() {
            return find_enclosing_hub_or_self(&as_path);
        }
        let direct = projects_root.join(arg);
        if direct.is_dir() {
            return Ok(direct);
        }
        // Tên gọi tắt khai báo trong inventory.json (vd: tên sản phẩm -> tên thư mục monorepo)
        let alias_dir = crate::inventory::inventory()
            .hub_aliases
            .iter()
            .find(|(alias, _)| arg.eq_ignore_ascii_case(alias))
            .map(|(_, dir)| projects_root.join(dir))
            .filter(|dir| dir.is_dir());
        if let Some(dir) = alias_dir {
            return Ok(dir);
        }
        return Err(format!("Không tìm thấy dự án lớn '{arg}' trong {}", projects_root.display()));
    }

    // No target given -> inspect current working directory or its parent for .projhub-hub
    let cwd = std::env::current_dir().map_err(|e| format!("Không đọc được CWD: {e}"))?;
    find_enclosing_hub_or_self(&cwd)
}

fn find_enclosing_hub_or_self(start: &Path) -> Result<PathBuf, String> {
    let mut cur = Some(start);
    let mut visited = HashSet::new();
    while let Some(dir) = cur {
        if !visited.insert(dir.to_path_buf()) {
            break;
        }
        if dir.join(HUB_DIR_NAME).is_dir() {
            return Ok(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    Ok(start.to_path_buf())
}

fn ensure_git_exclude(dir: &Path, entry: &str) {
    let git_path = dir.join(".git");
    let git_dir = if git_path.is_dir() {
        git_path
    } else if git_path.is_file() {
        // Git worktree `.git` file contains `gitdir: <path>`
        let Ok(raw) = fs::read_to_string(&git_path) else { return };
        let Some(gd) = raw.trim().strip_prefix("gitdir:").map(|s| s.trim()) else { return };
        let p = PathBuf::from(gd);
        if p.is_absolute() { p } else { dir.join(p) }
    } else {
        return;
    };
    let exclude_path = git_dir.join("info").join("exclude");
    if let Some(parent) = exclude_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let cur = fs::read_to_string(&exclude_path).unwrap_or_default();
    if cur.lines().any(|l| l.trim() == entry) {
        return;
    }
    let mut next = cur;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(entry);
    next.push('\n');
    let _ = fs::write(&exclude_path, next);
}

/// Đồng bộ .projhub-hub/{HUB.md,DECISIONS.md,BUS.jsonl} sang máy build/test từ xa qua SSH/SCP
pub fn sync_hub_to_remote(
    mega_dir: &Path,
    ssh_target: &str,
    remote_subdir: Option<&str>,
) -> Result<String, String> {
    let target = ssh_target.trim();
    if target.is_empty()
        || target.len() > 80
        || !target
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'))
    {
        return Err("Đích SSH không hợp lệ.".to_string());
    }
    let hub_dir = mega_dir.join(HUB_DIR_NAME);
    if !hub_dir.is_dir() {
        return Err("Dự án lớn này chưa khởi tạo .projhub-hub/.".to_string());
    }
    let _ = sync_hub_markdown(mega_dir, None);

    let mega_name = mega_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mega");
    let rdir = remote_subdir
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains("..") && !s.contains(';') && !s.contains('&'))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!(".projhub-hub-{mega_name}"));

    // Ensure remote directory exists (works on both Linux bash and Windows OpenSSH)
    let mk = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=4",
            target,
            &format!("mkdir -p {rdir} 2>/dev/null || mkdir {rdir}"),
        ])
        .output()
        .map_err(|e| format!("Không chạy được ssh tới {target}: {e}"))?;
    if !mk.status.success() {
        let err = String::from_utf8_lossy(&mk.stderr);
        if err.contains("timed out") || err.contains("No route") || err.contains("Permission denied") {
            return Err(format!("Không kết nối được SSH tới {target}: {}", err.lines().next().unwrap_or("")));
        }
    }

    let mut files_to_copy = Vec::new();
    for fname in ["HUB.md", "DECISIONS.md", "BUS.jsonl"] {
        let p = hub_dir.join(fname);
        if p.is_file() {
            files_to_copy.push(p.to_string_lossy().to_string());
        }
    }
    if files_to_copy.is_empty() {
        return Err("Không có tệp Hub nào để đồng bộ.".to_string());
    }

    let mut args = vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=4".to_string(),
    ];
    args.extend(files_to_copy.iter().cloned());
    args.push(format!("{target}:{rdir}/"));

    let cp = Command::new("scp")
        .args(&args)
        .output()
        .map_err(|e| format!("Không chạy được scp tới {target}: {e}"))?;
    if cp.status.success() {
        Ok(format!(
            "Đã đồng bộ {} tệp Hub (HUB.md, DECISIONS.md, BUS.jsonl) sang {target}:{rdir}/",
            files_to_copy.len()
        ))
    } else {
        let err = String::from_utf8_lossy(&cp.stderr);
        Err(format!(
            "Đồng bộ sang {target} thất bại: {}",
            err.lines().next().unwrap_or("Lỗi scp")
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubRepoCommit {
    pub hash: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubRepoDetail {
    pub name: String,
    pub abs_path: String,
    pub mega_path: Option<String>,
    pub mega_name: Option<String>,
    pub is_git: bool,
    pub git_info: Option<crate::analyzer::GitRepoInfo>,
    pub git_status_lines: Vec<String>,
    pub recent_commits: Vec<SubRepoCommit>,
    pub notes: crate::notes::ProjectNotesSummary,
    pub readme_markdown: Option<String>,
    pub top_entries: Vec<crate::scanner::FileEntryPreview>,
    pub card: Option<ProjectCard>,
    pub inbox_messages: Vec<BusMessage>,
}

/// Đọc chi tiết sâu của đúng 1 sub-repo / repo con khi người dùng click vào (Git branches/worktrees/commits/status, Notes, README, Agent Bus inbox)
pub fn inspect_sub_repo_detail(sub_dir: &Path, mega_dir_opt: Option<&Path>) -> Result<SubRepoDetail, String> {
    if !sub_dir.is_dir() {
        return Err(format!("Thư mục repo không tồn tại: {}", sub_dir.display()));
    }
    let name = sub_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo")
        .to_string();
    let abs_path = sub_dir.to_string_lossy().to_string();

    // Auto-detect enclosing Mega-Project Hub if not explicitly passed
    let mega_dir: Option<PathBuf> = mega_dir_opt
        .map(|p| p.to_path_buf())
        .or_else(|| {
            sub_dir
                .parent()
                .filter(|p| p.join(HUB_DIR_NAME).is_dir())
                .map(|p| p.to_path_buf())
        });
    let mega_name = mega_dir
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(|s| s.to_string());
    let mega_path = mega_dir.as_ref().map(|p| p.to_string_lossy().to_string());

    let is_git = sub_dir.join(".git").exists();
    let git_info = if is_git {
        Some(crate::analyzer::inspect_git_repo_deep(sub_dir, &name))
    } else {
        None
    };

    let mut git_status_lines = Vec::new();
    let mut recent_commits = Vec::new();
    if is_git {
        if let Ok(out) = Command::new("git")
            .args(["-C", &abs_path, "status", "--short"])
            .output()
        {
            if out.status.success() {
                git_status_lines = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .take(40)
                    .map(|l| l.to_string())
                    .collect();
            }
        }
        if let Ok(out) = Command::new("git")
            .args(["-C", &abs_path, "log", "-10", "--format=%h%x1f%cs%x1f%an%x1f%s"])
            .output()
        {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let parts: Vec<&str> = line.trim().split('\x1f').collect();
                    if parts.len() >= 4 {
                        recent_commits.push(SubRepoCommit {
                            hash: parts[0].to_string(),
                            date: parts[1].to_string(),
                            author: parts[2].to_string(),
                            subject: truncate_chars(parts[3], 120),
                        });
                    }
                }
            }
        }
    }

    let notes = crate::notes::scan_project_notes(sub_dir);
    let card = load_project_card(sub_dir);

    let mut readme_markdown = None;
    for rname in ["README.md", "readme.md", "Readme.md"] {
        let rp = sub_dir.join(rname);
        if rp.is_file() {
            if let Ok(raw) = fs::read_to_string(&rp) {
                readme_markdown = Some(truncate_chars(&raw, 4500));
                break;
            }
        }
    }

    let mut top_entries = Vec::new();
    if let Ok(rd) = fs::read_dir(sub_dir) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.starts_with('.') {
                continue;
            }
            if let Ok(md) = e.metadata() {
                top_entries.push(crate::scanner::FileEntryPreview {
                    name: fname,
                    is_dir: md.is_dir(),
                    size_bytes: if md.is_dir() { 0 } else { md.len() },
                });
            }
        }
    }
    top_entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    top_entries.truncate(40);

    let inbox_messages = if let Some(mdir) = &mega_dir {
        let nl = name.to_lowercase();
        load_bus_messages(mdir)
            .into_iter()
            .filter(|m| {
                m.to_repo.eq_ignore_ascii_case("all")
                    || m.to_repo.to_lowercase() == nl
                    || m.from_repo.to_lowercase() == nl
                    || m.from_agent.to_lowercase().contains(&nl)
            })
            .take(15)
            .collect()
    } else {
        Vec::new()
    };

    Ok(SubRepoDetail {
        name,
        abs_path,
        mega_path,
        mega_name,
        is_git,
        git_info,
        git_status_lines,
        recent_commits,
        notes,
        readme_markdown,
        top_entries,
        card,
        inbox_messages,
    })
}
