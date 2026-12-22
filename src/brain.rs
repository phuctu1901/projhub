use crate::config::{fold_vi, normalize_tokens};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainNote {
    pub slug: String,
    pub path: PathBuf,
    pub title: String,
    pub summary: String,
    pub mentioned_dir_counts: HashMap<String, usize>,
    pub primary_mentioned_dir: Option<String>,
    pub tokens: HashSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainLogEntry {
    pub date: String,        // "2026-12-20 17:00" or "2026-12-20"
    pub sort_key: String,    // sortable ISO-like key
    pub subject: String,     // detected prefix before "—" / ":"
    pub text: String,        // cleaned log body
    pub source_file: String, // "log/2026-12.md"
    pub blockers: Vec<String>,
    pub raw_lower: String,
    pub linked_slugs: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct BrainIndex {
    pub notes: Vec<BrainNote>,
    /// folder name (lowercase) -> count of lines across ~/brain referencing Desktop/projects/<name>
    pub ref_counts: HashMap<String, usize>,
    /// Chronological logs parsed from ~/brain/log/*.md (newest first)
    pub logs: Vec<BrainLogEntry>,
}

impl BrainIndex {
    pub fn load(brain_dir: &Path) -> Self {
        let mut index = Self::default();
        if !brain_dir.exists() {
            return index;
        }

        // 1. Scan ~/brain/projects/*.md
        let projects_md_dir = brain_dir.join("projects");
        if let Ok(entries) = fs::read_dir(&projects_md_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md") {
                    let slug = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    if slug.starts_with('_') {
                        continue;
                    }
                    if let Ok(content) = fs::read_to_string(&p) {
                        let note = parse_brain_note(&slug, &p, &content);
                        index.notes.push(note);
                    }
                }
            }
        }
        index.notes.sort_by(|a, b| a.slug.cmp(&b.slug));

        // 2. Count Desktop/projects/<name> references across ~/brain/*.md and ~/brain/projects/*.md
        let mut md_files = Vec::new();
        collect_md_files(brain_dir, 0, &mut md_files);
        for md in md_files {
            if md.file_name().and_then(|s| s.to_str()) == Some("projects-index.md") {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&md) {
                for line in content.lines() {
                    for dir_name in extract_project_refs(line) {
                        *index.ref_counts.entry(dir_name.to_lowercase()).or_insert(0) += 1;
                    }
                }
            }
        }

        // 3. Parse chronological session logs from ~/brain/log/*.md (newest first)
        index.logs = load_brain_logs(brain_dir);

        index
    }

    pub fn match_project(&self, folder_name: &str) -> Option<&BrainNote> {
        let lower = folder_name.to_lowercase();
        let folded = fold_vi(folder_name);
        let compact = folded
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>();

        // Priority 1: Dominant explicit path reference Desktop/projects/<folder_name> in a brain note
        if let Some(found) = self
            .notes
            .iter()
            .filter(|n| n.primary_mentioned_dir.as_deref() == Some(lower.as_str()))
            .max_by_key(|n| n.mentioned_dir_counts.get(&lower).copied().unwrap_or(0))
        {
            return Some(found);
        }

        // Priority 2: Exact or compact slug match (e.g. MyBackupViewer <-> mybackupviewer)
        if let Some(found) = self.notes.iter().find(|n| {
            let s_compact: String = fold_vi(&n.slug)
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            !compact.is_empty() && (s_compact == compact || n.slug.eq_ignore_ascii_case(folder_name))
        }) {
            return Some(found);
        }

        // Priority 3: High token overlap (e.g. czkawka-kho-anh <-> kho-anh-czkawka)
        let dir_tokens: HashSet<String> = normalize_tokens(folder_name).into_iter().collect();
        if dir_tokens.is_empty() {
            return None;
        }

        let mut best: Option<(&BrainNote, f64)> = None;
        for note in &self.notes {
            if note.tokens.is_empty() {
                continue;
            }
            let overlap = dir_tokens.intersection(&note.tokens).count();
            if overlap == 0 {
                continue;
            }
            let min_len = dir_tokens.len().min(note.tokens.len()).max(1);
            let max_len = dir_tokens.len().max(note.tokens.len()).max(1);
            let score = (overlap as f64 / min_len as f64) * 0.7 + (overlap as f64 / max_len as f64) * 0.3;
            // Require strong match: at least 2 shared tokens, or 1 distinctive token >= 5 chars matching slug
            let single_strong = overlap == 1
                && dir_tokens
                    .intersection(&note.tokens)
                    .any(|t| t.len() >= 6 && !is_generic_token(t));
            if (overlap >= 2 && score >= 0.6) || (single_strong && score >= 0.72) {
                if best.map(|(_, s)| score > s).unwrap_or(true) {
                    best = Some((note, score));
                }
            }
        }
        best.map(|(n, _)| n)
    }

    pub fn ref_count(&self, folder_name: &str) -> usize {
        self.ref_counts
            .get(&folder_name.to_lowercase())
            .copied()
            .unwrap_or(0)
    }

    /// Lấy tối đa `limit` dòng log gần nhất trong ~/brain/log/*.md thuộc về 1 dự án
    pub fn recent_logs_for_project(
        &self,
        folder_name: &str,
        brain_slug: Option<&str>,
        limit: usize,
    ) -> Vec<BrainLogEntry> {
        let name_lower = folder_name.to_lowercase();
        let slug_lower = brain_slug.map(|s| s.to_lowercase());
        if name_lower.len() < 3 && slug_lower.is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in &self.logs {
            let matched = {
                // 1. Explicit `projects/<slug>.md` reference inside the log line
                let by_slug_ref = slug_lower
                    .as_deref()
                    .map(|sl| entry.linked_slugs.iter().any(|x| x == sl))
                    .unwrap_or(false);
                // 2. Subject prefix matches folder name or brain slug
                let subj_l = entry.subject.to_lowercase();
                let by_subj = (!name_lower.is_empty()
                    && name_lower.len() >= 4
                    && word_contains(&subj_l, &name_lower))
                    || slug_lower
                        .as_deref()
                        .map(|sl| sl.len() >= 4 && word_contains(&subj_l, sl))
                        .unwrap_or(false);
                // 3. Explicit folder name mention at word boundary (for distinct names >= 6 chars)
                let by_body = name_lower.len() >= 6
                    && !is_generic_token(&name_lower)
                    && word_contains(&entry.raw_lower, &name_lower);
                by_slug_ref || by_subj || by_body
            };
            if matched {
                out.push(entry.clone());
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

fn word_contains(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0
            || !bytes[abs - 1].is_ascii_alphanumeric() && bytes[abs - 1] != b'-' && bytes[abs - 1] != b'_';
        let right_idx = abs + nlen;
        let right_ok = right_idx >= bytes.len()
            || !bytes[right_idx].is_ascii_alphanumeric() && bytes[right_idx] != b'-' && bytes[right_idx] != b'_';
        if left_ok && right_ok {
            return true;
        }
        start = abs + nlen.max(1);
    }
    false
}

fn load_brain_logs(brain_dir: &Path) -> Vec<BrainLogEntry> {
    let log_dir = brain_dir.join("log");
    let Ok(rd) = fs::read_dir(&log_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("md"))
        .collect();
    // Newest monthly file first (2026-12.md -> 2026-11.md -> ...)
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    let mut entries: Vec<BrainLogEntry> = Vec::new();
    for file in files {
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("log.md")
            .to_string();
        let source_file = format!("log/{fname}");
        let file_month = fname.trim_end_matches(".md").to_string();
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        // Read lines in reverse order so bottom (latest) entries come first!
        let lines: Vec<&str> = content.lines().collect();
        for (rev_idx, line) in lines.iter().rev().enumerate() {
            let trimmed = line.trim();
            let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) else {
                continue;
            };
            if rest.len() < 12 {
                continue;
            }
            let (date, body) = split_log_date_and_body(rest, &file_month);
            let sort_key = format!("{date}#{:05}", lines.len().saturating_sub(rev_idx));
            let subject = extract_log_subject(body);
            let linked_slugs = extract_project_md_slugs(body);
            let blockers = extract_blocker_clauses(body);
            let cleaned_text = body
                .replace("**", "")
                .replace('`', "");
            entries.push(BrainLogEntry {
                date,
                sort_key,
                subject,
                text: truncate_chars(&cleaned_text, 280),
                source_file: source_file.clone(),
                blockers,
                raw_lower: rest.to_lowercase(),
                linked_slugs,
            });
        }
    }

    entries.sort_by(|a, b| b.sort_key.cmp(&a.sort_key));
    entries
}

fn split_log_date_and_body<'a>(rest: &'a str, fallback_month: &str) -> (String, &'a str) {
    // Pattern: "2026-12-20 16:53: body" or "2026-12-20: body" or "2026-12-20 — body"
    let b = rest.as_bytes();
    if b.len() >= 10
        && b[0..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == b'-'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == b'-'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
    {
        let mut end = 10;
        if b.len() >= 16
            && b[10] == b' '
            && b[11..13].iter().all(|c| c.is_ascii_digit())
            && b[13] == b':'
            && b[14..16].iter().all(|c| c.is_ascii_digit())
        {
            end = 16;
        }
        let date = rest[..end].to_string();
        let after = rest[end..]
            .trim_start_matches([':', ' ', '—', '–', '-'])
            .trim();
        return (date, after);
    }
    (fallback_month.to_string(), rest.trim())
}

fn extract_log_subject(body: &str) -> String {
    let prefix = body
        .find(" — ")
        .or_else(|| body.find(" – "))
        .or_else(|| body.find(": "))
        .map(|idx| &body[..idx])
        .unwrap_or(body);
    truncate_chars(prefix.trim(), 56)
}

fn extract_project_md_slugs(body: &str) -> Vec<String> {
    let mut slugs = Vec::new();
    let mut rest = body;
    while let Some(pos) = rest.find("projects/") {
        let after = &rest[pos + 9..];
        let slug: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        if let Some(stem) = slug.strip_suffix(".md") {
            let sl = stem.to_lowercase();
            if !sl.is_empty() && !slugs.contains(&sl) {
                slugs.push(sl);
            }
        }
        rest = after;
    }
    slugs
}

/// Trích xuất tự động các mệnh đề cho biết dự án "đang vướng / chưa xong / chờ gì"
pub fn extract_blocker_clauses(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let cleaned = text.replace("**", "").replace('`', "");
    // Split into sentences / semicolon clauses
    for raw_clause in cleaned.split([';', '.', '\n']) {
        let c = raw_clause.trim().trim_start_matches(['-', '*', '—', '–', ' ']);
        if c.len() < 8 || c.len() > 180 || c.starts_with('#') {
            continue;
        }
        let lower = c.to_lowercase();
        if lower.starts_with("chi tiết:") {
            continue;
        }
        let is_blocker = lower.contains("chưa ")
            || lower.contains("chờ ")
            || lower.contains("vướng")
            || lower.contains("kẹt ")
            || lower.contains("lỗi ")
            || lower.contains("còn thiếu")
            || lower.contains("chốt chặn")
            || lower.contains("mất kết nối")
            || lower.contains("không chạy")
            || lower.contains("không thể")
            || lower.contains("cần sửa")
            || lower.contains("cần duyệt")
            || lower.contains("cần bổ sung")
            || lower.contains("blocked")
            || lower.contains("pending")
            || lower.contains("fixme")
            || lower.contains("tạm dừng");
        // Ignore negated "không lỗi", "0 lỗi", "không còn lỗi"
        let negated_ok = (lower.contains("không lỗi") || lower.contains("0 lỗi") || lower.contains("sạch lỗi"))
            && !lower.contains("chưa ")
            && !lower.contains("chờ ");
        if is_blocker && !negated_ok {
            let item = truncate_chars(c, 130);
            if !out.contains(&item) {
                out.push(item);
                if out.len() >= 3 {
                    break;
                }
            }
        }
    }
    out
}

/// Ghi thêm 1 dòng log chuẩn vào ~/brain/log/<YYYY-MM>.md
pub fn append_brain_log_entry(
    brain_dir: &Path,
    project_name: &str,
    brain_slug: Option<&str>,
    done: &str,
    blocker: &str,
    next_step: &str,
) -> Result<PathBuf, String> {
    let log_dir = brain_dir.join("log");
    fs::create_dir_all(&log_dir).map_err(|e| format!("Không tạo được thư mục ~/brain/log: {e}"))?;
    let month = Local::now().format("%Y-%m").to_string();
    let stamp = Local::now().format("%Y-%m-%d %H:%M").to_string();
    let log_path = log_dir.join(format!("{month}.md"));

    let mut parts = Vec::new();
    if !done.trim().is_empty() {
        parts.push(done.trim().to_string());
    }
    if !blocker.trim().is_empty() {
        parts.push(format!("Đang vướng: {}", blocker.trim()));
    }
    if !next_step.trim().is_empty() {
        parts.push(format!("Tiếp theo: {}", next_step.trim()));
    }
    if parts.is_empty() {
        return Err("Nội dung log không được để trống.".to_string());
    }
    let detail = brain_slug
        .map(|s| format!(" Chi tiết: projects/{s}.md"))
        .unwrap_or_default();
    let line = format!("- {stamp}: {project_name} — {}.{detail}\n", parts.join("; "));

    let mut existing = fs::read_to_string(&log_path).unwrap_or_default();
    if !existing.is_empty() && !existing.ends_with('\n') {
        existing.push('\n');
    }
    existing.push_str(&line);
    fs::write(&log_path, existing).map_err(|e| format!("Không ghi được ~/brain/log/{month}.md: {e}"))?;
    Ok(log_path)
}

fn is_generic_token(t: &str) -> bool {
    matches!(
        t,
        "project" | "projects" | "server" | "client" | "mobile" | "android" | "iphone" | "python"
            | "backup" | "viewer" | "export" | "import" | "script" | "system" | "analysis"
            | "phantich" | "quanly" | "website" | "desktop" | "report" | "admin"
    )
}

fn collect_md_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            collect_md_files(&p, depth + 1, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

fn extract_project_refs(line: &str) -> Vec<String> {
    let mut results = Vec::new();
    let needle = "Desktop/projects/";
    let mut rest = line;
    while let Some(idx) = rest.find(needle) {
        let after = &rest[idx + needle.len()..];
        let seg: String = after
            .chars()
            .take_while(|c| {
                !matches!(
                    c,
                    '/' | ' ' | '`' | ')' | ']' | '"' | '\'' | ',' | ';' | ':' | '*' | '\t'
                )
            })
            .collect();
        if !seg.is_empty() && !seg.starts_with('<') && !seg.starts_with('_') {
            results.push(seg);
        }
        rest = after;
    }
    results
}

fn parse_brain_note(slug: &str, path: &Path, content: &str) -> BrainNote {
    let mut title = slug.to_string();
    let mut summary = String::new();
    let mut mentioned_dir_counts: HashMap<String, usize> = HashMap::new();

    for line in content.lines() {
        for r in extract_project_refs(line) {
            *mentioned_dir_counts.entry(r.to_lowercase()).or_insert(0) += 1;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if title == slug && trimmed.starts_with("# ") {
            title = trimmed.trim_start_matches("# ").trim().to_string();
            continue;
        }
        if summary.is_empty() && !trimmed.starts_with('#') && !trimmed.starts_with("---") {
            let clean = trimmed
                .trim_start_matches("- ")
                .trim_start_matches("* ")
                .replace("**", "")
                .replace('`', "");
            if clean.len() >= 10 {
                summary = truncate_chars(&clean, 160);
            }
        }
    }

    let primary_mentioned_dir = mentioned_dir_counts
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(k, _)| k.clone());

    let tokens: HashSet<String> = normalize_tokens(slug).into_iter().collect();

    BrainNote {
        slug: slug.to_string(),
        path: path.to_path_buf(),
        title,
        summary,
        mentioned_dir_counts,
        primary_mentioned_dir,
        tokens,
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", collected.trim_end())
    } else {
        collected
    }
}

/// Xuất bảng chỉ mục chuẩn sang ~/brain/projects-index.md để cả người lẫn AI tra cứu 1 giây
pub fn export_projects_index_md(
    brain_dir: &Path,
    projects: &[crate::scanner::ProjectEntry],
) -> Result<PathBuf, String> {
    if !brain_dir.exists() {
        return Err(format!("Không tìm thấy thư mục brain: {}", brain_dir.display()));
    }
    let out_path = brain_dir.join("projects-index.md");
    let now = Local::now().format("%Y-%m-%d %H:%M").to_string();

    let active_count = projects.iter().filter(|p| p.status == "active" && !p.is_archived).count();
    let archived_count = projects.iter().filter(|p| p.is_archived).count();
    let loose_count = projects.iter().filter(|p| p.kind != "dir").count();
    let brain_linked = projects.iter().filter(|p| p.brain_slug.is_some()).count();

    let mut md = String::new();
    md.push_str("# Danh mục dự án — `~/Desktop/projects` (tự sinh bởi ProjHub)\n\n");
    md.push_str(&format!(
        "Cập nhật: **{}** · Tổng: **{}** mục (**{}** đang làm · **{}** có ghi chú brain · **{}** trong `_archive/` · **{}** tệp lẻ).\n\n",
        now,
        projects.len(),
        active_count,
        brain_linked,
        archived_count,
        loose_count
    ));
    md.push_str("> Tệp này được tạo tự động từ `ProjHub` (`projhub sync-brain`) để bạn và mọi công cụ AI tra cứu nhanh tên thư mục, vị trí, trạng thái và ghi chú liên kết.\n\n");

    let groups = [
        ("pinned", "Đã ghim / Ưu tiên"),
        ("work-ops", "Nghiệp vụ, Nội bộ & VPS"),
        ("products", "Sản phẩm & Ứng dụng"),
        ("research-re", "RE, OSINT, Bảo mật & CTF"),
        ("experiments", "Thử nghiệm & Nháp"),
        ("other", "Khác"),
        ("loose", "Tệp lẻ, Nén & Crash Log"),
    ];

    let mut listed = HashSet::new();

    for (key, heading) in groups {
        let items: Vec<&crate::scanner::ProjectEntry> = if key == "pinned" {
            projects.iter().filter(|p| p.pinned).collect()
        } else {
            projects
                .iter()
                .filter(|p| !listed.contains(&p.path) && p.category == key)
                .collect()
        };

        if items.is_empty() {
            continue;
        }

        md.push_str(&format!("## {} ({})\n\n", heading, items.len()));
        md.push_str("| Dự án | Trạng thái | Chưa đụng | Đã triển khai | Công nghệ / Git | Ghi chú | Brain |\n");
        md.push_str("|---|---|---|---|---|---|---|\n");
        for item in items {
            listed.insert(item.path.clone());
            let loc = if item.is_archived {
                format!("`{}` *(archive)*", item.name)
            } else {
                format!("`{}`", item.name)
            };
            let status_label = match item.status.as_str() {
                "active" => "Đang làm",
                "paused" => "Tạm dừng",
                "archive" => "Lưu trữ",
                _ => &item.status,
            };
            let age = if item.days_untouched == 0 {
                "Hôm nay".to_string()
            } else {
                format!("{} ngày", item.days_untouched)
            };
            let deployed_col = if !item.deploy_summary.is_empty() {
                item.deploy_summary.replace('|', "\\|")
            } else {
                "—".to_string()
            };
            let mut tech = item.tech_stack.join(", ");
            if item.is_git {
                let br = item.git_branch.as_deref().unwrap_or("git");
                let mut g = format!("git:{br}");
                if item.git_repo_count > 1 {
                    g.push_str(&format!(" ({} repos)", item.git_repo_count));
                }
                if item.git_dirty > 0 {
                    g.push_str(&format!(" *{}", item.git_dirty));
                }
                if item.git_ahead > 0 {
                    g.push_str(&format!(" +{}", item.git_ahead));
                }
                if tech.is_empty() {
                    tech = g;
                } else {
                    tech.push_str(&format!(" · {g}"));
                }
            }
            let summary = item
                .summary
                .replace('|', "\\|")
                .replace('\n', " ");
            let brain_col = item
                .brain_slug
                .as_ref()
                .map(|s| format!("[{s}.md](projects/{s}.md)"))
                .unwrap_or_else(|| "—".to_string());
            md.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                loc,
                status_label,
                age,
                deployed_col,
                if tech.is_empty() { "—" } else { &tech },
                if summary.is_empty() { "—" } else { &summary },
                brain_col
            ));
        }
        md.push('\n');
    }

    let tmp = out_path.with_extension("md.tmp");
    fs::write(&tmp, md).map_err(|e| format!("Lỗi ghi projects-index.md: {e}"))?;
    fs::rename(&tmp, &out_path).map_err(|e| format!("Lỗi lưu projects-index.md: {e}"))?;
    Ok(out_path)
}
