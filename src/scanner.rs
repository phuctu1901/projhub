use crate::analyzer::{
    analyze_project_deep, build_cross_project_relations, load_known_infra, DeepAnalysis,
};
use crate::brain::{extract_blocker_clauses, truncate_chars, BrainIndex, BrainLogEntry};
use crate::card::{load_project_card, ProjectCard};
use crate::config::{fold_vi, AppConfig};
use crate::inventory::inventory;
use crate::notes::{scan_project_notes, ProjectNotesSummary};
use crate::store::{DeepIndexCache, PersistedState};
use chrono::{TimeZone, Utc};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogHistoryItem {
    pub date: String,
    pub source: String, // "Brain Log" | ".projhub.json" | "Ghi chú" | "Git"
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectLastLog {
    pub date: String,
    pub source: String,
    pub summary: String,
    pub blockers: Vec<String>,
    pub next_steps: Vec<String>,
    pub recent_entries: Vec<LogHistoryItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub rel_path: String,
    /// "dir" | "archive_file" | "crash_log" | "loose_file"
    pub kind: String,
    pub is_archived: bool,
    pub is_scratch: bool,
    pub pinned: bool,
    /// "active" | "paused" | "archive"
    pub status: String,
    /// "work-ops" | "products" | "research-re" | "experiments" | "loose" | "other"
    pub category: String,
    pub tags: Vec<String>,
    pub custom_note: String,
    pub summary: String,
    pub tech_stack: Vec<String>,
    pub has_xcode: bool,
    pub is_git: bool,
    pub git_repo_count: usize,
    pub git_branch_count: usize,
    pub git_worktree_count: usize,
    pub git_root: Option<String>,
    pub git_branch: Option<String>,
    pub git_dirty: u32,
    pub git_ahead: u32,
    pub git_behind: u32,
    pub git_remote: Option<String>,
    pub brain_slug: Option<String>,
    pub brain_path: Option<String>,
    pub brain_title: Option<String>,
    pub brain_ref_count: usize,
    pub mtime_secs: i64,
    pub last_touched_secs: i64,
    pub days_untouched: i64,
    /// "hot" (<=7d) | "recent" (8..30d) | "cooling" (31..90d) | "frozen" (91..180d) | "dormant" (>180d)
    pub freshness: String,
    pub size_bytes: Option<u64>,
    pub reclaimable_bytes: u64,
    pub open_count: u32,
    pub last_opened: Option<i64>,
    /// Pre-folded search haystack for instant Vietnamese accent-insensitive filtering
    pub search_blob: String,
    /// Structured AI Project Card read from .projhub.json at project root
    pub has_card: bool,
    pub is_deployed: bool,
    pub deploy_summary: String,
    pub card: Option<ProjectCard>,
    /// Tên dự án lớn / hệ sinh thái cha
    pub suite: Option<String>,
    pub suite_source: String,
    /// Tự động đọc hiểu toàn bộ ghi chú cá nhân (NOTES.md, TODO.md, PLAN.md, HANDOFF.md...)
    pub notes: ProjectNotesSummary,
    pub open_todo_count: usize,
    pub done_todo_count: usize,
    /// Log cuối cùng + điểm đang vướng/chờ tổng hợp từ ~/brain/log, .projhub.json, ghi chú và Git
    pub last_log: Option<ProjectLastLog>,
    pub has_blockers: bool,
    /// Deep indexed data (multi-repo git, outbound hosts/services/domains/ports, resources, relations)
    pub deep: Option<DeepAnalysis>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewData {
    pub brain_markdown: Option<String>,
    pub brain_path: Option<String>,
    pub readme_markdown: Option<String>,
    pub readme_name: Option<String>,
    pub top_entries: Vec<FileEntryPreview>,
    pub git_status_lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntryPreview {
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
struct RawCandidate {
    path: PathBuf,
    name: String,
    rel_path: String,
    is_archived: bool,
    is_scratch: bool,
    archive_cat_hint: Option<String>,
}

pub fn scan_all_projects(
    cfg: &AppConfig,
    state: &PersistedState,
    brain: &BrainIndex,
) -> Vec<ProjectEntry> {
    scan_all_projects_opts(cfg, state, brain, false)
}

pub fn scan_all_projects_opts(
    cfg: &AppConfig,
    state: &PersistedState,
    brain: &BrainIndex,
    with_git_status: bool,
) -> Vec<ProjectEntry> {
    let mut candidates = Vec::new();
    let root = &cfg.projects_root;

    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if name == "_archive" && path.is_dir() {
                collect_archive_candidates(&path, &mut candidates);
                continue;
            }
            if name == "_scratch" && path.is_dir() {
                collect_scratch_candidates(&path, &mut candidates);
                continue;
            }
            candidates.push(RawCandidate {
                rel_path: name.clone(),
                path,
                name,
                is_archived: false,
                is_scratch: false,
                archive_cat_hint: None,
            });
        }
    }

    let mut projects: Vec<ProjectEntry> = candidates
        .into_par_iter()
        .map(|cand| inspect_candidate(cand, state, brain, with_git_status))
        .collect();

    // Default sort: pinned first, then newest mtime
    projects.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| a.is_archived.cmp(&b.is_archived))
            .then_with(|| b.mtime_secs.cmp(&a.mtime_secs))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    projects
}

fn collect_archive_candidates(archive_root: &Path, out: &mut Vec<RawCandidate>) {
    let Ok(cats) = fs::read_dir(archive_root) else {
        return;
    };
    for entry in cats.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let known_cat = matches!(
            name.as_str(),
            "work-ops" | "products" | "research-re" | "experiments" | "loose" | "other" | "loose-files"
        );
        if path.is_dir() && known_cat {
            if let Ok(children) = fs::read_dir(&path) {
                for child in children.flatten() {
                    let cname = child.file_name().to_string_lossy().to_string();
                    if cname.starts_with('.') {
                        continue;
                    }
                    let cpath = child.path();
                    out.push(RawCandidate {
                        rel_path: format!("_archive/{name}/{cname}"),
                        path: cpath,
                        name: cname,
                        is_archived: true,
                        is_scratch: false,
                        archive_cat_hint: Some(if name == "loose-files" {
                            "loose".to_string()
                        } else {
                            name.clone()
                        }),
                    });
                }
            }
        } else {
            out.push(RawCandidate {
                rel_path: format!("_archive/{name}"),
                path,
                name,
                is_archived: true,
                is_scratch: false,
                archive_cat_hint: None,
            });
        }
    }
}

fn collect_scratch_candidates(scratch_root: &Path, out: &mut Vec<RawCandidate>) {
    let Ok(children) = fs::read_dir(scratch_root) else {
        return;
    };
    for child in children.flatten() {
        let cname = child.file_name().to_string_lossy().to_string();
        if cname.starts_with('.') {
            continue;
        }
        out.push(RawCandidate {
            rel_path: format!("_scratch/{cname}"),
            path: child.path(),
            name: cname,
            is_archived: false,
            is_scratch: true,
            archive_cat_hint: Some("experiments".to_string()),
        });
    }
}

fn inspect_candidate(
    cand: RawCandidate,
    state: &PersistedState,
    brain: &BrainIndex,
    with_git_status: bool,
) -> ProjectEntry {
    let meta_fs = fs::symlink_metadata(&cand.path).ok();
    let is_dir = meta_fs.as_ref().map(|m| m.is_dir()).unwrap_or(false);
    let mtime_secs = meta_fs
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let path_str = cand.path.to_string_lossy().to_string();
    let lower_name = cand.name.to_lowercase();

    let kind = if is_dir {
        "dir".to_string()
    } else if lower_name.starts_with("hs_err_pid") && lower_name.ends_with(".log") {
        "crash_log".to_string()
    } else if lower_name.ends_with(".zip")
        || lower_name.ends_with(".tar.gz")
        || lower_name.ends_with(".tgz")
        || lower_name.ends_with(".rar")
        || lower_name.ends_with(".7z")
    {
        "archive_file".to_string()
    } else {
        "loose_file".to_string()
    };

    let size_bytes = if !is_dir {
        meta_fs.as_ref().map(|m| m.len())
    } else {
        state
            .size_cache
            .get(&path_str)
            .filter(|c| c.mtime_secs == mtime_secs)
            .map(|c| c.size_bytes)
    };

    let user_meta = state.meta_by_name.get(&cand.name);
    let card = if is_dir {
        load_project_card(&cand.path)
    } else {
        None
    };
    let notes = if is_dir {
        scan_project_notes(&cand.path)
    } else {
        ProjectNotesSummary::default()
    };
    let open_todo_count = notes.open_todo_count;
    let done_todo_count = notes.done_todo_count;
    let pinned = user_meta.map(|m| m.pinned).unwrap_or(false);
    let custom_note = user_meta
        .and_then(|m| m.note.clone())
        .unwrap_or_default();
    let mut tags = user_meta.map(|m| m.tags.clone()).unwrap_or_default();
    if let Some(c) = &card {
        for t in &c.tags {
            if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                tags.push(t.clone());
            }
        }
    }
    let open_count = user_meta.map(|m| m.open_count).unwrap_or(0);
    let last_opened = user_meta.and_then(|m| m.last_opened);

    // Brain note match: if curated .projhub.json exists, trust its brain_note (including explicit None!)
    let brain_note = if is_dir {
        match &card {
            Some(c) if c.last_session.agent != "ProjHub Auto-Index" => c
                .brain_note
                .as_deref()
                .and_then(|slug| brain.notes.iter().find(|n| n.slug.eq_ignore_ascii_case(slug))),
            Some(c) => c
                .brain_note
                .as_deref()
                .and_then(|slug| brain.notes.iter().find(|n| n.slug.eq_ignore_ascii_case(slug)))
                .or_else(|| brain.match_project(&cand.name)),
            None => brain.match_project(&cand.name),
        }
    } else {
        None
    };
    let brain_ref_count = brain.ref_count(&cand.name);

    // Inspect directory contents (shallow, ultra-fast)
    let (tech_stack, has_xcode, git_root_path, readme_summary) = if is_dir {
        inspect_dir_signals(&cand.path)
    } else {
        (vec![], false, None, String::new())
    };

    let (is_git, git_branch, git_dirty, git_remote) = match &git_root_path {
        Some(gr) => inspect_git_fast(gr, with_git_status),
        None => (false, None, 0, None),
    };

    // Determine category (user override > card > archive hint > auto classifier)
    let category = user_meta
        .and_then(|m| m.category.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| card.as_ref().map(|c| c.category.clone()).filter(|s| !s.is_empty()))
        .or(cand.archive_cat_hint)
        .unwrap_or_else(|| auto_classify(&cand.name, &kind, &tech_stack, brain_note.map(|b| b.slug.as_str())));

    // Determine status
    let now_secs = Utc::now().timestamp();
    let days_old = (now_secs - mtime_secs).max(0) / 86_400;
    let status = if cand.is_archived {
        "archive".to_string()
    } else if let Some(s) = user_meta.and_then(|m| m.status.clone()).filter(|s| !s.is_empty()) {
        s
    } else if let Some(s) = card.as_ref().map(|c| c.status.clone()).filter(|s| !s.is_empty()) {
        s
    } else if pinned || days_old <= 21 || git_dirty > 0 {
        "active".to_string()
    } else {
        "paused".to_string()
    };

    let summary = if !custom_note.trim().is_empty() {
        custom_note.trim().to_string()
    } else if let Some(tl) = card.as_ref().map(|c| c.tagline.trim()).filter(|s| !s.is_empty()) {
        tl.to_string()
    } else if let Some(bn) = brain_note {
        if !bn.summary.is_empty() {
            bn.summary.clone()
        } else {
            bn.title.clone()
        }
    } else if !readme_summary.is_empty() {
        readme_summary
    } else if kind == "crash_log" {
        "Crash log JVM (có thể bỏ Thùng rác)".to_string()
    } else if kind == "archive_file" {
        "Tệp nén nằm lẻ ở thư mục gốc".to_string()
    } else if kind == "loose_file" {
        "Tệp đơn lẻ nằm ở thư mục gốc".to_string()
    } else {
        String::new()
    };

    let mut search_parts = vec![
        cand.name.clone(),
        cand.rel_path.clone(),
        category.clone(),
        status.clone(),
        summary.clone(),
        tags.join(" "),
        tech_stack.join(" "),
    ];
    if let Some(c) = &card {
        search_parts.push(c.title.clone());
        search_parts.push(c.tagline.clone());
        search_parts.push(c.last_session.summary.clone());
        for dep in &c.deployments {
            search_parts.push(dep.env.clone());
            search_parts.push(dep.target.clone());
            search_parts.push(dep.service.clone());
            search_parts.push(dep.status.clone());
            if let Some(u) = &dep.url {
                search_parts.push(u.clone());
            }
        }
        for call in &c.calls {
            search_parts.push(call.target.clone());
            search_parts.push(call.role.clone());
        }
        for u in &c.urls {
            search_parts.push(u.label.clone());
            search_parts.push(u.url.clone());
        }
    }
    if let Some(bn) = brain_note {
        search_parts.push(bn.slug.clone());
        search_parts.push(bn.title.clone());
    }
    let brain_logs = if is_dir {
        brain.recent_logs_for_project(&cand.name, brain_note.map(|b| b.slug.as_str()), 5)
    } else {
        Vec::new()
    };
    let last_log = if is_dir {
        synthesize_last_log(&brain_logs, card.as_ref(), &notes)
    } else {
        None
    };
    let has_blockers = last_log
        .as_ref()
        .map(|l| !l.blockers.is_empty())
        .unwrap_or(false);

    if let Some(br) = &git_branch {
        search_parts.push(br.clone());
    }
    if !notes.search_text.is_empty() {
        search_parts.push(notes.search_text.clone());
    }
    if let Some(ll) = &last_log {
        search_parts.push(ll.summary.clone());
        for b in &ll.blockers {
            search_parts.push(b.clone());
        }
        for n in &ll.next_steps {
            search_parts.push(n.clone());
        }
    }
    let search_blob = fold_vi(&search_parts.join(" "));

    let freshness = classify_freshness(days_old);

    let (is_deployed, deploy_summary) = card
        .as_ref()
        .map(|c| {
            let active_deps: Vec<_> = c
                .deployments
                .iter()
                .filter(|d| !d.target.trim().is_empty())
                .collect();
            if active_deps.is_empty() {
                (false, String::new())
            } else {
                let first = active_deps[0];
                let st = if first.status.is_empty() {
                    "live"
                } else {
                    first.status.as_str()
                };
                let extra = if active_deps.len() > 1 {
                    format!(" (+{})", active_deps.len() - 1)
                } else {
                    String::new()
                };
                (
                    true,
                    format!("{} · {}{}", st.to_uppercase(), first.target, extra),
                )
            }
        })
        .unwrap_or((false, String::new()));

    ProjectEntry {
        id: path_str.clone(),
        name: cand.name,
        path: path_str,
        rel_path: cand.rel_path,
        kind,
        is_archived: cand.is_archived,
        is_scratch: cand.is_scratch,
        pinned,
        status,
        category,
        tags,
        custom_note,
        summary,
        tech_stack,
        has_xcode,
        is_git,
        git_repo_count: if is_git { 1 } else { 0 },
        git_branch_count: if is_git { 1 } else { 0 },
        git_worktree_count: 0,
        git_root: git_root_path.map(|p| p.to_string_lossy().to_string()),
        git_branch,
        git_dirty,
        git_ahead: 0,
        git_behind: 0,
        git_remote,
        brain_slug: brain_note.map(|b| b.slug.clone()),
        brain_path: brain_note.map(|b| b.path.to_string_lossy().to_string()),
        brain_title: brain_note.map(|b| b.title.clone()),
        brain_ref_count,
        mtime_secs,
        last_touched_secs: mtime_secs,
        days_untouched: days_old,
        freshness,
        size_bytes,
        reclaimable_bytes: 0,
        open_count,
        last_opened,
        search_blob,
        has_card: card.is_some(),
        is_deployed,
        deploy_summary,
        card,
        suite: None,
        suite_source: String::new(),
        notes,
        open_todo_count,
        done_todo_count,
        last_log,
        has_blockers,
        deep: None,
    }
}

pub fn classify_freshness(days: i64) -> String {
    if days <= 7 {
        "hot".to_string()
    } else if days <= 30 {
        "recent".to_string()
    } else if days <= 90 {
        "cooling".to_string()
    } else if days <= 180 {
        "frozen".to_string()
    } else {
        "dormant".to_string()
    }
}

pub fn apply_deep_analysis(p: &mut ProjectEntry, deep: DeepAnalysis) {
    let now = Utc::now().timestamp();
    let touched = if deep.last_touched_secs > 0 {
        deep.last_touched_secs
    } else {
        p.mtime_secs
    };
    let days = (now - touched).max(0) / 86_400;
    p.last_touched_secs = touched;
    p.days_untouched = days;
    p.freshness = classify_freshness(days);
    p.size_bytes = Some(deep.total_size_bytes);
    p.reclaimable_bytes = deep.reclaimable_bytes;

    if !deep.git_repos.is_empty() {
        p.is_git = true;
        p.git_repo_count = deep.git_repos.len();
        p.git_branch_count = deep
            .git_repos
            .iter()
            .map(|r| r.branches.len().max(1))
            .sum();
        // Đếm số Git Worktree liên kết mở rộng (không tính main worktree mặc định của mỗi repo)
        p.git_worktree_count = deep
            .git_repos
            .iter()
            .map(|r| r.worktrees.len().saturating_sub(1))
            .sum();
        p.git_dirty = deep.git_repos.iter().map(|r| r.dirty_count).sum();
        p.git_ahead = deep.git_repos.iter().map(|r| r.ahead).sum();
        p.git_behind = deep.git_repos.iter().map(|r| r.behind).sum();
        if p.git_branch.is_none() {
            p.git_branch = Some(deep.git_repos[0].branch.clone());
        }
        if p.git_remote.is_none() {
            p.git_remote = deep.git_repos[0].remote_url.clone();
        }
        if p.git_root.is_none() {
            p.git_root = Some(deep.git_repos[0].abs_path.clone());
        }

        // Enrich last_log with newest Git commit (fallback if no Brain/Card log yet, or appended to timeline)
        enrich_last_log_with_git(p, &deep);
    }
    p.deep = Some(deep);
}

fn synthesize_last_log(
    brain_logs: &[BrainLogEntry],
    card: Option<&ProjectCard>,
    notes: &ProjectNotesSummary,
) -> Option<ProjectLastLog> {
    let mut blockers: Vec<String> = Vec::new();
    let mut next_steps: Vec<String> = Vec::new();
    let mut recent_entries: Vec<LogHistoryItem> = Vec::new();

    let push_uniq = |vec: &mut Vec<String>, item: String, max_len: usize| {
        let t = item.trim();
        if t.len() < 4 || vec.len() >= max_len {
            return;
        }
        let tl = t.to_lowercase();
        if !vec.iter().any(|x| x.to_lowercase() == tl) {
            vec.push(truncate_chars(t, 150));
        }
    };

    // Collect recent brain log entries
    for bl in brain_logs {
        recent_entries.push(LogHistoryItem {
            date: bl.date.clone(),
            source: "Brain Log".to_string(),
            text: bl.text.clone(),
            detail: Some(bl.source_file.clone()),
        });
    }
    if let Some(first_bl) = brain_logs.first() {
        for b in &first_bl.blockers {
            push_uniq(&mut blockers, b.clone(), 5);
        }
    }

    // Collect .projhub.json last_session (only curated/real agent sessions, skip generic auto-index summary)
    let card_session = card.and_then(|c| {
        let ls = &c.last_session;
        let is_auto = ls.agent.eq_ignore_ascii_case("ProjHub Auto-Index");
        if !ls.summary.trim().is_empty() && !is_auto {
            Some(ls)
        } else {
            None
        }
    });
    if let Some(c) = card {
        for w in &c.last_session.warnings {
            push_uniq(&mut blockers, w.clone(), 5);
        }
        for ns in &c.last_session.next_steps {
            push_uniq(&mut next_steps, ns.clone(), 4);
        }
    }
    if let Some(ls) = card_session {
        recent_entries.push(LogHistoryItem {
            date: ls.date.clone(),
            source: if ls.agent.is_empty() {
                ".projhub.json".to_string()
            } else {
                ls.agent.clone()
            },
            text: truncate_chars(&ls.summary, 240),
            detail: Some(".projhub.json".to_string()),
        });
        for b in extract_blocker_clauses(&ls.summary) {
            push_uniq(&mut blockers, b, 5);
        }
    }

    // Collect project note highlights & top open TODOs
    for nf in &notes.files {
        for hl in &nf.highlights {
            let lower = hl.to_lowercase();
            if lower.contains("vướng")
                || lower.contains("lỗi")
                || lower.contains("cảnh báo")
                || lower.contains("fixme")
                || lower.contains("bug:")
                || lower.contains("chưa ")
                || lower.contains("chờ ")
            {
                push_uniq(&mut blockers, format!("{} ({})", hl, nf.rel_path), 5);
            }
        }
        for td in nf.open_todos.iter().take(2) {
            push_uniq(&mut next_steps, format!("{} ({})", td.text, td.file_rel), 4);
        }
    }

    // Choose headline log: compare newest Brain Log date vs curated .projhub.json date vs project note
    let mut headline: Option<(String, String, String)> = None;
    let bl_first = brain_logs.first();
    match (bl_first, card_session) {
        (Some(bl), Some(ls)) => {
            // Compare ISO date prefix (YYYY-MM-DD); Brain Log usually has exact HH:MM so prefer Brain Log if >= date
            let bl_day = bl.date.get(..10).unwrap_or(&bl.date);
            let ls_day = ls.date.get(..10).unwrap_or(&ls.date);
            if bl_day >= ls_day {
                headline = Some((bl.date.clone(), format!("Brain ({})", bl.source_file), bl.text.clone()));
            } else {
                headline = Some((
                    ls.date.clone(),
                    if ls.agent.is_empty() { "Phiên gần nhất".into() } else { ls.agent.clone() },
                    truncate_chars(&ls.summary, 260),
                ));
            }
        }
        (Some(bl), None) => {
            headline = Some((bl.date.clone(), format!("Brain ({})", bl.source_file), bl.text.clone()));
        }
        (None, Some(ls)) => {
            headline = Some((
                ls.date.clone(),
                if ls.agent.is_empty() { "Phiên gần nhất".into() } else { ls.agent.clone() },
                truncate_chars(&ls.summary, 260),
            ));
        }
        (None, None) => {
            if !notes.latest_snippet.is_empty() {
                let d_str = Utc
                    .timestamp_opt(notes.latest_note_mtime, 0)
                    .single()
                    .map(|dt| dt.format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                headline = Some((d_str, "Ghi chú dự án".to_string(), notes.latest_snippet.clone()));
            }
        }
    }

    recent_entries.sort_by(|a, b| b.date.cmp(&a.date));
    recent_entries.truncate(6);

    if let Some((date, source, summary)) = headline {
        Some(ProjectLastLog {
            date,
            source,
            summary,
            blockers,
            next_steps,
            recent_entries,
        })
    } else if !blockers.is_empty() || !next_steps.is_empty() {
        Some(ProjectLastLog {
            date: String::new(),
            source: "Trạng thái".to_string(),
            summary: String::new(),
            blockers,
            next_steps,
            recent_entries,
        })
    } else {
        None
    }
}

fn enrich_last_log_with_git(p: &mut ProjectEntry, deep: &DeepAnalysis) {
    let newest_repo = deep
        .git_repos
        .iter()
        .filter(|r| r.last_commit_msg.is_some())
        .max_by_key(|r| r.last_commit_ts.unwrap_or(0));

    let commit_item = newest_repo.and_then(|r| {
        let msg = r.last_commit_msg.as_ref()?;
        let hash = r.last_commit_hash.as_deref().unwrap_or("");
        let date = r
            .last_commit_ts
            .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        Some(LogHistoryItem {
            date,
            source: format!("Git ({})", r.branch),
            text: format!("{hash} · {msg}"),
            detail: if r.rel_path == "." { None } else { Some(r.rel_path.clone()) },
        })
    });

    let mut git_blockers: Vec<String> = Vec::new();
    if p.git_dirty > 0 {
        git_blockers.push(format!("Đang sửa dở {} tệp chưa commit", p.git_dirty));
    }
    if p.git_ahead > 0 {
        git_blockers.push(format!("Có {} commit cục bộ chưa push lên origin", p.git_ahead));
    }
    if p.git_behind > 0 {
        git_blockers.push(format!("Nhánh đang tụt sau origin {} commit", p.git_behind));
    }

    if p.last_log.is_none() {
        if let Some(ci) = commit_item.clone() {
            p.last_log = Some(ProjectLastLog {
                date: ci.date.clone(),
                source: ci.source.clone(),
                summary: ci.text.clone(),
                blockers: git_blockers.clone(),
                next_steps: Vec::new(),
                recent_entries: vec![ci],
            });
        } else if !git_blockers.is_empty() {
            p.last_log = Some(ProjectLastLog {
                date: String::new(),
                source: "Git".to_string(),
                summary: "Chưa có log phiên — đang có thay đổi cục bộ".to_string(),
                blockers: git_blockers.clone(),
                next_steps: Vec::new(),
                recent_entries: Vec::new(),
            });
        }
    } else if let Some(ll) = &mut p.last_log {
        if let Some(ci) = commit_item {
            if !ll.recent_entries.iter().any(|x| x.text == ci.text) {
                ll.recent_entries.push(ci);
                ll.recent_entries.sort_by(|a, b| b.date.cmp(&a.date));
                ll.recent_entries.truncate(6);
            }
        }
        for gb in git_blockers {
            if ll.blockers.len() < 6 && !ll.blockers.contains(&gb) {
                ll.blockers.push(gb);
            }
        }
    }

    p.has_blockers = p
        .last_log
        .as_ref()
        .map(|l| !l.blockers.is_empty())
        .unwrap_or(false);
}

pub fn hydrate_projects_from_cache(projects: &mut [ProjectEntry], cache: &DeepIndexCache) {
    for p in projects.iter_mut() {
        if let Some(deep) = cache.by_path.get(&p.path) {
            apply_deep_analysis(p, deep.clone());
        }
    }
    build_cross_project_relations(projects);
}

/// Chạy Deep Indexing song song trên toàn bộ dự án (hoặc chỉ mục mới / đổi mtime), sau đó dựng đồ thị quan hệ chéo
pub fn run_deep_index(
    cfg: &AppConfig,
    projects: &mut [ProjectEntry],
    cache: &mut DeepIndexCache,
    force_all: bool,
) -> usize {
    let known_infra = load_known_infra(&cfg.brain_dir);
    let all_names: HashSet<String> = projects.iter().map(|p| p.name.to_lowercase()).collect();

    let to_analyze: Vec<(usize, PathBuf, String, i64, Option<PathBuf>)> = projects
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            if force_all {
                return true;
            }
            match cache.by_path.get(&p.path) {
                None => true,
                Some(cached) => cached.root_mtime_secs != p.mtime_secs,
            }
        })
        .map(|(idx, p)| {
            (
                idx,
                PathBuf::from(&p.path),
                p.name.clone(),
                p.mtime_secs,
                p.brain_path.as_ref().map(PathBuf::from),
            )
        })
        .collect();

    let count = to_analyze.len();
    if count > 0 {
        let computed: Vec<(usize, String, DeepAnalysis)> = to_analyze
            .into_par_iter()
            .map(|(idx, path, name, mtime, brain_p)| {
                let res = analyze_project_deep(
                    &path,
                    &name,
                    mtime,
                    brain_p.as_deref(),
                    &known_infra,
                    &all_names,
                );
                (idx, path.to_string_lossy().to_string(), res)
            })
            .collect();

        for (idx, path_str, res) in computed {
            cache.by_path.insert(path_str, res.clone());
            apply_deep_analysis(&mut projects[idx], res);
        }
        let _ = cache.save(&cfg.deep_cache_file);
    }

    // Always rebuild cross-project relations across full set
    build_cross_project_relations(projects);
    count
}

fn inspect_dir_signals(dir: &Path) -> (Vec<String>, bool, Option<PathBuf>, String) {
    let mut stacks: HashSet<&'static str> = HashSet::new();
    let mut has_xcode = false;
    let mut git_root: Option<PathBuf> = None;
    let mut readme_path: Option<PathBuf> = None;

    if dir.join(".git").exists() {
        git_root = Some(dir.to_path_buf());
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return (vec![], false, git_root, String::new());
    };

    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        let path = entry.path();

        if path.is_dir() {
            if lower.ends_with(".xcodeproj") || lower.ends_with(".xcworkspace") {
                stacks.insert("Swift/iOS");
                has_xcode = true;
            } else if !name.starts_with('.')
                && !matches!(
                    lower.as_str(),
                    "node_modules" | "target" | "build" | "dist" | ".venv" | "venv" | "pods"
                )
            {
                subdirs.push(path);
            }
            continue;
        }

        match lower.as_str() {
            "cargo.toml" => {
                stacks.insert("Rust");
            }
            "go.mod" => {
                stacks.insert("Go");
            }
            "package.json" => {
                stacks.insert("Node/JS");
            }
            "package.swift" => {
                stacks.insert("Swift/iOS");
                has_xcode = true;
            }
            "pyproject.toml" | "requirements.txt" | "setup.py" => {
                stacks.insert("Python");
            }
            "build.gradle" | "build.gradle.kts" | "androidmanifest.xml" => {
                stacks.insert("Android");
            }
            "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => {
                stacks.insert("Docker");
            }
            "manifest.json" => {
                stacks.insert("Extension");
            }
            "readme.md" | "claude.md" | "agents.md" => {
                if readme_path.is_none() || lower == "readme.md" {
                    readme_path = Some(path);
                }
            }
            _ => {
                if lower.ends_with(".sln") || lower.ends_with(".csproj") {
                    stacks.insert(".NET");
                } else if lower.ends_with(".py") {
                    stacks.insert("Python");
                } else if lower.ends_with(".swift") {
                    stacks.insert("Swift/iOS");
                } else if lower.ends_with(".docx") || lower.ends_with(".pptx") {
                    stacks.insert("Docs");
                }
            }
        }
    }

    // Check up to 12 direct subdirs for nested git/tech stacks (e.g., app/server/admin, monorepo/golang-app)
    for sub in subdirs.iter().take(12) {
        if git_root.is_none() && sub.join(".git").exists() {
            git_root = Some(sub.clone());
        }
        if sub.join("Cargo.toml").exists() {
            stacks.insert("Rust");
        }
        if sub.join("go.mod").exists() {
            stacks.insert("Go");
        }
        if sub.join("package.json").exists() {
            stacks.insert("Node/JS");
        }
        if sub.join("Package.swift").exists() {
            stacks.insert("Swift/iOS");
            has_xcode = true;
        }
        if sub.join("build.gradle").exists() || sub.join("build.gradle.kts").exists() {
            stacks.insert("Android");
        }
        if git_root.is_none() {
            // Check 2nd level (e.g. app/server/admin/.git)
            if let Ok(sub2s) = fs::read_dir(sub) {
                for s2 in sub2s.flatten().take(6) {
                    let p2 = s2.path();
                    if p2.is_dir() && p2.join(".git").exists() {
                        git_root = Some(p2);
                        break;
                    }
                }
            }
        }
    }

    let summary = readme_path
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|c| extract_readme_summary(&c))
        .unwrap_or_default();

    let order = [
        "Rust",
        "Go",
        "Swift/iOS",
        "Android",
        "Node/JS",
        ".NET",
        "Python",
        "Extension",
        "Docker",
        "Docs",
    ];
    let sorted_stacks = order
        .iter()
        .filter(|s| stacks.contains(**s))
        .map(|s| s.to_string())
        .collect();

    (sorted_stacks, has_xcode, git_root, summary)
}

fn extract_readme_summary(content: &str) -> String {
    let mut in_code = false;
    for line in content.lines().take(40) {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || t.is_empty() || t.starts_with('#') || t.starts_with("![") || t.starts_with("[![") || t.starts_with("---") || t.starts_with('<') {
            continue;
        }
        let clean = t
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("> ")
            .replace("**", "")
            .replace('`', "");
        if clean.len() >= 12 {
            return truncate_chars(&clean, 150);
        }
    }
    String::new()
}

fn inspect_git_fast(git_root: &Path, with_git_status: bool) -> (bool, Option<String>, u32, Option<String>) {
    // 1. Read branch from .git/HEAD directly (zero process spawn for branch)
    let head_file = git_root.join(".git").join("HEAD");
    let branch = fs::read_to_string(&head_file).ok().map(|raw| {
        let trimmed = raw.trim();
        if let Some(r) = trimmed.strip_prefix("ref: refs/heads/") {
            r.to_string()
        } else {
            trimmed.chars().take(8).collect()
        }
    });

    // 2. Parse origin URL from .git/config directly (zero process spawn)
    let remote = fs::read_to_string(git_root.join(".git").join("config"))
        .ok()
        .and_then(|cfg| parse_git_origin(&cfg));

    // 3. Optional git status (runs in background for GUI so startup is < 60ms!)
    let dirty = if with_git_status {
        count_git_dirty(git_root)
    } else {
        0
    };

    (true, branch, dirty, remote)
}

pub fn count_git_dirty(git_root: &Path) -> u32 {
    Command::new("git")
        .args(["-C", &git_root.to_string_lossy(), "status", "--porcelain"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count() as u32
        })
        .unwrap_or(0)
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

fn auto_classify(
    name: &str,
    kind: &str,
    tech_stack: &[String],
    brain_slug: Option<&str>,
) -> String {
    if kind != "dir" {
        return "loose".to_string();
    }
    let n = fold_vi(name);
    let slug = brain_slug.map(fold_vi).unwrap_or_default();
    let hay = format!("{n} {slug}");

    // Từ khóa chung nằm trong mã; tên dự án riêng của từng người khai báo thêm ở inventory.json
    let inv = inventory();
    let hits = |builtin: &[&str], category: &str, hay: &str| {
        builtin.iter().any(|k| hay.contains(k))
            || inv.extra_keywords(category).iter().any(|k| hay.contains(k.as_str()))
    };

    if n.starts_with("test")
        || n.starts_with("untitled")
        || n == "tmp"
        || n == "plans"
        || n.contains("hackathon")
        || n.contains("-test")
        || inv.extra_keywords("experiments").iter().any(|k| n.starts_with(k.as_str()))
    {
        return "experiments".to_string();
    }

    let re_keywords = [
        "phantich",
        "reverse",
        "redteam",
        "bypass",
        "brute-force",
        "ctf",
        "trace",
        "osint",
        "dump-",
        "keygen",
        "decrypt",
    ];
    if hits(&re_keywords, "research-re", &hay) {
        return "research-re".to_string();
    }

    let work_keywords = ["quanly", "homelab", "vps-", "telegram-bot", "slide-"];
    if hits(&work_keywords, "work-ops", &hay) {
        return "work-ops".to_string();
    }

    let product_keywords = ["projhub"];
    if hits(&product_keywords, "products", &hay) {
        return "products".to_string();
    }

    if tech_stack.iter().any(|t| matches!(t.as_str(), "Rust" | "Go" | "Swift/iOS" | "Android" | ".NET")) {
        return "products".to_string();
    }

    "other".to_string()
}

pub fn load_project_preview(entry: &ProjectEntry) -> PreviewData {
    let brain_markdown = entry
        .brain_path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| truncate_chars(&s, 24_000));

    let p = Path::new(&entry.path);
    let mut readme_markdown = None;
    let mut readme_name = None;
    let mut top_entries = Vec::new();

    if p.is_dir() {
        for cand in ["README.md", "CLAUDE.md", "AGENTS.md", "readme.md"] {
            let rp = p.join(cand);
            if rp.is_file() {
                if let Ok(content) = fs::read_to_string(&rp) {
                    readme_markdown = Some(truncate_chars(&content, 24_000));
                    readme_name = Some(cand.to_string());
                    break;
                }
            }
        }

        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name == ".DS_Store" {
                    continue;
                }
                let md = e.metadata().ok();
                let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size_bytes = if is_dir {
                    0
                } else {
                    md.as_ref().map(|m| m.len()).unwrap_or(0)
                };
                top_entries.push(FileEntryPreview {
                    name,
                    is_dir,
                    size_bytes,
                });
            }
            top_entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            top_entries.truncate(60);
        }
    }

    let git_status_lines = entry
        .git_root
        .as_ref()
        .and_then(|gr| {
            Command::new("git")
                .args(["-C", gr, "status", "--short"])
                .output()
                .ok()
        })
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .take(40)
                .map(|l| l.to_string())
                .collect()
        })
        .unwrap_or_default();

    PreviewData {
        brain_markdown,
        brain_path: entry.brain_path.clone(),
        readme_markdown,
        readme_name,
        top_entries,
        git_status_lines,
    }
}

/// Fuzzy score (higher is better; 0 means no match). Supports Vietnamese accent-insensitive tokens.
pub fn score_project_query(p: &ProjectEntry, raw_query: &str) -> i32 {
    let q = fold_vi(raw_query.trim());
    if q.is_empty() {
        return 1;
    }
    let name_f = fold_vi(&p.name);
    if name_f == q {
        return 1000;
    }
    if name_f.starts_with(&q) {
        return 750;
    }
    if name_f.contains(&q) {
        return 500;
    }

    let tokens: Vec<&str> = q.split_whitespace().filter(|t| !t.is_empty()).collect();
    if tokens.is_empty() {
        return 1;
    }

    let mut score = 0;
    for tok in &tokens {
        if name_f.contains(tok) {
            score += 180;
        } else if p.search_blob.contains(tok) {
            score += 90;
        } else if is_subsequence(tok, &name_f) {
            score += 60;
        } else {
            return 0;
        }
    }

    if p.pinned {
        score += 35;
    }
    if !p.is_archived {
        score += 20;
    }
    score
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut hi = haystack.chars();
    for nc in needle.chars() {
        if !hi.any(|hc| hc == nc) {
            return false;
        }
    }
    true
}
