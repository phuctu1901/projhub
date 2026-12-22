use crate::config::fold_vi;
use crate::inventory::inventory;
use crate::scanner::ProjectEntry;
use crate::store::PersistedState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuiteMemberRef {
    pub name: String,
    pub path: String,
    pub status: String,
    pub category: String,
    pub days_untouched: i64,
    pub size_bytes: u64,
    pub git_branch: Option<String>,
    pub git_branch_count: usize,
    pub git_worktree_count: usize,
    pub git_dirty: u32,
    pub open_todos: usize,
    pub is_deployed: bool,
    pub deploy_summary: String,
    pub summary: String,
    pub suite_source: String, // "manual" | "card" | "auto"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuiteSummary {
    pub id: String,
    pub name: String,
    pub source: String, // "manual" | "auto"
    pub member_count: usize,
    pub repo_count: usize,
    pub branch_count: usize,
    pub worktree_count: usize,
    pub dirty_count: u32,
    pub deployed_count: usize,
    pub open_todo_count: usize,
    pub total_size_bytes: u64,
    pub freshest_days: i64,
    pub hosts: Vec<String>,
    pub members: Vec<SuiteMemberRef>,
}

/// Xác định Dự án lớn (Suite / Umbrella Program) cho từng dự án và tổng hợp rollup
pub fn resolve_and_build_suites(
    projects: &mut [ProjectEntry],
    state: &PersistedState,
) -> Vec<SuiteSummary> {
    // Pass 1: Detect shared brain_note counts & shared non-generic name prefix counts
    let mut brain_counts: HashMap<String, usize> = HashMap::new();
    let mut prefix_counts: HashMap<String, usize> = HashMap::new();
    let mut wt_root_counts: HashMap<String, Vec<usize>> = HashMap::new();

    for (idx, p) in projects.iter().enumerate() {
        if p.kind != "dir" {
            continue;
        }
        if let Some(slug) = &p.brain_slug {
            *brain_counts.entry(slug.clone()).or_insert(0) += 1;
        }
        if let Some(pref) = extract_meaningful_prefix(&p.name) {
            *prefix_counts.entry(pref).or_insert(0) += 1;
        }
        if let Some(deep) = &p.deep {
            for r in &deep.git_repos {
                if let Some(main_wt) = r.worktrees.iter().find(|w| w.is_main) {
                    wt_root_counts
                        .entry(main_wt.path.clone())
                        .or_default()
                        .push(idx);
                }
            }
        }
    }

    // Map any project index sharing a git main worktree with another folder
    let mut shared_wt_suite: HashMap<usize, String> = HashMap::new();
    for (main_path, idxs) in wt_root_counts {
        let uniq: HashSet<usize> = idxs.into_iter().collect();
        if uniq.len() >= 2 {
            let base = std::path::Path::new(&main_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Git Worktree")
                .to_string();
            for i in uniq {
                shared_wt_suite.insert(i, format!("{base} (Worktrees)"));
            }
        }
    }

    // Pass 2: Assign suite + suite_source to every project
    for (idx, p) in projects.iter_mut().enumerate() {
        if p.kind != "dir" {
            p.suite = None;
            p.suite_source = String::new();
            continue;
        }

        // Priority 1: Explicit user override in state.json
        if let Some(meta) = state.meta_by_name.get(&p.name) {
            if let Some(s) = &meta.suite {
                let t = s.trim();
                if t == "-" || t.eq_ignore_ascii_case("none") {
                    // Explicitly ungrouped by user
                    p.suite = None;
                    p.suite_source = "none".to_string();
                    continue;
                } else if !t.is_empty() {
                    p.suite = Some(t.to_string());
                    p.suite_source = "manual".to_string();
                    continue;
                }
            }
        }

        // Priority 2: Explicit `suite` field in `.projhub.json`
        if let Some(card) = &p.card {
            if let Some(s) = &card.suite {
                let t = s.trim();
                if !t.is_empty() {
                    p.suite = Some(t.to_string());
                    p.suite_source = "card".to_string();
                    continue;
                }
            }
        }

        // Priority 3: Shared git worktree repository
        if let Some(wt_suite) = shared_wt_suite.get(&idx) {
            p.suite = Some(wt_suite.clone());
            p.suite_source = "auto".to_string();
            continue;
        }

        // Priority 4: Known domain/ecosystem rules (matching real workspace programs)
        if let Some(eco) = detect_ecosystem_suite(p) {
            p.suite = Some(eco.to_string());
            p.suite_source = "auto".to_string();
            continue;
        }

        // Priority 5: Shared ~/brain/projects/<slug>.md across >=2 folders
        if let Some(slug) = &p.brain_slug {
            if brain_counts.get(slug).copied().unwrap_or(0) >= 2 {
                let label = p
                    .brain_title
                    .as_deref()
                    .and_then(|t| t.split(['—', '-', ':']).next())
                    .map(|s| s.trim())
                    .filter(|s| s.len() >= 3 && s.len() <= 42)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format_suite_name(slug));
                p.suite = Some(label);
                p.suite_source = "auto".to_string();
                continue;
            }
        }

        // Priority 6: Multi-repo umbrella folder itself (contains >= 2 nested git repos, e.g. a monorepo parent)
        if p.git_repo_count >= 2 {
            p.suite = Some(format!("{} (Đa repo)", p.name));
            p.suite_source = "auto".to_string();
            continue;
        }

        // Priority 7: Strong shared prefix across >= 2 projects (e.g. telegram-*, osint-*, phantich-*)
        if let Some(pref) = extract_meaningful_prefix(&p.name) {
            if prefix_counts.get(&pref).copied().unwrap_or(0) >= 2 {
                p.suite = Some(format_prefix_suite(&pref));
                p.suite_source = "auto".to_string();
                continue;
            }
        }

        p.suite = None;
        p.suite_source = String::new();
    }

    // Pass 3: Aggregate into SuiteSummary (keep suites with >= 2 members, OR manual/card suites, OR multi-repo umbrellas)
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, p) in projects.iter().enumerate() {
        if let Some(s) = &p.suite {
            groups.entry(s.clone()).or_default().push(idx);
        }
    }

    let mut suites: Vec<SuiteSummary> = Vec::new();
    for (suite_name, idxs) in groups {
        let has_manual = idxs
            .iter()
            .any(|&i| projects[i].suite_source == "manual" || projects[i].suite_source == "card");
        let is_multi_repo_umbrella = idxs.len() == 1 && projects[idxs[0]].git_repo_count >= 2;

        // Drop singleton auto-detected suites so we don't clutter with 1-item groups
        if idxs.len() < 2 && !has_manual && !is_multi_repo_umbrella {
            for &i in &idxs {
                projects[i].suite = None;
                projects[i].suite_source.clear();
            }
            continue;
        }

        let mut members: Vec<SuiteMemberRef> = Vec::new();
        let mut repo_count = 0usize;
        let mut branch_count = 0usize;
        let mut worktree_count = 0usize;
        let mut dirty_count = 0u32;
        let mut deployed_count = 0usize;
        let mut open_todo_count = 0usize;
        let mut total_size_bytes = 0u64;
        let mut freshest_days = i64::MAX;
        let mut host_set: HashSet<String> = HashSet::new();

        for &i in &idxs {
            let p = &projects[i];
            repo_count += p.git_repo_count;
            branch_count += p.git_branch_count;
            worktree_count += p.git_worktree_count;
            dirty_count = dirty_count.saturating_add(p.git_dirty);
            if p.is_deployed {
                deployed_count += 1;
            }
            open_todo_count += p.open_todo_count;
            total_size_bytes = total_size_bytes.saturating_add(p.size_bytes.unwrap_or(0));
            if p.days_untouched < freshest_days {
                freshest_days = p.days_untouched;
            }
            if let Some(deep) = &p.deep {
                for h in &deep.outbound_hosts {
                    host_set.insert(h.clone());
                }
            }
            members.push(SuiteMemberRef {
                name: p.name.clone(),
                path: p.path.clone(),
                status: p.status.clone(),
                category: p.category.clone(),
                days_untouched: p.days_untouched,
                size_bytes: p.size_bytes.unwrap_or(0),
                git_branch: p.git_branch.clone(),
                git_branch_count: p.git_branch_count,
                git_worktree_count: p.git_worktree_count,
                git_dirty: p.git_dirty,
                open_todos: p.open_todo_count,
                is_deployed: p.is_deployed,
                deploy_summary: p.deploy_summary.clone(),
                summary: p.summary.clone(),
                suite_source: p.suite_source.clone(),
            });
        }

        // Enrich member search_blob with suite name so searching the umbrella name finds all child projects!
        let folded_suite = fold_vi(&suite_name);
        for &i in &idxs {
            projects[i].search_blob.push(' ');
            projects[i].search_blob.push_str(&folded_suite);
        }

        members.sort_by(|a, b| {
            b.is_deployed
                .cmp(&a.is_deployed)
                .then_with(|| a.days_untouched.cmp(&b.days_untouched))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut hosts: Vec<String> = host_set.into_iter().collect();
        hosts.sort();

        suites.push(SuiteSummary {
            id: fold_vi(&suite_name).replace(' ', "-"),
            name: suite_name,
            source: if has_manual { "manual" } else { "auto" }.to_string(),
            member_count: members.len(),
            repo_count,
            branch_count,
            worktree_count,
            dirty_count,
            deployed_count,
            open_todo_count,
            total_size_bytes,
            freshest_days: if freshest_days == i64::MAX { 0 } else { freshest_days },
            hosts,
            members,
        });
    }

    // Sort suites: active/deployed + freshest first
    suites.sort_by(|a, b| {
        (b.deployed_count > 0)
            .cmp(&(a.deployed_count > 0))
            .then_with(|| a.freshest_days.cmp(&b.freshest_days))
            .then_with(|| b.member_count.cmp(&a.member_count))
    });

    suites
}

/// Gom theo quy tắc trong kho dữ liệu riêng; quy tắc khớp đầu tiên thắng.
fn detect_ecosystem_suite(p: &ProjectEntry) -> Option<&'static str> {
    let n = p.name.to_lowercase();
    let bn = p.brain_slug.as_deref().unwrap_or("").to_lowercase();

    inventory()
        .suite_rules
        .iter()
        .find(|rule| rule.matches(&n, &bn))
        .map(|rule| rule.suite.as_str())
}

fn extract_meaningful_prefix(name: &str) -> Option<String> {
    let lower = name.to_lowercase().replace('_', "-");
    let first = lower.split('-').next()?;
    if first.len() < 4 {
        return None;
    }
    let generic = [
        "test", "demo", "temp", "tool", "tools", "check", "auto", "open", "mini", "fast", "super",
        "simple", "my", "new", "old", "app", "web", "bot", "api", "data",
    ];
    if generic.contains(&first) {
        return None;
    }
    Some(first.to_string())
}

fn format_prefix_suite(pref: &str) -> String {
    match pref {
        "phantich" => "Nhóm Phân tích & Reverse".to_string(),
        "bypass" => "Nhóm Bypass & PoC".to_string(),
        "dump" => "Nhóm Dump & Trích xuất".to_string(),
        "slide" => "Nhóm Slide & Trình bày".to_string(),
        "trace" => "Nhóm Truy vết (Trace)".to_string(),
        other => format!("Nhóm {}", format_suite_name(other)),
    }
}

fn format_suite_name(raw: &str) -> String {
    raw.split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), ch.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
