use crate::brain::truncate_chars;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteTodoItem {
    pub file_rel: String,
    pub file_abs: String,
    pub line_no: usize, // 1-based line number in file
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteFileSummary {
    pub rel_path: String,
    pub abs_path: String,
    pub title: String,
    pub kind: String, // "note" | "todo" | "plan" | "handoff" | "doc"
    pub mtime_secs: i64,
    pub size_bytes: u64,
    pub open_todos: Vec<NoteTodoItem>,
    pub done_count: u32,
    pub highlights: Vec<String>,
    pub latest_heading: Option<String>,
    pub excerpt: String,
    pub mentioned_urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectNotesSummary {
    pub files: Vec<NoteFileSummary>,
    pub open_todo_count: usize,
    pub done_todo_count: usize,
    pub latest_note_mtime: i64,
    pub latest_snippet: String,
    pub search_text: String,
}

const PRIORITY_NOTE_NAMES: &[(&str, &str)] = &[
    ("notes.md", "note"),
    ("note.md", "note"),
    ("ghichu.md", "note"),
    ("ghi-chu.md", "note"),
    ("memo.md", "note"),
    ("scratch.md", "note"),
    ("worklog.md", "note"),
    ("journal.md", "note"),
    ("notes.txt", "note"),
    ("note.txt", "note"),
    ("todo.md", "todo"),
    ("todos.md", "todo"),
    ("todo.txt", "todo"),
    ("plan.md", "plan"),
    ("plans.md", "plan"),
    ("roadmap.md", "plan"),
    ("handoff.md", "handoff"),
];

fn classify_note_filename(name_lower: &str) -> Option<&'static str> {
    for (pat, kind) in PRIORITY_NOTE_NAMES {
        if name_lower == *pat {
            return Some(kind);
        }
    }
    if name_lower.ends_with(".note.md")
        || name_lower.ends_with(".notes.md")
        || name_lower.starts_with("note-")
        || name_lower.starts_with("notes-")
        || name_lower.starts_with("ghi-chu")
    {
        return Some("note");
    }
    if name_lower.starts_with("todo-") || name_lower.ends_with(".todo.md") {
        return Some("todo");
    }
    if name_lower.starts_with("handoff") {
        return Some("handoff");
    }
    if name_lower.starts_with("plan-") || name_lower.ends_with("-plan.md") {
        return Some("plan");
    }
    None
}

/// Tự động tìm và đọc hiểu toàn bộ file ghi chú / TODO / PLAN / HANDOFF trong 1 dự án
pub fn scan_project_notes(project_dir: &Path) -> ProjectNotesSummary {
    if !project_dir.is_dir() {
        return ProjectNotesSummary::default();
    }

    let mut candidates: Vec<(PathBuf, String, String, i64, u64)> = Vec::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();

    // 1. Scan root files of project
    if let Ok(rd) = fs::read_dir(project_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(md) = entry.metadata() else { continue };
            if !md.is_file() || md.len() > 256 * 1024 {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if lower == "readme.md"
                || lower == "license.md"
                || lower == "changelog.md"
                || lower == "agents.md"
                || lower == "claude.md"
                || lower == "gemini.md"
                || lower.starts_with('.') && lower != ".notes.md" && lower != ".todo.md"
            {
                continue;
            }
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            if let Some(kind) = classify_note_filename(&lower) {
                if seen_paths.insert(path.clone()) {
                    candidates.push((path, name, kind.to_string(), mtime, md.len()));
                }
            } else if lower.ends_with(".md") || lower.ends_with(".txt") {
                // Check if this free-form markdown/txt file looks like a personal dev note (has checkboxes or NOTE/TODO markers)
                if let Ok(raw) = fs::read_to_string(&path) {
                    let head: String = raw.chars().take(4096).collect();
                    if looks_like_working_note(&head) && seen_paths.insert(path.clone()) {
                        candidates.push((path, name, "note".to_string(), mtime, md.len()));
                    }
                }
            }
        }
    }

    // 2. Scan notes/, plans/, docs/ (latest up to 6 markdown files per folder)
    for (sub_dir, default_kind) in [("notes", "note"), ("plans", "plan"), ("docs", "doc")] {
        let dir = project_dir.join(sub_dir);
        if !dir.is_dir() {
            continue;
        }
        let mut sub_files: Vec<(PathBuf, String, String, i64, u64)> = Vec::new();
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(md) = entry.metadata() else { continue };
                if !md.is_file() || md.len() > 256 * 1024 {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let lower = name.to_lowercase();
                if !lower.ends_with(".md") && !lower.ends_with(".txt") {
                    continue;
                }
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let rel = format!("{sub_dir}/{name}");
                let kind = classify_note_filename(&lower).unwrap_or(default_kind).to_string();
                sub_files.push((path, rel, kind, mtime, md.len()));
            }
        }
        sub_files.sort_by(|a, b| b.3.cmp(&a.3));
        for item in sub_files.into_iter().take(6) {
            if seen_paths.insert(item.0.clone()) {
                candidates.push(item);
            }
        }
    }

    // Sort: priority notes (note/todo/handoff/plan) first, then newest mtime
    candidates.sort_by(|a, b| {
        let rank = |k: &str| match k {
            "note" => 0,
            "todo" => 1,
            "handoff" => 2,
            "plan" => 3,
            _ => 4,
        };
        rank(&a.2).cmp(&rank(&b.2)).then_with(|| b.3.cmp(&a.3))
    });
    candidates.truncate(14);

    let mut summary = ProjectNotesSummary::default();
    let mut search_chunks: Vec<String> = Vec::new();

    for (abs_path, rel_path, kind, mtime_secs, size_bytes) in candidates {
        let Ok(raw) = fs::read_to_string(&abs_path) else {
            continue;
        };
        let parsed = parse_note_file(&abs_path, &rel_path, &kind, mtime_secs, size_bytes, &raw);
        if parsed.mtime_secs > summary.latest_note_mtime {
            summary.latest_note_mtime = parsed.mtime_secs;
            if !parsed.excerpt.is_empty() {
                summary.latest_snippet = format!("{}: {}", parsed.rel_path, parsed.excerpt);
            }
        }
        summary.open_todo_count += parsed.open_todos.len();
        summary.done_todo_count += parsed.done_count as usize;

        search_chunks.push(parsed.rel_path.clone());
        search_chunks.push(parsed.title.clone());
        if let Some(h) = &parsed.latest_heading {
            search_chunks.push(h.clone());
        }
        for t in &parsed.open_todos {
            search_chunks.push(t.text.clone());
        }
        for hl in &parsed.highlights {
            search_chunks.push(hl.clone());
        }
        if !parsed.excerpt.is_empty() {
            search_chunks.push(parsed.excerpt.clone());
        }

        summary.files.push(parsed);
    }

    if summary.latest_snippet.is_empty() {
        if let Some(first) = summary.files.first() {
            if let Some(todo) = first.open_todos.first() {
                summary.latest_snippet = format!("[ ] {}", todo.text);
            } else {
                summary.latest_snippet = first.title.clone();
            }
        }
    }

    summary.search_text = truncate_chars(&search_chunks.join(" "), 1600);
    summary
}

fn looks_like_working_note(head: &str) -> bool {
    let lower = head.to_lowercase();
    head.contains("- [ ]")
        || head.contains("- [x]")
        || head.contains("- [X]")
        || lower.contains("todo:")
        || lower.contains("ghi chu")
        || lower.contains("ghi chú")
        || lower.contains("lưu ý:")
        || lower.contains("handoff")
        || lower.contains("## 2026-")
        || lower.contains("## 2025-")
}

fn parse_note_file(
    abs_path: &Path,
    rel_path: &str,
    kind: &str,
    mtime_secs: i64,
    size_bytes: u64,
    raw: &str,
) -> NoteFileSummary {
    let mut title = String::new();
    let mut latest_heading: Option<String> = None;
    let mut open_todos: Vec<NoteTodoItem> = Vec::new();
    let mut done_count = 0u32;
    let mut highlights: Vec<String> = Vec::new();
    let mut excerpt_lines: Vec<String> = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut in_code_fence = false;

    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence || trimmed.is_empty() {
            continue;
        }

        // Extract headings
        if let Some(h1) = trimmed.strip_prefix("# ") {
            if title.is_empty() {
                title = truncate_chars(h1.trim(), 90);
            }
            latest_heading = Some(truncate_chars(h1.trim(), 90));
            continue;
        }
        if trimmed.starts_with("## ") || trimmed.starts_with("### ") {
            let h = trimmed.trim_start_matches('#').trim();
            if !h.is_empty() {
                latest_heading = Some(truncate_chars(h, 90));
            }
            continue;
        }

        // Extract markdown checkboxes: - [ ] / * [ ] / - [x] / - [X]
        let cb_rest = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "));
        if let Some(rest) = cb_rest {
            if let Some(task) = rest.strip_prefix("[ ] ") {
                let text = task.trim();
                if !text.is_empty() && open_todos.len() < 40 {
                    open_todos.push(NoteTodoItem {
                        file_rel: rel_path.to_string(),
                        file_abs: abs_path.to_string_lossy().to_string(),
                        line_no: idx + 1,
                        text: truncate_chars(text, 160),
                        done: false,
                    });
                }
                continue;
            } else if rest.starts_with("[x] ") || rest.starts_with("[X] ") {
                done_count = done_count.saturating_add(1);
                continue;
            }
        }

        // Extract URLs mentioned in notes
        for token in trimmed.split_whitespace() {
            let cleaned = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | ',' | '.' | '"' | '\'' | '`'));
            if (cleaned.starts_with("http://") || cleaned.starts_with("https://"))
                && cleaned.len() > 10
                && urls.len() < 8
                && seen_urls.insert(cleaned.to_string())
            {
                urls.push(cleaned.to_string());
            }
        }

        // Extract explicit highlights / warnings / decisions
        let lower = trimmed.to_lowercase();
        let is_highlight = lower.starts_with("todo:")
            || lower.starts_with("fixme:")
            || lower.starts_with("bug:")
            || lower.starts_with("note:")
            || lower.starts_with("lưu ý:")
            || lower.starts_with("cảnh báo:")
            || lower.starts_with("quyết định:")
            || lower.contains("quan trọng:")
            || trimmed.starts_with("> [!IMPORTANT]")
            || trimmed.starts_with("> [!WARNING]");
        if is_highlight && highlights.len() < 6 {
            highlights.push(truncate_chars(trimmed.trim_start_matches(['-', '*', '>', ' ']), 140));
        }

        // Capture concise excerpt from plain text / bullet points
        if excerpt_lines.len() < 3
            && !trimmed.starts_with("---")
            && !trimmed.starts_with('|')
            && !trimmed.starts_with("![")
        {
            let clean = trimmed
                .trim_start_matches(['-', '*', '>', ' '])
                .replace("**", "")
                .replace('`', "");
            if clean.len() >= 6 {
                excerpt_lines.push(truncate_chars(&clean, 140));
            }
        }
    }

    if title.is_empty() {
        title = rel_path.to_string();
    }
    let excerpt = truncate_chars(&excerpt_lines.join(" · "), 220);

    NoteFileSummary {
        rel_path: rel_path.to_string(),
        abs_path: abs_path.to_string_lossy().to_string(),
        title,
        kind: kind.to_string(),
        mtime_secs,
        size_bytes,
        open_todos,
        done_count,
        highlights,
        latest_heading,
        excerpt,
        mentioned_urls: urls,
    }
}

/// Ghi thêm nhanh 1 dòng ghi chú hoặc TODO vào NOTES.md của dự án (tự nhóm theo ngày hôm nay)
pub fn append_quick_note(
    project_dir: &Path,
    rel_file: Option<&str>,
    text: &str,
    as_todo: bool,
    git_exclude: bool,
) -> Result<PathBuf, String> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return Err("Nội dung ghi chú không được để trống.".to_string());
    }
    let target_rel = rel_file
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains("..") && !s.starts_with('/'))
        .unwrap_or("NOTES.md");
    let target_path = project_dir.join(target_rel);
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Không tạo được thư mục ghi chú: {e}"))?;
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let time_hm = Local::now().format("%H:%M").to_string();
    let date_header = format!("## {today}");

    let entry_line = if as_todo {
        let stripped = cleaned
            .strip_prefix("- [ ] ")
            .or_else(|| cleaned.strip_prefix("[ ] "))
            .unwrap_or(cleaned);
        format!("- [ ] {stripped}")
    } else if cleaned.starts_with("- ") || cleaned.starts_with("* ") || cleaned.starts_with('#') {
        cleaned.to_string()
    } else {
        format!("- [{time_hm}] {cleaned}")
    };

    let existing = fs::read_to_string(&target_path).unwrap_or_default();
    let new_content = if existing.trim().is_empty() {
        let proj_name = project_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Project");
        format!("# Ghi chú — {proj_name}\n\n{date_header}\n{entry_line}\n")
    } else if existing.contains(&date_header) {
        let mut out = existing.trim_end().to_string();
        out.push('\n');
        out.push_str(&entry_line);
        out.push('\n');
        out
    } else {
        let mut out = existing.trim_end().to_string();
        out.push_str("\n\n");
        out.push_str(&date_header);
        out.push('\n');
        out.push_str(&entry_line);
        out.push('\n');
        out
    };

    let tmp = target_path.with_extension("md.tmp");
    fs::write(&tmp, &new_content).map_err(|e| format!("Không ghi được file ghi chú tạm: {e}"))?;
    fs::rename(&tmp, &target_path).map_err(|e| format!("Không lưu được {target_rel}: {e}"))?;

    if git_exclude {
        ensure_git_info_exclude_entry(project_dir, target_rel);
    }

    Ok(target_path)
}

/// Đánh dấu hoàn thành / mở lại 1 mục `- [ ]` ↔ `- [x]` trực tiếp trong file markdown
pub fn toggle_todo_line(file_path: &Path, line_no: usize) -> Result<bool, String> {
    if line_no == 0 {
        return Err("Số dòng không hợp lệ.".to_string());
    }
    let raw = fs::read_to_string(file_path)
        .map_err(|e| format!("Không đọc được file ghi chú: {e}"))?;
    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
    let idx = line_no - 1;
    if idx >= lines.len() {
        return Err("Dòng TODO đã thay đổi, hãy làm mới ghi chú.".to_string());
    }
    let line = &lines[idx];
    let (updated, now_done) = if let Some(pos) = line.find("[ ] ") {
        let mut s = line.clone();
        s.replace_range(pos..pos + 3, "[x]");
        (s, true)
    } else if let Some(pos) = line.find("[x] ").or_else(|| line.find("[X] ")) {
        let mut s = line.clone();
        s.replace_range(pos..pos + 3, "[ ]");
        (s, false)
    } else {
        return Err("Dòng này không còn là checkbox Markdown (- [ ] / - [x]).".to_string());
    };
    lines[idx] = updated;
    let mut out = lines.join("\n");
    if raw.ends_with('\n') {
        out.push('\n');
    }
    let tmp = file_path.with_extension("md.tmp");
    fs::write(&tmp, out).map_err(|e| format!("Không ghi được file tạm: {e}"))?;
    fs::rename(&tmp, file_path).map_err(|e| format!("Không cập nhật được file ghi chú: {e}"))?;
    Ok(now_done)
}

fn ensure_git_info_exclude_entry(project_dir: &Path, entry: &str) {
    let git_dir = project_dir.join(".git");
    if !git_dir.is_dir() {
        return;
    }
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
