use crate::actions;
use crate::brain::{append_brain_log_entry, export_projects_index_md, BrainIndex};
use crate::card::{load_project_card, save_project_card, synthesize_card_from_project, ProjectCard};
use crate::config::AppConfig;
use crate::hub::{
    append_hub_decision, init_and_link_mega_hub, inspect_mega_hub, inspect_sub_repo_detail,
    post_bus_message, sync_hub_markdown, sync_hub_to_remote, update_bus_message_status,
};
use crate::infra::{
    build_infra_hub, generate_ed25519_key, probe_dns_parallel, resolve_mdns_and_update_ssh,
    save_ssh_host_entry, test_ssh_connection, DnsProbeResult,
};
use crate::inventory::{inventory, RemoteSyncTarget};
use crate::live::{
    git_checkout_branch_safe, git_fetch_prune, probe_urls_parallel, probe_vps_telemetry_parallel,
    scan_active_ai_agents, scan_local_running_servers, search_code_parallel, stop_local_project_pid,
    HealthResult, VpsTelemetry,
};
use crate::notes::{append_quick_note, scan_project_notes, toggle_todo_line};
use crate::scanner::{
    hydrate_projects_from_cache, load_project_preview, run_deep_index, scan_all_projects,
    ProjectEntry,
};
use crate::store::{DeepIndexCache, PersistedState};
use crate::suites::{resolve_and_build_suites, SuiteSummary};
use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const APP_CSS: &str = include_str!("../ui/app.css");
const APP_JS: &str = include_str!("../ui/app.js");

pub struct SharedState {
    pub cfg: AppConfig,
    pub state: PersistedState,
    pub deep_cache: DeepIndexCache,
    pub brain: BrainIndex,
    pub projects: Vec<ProjectEntry>,
    pub suites: Vec<SuiteSummary>,
    pub deep_indexing: bool,
    pub health_map: HashMap<String, HealthResult>,
    pub dns_map: HashMap<String, DnsProbeResult>,
    pub vps_telemetry: Vec<VpsTelemetry>,
    pub revision: u64,
    pub last_auto_sync: i64,
    pub last_sync_hint: String,
}

#[derive(Serialize)]
struct StatsPayload {
    total: usize,
    dirs: usize,
    active: usize,
    pinned: usize,
    brain_linked: usize,
    git_projects: usize,
    git_repos_total: usize,
    git_dirty: usize,
    git_ahead: usize,
    multi_branch_count: usize,
    worktree_projects_count: usize,
    suites_count: usize,
    notes_projects_count: usize,
    open_todos_total: usize,
    blocked_projects_count: usize,
    archived: usize,
    loose: usize,
    indexed_count: usize,
    cards_count: usize,
    deployed_count: usize,
    live_deployed_count: usize,
    total_size_bytes: u64,
    reclaimable_bytes: u64,
    databases_total: usize,
    hosts_total: usize,
}

#[derive(Serialize)]
struct FreshnessStats {
    hot: usize,     // <= 7d
    recent: usize,  // 8..30d
    cooling: usize, // 31..90d
    frozen: usize,  // 91..180d
    dormant: usize, // > 180d
}

#[derive(Serialize)]
struct NameCount {
    name: String,
    count: usize,
    size_bytes: u64,
}

#[derive(Serialize)]
struct InfraProjectRef {
    name: String,
    path: String,
    days_untouched: i64,
    is_archived: bool,
    ports: Vec<u16>,
}

#[derive(Serialize)]
struct InfraGroup {
    name: String,
    kind: String, // "host" | "service" | "domain"
    projects: Vec<InfraProjectRef>,
}

#[derive(Serialize)]
struct DiskItem {
    name: String,
    path: String,
    category: String,
    size_bytes: u64,
    reclaimable_bytes: u64,
    days_untouched: i64,
    is_archived: bool,
}

#[derive(Serialize)]
struct GitWatchItem {
    project_name: String,
    project_path: String,
    repo_rel: String,
    branch: String,
    branch_count: usize,
    worktree_count: usize,
    dirty_count: u32,
    ahead: u32,
    behind: u32,
    web_url: Option<String>,
    last_commit_msg: Option<String>,
    days_untouched: i64,
}

#[derive(Serialize)]
struct StaleCandidate {
    name: String,
    path: String,
    category: String,
    kind: String,
    days_untouched: i64,
    size_bytes: u64,
    reclaimable_bytes: u64,
    brain_ref_count: usize,
}

#[derive(Serialize)]
struct DeployedWatchItem {
    project_name: String,
    project_path: String,
    title: String,
    env: String,
    target: String,
    service: String,
    url: Option<String>,
    status: String,
    days_untouched: i64,
}

#[derive(Serialize)]
struct CleanupCacheItem {
    project_name: String,
    project_path: String,
    sub_path: String,
    rel_path: String,
    kind: String,
    size_bytes: u64,
    days_untouched: i64,
}

#[derive(Serialize)]
struct GlobalTodoItem {
    project_name: String,
    project_path: String,
    suite: Option<String>,
    file_rel: String,
    file_abs: String,
    line_no: usize,
    text: String,
    days_untouched: i64,
}

#[derive(Serialize)]
struct RecentSessionItem {
    project_name: String,
    project_path: String,
    date: String,
    source: String,
    summary: String,
    blockers: Vec<String>,
    days_untouched: i64,
}

#[derive(Serialize)]
struct DashboardPayload {
    freshness: FreshnessStats,
    tech_counts: Vec<NameCount>,
    category_counts: Vec<NameCount>,
    infra_hosts: Vec<InfraGroup>,
    infra_services: Vec<InfraGroup>,
    top_disk: Vec<DiskItem>,
    git_attention: Vec<GitWatchItem>,
    stale_candidates: Vec<StaleCandidate>,
    deployments: Vec<DeployedWatchItem>,
    cleanup_caches: Vec<CleanupCacheItem>,
    health_map: HashMap<String, HealthResult>,
    vps_telemetry: Vec<VpsTelemetry>,
    suites: Vec<SuiteSummary>,
    open_todos: Vec<GlobalTodoItem>,
    recent_sessions: Vec<RecentSessionItem>,
}

#[derive(Serialize)]
struct ProjectsPayload<'a> {
    root: String,
    brain_dir: String,
    deep_indexing: bool,
    revision: u64,
    last_auto_sync: i64,
    last_sync_hint: String,
    focus_suite: Option<String>,
    remote_sync_targets: &'a [RemoteSyncTarget],
    stats: StatsPayload,
    dashboard: DashboardPayload,
    projects: &'a [ProjectEntry],
}

#[derive(Deserialize)]
struct MetaUpdateReq {
    path: String,
    pinned: Option<bool>,
    status: Option<String>,
    category: Option<String>,
    suite: Option<String>,
    tags: Option<Vec<String>>,
    note: Option<String>,
}

#[derive(Deserialize)]
struct OpenReq {
    path: String,
    target: String,
}

#[derive(Deserialize)]
struct UrlReq {
    url: String,
}

#[derive(Deserialize)]
struct ArchiveReq {
    path: String,
    category: Option<String>,
}

#[derive(Deserialize)]
struct PathReq {
    path: String,
}

#[derive(Deserialize)]
struct TrashCacheReq {
    project_path: String,
    sub_path: String,
}

#[derive(Deserialize)]
struct ScratchReq {
    name: String,
    open_with: Option<String>,
}

#[derive(Deserialize)]
struct RunCmdReq {
    path: String,
    command: String,
}

#[derive(Deserialize)]
struct CardGenReq {
    path: Option<String>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
struct CardSaveReq {
    path: String,
    card: ProjectCard,
}

#[derive(Deserialize)]
struct StopPidReq {
    pid: u32,
}

#[derive(Deserialize)]
struct BatchTrashCacheReq {
    items: Vec<TrashCacheReq>,
}

#[derive(Deserialize)]
struct BatchPathsReq {
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct NoteAppendReq {
    path: String,
    file: Option<String>,
    text: String,
    #[serde(default)]
    as_todo: bool,
    #[serde(default)]
    git_exclude: bool,
}

#[derive(Deserialize)]
struct NoteSaveReq {
    path: String,
    file: String,
    content: String,
}

#[derive(Deserialize)]
struct ToggleTodoReq {
    path: String,
    file: String,
    line_no: usize,
}

#[derive(Deserialize)]
struct SuiteAssignReq {
    paths: Vec<String>,
    suite: String,
}

#[derive(Deserialize)]
struct CodeSearchReq {
    query: String,
}

#[derive(Deserialize)]
struct OpenFileReq {
    file: String,
    #[serde(default)]
    line: usize,
}

#[derive(Deserialize)]
struct OpenSshReq {
    target: String,
}

#[derive(Deserialize)]
struct GitCheckoutReq {
    project_path: String,
    repo_path: String,
    branch: String,
}

#[derive(Deserialize)]
struct GitFetchReq {
    project_path: String,
    repo_path: String,
}

#[derive(Deserialize)]
struct SessionLogReq {
    path: String,
    done: String,
    #[serde(default)]
    blocker: String,
    #[serde(default)]
    next_step: String,
    #[serde(default)]
    also_brain_log: bool,
    #[serde(default = "default_true")]
    git_exclude: bool,
}

#[derive(Deserialize)]
struct SshTestReq {
    target: String,
}

#[derive(Deserialize)]
struct SshHostSaveReq {
    host: String,
    hostname: String,
    #[serde(default)]
    user: String,
    #[serde(default = "default_ssh_port")]
    port: u16,
    #[serde(default)]
    identity_file: String,
    #[serde(default)]
    proxy_jump: String,
}

fn default_ssh_port() -> u16 {
    22
}

#[derive(Deserialize)]
struct SshKeygenReq {
    name: String,
    #[serde(default)]
    comment: String,
}

#[derive(Deserialize)]
struct HubInitReq {
    path: String,
    #[serde(default)]
    suite: Option<String>,
}

#[derive(Deserialize)]
struct BusPostReq {
    path: String,
    #[serde(default)]
    from_agent: String,
    #[serde(default)]
    from_repo: String,
    #[serde(default)]
    to_repo: String,
    #[serde(default)]
    kind: String,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize)]
struct BusAckReq {
    path: String,
    id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    by: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
struct HubDecisionReq {
    path: String,
    title: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    author: String,
}

#[derive(Deserialize)]
struct FocusSuiteReq {
    suite: String,
}

#[derive(Deserialize)]
struct ResolveMdnsReq {
    alias: String,
    mdns_host: String,
}

#[derive(Deserialize)]
struct HubSyncRemoteReq {
    path: String,
    ssh_target: String,
    #[serde(default)]
    remote_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

pub fn start_local_server(cfg: AppConfig) -> Result<(String, String), String> {
    let token: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();

    let state = PersistedState::load(&cfg.state_file);
    let deep_cache = DeepIndexCache::load(&cfg.deep_cache_file);
    let brain = BrainIndex::load(&cfg.brain_dir);
    let mut projects = scan_all_projects(&cfg, &state, &brain);
    hydrate_projects_from_cache(&mut projects, &deep_cache);
    let suites = resolve_and_build_suites(&mut projects, &state);

    let shared = Arc::new(Mutex::new(SharedState {
        cfg,
        state,
        deep_cache,
        brain,
        projects,
        suites,
        deep_indexing: false,
        health_map: HashMap::new(),
        dns_map: HashMap::new(),
        vps_telemetry: Vec::new(),
        revision: 1,
        last_auto_sync: Utc::now().timestamp(),
        last_sync_hint: "Khởi động".to_string(),
    }));

    // Incremental background deep index on launch (skips unchanged cached projects!)
    spawn_deep_worker(Arc::clone(&shared), false);
    // Lightweight live file watcher (detects NOTES.md / TODO.md / .projhub.json / .git/HEAD changes every 2.5s)
    spawn_live_watcher(Arc::clone(&shared));

    let server = Server::http("127.0.0.1:0")
        .map_err(|e| format!("Không thể khởi chạy local API server: {e}"))?;
    let addr = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| "Không lấy được địa chỉ local server".to_string())?;
    let url = format!("http://127.0.0.1:{}", addr.port());

    let token_clone = token.clone();
    thread::spawn(move || {
        for req in server.incoming_requests() {
            let shared_req = Arc::clone(&shared);
            let tok = token_clone.clone();
            thread::spawn(move || {
                handle_request(req, &shared_req, &tok);
            });
        }
    });

    Ok((url, token))
}

fn rebuild_suites_and_bump(guard: &mut SharedState, hint: &str) {
    let state_snap = guard.state.clone();
    guard.suites = resolve_and_build_suites(&mut guard.projects, &state_snap);
    guard.revision = guard.revision.saturating_add(1);
    guard.last_auto_sync = Utc::now().timestamp();
    if !hint.is_empty() {
        guard.last_sync_hint = hint.to_string();
    }
}

fn rescan_projects_in_place(guard: &mut SharedState, reload_brain: bool, hint: &str) {
    if reload_brain {
        guard.brain = BrainIndex::load(&guard.cfg.brain_dir);
    }
    let mut fresh = scan_all_projects(&guard.cfg, &guard.state, &guard.brain);
    hydrate_projects_from_cache(&mut fresh, &guard.deep_cache);
    guard.projects = fresh;
    rebuild_suites_and_bump(guard, hint);
}

fn spawn_deep_worker(shared: Arc<Mutex<SharedState>>, force_all: bool) {
    let (cfg, mut projects_snap, mut cache_snap) = {
        let mut guard = shared.lock().unwrap();
        if guard.deep_indexing {
            return;
        }
        guard.deep_indexing = true;
        (
            guard.cfg.clone(),
            guard.projects.clone(),
            guard.deep_cache.clone(),
        )
    };

    thread::spawn(move || {
        let _updated = run_deep_index(&cfg, &mut projects_snap, &mut cache_snap, force_all);
        let mut guard = shared.lock().unwrap();
        // Merge freshly analyzed deep results back into live projects (preserving any user meta edits made during scan)
        for p in guard.projects.iter_mut() {
            if let Some(d) = cache_snap.by_path.get(&p.path) {
                crate::scanner::apply_deep_analysis(p, d.clone());
            }
        }
        crate::analyzer::build_cross_project_relations(&mut guard.projects);
        guard.deep_cache = cache_snap;
        guard.deep_indexing = false;
        rebuild_suites_and_bump(&mut guard, "Hoàn tất Deep Index");
    });
}

fn file_mtime_u64(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs().wrapping_mul(1000).wrapping_add(d.subsec_millis() as u64))
        .unwrap_or(0)
}

fn compute_watch_fingerprint(cfg: &AppConfig, tracked_paths: &[(String, Vec<String>)]) -> (u64, Option<String>) {
    let mut h: u64 = 14695981039346656037;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(1099511628211);
    };
    let root_mt = file_mtime_u64(&cfg.projects_root);
    mix(&mut h, root_mt);
    mix(&mut h, file_mtime_u64(&cfg.brain_dir.join("projects")));
    let brain_log_dir = cfg.brain_dir.join("log");
    mix(&mut h, file_mtime_u64(&brain_log_dir));
    if let Ok(rd) = fs::read_dir(&brain_log_dir) {
        for e in rd.flatten() {
            mix(&mut h, file_mtime_u64(&e.path()));
        }
    }

    let mut newest_ts = 0u64;
    let mut newest_name: Option<String> = None;

    for (proj_path, note_files) in tracked_paths {
        let p = Path::new(proj_path);
        let pname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let mut max_local = 0u64;
        for rel in [
            "",
            ".projhub.json",
            ".projhub-hub/BUS.jsonl",
            ".projhub-hub/DECISIONS.md",
            ".projhub-hub/HUB.md",
            ".git/HEAD",
            ".git/refs/heads",
            "NOTES.md",
            "notes.md",
            "TODO.md",
            "todo.md",
            "PLAN.md",
            "HANDOFF.md",
            "SCRATCH.md",
            "WORKLOG.md",
        ] {
            let mt = if rel.is_empty() {
                file_mtime_u64(p)
            } else {
                file_mtime_u64(&p.join(rel))
            };
            if mt > 0 {
                mix(&mut h, mt);
                if mt > max_local {
                    max_local = mt;
                }
            }
        }
        for nf in note_files {
            let mt = file_mtime_u64(Path::new(nf));
            if mt > 0 {
                mix(&mut h, mt);
                if mt > max_local {
                    max_local = mt;
                }
            }
        }
        if max_local > newest_ts {
            newest_ts = max_local;
            newest_name = Some(pname.to_string());
        }
    }
    (h, newest_name)
}

/// Theo dõi thay đổi nhẹ (stat mtime mỗi 2.5s, <2ms/lượt) để tự đọc ngay NOTES.md, TODO.md, .projhub.json, đổi nhánh Git
fn spawn_live_watcher(shared: Arc<Mutex<SharedState>>) {
    thread::spawn(move || {
        let mut last_fp: Option<u64> = None;
        loop {
            thread::sleep(Duration::from_millis(2500));
            let (cfg, tracked, busy) = {
                let guard = shared.lock().unwrap();
                let list: Vec<(String, Vec<String>)> = guard
                    .projects
                    .iter()
                    .filter(|p| p.kind == "dir" && !p.is_archived)
                    .map(|p| {
                        let nfs = p
                            .notes
                            .files
                            .iter()
                            .map(|f| f.abs_path.clone())
                            .collect();
                        (p.path.clone(), nfs)
                    })
                    .collect();
                (guard.cfg.clone(), list, guard.deep_indexing)
            };
            if busy {
                continue;
            }
            let (fp, newest_hint) = compute_watch_fingerprint(&cfg, &tracked);
            match last_fp {
                None => {
                    last_fp = Some(fp);
                }
                Some(prev) if prev != fp => {
                    last_fp = Some(fp);
                    let hint = match newest_hint {
                        Some(n) if !n.is_empty() => format!("Tự đồng bộ: {n}"),
                        _ => "Tự đồng bộ thay đổi tệp".to_string(),
                    };
                    let mut guard = shared.lock().unwrap();
                    rescan_projects_in_place(&mut guard, true, &hint);
                }
                _ => {}
            }
        }
    });
}

fn handle_request(mut req: Request, shared: &Arc<Mutex<SharedState>>, expected_token: &str) {
    let raw_url = req.url().to_string();
    let (path, query) = match raw_url.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (raw_url.as_str(), None),
    };
    let method = req.method().clone();

    if method == Method::Get && (path == "/" || path == "/index.html") {
        let html = INDEX_HTML.replace("%%PROJHUB_TOKEN_VALUE%%", expected_token);
        let _ = req.respond(text_response(html, "text/html; charset=utf-8", 200));
        return;
    }
    if method == Method::Get && path == "/app.css" {
        let _ = req.respond(text_response(APP_CSS.to_string(), "text/css; charset=utf-8", 200));
        return;
    }
    if method == Method::Get && path == "/app.js" {
        let _ = req.respond(text_response(
            APP_JS.to_string(),
            "application/javascript; charset=utf-8",
            200,
        ));
        return;
    }

    if path.starts_with("/api/") {
        let header_ok = req.headers().iter().any(|h| {
            h.field.equiv("X-ProjHub-Token") && h.value.as_str() == expected_token
        });
        if !header_ok {
            let _ = req.respond(json_err(401, "Unauthorized"));
            return;
        }
    }

    match (method, path) {
        (Method::Get, "/api/revision") => {
            let guard = shared.lock().unwrap();
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "revision": guard.revision,
                "deep_indexing": guard.deep_indexing,
                "last_auto_sync": guard.last_auto_sync,
                "last_sync_hint": guard.last_sync_hint
            })));
        }
        (Method::Get, "/api/projects") => {
            let guard = shared.lock().unwrap();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&payload));
        }
        (Method::Post, "/api/rescan") => {
            {
                let mut guard = shared.lock().unwrap();
                rescan_projects_in_place(&mut guard, true, "Quét nhanh thủ công");
            }
            spawn_deep_worker(Arc::clone(shared), false);
            let guard = shared.lock().unwrap();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&payload));
        }
        (Method::Post, "/api/deep-reindex") => {
            {
                let mut guard = shared.lock().unwrap();
                rescan_projects_in_place(&mut guard, true, "Đang Deep Index lại toàn bộ");
            }
            spawn_deep_worker(Arc::clone(shared), true);
            let guard = shared.lock().unwrap();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&payload));
        }
        (Method::Get, "/api/preview") => {
            let Some(target_path) = query.and_then(|q| parse_query_param(q, "path")) else {
                let _ = req.respond(json_err(400, "Thiếu tham số path"));
                return;
            };
            let entry = {
                let guard = shared.lock().unwrap();
                guard.projects.iter().find(|p| p.path == target_path).cloned()
            };
            let Some(entry) = entry else {
                let _ = req.respond(json_err(404, "Không tìm thấy dự án"));
                return;
            };
            let preview = load_project_preview(&entry);
            let _ = req.respond(json_ok(&preview));
        }
        (Method::Post, "/api/meta") => {
            let body: MetaUpdateReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let Some(idx) = guard.projects.iter().position(|p| p.path == body.path) else {
                let _ = req.respond(json_err(404, "Không tìm thấy dự án"));
                return;
            };
            let proj_name = guard.projects[idx].name.clone();
            {
                let meta = guard.state.meta_by_name.entry(proj_name).or_default();
                if let Some(pin) = body.pinned {
                    meta.pinned = pin;
                }
                if let Some(st) = body.status {
                    meta.status = if st.trim().is_empty() { None } else { Some(st) };
                }
                if let Some(cat) = body.category {
                    meta.category = if cat.trim().is_empty() { None } else { Some(cat) };
                }
                if let Some(suite) = body.suite {
                    meta.suite = if suite.trim().is_empty() {
                        None
                    } else {
                        Some(suite.trim().to_string())
                    };
                }
                if let Some(tags) = body.tags {
                    meta.tags = tags
                        .into_iter()
                        .map(|t| t.trim().trim_start_matches('#').to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                }
                if let Some(note) = body.note {
                    meta.note = if note.trim().is_empty() {
                        None
                    } else {
                        Some(note.trim().to_string())
                    };
                }
            }
            if let Err(e) = guard.state.save(&guard.cfg.state_file) {
                let _ = req.respond(json_err(500, &e));
                return;
            }
            rescan_projects_in_place(&mut guard, false, "Cập nhật thông tin dự án");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&payload));
        }
        (Method::Post, "/api/open") => {
            let body: OpenReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let (proj_name, brain_path) = {
                let guard = shared.lock().unwrap();
                let found = guard.projects.iter().find(|p| p.path == body.path);
                (
                    found.map(|p| p.name.clone()),
                    found.and_then(|p| p.brain_path.clone()),
                )
            };
            match actions::open_project_with(Path::new(&body.path), &body.target, brain_path.as_deref()) {
                Ok(msg) => {
                    if let Some(name) = proj_name {
                        let mut guard = shared.lock().unwrap();
                        guard.state.record_open(&name);
                        let last_opened = guard
                            .state
                            .meta_by_name
                            .get(&name)
                            .and_then(|m| m.last_opened);
                        if let Some(p) = guard.projects.iter_mut().find(|x| x.path == body.path) {
                            p.open_count = p.open_count.saturating_add(1);
                            p.last_opened = last_opened;
                        }
                        let _ = guard.state.save(&guard.cfg.state_file);
                    }
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/open-url") => {
            let body: UrlReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match actions::open_web_url(&body.url) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/run-cmd") => {
            let body: RunCmdReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match actions::run_shell_in_project_terminal(&cfg, Path::new(&body.path), &body.command) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/card/generate") => {
            let body: CardGenReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let mut created = 0usize;
            if body.all {
                for p in &guard.projects {
                    if p.kind != "dir" {
                        continue;
                    }
                    if p.has_card && !body.force {
                        continue;
                    }
                    let card = synthesize_card_from_project(p);
                    if save_project_card(Path::new(&p.path), &card, true).is_ok() {
                        created += 1;
                    }
                }
            } else if let Some(target) = body.path.as_deref() {
                if let Some(p) = guard.projects.iter().find(|x| x.path == target).cloned() {
                    let card = synthesize_card_from_project(&p);
                    if let Err(e) = save_project_card(Path::new(&p.path), &card, true) {
                        let _ = req.respond(json_err(400, &e));
                        return;
                    }
                    created = 1;
                } else {
                    let _ = req.respond(json_err(404, "Không tìm thấy dự án"));
                    return;
                }
            }
            rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "created": created,
                "data": payload
            })));
        }
        (Method::Post, "/api/card/save") => {
            let body: CardSaveReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            if !guard.cfg.is_within_projects_root(Path::new(&body.path)) {
                let _ = req.respond(json_err(400, "Đường dẫn nằm ngoài thư mục projects."));
                return;
            }
            if let Err(e) = save_project_card(Path::new(&body.path), &body.card, true) {
                let _ = req.respond(json_err(400, &e));
                return;
            }
            rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "data": payload
            })));
        }
        (Method::Post, "/api/health-check") => {
            let urls: Vec<String> = {
                let guard = shared.lock().unwrap();
                let mut list = Vec::new();
                for p in &guard.projects {
                    if let Some(c) = &p.card {
                        for dep in &c.deployments {
                            if let Some(u) = &dep.url {
                                list.push(u.clone());
                            }
                        }
                    }
                }
                list
            };
            let results = probe_urls_parallel(urls);
            let mut guard = shared.lock().unwrap();
            guard.health_map = results.clone();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "checked": results.len(),
                "up": results.values().filter(|r| r.ok).count(),
                "down": results.values().filter(|r| !r.ok).count(),
                "data": payload
            })));
        }
        (Method::Get, "/api/running") => {
            let (cfg, projects_snap) = {
                let guard = shared.lock().unwrap();
                (guard.cfg.clone(), guard.projects.clone())
            };
            let running = scan_local_running_servers(&cfg, &projects_snap);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "running": running
            })));
        }
        (Method::Get, "/api/agents") => {
            let (cfg, projects_snap) = {
                let guard = shared.lock().unwrap();
                (guard.cfg.clone(), guard.projects.clone())
            };
            let agents = scan_active_ai_agents(&cfg, &projects_snap);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "agents": agents
            })));
        }
        (Method::Post, "/api/focus") => {
            let body: FocusSuiteReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let val = body.suite.trim();
            guard.state.focus_suite = if val.is_empty() {
                None
            } else {
                Some(val.to_string())
            };
            if let Err(e) = guard.state.save(&guard.cfg.state_file) {
                let _ = req.respond(json_err(500, &e));
                return;
            }
            guard.revision = guard.revision.saturating_add(1);
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "focus_suite": guard.state.focus_suite,
                "data": payload
            })));
        }
        (Method::Post, "/api/ssh/resolve-mdns") => {
            let body: ResolveMdnsReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match resolve_mdns_and_update_ssh(&body.alias, &body.mdns_host) {
                Ok((ip, msg)) => {
                    let guard = shared.lock().unwrap();
                    let hub = build_infra_hub(
                        &guard.projects,
                        &guard.health_map,
                        &guard.dns_map,
                        &guard.vps_telemetry,
                    );
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "ip": ip,
                        "message": msg,
                        "infra": hub
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/hub/sync-remote") => {
            let body: HubSyncRemoteReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match sync_hub_to_remote(dir, &body.ssh_target, body.remote_dir.as_deref()) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": msg
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/stop-pid") => {
            let body: StopPidReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match stop_local_project_pid(&cfg, body.pid) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/batch-trash-cache") => {
            let body: BatchTrashCacheReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let mut done = 0usize;
            let mut errors = Vec::new();
            let mut touched_projects = Vec::new();
            for item in body.items {
                match actions::trash_reclaimable_subpath(&cfg, Path::new(&item.sub_path)) {
                    Ok(()) => {
                        done += 1;
                        touched_projects.push(item.project_path);
                    }
                    Err(e) => errors.push(e),
                }
            }
            {
                let mut guard = shared.lock().unwrap();
                for pp in touched_projects {
                    guard.deep_cache.by_path.remove(&pp);
                }
                let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                let mut fresh = scan_all_projects(&guard.cfg, &guard.state, &guard.brain);
                hydrate_projects_from_cache(&mut fresh, &guard.deep_cache);
                guard.projects = fresh;
            }
            spawn_deep_worker(Arc::clone(shared), false);
            let guard = shared.lock().unwrap();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "cleaned": done,
                "errors": errors,
                "data": payload
            })));
        }
        (Method::Post, "/api/batch-archive") => {
            let body: BatchPathsReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let cfg = guard.cfg.clone();
            let mut moved = 0usize;
            let mut errors = Vec::new();
            for p_str in body.paths {
                let cat = guard
                    .projects
                    .iter()
                    .find(|x| x.path == p_str)
                    .map(|x| x.category.clone())
                    .unwrap_or_else(|| "other".to_string());
                match actions::archive_project(&cfg, &mut guard.state, Path::new(&p_str), &cat) {
                    Ok(dest) => {
                        moved += 1;
                        let dest_str = dest.to_string_lossy().to_string();
                        if let Some(d) = guard.deep_cache.by_path.remove(&p_str) {
                            guard.deep_cache.by_path.insert(dest_str, d);
                        }
                    }
                    Err(e) => errors.push(e),
                }
            }
            let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
            rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "moved": moved,
                "errors": errors,
                "data": payload
            })));
        }
        (Method::Post, "/api/batch-trash") => {
            let body: BatchPathsReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let cfg = guard.cfg.clone();
            let mut trashed = 0usize;
            let mut errors = Vec::new();
            for p_str in body.paths {
                match actions::move_to_trash(&cfg, &mut guard.state, Path::new(&p_str)) {
                    Ok(()) => {
                        trashed += 1;
                        guard.deep_cache.by_path.remove(&p_str);
                    }
                    Err(e) => errors.push(e),
                }
            }
            let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
            rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "trashed": trashed,
                "errors": errors,
                "data": payload
            })));
        }
        (Method::Post, "/api/archive") => {
            let body: ArchiveReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let cat = body.category.unwrap_or_else(|| {
                guard
                    .projects
                    .iter()
                    .find(|p| p.path == body.path)
                    .map(|p| p.category.clone())
                    .unwrap_or_else(|| "other".to_string())
            });
            let cfg = guard.cfg.clone();
            match actions::archive_project(&cfg, &mut guard.state, Path::new(&body.path), &cat) {
                Ok(dest) => {
                    let dest_str = dest.to_string_lossy().to_string();
                    if let Some(d) = guard.deep_cache.by_path.remove(&body.path) {
                        guard.deep_cache.by_path.insert(dest_str.clone(), d);
                        let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                    }
                    rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "new_path": dest_str,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/restore") => {
            let body: PathReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let cfg = guard.cfg.clone();
            match actions::restore_project(&cfg, &mut guard.state, Path::new(&body.path)) {
                Ok(dest) => {
                    let dest_str = dest.to_string_lossy().to_string();
                    if let Some(d) = guard.deep_cache.by_path.remove(&body.path) {
                        guard.deep_cache.by_path.insert(dest_str.clone(), d);
                        let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                    }
                    rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "new_path": dest_str,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/trash") => {
            let body: PathReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let cfg = guard.cfg.clone();
            match actions::move_to_trash(&cfg, &mut guard.state, Path::new(&body.path)) {
                Ok(()) => {
                    guard.deep_cache.by_path.remove(&body.path);
                    let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                    rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/trash-cache") => {
            let body: TrashCacheReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match actions::trash_reclaimable_subpath(&cfg, Path::new(&body.sub_path)) {
                Ok(()) => {
                    {
                        let mut guard = shared.lock().unwrap();
                        guard.deep_cache.by_path.remove(&body.project_path);
                        let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                        let mut fresh = scan_all_projects(&guard.cfg, &guard.state, &guard.brain);
                        hydrate_projects_from_cache(&mut fresh, &guard.deep_cache);
                        guard.projects = fresh;
                    }
                    spawn_deep_worker(Arc::clone(shared), false);
                    let guard = shared.lock().unwrap();
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/scratch") => {
            let body: ScratchReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            match actions::create_scratch_folder(&guard.cfg, &body.name) {
                Ok(created) => {
                    if let Some(tool) = body.open_with.as_deref() {
                        if !tool.is_empty() {
                            let _ = actions::open_project_with(&created, tool, None);
                        }
                    }
                    rescan_projects_in_place(&mut guard, false, "Đồng bộ lại danh sách");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "new_path": created.to_string_lossy(),
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/sync-brain") => {
            let guard = shared.lock().unwrap();
            match export_projects_index_md(&guard.cfg.brain_dir, &guard.projects) {
                Ok(out_path) => {
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "path": out_path.to_string_lossy(),
                        "count": guard.projects.len()
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(500, &e));
                }
            }
        }
        (Method::Get, "/api/notes/read") => {
            let Some(proj_path) = query.and_then(|q| parse_query_param(q, "path")) else {
                let _ = req.respond(json_err(400, "Thiếu tham số path"));
                return;
            };
            let rel_file = query
                .and_then(|q| parse_query_param(q, "file"))
                .unwrap_or_else(|| "NOTES.md".to_string());
            if rel_file.contains("..") || rel_file.starts_with('/') {
                let _ = req.respond(json_err(400, "Đường dẫn file ghi chú không hợp lệ"));
                return;
            }
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&proj_path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Dự án nằm ngoài thư mục projects."));
                return;
            }
            let target = dir.join(&rel_file);
            let exists = target.is_file();
            let content = if exists {
                fs::read_to_string(&target).unwrap_or_default()
            } else {
                String::new()
            };
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "exists": exists,
                "file": rel_file,
                "abs_path": target.to_string_lossy(),
                "content": content
            })));
        }
        (Method::Post, "/api/notes/append") => {
            let body: NoteAppendReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let dir = Path::new(&body.path);
            if !guard.cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Dự án nằm ngoài thư mục projects."));
                return;
            }
            match append_quick_note(dir, body.file.as_deref(), &body.text, body.as_todo, body.git_exclude) {
                Ok(saved_path) => {
                    // Refresh just notes on that project quickly + rebuild suites
                    let fresh_notes = scan_project_notes(dir);
                    if let Some(p) = guard.projects.iter_mut().find(|x| x.path == body.path) {
                        p.open_todo_count = fresh_notes.open_todo_count;
                        p.done_todo_count = fresh_notes.done_todo_count;
                        if !fresh_notes.search_text.is_empty() {
                            p.search_blob.push(' ');
                            p.search_blob.push_str(&crate::config::fold_vi(&fresh_notes.search_text));
                        }
                        p.notes = fresh_notes;
                    }
                    rebuild_suites_and_bump(&mut guard, "Đã ghi chú mới");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "saved_path": saved_path.to_string_lossy(),
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/notes/save") => {
            let body: NoteSaveReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            if body.file.contains("..") || body.file.starts_with('/') || body.file.trim().is_empty() {
                let _ = req.respond(json_err(400, "Tên tệp ghi chú không hợp lệ."));
                return;
            }
            let mut guard = shared.lock().unwrap();
            let dir = Path::new(&body.path);
            if !guard.cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Dự án nằm ngoài thư mục projects."));
                return;
            }
            let target = dir.join(body.file.trim());
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp = target.with_extension("md.tmp");
            if let Err(e) = fs::write(&tmp, &body.content).and_then(|_| fs::rename(&tmp, &target)) {
                let _ = req.respond(json_err(500, &format!("Không lưu được file ghi chú: {e}")));
                return;
            }
            let fresh_notes = scan_project_notes(dir);
            if let Some(p) = guard.projects.iter_mut().find(|x| x.path == body.path) {
                p.open_todo_count = fresh_notes.open_todo_count;
                p.done_todo_count = fresh_notes.done_todo_count;
                if !fresh_notes.search_text.is_empty() {
                    p.search_blob.push(' ');
                    p.search_blob.push_str(&crate::config::fold_vi(&fresh_notes.search_text));
                }
                p.notes = fresh_notes;
            }
            rebuild_suites_and_bump(&mut guard, "Đã lưu file ghi chú");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "data": payload
            })));
        }
        (Method::Post, "/api/notes/toggle-todo") => {
            let body: ToggleTodoReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            if body.file.contains("..") || body.file.starts_with('/') {
                let _ = req.respond(json_err(400, "Tên tệp không hợp lệ."));
                return;
            }
            let mut guard = shared.lock().unwrap();
            let dir = Path::new(&body.path);
            if !guard.cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Dự án nằm ngoài thư mục projects."));
                return;
            }
            let target = dir.join(&body.file);
            match toggle_todo_line(&target, body.line_no) {
                Ok(now_done) => {
                    let fresh_notes = scan_project_notes(dir);
                    if let Some(p) = guard.projects.iter_mut().find(|x| x.path == body.path) {
                        p.open_todo_count = fresh_notes.open_todo_count;
                        p.done_todo_count = fresh_notes.done_todo_count;
                        p.notes = fresh_notes;
                    }
                    rebuild_suites_and_bump(&mut guard, "Đã cập nhật TODO");
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "done": now_done,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/suite/assign") => {
            let body: SuiteAssignReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let mut guard = shared.lock().unwrap();
            let suite_val = body.suite.trim().to_string();
            let mut updated = 0usize;
            for p_path in &body.paths {
                if let Some(proj) = guard.projects.iter().find(|p| &p.path == p_path) {
                    let pname = proj.name.clone();
                    let meta = guard.state.meta_by_name.entry(pname).or_default();
                    meta.suite = if suite_val.is_empty() {
                        None
                    } else {
                        Some(suite_val.clone())
                    };
                    updated += 1;
                }
            }
            if let Err(e) = guard.state.save(&guard.cfg.state_file) {
                let _ = req.respond(json_err(500, &e));
                return;
            }
            rebuild_suites_and_bump(&mut guard, "Đã cập nhật Dự án lớn");
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "updated": updated,
                "data": payload
            })));
        }
        (Method::Post, "/api/search-code") => {
            let body: CodeSearchReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let (cfg, projects_snap) = {
                let guard = shared.lock().unwrap();
                (guard.cfg.clone(), guard.projects.clone())
            };
            let result = search_code_parallel(&cfg, &projects_snap, &body.query);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "result": result
            })));
        }
        (Method::Post, "/api/open-file") => {
            let body: OpenFileReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match actions::open_file_at_line(&cfg, Path::new(&body.file), body.line) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/vps-telemetry") => {
            let results = probe_vps_telemetry_parallel();
            let mut guard = shared.lock().unwrap();
            guard.vps_telemetry = results.clone();
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "online": results.iter().filter(|r| r.ok).count(),
                "total": results.len(),
                "telemetry": results,
                "data": payload
            })));
        }
        (Method::Get, "/api/subrepo") => {
            let Some(sub_path) = query.and_then(|q| parse_query_param(q, "path")) else {
                let _ = req.respond(json_err(400, "Thiếu tham số path"));
                return;
            };
            let mega_opt = query.and_then(|q| parse_query_param(q, "mega"));
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&sub_path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Repo nằm ngoài ~/Desktop/projects."));
                return;
            }
            match inspect_sub_repo_detail(dir, mega_opt.as_deref().map(Path::new)) {
                Ok(detail) => {
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "detail": detail
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Get, "/api/hub") => {
            let Some(target_path) = query.and_then(|q| parse_query_param(q, "path")) else {
                let _ = req.respond(json_err(400, "Thiếu tham số path"));
                return;
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&target_path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            let view = inspect_mega_hub(dir);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "hub": view
            })));
        }
        (Method::Post, "/api/hub/init") => {
            let body: HubInitReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let (cfg, projects_snap) = {
                let guard = shared.lock().unwrap();
                (guard.cfg.clone(), guard.projects.clone())
            };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match init_and_link_mega_hub(dir, body.suite.as_deref(), &projects_snap) {
                Ok(view) => {
                    let mut guard = shared.lock().unwrap();
                    rebuild_suites_and_bump(&mut guard, &format!("Đã liên kết Hub: {}", view.mega_name));
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": format!("Đã liên kết {} sub-repo vào .projhub-hub/", view.sub_repos.len()),
                        "hub": view
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/hub/sync") => {
            let body: HubInitReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match sync_hub_markdown(dir, body.suite.as_deref()) {
                Ok(_) => {
                    let view = inspect_mega_hub(dir);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": "Đã đồng bộ .projhub-hub/HUB.md",
                        "hub": view
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/bus/post") => {
            let body: BusPostReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match post_bus_message(
                dir,
                &body.from_agent,
                &body.from_repo,
                &body.to_repo,
                &body.kind,
                &body.title,
                &body.body,
                body.files,
            ) {
                Ok(msg) => {
                    let view = inspect_mega_hub(dir);
                    let mut guard = shared.lock().unwrap();
                    rebuild_suites_and_bump(&mut guard, &format!("Agent Bus: {}", msg.title));
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": format!("Đã gửi tin {} -> {}", msg.id, msg.to_repo),
                        "bus_msg": msg,
                        "hub": view
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/bus/ack") => {
            let body: BusAckReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match update_bus_message_status(dir, &body.id, &body.status, &body.by, &body.note) {
                Ok(msg) => {
                    let view = inspect_mega_hub(dir);
                    let mut guard = shared.lock().unwrap();
                    rebuild_suites_and_bump(&mut guard, &format!("Bus {} -> {}", msg.id, msg.status));
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "hub": view
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/hub/decision") => {
            let body: HubDecisionReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            let dir = Path::new(&body.path);
            if !cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Thư mục nằm ngoài ~/Desktop/projects."));
                return;
            }
            match append_hub_decision(dir, &body.title, &body.scope, &body.body, &body.author) {
                Ok(()) => {
                    let view = inspect_mega_hub(dir);
                    let mut guard = shared.lock().unwrap();
                    rebuild_suites_and_bump(&mut guard, "Đã ghi Quyết định chung");
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": "Đã ghi vào .projhub-hub/DECISIONS.md",
                        "hub": view
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Get, "/api/infra") => {
            let guard = shared.lock().unwrap();
            let hub = build_infra_hub(
                &guard.projects,
                &guard.health_map,
                &guard.dns_map,
                &guard.vps_telemetry,
            );
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "infra": hub
            })));
        }
        (Method::Post, "/api/ssh/test") => {
            let body: SshTestReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match test_ssh_connection(&body.target) {
                Ok((ok, latency_ms, note)) => {
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "connected": ok,
                        "latency_ms": latency_ms,
                        "note": note
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/ssh/host-save") => {
            let body: SshHostSaveReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match save_ssh_host_entry(
                &body.host,
                &body.hostname,
                &body.user,
                body.port,
                &body.identity_file,
                &body.proxy_jump,
            ) {
                Ok(msg) => {
                    let guard = shared.lock().unwrap();
                    let hub = build_infra_hub(
                        &guard.projects,
                        &guard.health_map,
                        &guard.dns_map,
                        &guard.vps_telemetry,
                    );
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": msg,
                        "infra": hub
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/ssh/keygen") => {
            let body: SshKeygenReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match generate_ed25519_key(&body.name, &body.comment) {
                Ok(msg) => {
                    let guard = shared.lock().unwrap();
                    let hub = build_infra_hub(
                        &guard.projects,
                        &guard.health_map,
                        &guard.dns_map,
                        &guard.vps_telemetry,
                    );
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": msg,
                        "infra": hub
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/dns-check") => {
            let fqdns: Vec<String> = {
                let guard = shared.lock().unwrap();
                let hub = build_infra_hub(
                    &guard.projects,
                    &guard.health_map,
                    &guard.dns_map,
                    &guard.vps_telemetry,
                );
                hub.domain_groups
                    .into_iter()
                    .flat_map(|g| g.records.into_iter().map(|r| r.fqdn))
                    .collect()
            };
            let urls: Vec<String> = fqdns.iter().map(|h| format!("https://{h}")).collect();
            let dns_res = probe_dns_parallel(fqdns);
            let http_res = probe_urls_parallel(urls);
            let mut guard = shared.lock().unwrap();
            guard.dns_map = dns_res.clone();
            for (k, v) in http_res {
                guard.health_map.insert(k, v);
            }
            let hub = build_infra_hub(
                &guard.projects,
                &guard.health_map,
                &guard.dns_map,
                &guard.vps_telemetry,
            );
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "checked": dns_res.len(),
                "resolved": dns_res.values().filter(|d| d.ok).count(),
                "infra": hub
            })));
        }
        (Method::Post, "/api/open-ssh") => {
            let body: OpenSshReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            match actions::open_ssh_in_terminal(&body.target) {
                Ok(msg) => {
                    let _ = req.respond(json_ok(&serde_json::json!({ "ok": true, "message": msg })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/git/checkout") => {
            let body: GitCheckoutReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match git_checkout_branch_safe(&cfg, Path::new(&body.repo_path), &body.branch) {
                Ok(msg) => {
                    {
                        let mut guard = shared.lock().unwrap();
                        guard.deep_cache.by_path.remove(&body.project_path);
                        let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                        rescan_projects_in_place(&mut guard, false, &msg);
                    }
                    spawn_deep_worker(Arc::clone(shared), false);
                    let guard = shared.lock().unwrap();
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": msg,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/git/fetch") => {
            let body: GitFetchReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let cfg = { shared.lock().unwrap().cfg.clone() };
            match git_fetch_prune(&cfg, Path::new(&body.repo_path)) {
                Ok(msg) => {
                    {
                        let mut guard = shared.lock().unwrap();
                        guard.deep_cache.by_path.remove(&body.project_path);
                        let _ = guard.deep_cache.save(&guard.cfg.deep_cache_file);
                    }
                    spawn_deep_worker(Arc::clone(shared), false);
                    let guard = shared.lock().unwrap();
                    let payload = build_projects_payload(&guard);
                    let _ = req.respond(json_ok(&serde_json::json!({
                        "ok": true,
                        "message": msg,
                        "data": payload
                    })));
                }
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                }
            }
        }
        (Method::Post, "/api/session-log") => {
            let body: SessionLogReq = match read_json(&mut req) {
                Ok(v) => v,
                Err(e) => {
                    let _ = req.respond(json_err(400, &e));
                    return;
                }
            };
            let done = body.done.trim();
            let blocker = body.blocker.trim();
            let next_step = body.next_step.trim();
            if done.is_empty() && blocker.is_empty() && next_step.is_empty() {
                let _ = req.respond(json_err(400, "Hãy nhập ít nhất 1 mục (Đã làm gì, Đang vướng, hoặc Bước tiếp theo)."));
                return;
            }
            let mut guard = shared.lock().unwrap();
            let dir = Path::new(&body.path);
            if !guard.cfg.is_within_projects_root(dir) {
                let _ = req.respond(json_err(400, "Dự án nằm ngoài ~/Desktop/projects."));
                return;
            }
            let Some(proj) = guard.projects.iter().find(|p| p.path == body.path).cloned() else {
                let _ = req.respond(json_err(404, "Không tìm thấy dự án."));
                return;
            };

            // 1. Update .projhub.json last_session atomically
            let mut card = load_project_card(dir).unwrap_or_else(|| synthesize_card_from_project(&proj));
            card.last_session.date = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            card.last_session.agent = "Nhật ký phiên".to_string();
            if !done.is_empty() {
                card.last_session.summary = done.to_string();
            }
            if !blocker.is_empty() {
                let items: Vec<String> = blocker
                    .lines()
                    .map(|l| l.trim().trim_start_matches(['-', '*', ' ']).to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                card.last_session.warnings = items;
            } else {
                // If user explicitly cleared blocker while logging a new session, clear old blocker warnings
                card.last_session.warnings.clear();
            }
            if !next_step.is_empty() {
                let items: Vec<String> = next_step
                    .lines()
                    .map(|l| l.trim().trim_start_matches(['-', '*', ' ']).to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                card.last_session.next_steps = items;
            }
            if let Err(e) = save_project_card(dir, &card, true) {
                let _ = req.respond(json_err(500, &e));
                return;
            }

            // 2. Append to project's WORKLOG.md (or existing NOTES.md)
            let mut note_parts = Vec::new();
            if !done.is_empty() {
                note_parts.push(format!("Đã làm: {done}"));
            }
            if !blocker.is_empty() {
                note_parts.push(format!("Vướng: {blocker}"));
            }
            if !next_step.is_empty() {
                note_parts.push(format!("Tiếp theo: {next_step}"));
            }
            let target_note_file = if dir.join("NOTES.md").is_file() {
                "NOTES.md"
            } else {
                "WORKLOG.md"
            };
            let _ = append_quick_note(
                dir,
                Some(target_note_file),
                &note_parts.join(" | "),
                false,
                body.git_exclude,
            );

            // 3. Optionally also append 1 line to ~/brain/log/<YYYY-MM>.md
            if body.also_brain_log {
                let _ = append_brain_log_entry(
                    &guard.cfg.brain_dir,
                    &proj.name,
                    proj.brain_slug.as_deref(),
                    done,
                    blocker,
                    next_step,
                );
            }

            rescan_projects_in_place(&mut guard, body.also_brain_log, &format!("Đã ghi log phiên: {}", proj.name));
            let payload = build_projects_payload(&guard);
            let _ = req.respond(json_ok(&serde_json::json!({
                "ok": true,
                "message": format!("Đã lưu log cuối phiên cho {}", proj.name),
                "data": payload
            })));
        }
        _ => {
            let _ = req.respond(json_err(404, "Not Found"));
        }
    }
}

fn build_projects_payload(guard: &SharedState) -> ProjectsPayload<'_> {
    let projects = &guard.projects;

    let mut freshness = FreshnessStats {
        hot: 0,
        recent: 0,
        cooling: 0,
        frozen: 0,
        dormant: 0,
    };
    let mut tech_map: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut cat_map: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut host_map: BTreeMap<String, Vec<InfraProjectRef>> = BTreeMap::new();
    let mut svc_map: BTreeMap<String, Vec<InfraProjectRef>> = BTreeMap::new();
    let mut git_attention: Vec<GitWatchItem> = Vec::new();
    let mut deployments: Vec<DeployedWatchItem> = Vec::new();
    let mut cleanup_caches: Vec<CleanupCacheItem> = Vec::new();
    let mut open_todos: Vec<GlobalTodoItem> = Vec::new();
    let mut recent_sessions: Vec<RecentSessionItem> = Vec::new();
    let mut databases_total = 0usize;

    for p in projects {
        let sz = p.size_bytes.unwrap_or(0);
        if p.kind == "dir" && !p.is_archived {
            match p.freshness.as_str() {
                "hot" => freshness.hot += 1,
                "recent" => freshness.recent += 1,
                "cooling" => freshness.cooling += 1,
                "frozen" => freshness.frozen += 1,
                _ => freshness.dormant += 1,
            }
        }

        let ce = cat_map.entry(p.category.clone()).or_insert((0, 0));
        ce.0 += 1;
        ce.1 = ce.1.saturating_add(sz);

        for tech in &p.tech_stack {
            let te = tech_map.entry(tech.clone()).or_insert((0, 0));
            te.0 += 1;
            te.1 = te.1.saturating_add(sz);
        }

        if let Some(card) = &p.card {
            for dep in &card.deployments {
                if !dep.target.trim().is_empty() {
                    deployments.push(DeployedWatchItem {
                        project_name: p.name.clone(),
                        project_path: p.path.clone(),
                        title: if card.title.is_empty() { p.name.clone() } else { card.title.clone() },
                        env: if dep.env.is_empty() { "production".into() } else { dep.env.clone() },
                        target: dep.target.clone(),
                        service: dep.service.clone(),
                        url: dep.url.clone(),
                        status: if dep.status.is_empty() { "live".into() } else { dep.status.clone() },
                        days_untouched: p.days_untouched,
                    });
                }
            }
        }

        if !p.is_archived && p.kind == "dir" {
            if let Some(ll) = &p.last_log {
                if !ll.summary.is_empty() || !ll.blockers.is_empty() {
                    recent_sessions.push(RecentSessionItem {
                        project_name: p.name.clone(),
                        project_path: p.path.clone(),
                        date: ll.date.clone(),
                        source: ll.source.clone(),
                        summary: ll.summary.clone(),
                        blockers: ll.blockers.clone(),
                        days_untouched: p.days_untouched,
                    });
                }
            }
        }

        if !p.is_archived {
            for nf in &p.notes.files {
                for td in &nf.open_todos {
                    open_todos.push(GlobalTodoItem {
                        project_name: p.name.clone(),
                        project_path: p.path.clone(),
                        suite: p.suite.clone(),
                        file_rel: td.file_rel.clone(),
                        file_abs: td.file_abs.clone(),
                        line_no: td.line_no,
                        text: td.text.clone(),
                        days_untouched: p.days_untouched,
                    });
                }
            }
        }

        if let Some(deep) = &p.deep {
            databases_total += deep.databases.len();
            for rd in &deep.reclaimable_dirs {
                if rd.size_bytes >= 5_000_000 {
                    cleanup_caches.push(CleanupCacheItem {
                        project_name: p.name.clone(),
                        project_path: p.path.clone(),
                        sub_path: rd.abs_path.clone(),
                        rel_path: rd.rel_path.clone(),
                        kind: rd.kind.clone(),
                        size_bytes: rd.size_bytes,
                        days_untouched: p.days_untouched,
                    });
                }
            }
            let pref = || InfraProjectRef {
                name: p.name.clone(),
                path: p.path.clone(),
                days_untouched: p.days_untouched,
                is_archived: p.is_archived,
                ports: deep.ports.clone(),
            };
            for h in &deep.outbound_hosts {
                host_map.entry(h.clone()).or_default().push(pref());
            }
            for s in &deep.outbound_services {
                svc_map.entry(s.clone()).or_default().push(pref());
            }
            for repo in &deep.git_repos {
                let b_cnt = repo.branches.len().max(1);
                let wt_cnt = repo.worktrees.len().saturating_sub(1);
                if repo.dirty_count > 0 || repo.ahead > 0 || repo.behind > 0 || b_cnt > 1 || wt_cnt > 0 {
                    git_attention.push(GitWatchItem {
                        project_name: p.name.clone(),
                        project_path: p.path.clone(),
                        repo_rel: repo.rel_path.clone(),
                        branch: repo.branch.clone(),
                        branch_count: b_cnt,
                        worktree_count: wt_cnt,
                        dirty_count: repo.dirty_count,
                        ahead: repo.ahead,
                        behind: repo.behind,
                        web_url: repo.web_url.clone(),
                        last_commit_msg: repo.last_commit_msg.clone(),
                        days_untouched: p.days_untouched,
                    });
                }
            }
        }
    }

    let mut tech_counts: Vec<NameCount> = tech_map
        .into_iter()
        .map(|(name, (count, size_bytes))| NameCount { name, count, size_bytes })
        .collect();
    tech_counts.sort_by(|a, b| b.count.cmp(&a.count));

    let mut category_counts: Vec<NameCount> = cat_map
        .into_iter()
        .map(|(name, (count, size_bytes))| NameCount { name, count, size_bytes })
        .collect();
    category_counts.sort_by(|a, b| b.count.cmp(&a.count));

    let mut infra_hosts: Vec<InfraGroup> = host_map
        .into_iter()
        .map(|(name, mut ps)| {
            ps.sort_by_key(|x| x.days_untouched);
            InfraGroup {
                name,
                kind: "host".into(),
                projects: ps,
            }
        })
        .collect();
    infra_hosts.sort_by(|a, b| b.projects.len().cmp(&a.projects.len()));

    let mut infra_services: Vec<InfraGroup> = svc_map
        .into_iter()
        .map(|(name, mut ps)| {
            ps.sort_by_key(|x| x.days_untouched);
            InfraGroup {
                name,
                kind: "service".into(),
                projects: ps,
            }
        })
        .collect();
    infra_services.sort_by(|a, b| b.projects.len().cmp(&a.projects.len()));

    let mut top_disk: Vec<DiskItem> = projects
        .iter()
        .filter(|p| p.size_bytes.unwrap_or(0) > 0)
        .map(|p| DiskItem {
            name: p.name.clone(),
            path: p.path.clone(),
            category: p.category.clone(),
            size_bytes: p.size_bytes.unwrap_or(0),
            reclaimable_bytes: p.reclaimable_bytes,
            days_untouched: p.days_untouched,
            is_archived: p.is_archived,
        })
        .collect();
    top_disk.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    top_disk.truncate(12);

    git_attention.sort_by(|a, b| {
        b.ahead
            .cmp(&a.ahead)
            .then_with(|| b.dirty_count.cmp(&a.dirty_count))
            .then_with(|| a.days_untouched.cmp(&b.days_untouched))
    });
    git_attention.truncate(30);

    let mut stale_candidates: Vec<StaleCandidate> = projects
        .iter()
        .filter(|p| !p.is_archived && !p.pinned && (p.days_untouched >= 60 || p.kind != "dir"))
        .map(|p| StaleCandidate {
            name: p.name.clone(),
            path: p.path.clone(),
            category: p.category.clone(),
            kind: p.kind.clone(),
            days_untouched: p.days_untouched,
            size_bytes: p.size_bytes.unwrap_or(0),
            reclaimable_bytes: p.reclaimable_bytes,
            brain_ref_count: p.brain_ref_count,
        })
        .collect();
    stale_candidates.sort_by(|a, b| {
        (b.kind != "dir")
            .cmp(&(a.kind != "dir"))
            .then_with(|| b.days_untouched.cmp(&a.days_untouched))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    stale_candidates.truncate(20);

    deployments.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "live" => 0,
            "staging" => 1,
            "pending" => 2,
            "stopped" => 3,
            _ => 4,
        };
        rank(&a.status)
            .cmp(&rank(&b.status))
            .then_with(|| a.days_untouched.cmp(&b.days_untouched))
            .then_with(|| a.project_name.cmp(&b.project_name))
    });

    let live_deployed_count = projects
        .iter()
        .filter(|p| {
            p.card
                .as_ref()
                .map(|c| c.deployments.iter().any(|d| d.status == "live"))
                .unwrap_or(false)
        })
        .count();

    let stats = StatsPayload {
        total: projects.len(),
        dirs: projects.iter().filter(|p| p.kind == "dir").count(),
        active: projects
            .iter()
            .filter(|p| !p.is_archived && p.status == "active")
            .count(),
        pinned: projects.iter().filter(|p| p.pinned).count(),
        brain_linked: projects.iter().filter(|p| p.brain_slug.is_some()).count(),
        git_projects: projects.iter().filter(|p| p.is_git).count(),
        git_repos_total: projects.iter().map(|p| p.git_repo_count).sum(),
        git_dirty: projects.iter().filter(|p| p.git_dirty > 0).count(),
        git_ahead: projects.iter().filter(|p| p.git_ahead > 0).count(),
        multi_branch_count: projects.iter().filter(|p| p.git_branch_count > 1).count(),
        worktree_projects_count: projects.iter().filter(|p| p.git_worktree_count > 0).count(),
        suites_count: guard.suites.len(),
        notes_projects_count: projects.iter().filter(|p| !p.notes.files.is_empty()).count(),
        open_todos_total: projects.iter().map(|p| p.open_todo_count).sum(),
        blocked_projects_count: projects.iter().filter(|p| p.kind == "dir" && !p.is_archived && p.has_blockers).count(),
        archived: projects.iter().filter(|p| p.is_archived).count(),
        loose: projects.iter().filter(|p| p.kind != "dir").count(),
        indexed_count: projects.iter().filter(|p| p.deep.is_some()).count(),
        cards_count: projects.iter().filter(|p| p.has_card).count(),
        deployed_count: projects.iter().filter(|p| p.is_deployed).count(),
        live_deployed_count,
        total_size_bytes: projects.iter().filter_map(|p| p.size_bytes).sum(),
        reclaimable_bytes: projects.iter().map(|p| p.reclaimable_bytes).sum(),
        databases_total,
        hosts_total: infra_hosts.len(),
    };

    cleanup_caches.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    cleanup_caches.truncate(80);

    open_todos.sort_by(|a, b| a.days_untouched.cmp(&b.days_untouched).then_with(|| a.project_name.cmp(&b.project_name)));
    open_todos.truncate(40);

    // Prioritize projects with recent dated session logs / active blockers
    recent_sessions.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| b.blockers.len().cmp(&a.blockers.len()))
            .then_with(|| a.days_untouched.cmp(&b.days_untouched))
    });
    recent_sessions.truncate(12);

    ProjectsPayload {
        root: guard.cfg.projects_root.to_string_lossy().to_string(),
        brain_dir: guard.cfg.brain_dir.to_string_lossy().to_string(),
        deep_indexing: guard.deep_indexing,
        revision: guard.revision,
        last_auto_sync: guard.last_auto_sync,
        last_sync_hint: guard.last_sync_hint.clone(),
        focus_suite: guard.state.focus_suite.clone().or_else(|| {
            let default_name = inventory().default_focus_suite.as_deref()?;
            guard
                .suites
                .iter()
                .find(|s| s.name == default_name)
                .map(|s| s.name.clone())
        }),
        remote_sync_targets: &inventory().remote_sync_targets,
        stats,
        dashboard: DashboardPayload {
            freshness,
            tech_counts,
            category_counts,
            infra_hosts,
            infra_services,
            top_disk,
            git_attention,
            stale_candidates,
            deployments,
            cleanup_caches,
            health_map: guard.health_map.clone(),
            vps_telemetry: guard.vps_telemetry.clone(),
            suites: guard.suites.clone(),
            open_todos,
            recent_sessions,
        },
        projects,
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(req: &mut Request) -> Result<T, String> {
    let mut buf = String::new();
    req.as_reader()
        .take(1_048_576)
        .read_to_string(&mut buf)
        .map_err(|e| format!("Lỗi đọc body: {e}"))?;
    serde_json::from_str(&buf).map_err(|e| format!("JSON không hợp lệ: {e}"))
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return urlencoding::decode(v).ok().map(|s| s.into_owned());
            }
        }
    }
    None
}

fn text_response(body: String, content_type: &str, code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut resp = Response::from_string(body).with_status_code(StatusCode(code));
    if let Ok(h) = Header::from_bytes("Content-Type", content_type) {
        resp = resp.with_header(h);
    }
    if let Ok(h) = Header::from_bytes("Cache-Control", "no-store") {
        resp = resp.with_header(h);
    }
    resp
}

fn json_ok<T: Serialize>(val: &T) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string());
    text_response(body, "application/json; charset=utf-8", 200)
}

fn json_err(code: u16, msg: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::json!({ "ok": false, "error": msg }).to_string();
    text_response(body, "application/json; charset=utf-8", code)
}
