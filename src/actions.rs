use crate::config::AppConfig;
use crate::store::{ArchiveRecord, PersistedState};
use chrono::Utc;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn open_project_with(path: &Path, target: &str, brain_path: Option<&str>) -> Result<String, String> {
    if target == "obsidian" || target == "brain" {
        let bp = brain_path.ok_or_else(|| "Dự án này chưa có ghi chú liên kết trong ~/brain.".to_string())?;
        let status = Command::new("open")
            .arg(bp)
            .status()
            .map_err(|e| format!("Không mở được ghi chú brain: {e}"))?;
        return if status.success() {
            Ok(format!("Đã mở ghi chú {bp}"))
        } else {
            Err("Không mở được tệp ghi chú.".to_string())
        };
    }

    if !path.exists() {
        return Err(format!("Đường dẫn không tồn tại: {}", path.display()));
    }

    let open_dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };

    match target {
        "finder" => {
            if path.is_dir() {
                run_ok("open", &[path.to_string_lossy().as_ref()])?;
            } else {
                run_ok("open", &["-R", path.to_string_lossy().as_ref()])?;
            }
            Ok("Đã mở trong Finder".to_string())
        }
        "terminal" => {
            run_ok("open", &["-a", "Terminal", open_dir.to_string_lossy().as_ref()])?;
            Ok("Đã mở Terminal".to_string())
        }
        "vscode" | "code" => {
            if Command::new("code").arg(path).spawn().is_ok() {
                Ok("Đã mở trong VS Code".to_string())
            } else {
                run_ok(
                    "open",
                    &["-a", "Visual Studio Code", path.to_string_lossy().as_ref()],
                )?;
                Ok("Đã mở trong VS Code".to_string())
            }
        }
        "antigravity" | "agy" => {
            // Prefer Antigravity IDE.app on macOS; fallback to agy CLI
            let app_path = Path::new("/Applications/Antigravity IDE.app");
            if app_path.exists() {
                run_ok(
                    "open",
                    &["-a", "Antigravity IDE", open_dir.to_string_lossy().as_ref()],
                )?;
                Ok("Đã mở trong Antigravity IDE".to_string())
            } else {
                launch_in_terminal(&open_dir, "agy")?;
                Ok("Đã mở Antigravity CLI trong Terminal".to_string())
            }
        }
        "claude" => {
            launch_in_terminal(&open_dir, "claude")?;
            Ok("Đã mở Claude Code trong Terminal".to_string())
        }
        "codex" => {
            launch_in_terminal(&open_dir, "codex")?;
            Ok("Đã mở Codex trong Terminal".to_string())
        }
        "xcode" => {
            let target_file = find_xcode_target(&open_dir).unwrap_or_else(|| open_dir.clone());
            run_ok("open", &["-a", "Xcode", target_file.to_string_lossy().as_ref()])?;
            Ok("Đã mở trong Xcode".to_string())
        }
        "copy" => {
            let mut child = Command::new("pbcopy")
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Không chạy được pbcopy: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(path.to_string_lossy().as_bytes());
            }
            let _ = child.wait();
            Ok("Đã sao chép đường dẫn vào Clipboard".to_string())
        }
        other => Err(format!("Hành động không hỗ trợ: {other}")),
    }
}

fn find_xcode_target(dir: &Path) -> Option<PathBuf> {
    let entries: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    for ext in [".xcworkspace", ".xcodeproj"] {
        if let Some(p) = entries.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.ends_with(ext))
                .unwrap_or(false)
        }) {
            return Some(p.clone());
        }
    }
    let pkg = dir.join("Package.swift");
    if pkg.is_file() {
        return Some(pkg);
    }
    None
}

fn run_ok(cmd: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(cmd)
        .args(args)
        .status()
        .map_err(|e| format!("Không thể chạy {cmd}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Lệnh {cmd} trả mã lỗi"))
    }
}

fn launch_in_terminal(dir: &Path, cli_cmd: &str) -> Result<(), String> {
    let escaped = dir.to_string_lossy().replace('\'', "'\\''");
    let script = format!(
        "tell application \"Terminal\"\n\
         activate\n\
         do script \"cd '{}' && {}\"\n\
         end tell",
        escaped.replace('\\', "\\\\").replace('"', "\\\""),
        cli_cmd
    );
    let status = Command::new("osascript")
        .args(["-e", &script])
        .status()
        .map_err(|e| format!("Không mở được Terminal qua AppleScript: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        // Fallback: just open Terminal at directory
        run_ok("open", &["-a", "Terminal", dir.to_string_lossy().as_ref()])
    }
}

/// Di chuyển an toàn vào ~/Desktop/projects/_archive/<category>/<name> (không ghi đè, lưu lịch sử để 1 chạm Khôi phục)
pub fn archive_project(
    cfg: &AppConfig,
    state: &mut PersistedState,
    src_path: &Path,
    category: &str,
) -> Result<PathBuf, String> {
    if !cfg.is_within_projects_root(src_path) {
        return Err("Đường dẫn nằm ngoài thư mục projects — từ chối thao tác.".to_string());
    }
    if src_path.starts_with(cfg.archive_root()) {
        return Err("Mục này đã nằm trong _archive rồi.".to_string());
    }
    let name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Tên mục không hợp lệ.".to_string())?
        .to_string();

    let safe_cat = match category {
        "work-ops" | "products" | "research-re" | "experiments" | "loose" | "other" => category,
        _ => "other",
    };

    let dest_dir = cfg.archive_root().join(safe_cat);
    fs::create_dir_all(&dest_dir).map_err(|e| format!("Không tạo được thư mục _archive: {e}"))?;

    let dest = dest_dir.join(&name);
    if dest.exists() {
        return Err(format!(
            "Trong _archive/{safe_cat} đã có sẵn mục tên \"{name}\". Hãy kiểm tra trước khi di chuyển."
        ));
    }

    fs::rename(src_path, &dest).map_err(|e| format!("Không di chuyển được vào _archive: {e}"))?;

    let orig_str = src_path.to_string_lossy().to_string();
    let dest_str = dest.to_string_lossy().to_string();

    // Carry over cached size to new path
    if let Some(sz) = state.size_cache.remove(&orig_str) {
        state.size_cache.insert(dest_str.clone(), sz);
    }
    state.archive_history.insert(
        dest_str,
        ArchiveRecord {
            original_path: orig_str,
            archived_at: Utc::now().timestamp(),
        },
    );
    let meta = state.meta_by_name.entry(name).or_default();
    meta.status = Some("archive".to_string());
    meta.category = Some(safe_cat.to_string());

    state.save(&cfg.state_file)?;
    Ok(dest)
}

/// Khôi phục 1 chạm từ _archive/<cat>/<name> về vị trí ban đầu trong ~/Desktop/projects/<name>
pub fn restore_project(
    cfg: &AppConfig,
    state: &mut PersistedState,
    archived_path: &Path,
) -> Result<PathBuf, String> {
    if !cfg.is_within_projects_root(archived_path) {
        return Err("Đường dẫn nằm ngoài thư mục projects.".to_string());
    }
    let name = archived_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Tên mục không hợp lệ.".to_string())?
        .to_string();

    let archived_str = archived_path.to_string_lossy().to_string();
    let dest = state
        .archive_history
        .get(&archived_str)
        .map(|r| PathBuf::from(&r.original_path))
        .unwrap_or_else(|| cfg.projects_root.join(&name));

    if dest.exists() {
        return Err(format!(
            "Vị trí đích \"{}\" đã tồn tại. Không ghi đè để tránh mất dữ liệu.",
            dest.display()
        ));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Không tạo được thư mục đích: {e}"))?;
    }

    fs::rename(archived_path, &dest).map_err(|e| format!("Không khôi phục được: {e}"))?;

    let dest_str = dest.to_string_lossy().to_string();
    if let Some(sz) = state.size_cache.remove(&archived_str) {
        state.size_cache.insert(dest_str, sz);
    }
    state.archive_history.remove(&archived_str);
    let meta = state.meta_by_name.entry(name).or_default();
    meta.status = Some("active".to_string());

    state.save(&cfg.state_file)?;
    Ok(dest)
}

/// Đưa an toàn vào Thùng rác macOS (Finder Trash — có thể Put Back), KHÔNG dùng rm -rf
pub fn move_to_trash(
    cfg: &AppConfig,
    state: &mut PersistedState,
    target_path: &Path,
) -> Result<(), String> {
    if !cfg.is_within_projects_root(target_path) {
        return Err("Đường dẫn nằm ngoài thư mục projects — từ chối xóa.".to_string());
    }
    let path_str = target_path.to_string_lossy().to_string();
    trash::delete(target_path).map_err(|e| format!("Không chuyển được vào Thùng rác: {e}"))?;
    state.size_cache.remove(&path_str);
    state.archive_history.remove(&path_str);
    let _ = state.save(&cfg.state_file);
    Ok(())
}

/// Tạo thư mục thử nghiệm mới trong ~/Desktop/projects/_scratch/<name> để giữ tầng gốc luôn sạch
pub fn create_scratch_folder(cfg: &AppConfig, raw_name: &str) -> Result<PathBuf, String> {
    let clean: String = raw_name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches(|c| c == '-' || c == '_').to_string();
    if clean.is_empty() {
        return Err("Vui lòng nhập tên thư mục nháp hợp lệ.".to_string());
    }
    let scratch_root = cfg.scratch_root();
    fs::create_dir_all(&scratch_root)
        .map_err(|e| format!("Không tạo được thư mục _scratch: {e}"))?;
    let target = scratch_root.join(&clean);
    if target.exists() {
        return Err(format!("Trong _scratch đã có thư mục \"{clean}\"."));
    }
    fs::create_dir_all(&target).map_err(|e| format!("Không tạo được thư mục mới: {e}"))?;
    Ok(target)
}

/// Mở URL web (GitHub/GitLab/domain) an toàn trên trình duyệt mặc định
pub fn open_web_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("Chỉ hỗ trợ mở liên kết http:// hoặc https://.".to_string());
    }
    run_ok("open", &[trimmed])?;
    Ok(format!("Đã mở {trimmed}"))
}

/// Chạy một lệnh trong Terminal tại thư mục dự án (dùng cho nút ▶ Chạy lệnh của AI Card)
pub fn run_shell_in_project_terminal(
    cfg: &AppConfig,
    project_path: &Path,
    command: &str,
) -> Result<String, String> {
    if !cfg.is_within_projects_root(project_path) {
        return Err("Đường dẫn nằm ngoài thư mục projects.".to_string());
    }
    let dir = if project_path.is_dir() {
        project_path.to_path_buf()
    } else {
        project_path.parent().unwrap_or(project_path).to_path_buf()
    };
    let clean_cmd = command.trim();
    if clean_cmd.is_empty() || clean_cmd.contains('\n') || clean_cmd.contains('\r') {
        return Err("Lệnh chạy không hợp lệ.".to_string());
    }
    let dir_escaped = dir.to_string_lossy().replace('\'', "'\\''");
    let full_cmd = format!("cd '{}' && {}", dir_escaped, clean_cmd);
    let as_escaped = full_cmd.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
        as_escaped
    );
    let status = Command::new("osascript")
        .args(["-e", &script])
        .status()
        .map_err(|e| format!("Không mở được Terminal: {e}"))?;
    if status.success() {
        Ok(format!("Đang chạy lệnh trong Terminal: {clean_cmd}"))
    } else {
        Err("AppleScript không thực thi được lệnh Terminal.".to_string())
    }
}

/// Đưa 1 thư mục build/cache tái sinh được (node_modules, target, .venv, dist, build...) vào Thùng rác macOS
pub fn trash_reclaimable_subpath(cfg: &AppConfig, target_path: &Path) -> Result<(), String> {
    if !cfg.is_within_projects_root(target_path) {
        return Err("Đường dẫn nằm ngoài thư mục projects.".to_string());
    }
    let name = target_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let allowed = matches!(
        name.as_str(),
        "node_modules"
            | "target"
            | ".venv"
            | "venv"
            | "__pycache__"
            | ".next"
            | ".nuxt"
            | "dist"
            | "build"
            | ".gradle"
            | "pods"
            | "deriveddata"
            | ".turbo"
            | ".parcel-cache"
            | "bin"
            | "obj"
    );
    if !allowed {
        return Err(format!(
            "Thư mục \"{name}\" không thuộc nhóm build/cache tái sinh được."
        ));
    }
    trash::delete(target_path).map_err(|e| format!("Không đưa được vào Thùng rác: {e}"))
}

/// Mở chính xác 1 file tại dòng cụ thể trong VS Code (fallback sang open mặc định)
pub fn open_file_at_line(cfg: &AppConfig, file_path: &Path, line_no: usize) -> Result<String, String> {
    let within_proj = cfg.is_within_projects_root(file_path);
    let within_brain = fs::canonicalize(file_path)
        .ok()
        .and_then(|c| fs::canonicalize(&cfg.brain_dir).ok().map(|b| c.starts_with(b)))
        .unwrap_or(false);
    if !within_proj && !within_brain {
        return Err("Tệp nằm ngoài phạm vi ~/Desktop/projects và ~/brain.".to_string());
    }
    let spec = format!("{}:{}", file_path.display(), line_no.max(1));
    if Command::new("code").args(["-g", &spec]).spawn().is_ok() {
        return Ok(format!("Đã mở {} dòng {}", file_path.file_name().and_then(|s| s.to_str()).unwrap_or("tệp"), line_no));
    }
    run_ok("open", &[file_path.to_string_lossy().as_ref()])?;
    Ok("Đã mở tệp".to_string())
}

/// Mở phiên SSH an toàn trong Terminal tới host đã cấu hình (chỉ chấp nhận ký tự hợp lệ của host SSH)
pub fn open_ssh_in_terminal(ssh_target: &str) -> Result<String, String> {
    let clean = ssh_target.trim();
    if clean.is_empty()
        || clean.len() > 80
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'))
    {
        return Err("Đích SSH không hợp lệ.".to_string());
    }
    let script = format!(
        "tell application \"Terminal\"\nactivate\ndo script \"ssh {}\"\nend tell",
        clean
    );
    run_ok("osascript", &["-e", &script])?;
    Ok(format!("Đang mở SSH tới {clean} trong Terminal"))
}
