use crate::actions;
use crate::brain::{export_projects_index_md, BrainIndex};
use crate::card::{
    load_project_card, save_project_card, schema_guide_text, synthesize_card_from_project,
    CardDeployment, CardUrl,
};
use crate::config::AppConfig;
use crate::hub::{
    append_hub_decision, init_and_link_mega_hub, inspect_mega_hub, post_bus_message,
    resolve_mega_dir, sync_hub_markdown, sync_hub_to_remote, update_bus_message_status,
};
use crate::scanner::{
    hydrate_projects_from_cache, run_deep_index, scan_all_projects, score_project_query,
    ProjectEntry,
};
use crate::store::{DeepIndexCache, PersistedState};
use chrono::Local;
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "projhub",
    version,
    about = "ProjHub v2 — App Desktop & CLI quản lý sâu ~/Desktop/projects và ~/brain"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Mở giao diện Desktop macOS (mặc định nếu không truyền tham số)
    Gui,
    /// Lập chỉ mục sâu toàn bộ dự án (git đa repo, VPS/API đang gọi, tài nguyên, dung lượng, độ cũ)
    Index {
        /// Quét lại toàn bộ từ đầu bỏ qua cache
        #[arg(long)]
        force: bool,
    },
    /// Liệt kê / tìm nhanh dự án (theo tên, mô tả, IP/VPS, dịch vụ, port, git, brain)
    Ls {
        /// Từ khóa tìm kiếm (hỗ trợ tiếng Việt không dấu)
        query: Vec<String>,
        /// Chỉ hiển thị dự án đang ghim
        #[arg(long)]
        pinned: bool,
        /// Chỉ hiển thị dự án đã lưu trữ trong _archive
        #[arg(long)]
        archived: bool,
        /// Chỉ hiển thị tệp lẻ / rác
        #[arg(long)]
        loose: bool,
        /// Chỉ hiển thị dự án chưa đụng >= N ngày
        #[arg(long)]
        stale: Option<i64>,
        /// Chỉ hiển thị dự án đã triển khai (Production/Homelab/Store)
        #[arg(long)]
        deployed: bool,
    },
    /// Trả về đường dẫn tuyệt đối khớp nhất (dùng cho hàm `p <tên>` để cd nhanh)
    Path {
        /// Từ khóa dự án
        query: Vec<String>,
    },
    /// Mở dự án khớp nhất bằng công cụ chỉ định
    Open {
        /// Từ khóa dự án
        query: Vec<String>,
        /// Công cụ: finder | terminal | vscode | antigravity | claude | codex | xcode | brain
        #[arg(short = 'w', long = "with", default_value = "finder")]
        with: String,
    },
    /// Quét toàn bộ dự án và cập nhật bảng chỉ mục ~/brain/projects-index.md
    SyncBrain,
    /// Thống kê tổng quan (độ nóng/nguội, Git, hạ tầng, dung lượng)
    Stats,
    /// Tạo thư mục nháp trong ~/Desktop/projects/_scratch/<tên>
    Scratch {
        /// Tên thư mục nháp
        name: String,
        /// Tự mở sau khi tạo (finder | terminal | vscode | antigravity)
        #[arg(short = 'w', long = "with")]
        with: Option<String>,
    },
    /// Quản lý thẻ dự án .projhub.json cho AI Agent (Claude Code / Codex / Antigravity)
    Card {
        #[command(subcommand)]
        action: CardCommands,
    },
    /// Quản lý Hub cho Dự án lớn đa repo (tự liên kết toàn bộ sub-repo + đồng bộ HUB.md)
    Hub {
        #[command(subcommand)]
        action: HubCommands,
    },
    /// Kênh liên lạc giữa các AI Agent (BUS.jsonl) & Quyết định chung của Dự án lớn
    Bus {
        #[command(subcommand)]
        action: BusCommands,
    },
}

#[derive(Subcommand, Debug)]
pub enum HubCommands {
    /// Khởi tạo .projhub-hub/ và tự động liên kết toàn bộ sub-repo (vd: projhub hub init my-shop)
    Init {
        /// Tên dự án lớn hoặc đường dẫn (mặc định: thư mục hiện tại)
        target: Option<String>,
        /// Tên hiển thị hệ sinh thái
        #[arg(long)]
        suite: Option<String>,
    },
    /// Đồng bộ lại .projhub-hub/HUB.md theo trạng thái Git & Bus mới nhất
    Sync {
        target: Option<String>,
    },
    /// Xem trạng thái nhanh các sub-repo và số tin nhắn Agent đang mở
    Status {
        target: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum BusCommands {
    /// Xem hộp thư tin nhắn từ các Agent anh em (vd: projhub bus inbox my-shop --for shop-api)
    Inbox {
        /// Tên dự án lớn (bỏ trống nếu đang đứng trong thư mục con của dự án lớn)
        target: Option<String>,
        /// Lọc tin nhắn gửi tới module cụ thể (hoặc "all")
        #[arg(long = "for")]
        for_repo: Option<String>,
        /// Hiện cả tin nhắn đã xử lý xong (mặc định chỉ hiện tin đang mở/ack)
        #[arg(long)]
        all: bool,
    },
    /// Gửi tin nhắn / yêu cầu / handoff lên Agent Bus của Dự án lớn
    Post {
        /// Tên dự án lớn (tên thư mục hoặc tên gọi tắt khai báo trong inventory.json)
        target: String,
        #[arg(long, default_value = "AI Agent")]
        from: String,
        #[arg(long = "from-repo", default_value = "")]
        from_repo: String,
        #[arg(long = "to", default_value = "all")]
        to_repo: String,
        /// handoff | request | blocker | decision | sync | done
        #[arg(long, default_value = "handoff")]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long = "file")]
        files: Vec<String>,
    },
    /// Xác nhận đã nhận / hoàn tất 1 tin nhắn trên Agent Bus
    Ack {
        target: String,
        /// Mã tin nhắn (vd: m-1220-1715-a1b2)
        id: String,
        #[arg(long, default_value = "AI Agent")]
        by: String,
        /// ack | resolved | open
        #[arg(long, default_value = "resolved")]
        status: String,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Ghi thêm 1 Quyết định / Chuẩn chung vào DECISIONS.md của Dự án lớn
    Decide {
        target: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "Toàn dự án")]
        scope: String,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long, default_value = "AI Agent")]
        author: String,
    },
    /// Đẩy HUB.md + DECISIONS.md + BUS.jsonl sang máy build/test từ xa qua SSH (alias trong ~/.ssh/config)
    SyncRemote {
        target: String,
        #[arg(long = "to")]
        ssh_target: String,
        #[arg(long)]
        remote_dir: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum CardCommands {
    /// In ra schema JSON chuẩn của .projhub.json để AI Agent tham chiếu
    Schema,
    /// Sinh tự động .projhub.json từ Deep Index + ~/brain (cho 1 dự án hoặc --all toàn bộ)
    Init {
        /// Đường dẫn hoặc từ khóa tên dự án (bỏ trống nếu dùng --all hoặc thư mục hiện tại)
        target: Option<String>,
        /// Sinh cho toàn bộ thư mục dự án trong ~/Desktop/projects
        #[arg(long)]
        all: bool,
        /// Ghi đè kể cả dự án đã có .projhub.json
        #[arg(long)]
        force: bool,
        /// Cho phép git track .projhub.json thay vì tự thêm vào .git/info/exclude
        #[arg(long)]
        track_git: bool,
    },
    /// Cập nhật nhanh thẻ .projhub.json (dành cho AI Agent sau mỗi phiên làm việc)
    Update {
        /// Đường dẫn hoặc từ khóa tên dự án (mặc định: thư mục hiện tại ".")
        #[arg(default_value = ".")]
        target: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        tagline: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        /// Thêm bước tiếp theo (có thể truyền nhiều lần)
        #[arg(long = "next")]
        next_steps: Vec<String>,
        /// Thêm cảnh báo/bẫy quan trọng (có thể truyền nhiều lần)
        #[arg(long = "warn")]
        warnings: Vec<String>,
        /// Thêm URL dạng "Nhãn=https://..."
        #[arg(long = "url")]
        urls: Vec<String>,
        /// Thêm lệnh chạy dạng "dev=npm run dev"
        #[arg(long = "cmd")]
        commands: Vec<String>,
        /// Thêm môi trường triển khai dạng "env|target|service|url|status"
        #[arg(long = "deploy")]
        deployments: Vec<String>,
        /// Cho phép git track .projhub.json
        #[arg(long)]
        track_git: bool,
    },
}

fn load_hydrated(cfg: &AppConfig) -> (PersistedState, DeepIndexCache, BrainIndex, Vec<ProjectEntry>) {
    let state = PersistedState::load(&cfg.state_file);
    let deep_cache = DeepIndexCache::load(&cfg.deep_cache_file);
    let brain = BrainIndex::load(&cfg.brain_dir);
    let mut projects = scan_all_projects(cfg, &state, &brain);
    hydrate_projects_from_cache(&mut projects, &deep_cache);
    (state, deep_cache, brain, projects)
}

fn fmt_bytes(b: u64) -> String {
    if b < 1024 {
        return format!("{b} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = b as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", units[i])
}

pub fn run_cli_command(cfg: AppConfig, cmd: Commands) -> Result<(), String> {
    match cmd {
        Commands::Gui => crate::gui::launch_desktop_app(cfg),
        Commands::Index { force } => {
            let t0 = std::time::Instant::now();
            let (_state, mut deep_cache, _brain, mut projects) = load_hydrated(&cfg);
            let analyzed = run_deep_index(&cfg, &mut projects, &mut deep_cache, force);
            let elapsed = t0.elapsed().as_secs_f64();
            let total_sz: u64 = projects.iter().filter_map(|p| p.size_bytes).sum();
            let reclaim: u64 = projects.iter().map(|p| p.reclaimable_bytes).sum();
            let repos: usize = projects.iter().map(|p| p.git_repo_count).sum();
            let dirty: usize = projects.iter().filter(|p| p.git_dirty > 0).count();
            let ahead: usize = projects.iter().filter(|p| p.git_ahead > 0).count();
            let with_hosts: usize = projects
                .iter()
                .filter(|p| p.deep.as_ref().map(|d| !d.outbound_hosts.is_empty()).unwrap_or(false))
                .count();
            println!("[OK] Deep Index hoan tat trong {:.2}s (phan tich moi {}/{} muc)", elapsed, analyzed, projects.len());
            println!("Dung luong:  {} (co the giai phong cache/build: {})", fmt_bytes(total_sz), fmt_bytes(reclaim));
            println!("Git:         {} repo ({} du an dang sua do | {} du an co commit chua push)", repos, dirty, ahead);
            println!("Ha tang:     {} du an co ket noi VPS/Homelab duoc nhan dien", with_hosts);
            Ok(())
        }
        Commands::Ls {
            query,
            pinned,
            archived,
            loose,
            stale,
            deployed,
        } => {
            let (_state, _dc, _brain, projects) = load_hydrated(&cfg);
            let q = query.join(" ");

            let mut filtered: Vec<(&ProjectEntry, i32)> = projects
                .iter()
                .filter(|p| {
                    if pinned && !p.pinned {
                        return false;
                    }
                    if archived && !p.is_archived {
                        return false;
                    }
                    if loose && p.kind == "dir" {
                        return false;
                    }
                    if deployed && !p.is_deployed {
                        return false;
                    }
                    if let Some(min_days) = stale {
                        if p.days_untouched < min_days {
                            return false;
                        }
                    }
                    true
                })
                .filter_map(|p| {
                    let s = score_project_query(p, &q);
                    if s > 0 { Some((p, s)) } else { None }
                })
                .collect();

            if !q.trim().is_empty() {
                filtered.sort_by(|a, b| b.1.cmp(&a.1));
            }

            if filtered.is_empty() {
                println!("Khong tim thay du an nao khop \"{}\".", q);
                return Ok(());
            }

            println!(
                "{:<28} {:<9} {:<10} {:<24} {}",
                "DU AN", "CHUA DUNG", "DUNG LUONG", "TRIEN KHAI / GIT", "TOM TAT"
            );
            println!("{}", "-".repeat(110));
            for (p, _) in filtered.iter().take(60) {
                let star = if p.pinned { "* " } else { "  " };
                let name_disp = format!("{}{}", star, p.name);
                let age = format!("{}d", p.days_untouched);
                let sz = p.size_bytes.map(fmt_bytes).unwrap_or_else(|| "-".to_string());
                let badge = if !p.deploy_summary.is_empty() {
                    p.deploy_summary.chars().take(23).collect::<String>()
                } else {
                    let mut b = String::new();
                    if p.brain_slug.is_some() {
                        b.push_str("brain ");
                    }
                    if p.is_git {
                        b.push_str("git");
                        if p.git_dirty > 0 {
                            b.push_str(&format!("*{}", p.git_dirty));
                        }
                        if p.git_ahead > 0 {
                            b.push_str(&format!("+{}", p.git_ahead));
                        }
                    }
                    b
                };
                let summary: String = p.summary.chars().take(42).collect();
                println!(
                    "{:<28} {:<9} {:<10} {:<24} {}",
                    name_disp.chars().take(27).collect::<String>(),
                    age,
                    sz,
                    badge,
                    summary
                );
            }
            println!("\nTong hien thi: {}/{}", filtered.len().min(60), filtered.len());
            Ok(())
        }
        Commands::Path { query } => {
            let q = query.join(" ");
            if q.trim().is_empty() {
                println!("{}", cfg.projects_root.display());
                return Ok(());
            }
            let (_state, _dc, _brain, projects) = load_hydrated(&cfg);
            let best = projects
                .iter()
                .filter(|p| p.kind == "dir")
                .filter_map(|p| {
                    let s = score_project_query(p, &q);
                    if s > 0 { Some((p, s)) } else { None }
                })
                .max_by_key(|(p, s)| (*s, p.pinned, !p.is_archived, p.last_touched_secs));

            match best {
                Some((p, _)) => {
                    println!("{}", p.path);
                    Ok(())
                }
                None => Err(format!("Không tìm thấy thư mục dự án khớp \"{q}\"")),
            }
        }
        Commands::Open { query, with } => {
            let q = query.join(" ");
            if q.trim().is_empty() {
                return Err("Vui lòng nhập từ khóa tên dự án cần mở.".to_string());
            }
            let (mut state, _dc, _brain, projects) = load_hydrated(&cfg);
            let best = projects
                .iter()
                .filter_map(|p| {
                    let s = score_project_query(p, &q);
                    if s > 0 { Some((p, s)) } else { None }
                })
                .max_by_key(|(p, s)| (*s, p.pinned, !p.is_archived, p.last_touched_secs))
                .map(|(p, _)| p.clone())
                .ok_or_else(|| format!("Không tìm thấy dự án nào khớp \"{q}\""))?;

            let msg = actions::open_project_with(
                Path::new(&best.path),
                &with,
                best.brain_path.as_deref(),
            )?;
            state.record_open(&best.name);
            let _ = state.save(&cfg.state_file);
            println!("[OK] {} — {} ({})", best.name, msg, best.path);
            Ok(())
        }
        Commands::SyncBrain => {
            let (_state, _dc, _brain, projects) = load_hydrated(&cfg);
            let out = export_projects_index_md(&cfg.brain_dir, &projects)?;
            println!(
                "[OK] Da cap nhat danh muc {} du an vao {}",
                projects.len(),
                out.display()
            );
            Ok(())
        }
        Commands::Stats => {
            let (_state, _dc, _brain, projects) = load_hydrated(&cfg);
            let dirs = projects.iter().filter(|p| p.kind == "dir").count();
            let loose = projects.iter().filter(|p| p.kind != "dir").count();
            let hot = projects.iter().filter(|p| p.kind == "dir" && !p.is_archived && p.days_untouched <= 7).count();
            let dormant = projects.iter().filter(|p| p.kind == "dir" && !p.is_archived && p.days_untouched > 90).count();
            let archived = projects.iter().filter(|p| p.is_archived).count();
            let deployed = projects.iter().filter(|p| p.is_deployed).count();
            let brain_linked = projects.iter().filter(|p| p.brain_slug.is_some()).count();
            let git_repos: usize = projects.iter().map(|p| p.git_repo_count).sum();
            let git_dirty = projects.iter().filter(|p| p.git_dirty > 0).count();
            let git_ahead = projects.iter().filter(|p| p.git_ahead > 0).count();
            let total_sz: u64 = projects.iter().filter_map(|p| p.size_bytes).sum();
            let reclaim: u64 = projects.iter().map(|p| p.reclaimable_bytes).sum();
            println!("Goc:            {}", cfg.projects_root.display());
            println!("Brain:          {}", cfg.brain_dir.display());
            println!("--------------------------------------");
            println!("Tong muc:       {} ({} thu muc | {} tep le/rac)", projects.len(), dirs, loose);
            println!("Do tuoi:        {} nong (<=7d) | {} ngu dong (>90d) | {} archive", hot, dormant, archived);
            println!("Da trien khai:  {} du an", deployed);
            println!("Khop ~/brain:   {} du an", brain_linked);
            println!("Git:            {} repo ({} du an sua do | {} du an chua push)", git_repos, git_dirty, git_ahead);
            println!("Dung luong:     {} (cache/build don duoc: {})", fmt_bytes(total_sz), fmt_bytes(reclaim));
            Ok(())
        }
        Commands::Scratch { name, with } => {
            let created = actions::create_scratch_folder(&cfg, &name)?;
            if let Some(tool) = with.as_deref() {
                let _ = actions::open_project_with(&created, tool, None);
            }
            println!("[OK] Da tao thu muc nhap: {}", created.display());
            Ok(())
        }
        Commands::Card { action } => run_card_command(&cfg, action),
        Commands::Hub { action } => run_hub_command(&cfg, action),
        Commands::Bus { action } => run_bus_command(&cfg, action),
    }
}

fn run_hub_command(cfg: &AppConfig, action: HubCommands) -> Result<(), String> {
    match action {
        HubCommands::Init { target, suite } => {
            let mega = resolve_mega_dir(&cfg.projects_root, target.as_deref())?;
            let (_st, _dc, _br, projects) = load_hydrated(cfg);
            let view = init_and_link_mega_hub(&mega, suite.as_deref(), &projects)?;
            println!(
                "[OK] Da khoi tao Mega-Project Hub: {} ({} sub-repo da lien ket)",
                view.hub_dir,
                view.sub_repos.len()
            );
            Ok(())
        }
        HubCommands::Sync { target } => {
            let mega = resolve_mega_dir(&cfg.projects_root, target.as_deref())?;
            let path = sync_hub_markdown(&mega, None)?;
            println!("[OK] Da dong bo {}", path.display());
            Ok(())
        }
        HubCommands::Status { target } => {
            let mega = resolve_mega_dir(&cfg.projects_root, target.as_deref())?;
            let view = inspect_mega_hub(&mega);
            println!(
                "Hub: {} ({}) | {} sub-repo | {} tin mo | {} quyet dinh",
                view.mega_name,
                if view.initialized { "ACTIVE" } else { "CHUA KHOI TAO" },
                view.sub_repos.len(),
                view.open_messages_count,
                view.decisions_count
            );
            for sr in &view.sub_repos {
                let dirty = if sr.dirty_count > 0 { format!(" *{}", sr.dirty_count) } else { String::new() };
                println!(
                    "  - {:26} git:{}{} ({} br) | inbox:{}",
                    sr.name, sr.branch, dirty, sr.branch_count, sr.open_inbox_count
                );
            }
            Ok(())
        }
    }
}

fn run_bus_command(cfg: &AppConfig, action: BusCommands) -> Result<(), String> {
    match action {
        BusCommands::Inbox { target, for_repo, all } => {
            let mega = resolve_mega_dir(&cfg.projects_root, target.as_deref())?;
            let view = inspect_mega_hub(&mega);
            let filter_for = for_repo.as_deref().map(|s| s.to_lowercase());
            let list: Vec<_> = view
                .messages
                .iter()
                .filter(|m| {
                    if !all && m.status == "resolved" {
                        return false;
                    }
                    if let Some(f) = &filter_for {
                        return m.to_repo.eq_ignore_ascii_case("all") || m.to_repo.to_lowercase() == *f;
                    }
                    true
                })
                .collect();
            if list.is_empty() {
                println!("(Khong co tin nhan Agent nao trong {})", view.mega_name);
                return Ok(());
            }
            println!("=== Agent Bus Inbox: {} ({} tin) ===", view.mega_name, list.len());
            for m in list {
                println!(
                    "[{} | {} | {}] {} -> {} ({})",
                    m.id,
                    m.status.to_uppercase(),
                    m.kind.to_uppercase(),
                    m.from_agent,
                    m.to_repo,
                    m.ts
                );
                println!("  Title: {}", m.title);
                if !m.body.is_empty() {
                    println!("  Body:  {}", m.body);
                }
                if let Some(by) = &m.ack_by {
                    println!("  Ack:   {} ({})", by, m.ack_note.as_deref().unwrap_or(""));
                }
            }
            Ok(())
        }
        BusCommands::Post {
            target,
            from,
            from_repo,
            to_repo,
            kind,
            title,
            body,
            files,
        } => {
            let mega = resolve_mega_dir(&cfg.projects_root, Some(&target))?;
            let msg = post_bus_message(&mega, &from, &from_repo, &to_repo, &kind, &title, &body, files)?;
            println!("[OK] Da gui tin {} ({} -> {}): {}", msg.id, msg.from_agent, msg.to_repo, msg.title);
            Ok(())
        }
        BusCommands::Ack {
            target,
            id,
            by,
            status,
            note,
        } => {
            let mega = resolve_mega_dir(&cfg.projects_root, Some(&target))?;
            let msg = update_bus_message_status(&mega, &id, &status, &by, &note)?;
            println!("[OK] Tin {} -> {} (by {})", msg.id, msg.status, by);
            Ok(())
        }
        BusCommands::Decide {
            target,
            title,
            scope,
            body,
            author,
        } => {
            let mega = resolve_mega_dir(&cfg.projects_root, Some(&target))?;
            append_hub_decision(&mega, &title, &scope, &body, &author)?;
            println!("[OK] Da ghi quyet dinh '{}' vao {}/.projhub-hub/DECISIONS.md", title, mega.display());
            Ok(())
        }
        BusCommands::SyncRemote {
            target,
            ssh_target,
            remote_dir,
        } => {
            let mega = resolve_mega_dir(&cfg.projects_root, Some(&target))?;
            let msg = sync_hub_to_remote(&mega, &ssh_target, remote_dir.as_deref())?;
            println!("[OK] {msg}");
            Ok(())
        }
    }
}

fn resolve_target_project<'a>(
    target: &str,
    projects: &'a [ProjectEntry],
) -> Result<&'a ProjectEntry, String> {
    let p = Path::new(target);
    if p.exists() {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(target));
        let canon_str = canon.to_string_lossy();
        if let Some(found) = projects.iter().find(|x| x.path == canon_str) {
            return Ok(found);
        }
        // If current dir is a subdirectory inside a project (e.g. app/server/admin), resolve parent project!
        if let Some(found) = projects
            .iter()
            .filter(|x| x.kind == "dir" && canon.starts_with(Path::new(&x.path)))
            .max_by_key(|x| x.path.len())
        {
            return Ok(found);
        }
    }
    projects
        .iter()
        .filter(|x| x.kind == "dir")
        .filter_map(|x| {
            let s = score_project_query(x, target);
            if s > 0 { Some((x, s)) } else { None }
        })
        .max_by_key(|(x, s)| (*s, x.pinned, !x.is_archived, x.last_touched_secs))
        .map(|(x, _)| x)
        .ok_or_else(|| format!("Không tìm thấy dự án khớp \"{target}\""))
}

fn run_card_command(cfg: &AppConfig, action: CardCommands) -> Result<(), String> {
    match action {
        CardCommands::Schema => {
            println!("{}", schema_guide_text());
            Ok(())
        }
        CardCommands::Init {
            target,
            all,
            force,
            track_git,
        } => {
            let (_state, mut deep_cache, _brain, mut projects) = load_hydrated(cfg);
            let exclude_git = !track_git;
            if all {
                // Ensure deep index is up to date first so synthesized cards are rich
                run_deep_index(cfg, &mut projects, &mut deep_cache, false);
                let mut created = 0usize;
                let mut skipped = 0usize;
                for p in &projects {
                    if p.kind != "dir" {
                        continue;
                    }
                    if p.has_card && !force {
                        skipped += 1;
                        continue;
                    }
                    let card = synthesize_card_from_project(p);
                    if save_project_card(Path::new(&p.path), &card, exclude_git).is_ok() {
                        created += 1;
                    }
                }
                println!(
                    "[OK] Da sinh {} the .projhub.json (bo qua {} du an da co san; {} git status).",
                    created,
                    skipped,
                    if exclude_git { "da an khoi" } else { "duoc track trong" }
                );
                return Ok(());
            }

            let t = target.as_deref().unwrap_or(".");
            let entry = resolve_target_project(t, &projects)?.clone();
            if entry.has_card && !force {
                println!("[INFO] {} da co .projhub.json (dung --force de sinh lai).", entry.name);
                return Ok(());
            }
            let card = synthesize_card_from_project(&entry);
            let saved = save_project_card(Path::new(&entry.path), &card, exclude_git)?;
            println!("[OK] Da tao {}", saved.display());
            Ok(())
        }
        CardCommands::Update {
            target,
            title,
            tagline,
            status,
            category,
            agent,
            summary,
            next_steps,
            warnings,
            urls,
            commands,
            deployments,
            track_git,
        } => {
            let (_state, _dc, _brain, projects) = load_hydrated(cfg);
            let entry = resolve_target_project(&target, &projects)?.clone();
            let dir = Path::new(&entry.path);
            let mut card = load_project_card(dir).unwrap_or_else(|| synthesize_card_from_project(&entry));

            if let Some(v) = title { card.title = v; }
            if let Some(v) = tagline { card.tagline = v; }
            if let Some(v) = status { card.status = v; }
            if let Some(v) = category { card.category = v; }
            if let Some(v) = agent { card.last_session.agent = v; }
            if let Some(v) = summary {
                card.last_session.summary = v;
                card.last_session.date = Local::now().format("%Y-%m-%d").to_string();
            }
            if !next_steps.is_empty() {
                card.last_session.next_steps = next_steps;
            }
            if !warnings.is_empty() {
                card.last_session.warnings = warnings;
            }
            for u in urls {
                if let Some((lbl, link)) = u.split_once('=') {
                    let lbl = lbl.trim().to_string();
                    let link = link.trim().to_string();
                    if !card.urls.iter().any(|x| x.url == link) {
                        card.urls.push(CardUrl { label: lbl, url: link });
                    }
                }
            }
            for c in commands {
                if let Some((k, v)) = c.split_once('=') {
                    card.commands.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
            if !deployments.is_empty() {
                let mut parsed = Vec::new();
                for d in deployments {
                    let parts: Vec<&str> = d.split('|').collect();
                    if parts.len() >= 2 {
                        let env = parts[0].trim().to_string();
                        let target = parts[1].trim().to_string();
                        let service = parts.get(2).map(|s| s.trim().to_string()).unwrap_or_default();
                        let url = parts
                            .get(3)
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string());
                        let status = parts
                            .get(4)
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("live")
                            .to_string();
                        parsed.push(CardDeployment {
                            env,
                            target,
                            service,
                            url,
                            status,
                        });
                    }
                }
                if !parsed.is_empty() {
                    card.deployments = parsed;
                }
            }

            let saved = save_project_card(dir, &card, !track_git)?;
            println!("[OK] Da cap nhat {} ({})", saved.display(), entry.name);
            Ok(())
        }
    }
}
