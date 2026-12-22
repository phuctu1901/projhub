use crate::inventory::inventory;
use crate::live::{HealthResult, VpsTelemetry};
use crate::scanner::ProjectEntry;
use chrono::Local;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshHostEntry {
    pub host: String,
    pub aliases: Vec<String>,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    pub host_key_alias: Option<String>,
    pub ssh_cmd: String,
    /// Tên mDNS (.local) để dò lại IP DHCP, lấy từ kho dữ liệu riêng
    #[serde(default)]
    pub mdns_host: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshKeyInfo {
    pub name: String,
    pub path: String,
    pub pub_path: Option<String>,
    pub algorithm: String,
    pub bits: String,
    pub fingerprint: String,
    pub comment: String,
    pub public_key: Option<String>,
    pub perm_octal: String,
    pub perm_ok: bool,
    pub used_by_hosts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerNode {
    pub id: String,
    pub name: String,
    pub zone: String, // "vps_online" | "homelab_pve" | "homelab_vm" | "workstation" | "local_mac"
    pub parent_id: Option<String>,
    pub vmid: Option<String>,
    pub ip_primary: String,
    pub ip_alt: Option<String>,
    pub ssh_target: Option<String>,
    pub ssh_alias: Option<String>,
    pub ssh_key: Option<String>,
    pub os: String,
    pub specs: String,
    pub gpu: Option<String>,
    pub role: String,
    pub services: Vec<String>,
    pub domains: Vec<String>,
    pub linked_projects: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnsProbeResult {
    pub host: String,
    pub ips: Vec<String>,
    pub cname: Option<String>,
    pub via_cloudflare: bool,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainRecord {
    pub fqdn: String,
    pub root_domain: String,
    pub is_subdomain: bool,
    pub target_server: String,
    pub service_port: String,
    pub routing_via: String, // "Nginx + Cloudflare" | "Cloudflare Tunnel" | "Nginx Direct" | "DNS pending"
    pub status: String,
    pub project_name: Option<String>,
    pub project_path: Option<String>,
    pub url: String,
    pub health: Option<HealthResult>,
    pub dns: Option<DnsProbeResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainGroup {
    pub root_domain: String,
    pub count: usize,
    pub live_count: usize,
    pub records: Vec<DomainRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfraHubPayload {
    pub servers: Vec<ServerNode>,
    pub ssh_hosts: Vec<SshHostEntry>,
    pub ssh_keys: Vec<SshKeyInfo>,
    pub domain_groups: Vec<DomainGroup>,
    pub total_domains: usize,
    pub telemetry: Vec<VpsTelemetry>,
}

fn ssh_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/"))
        .join(".ssh")
}

/// Đọc toàn bộ các khối `Host` từ ~/.ssh/config (chỉ đọc metadata cấu hình, không đọc private key)
pub fn parse_ssh_config() -> Vec<SshHostEntry> {
    let cfg_path = ssh_dir().join("config");
    let Ok(raw) = fs::read_to_string(&cfg_path) else {
        return Vec::new();
    };

    let mut entries: Vec<SshHostEntry> = Vec::new();
    let mut cur: Option<SshHostEntry> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('=')
            .trim()
            .to_string();
        if val.is_empty() {
            continue;
        }

        if key == "host" {
            if let Some(done) = cur.take() {
                if done.host != "*" {
                    entries.push(done);
                }
            }
            let aliases: Vec<String> = val.split_whitespace().map(|s| s.to_string()).collect();
            let primary = aliases.first().cloned().unwrap_or_else(|| val.clone());
            cur = Some(SshHostEntry {
                ssh_cmd: format!("ssh {primary}"),
                mdns_host: inventory().mdns_hosts.get(&primary).cloned(),
                host: primary,
                aliases,
                hostname: String::new(),
                user: String::new(),
                port: 22,
                identity_file: None,
                proxy_jump: None,
                host_key_alias: None,
            });
        } else if let Some(ref mut e) = cur {
            match key.as_str() {
                "hostname" => e.hostname = val,
                "user" => e.user = val,
                "port" => {
                    if let Ok(p) = val.parse::<u16>() {
                        e.port = p;
                    }
                }
                "identityfile" => e.identity_file = Some(val),
                "proxyjump" => e.proxy_jump = Some(val),
                "hostkeyalias" => e.host_key_alias = Some(val),
                _ => {}
            }
        }
    }
    if let Some(done) = cur.take() {
        if done.host != "*" {
            entries.push(done);
        }
    }

    entries
}

/// Quét danh sách SSH Keys trong ~/.ssh/ (CHỈ đọc metadata + .pub + SHA256 fingerprint, TUYỆT ĐỐI không đọc private key)
pub fn scan_ssh_keys(hosts: &[SshHostEntry]) -> Vec<SshKeyInfo> {
    let dir = ssh_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut pub_files: HashSet<String> = HashSet::new();
    let mut priv_candidates: Vec<(String, PathBuf, u32)> = Vec::new();

    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let Ok(md) = entry.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        if name.ends_with(".pub") {
            pub_files.insert(name);
            continue;
        }
        // Skip non-key files in ~/.ssh/
        if name == "config"
            || name.starts_with("config.")
            || name.starts_with("known_hosts")
            || name == "authorized_keys"
            || name.starts_with('.')
            || name.ends_with(".bak")
            || name.ends_with(".old")
        {
            continue;
        }
        let mode = md.permissions().mode() & 0o777;
        priv_candidates.push((name, path, mode));
    }

    priv_candidates.sort_by(|a, b| a.0.cmp(&b.0));

    let mut keys = Vec::new();
    for (name, path, mode) in priv_candidates {
        let pub_name = format!("{name}.pub");
        let has_pub = pub_files.contains(&pub_name);
        let pub_path_buf = dir.join(&pub_name);
        let public_key = if has_pub {
            fs::read_to_string(&pub_path_buf)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        };

        // Run ssh-keygen -lf ONLY on .pub if available, else metadata fingerprint
        let fp_target = if has_pub { &pub_path_buf } else { &path };
        let (bits, fingerprint, comment, algorithm) = Command::new("ssh-keygen")
            .args(["-lf", fp_target.to_string_lossy().as_ref()])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_keygen_lf(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_else(|| ("-".into(), "-".into(), "".into(), "UNKNOWN".into()));

        // Only include valid SSH keys (filter random stray files if any)
        if !has_pub && fingerprint == "-" {
            continue;
        }

        let perm_octal = format!("{mode:03o}");
        let perm_ok = (mode & 0o077) == 0;

        let used_by_hosts: Vec<String> = hosts
            .iter()
            .filter(|h| {
                h.identity_file
                    .as_deref()
                    .map(|id| id.ends_with(&format!("/{name}")) || id.ends_with(&name))
                    .unwrap_or(false)
            })
            .map(|h| h.host.clone())
            .collect();

        keys.push(SshKeyInfo {
            name: name.clone(),
            path: format!("~/.ssh/{name}"),
            pub_path: if has_pub {
                Some(format!("~/.ssh/{pub_name}"))
            } else {
                None
            },
            algorithm,
            bits,
            fingerprint,
            comment,
            public_key,
            perm_octal,
            perm_ok,
            used_by_hosts,
        });
    }

    keys
}

fn parse_keygen_lf(line: &str) -> (String, String, String, String) {
    // Format: "256 SHA256:xxxx comment words (ED25519)"
    let t = line.trim();
    let algo = t
        .rsplit_once('(')
        .map(|(_, r)| r.trim_end_matches(')').trim().to_string())
        .unwrap_or_else(|| "KEY".to_string());
    let without_algo = t
        .rsplit_once('(')
        .map(|(l, _)| l.trim())
        .unwrap_or(t);
    let mut parts = without_algo.splitn(3, char::is_whitespace);
    let bits = parts.next().unwrap_or("-").to_string();
    let fp = parts.next().unwrap_or("-").to_string();
    let comment = parts.next().unwrap_or("").trim().to_string();
    (bits, fp, comment, algo)
}

/// Kiểm tra kết nối SSH tới 1 alias/host (BatchMode=yes, timeout 3s)
pub fn test_ssh_connection(target: &str) -> Result<(bool, u64, String), String> {
    let clean = target.trim();
    if clean.is_empty()
        || clean.len() > 80
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'))
    {
        return Err("Đích SSH không hợp lệ.".to_string());
    }
    let start = Instant::now();
    let out = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=3",
            "-o",
            "StrictHostKeyChecking=accept-new",
            clean,
            "echo PROJHUB_OK",
        ])
        .output()
        .map_err(|e| format!("Không chạy được ssh: {e}"))?;
    let ms = start.elapsed().as_millis() as u64;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() && stdout.contains("PROJHUB_OK") {
        Ok((true, ms, format!("Kết nối OK ({ms}ms)")))
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = if stderr.contains("Permission denied") {
            "Từ chối SSH key / cần đúng IdentityFile".to_string()
        } else if stderr.contains("timed out") || stderr.contains("No route") {
            "Timeout / Không tới được IP".to_string()
        } else if stderr.contains("Connection refused") {
            "Cổng SSH bị từ chối".to_string()
        } else {
            stderr.lines().next().unwrap_or("Không kết nối được").chars().take(90).collect()
        };
        Ok((false, ms, msg))
    }
}

/// Thêm hoặc cập nhật 1 Host block vào ~/.ssh/config (tự sao lưu .bak trước khi ghi)
pub fn save_ssh_host_entry(
    host: &str,
    hostname: &str,
    user: &str,
    port: u16,
    identity_file: &str,
    proxy_jump: &str,
) -> Result<String, String> {
    let clean_token = |s: &str| {
        let t = s.trim();
        !t.contains('\n') && !t.contains('\r') && !t.contains(';')
    };
    let h = host.trim();
    let hn = hostname.trim();
    let u = user.trim();
    if h.is_empty() || hn.is_empty() || !clean_token(h) || !clean_token(hn) || !clean_token(u) {
        return Err("Host và HostName không hợp lệ.".to_string());
    }
    if !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err("Tên Host alias chỉ được gồm chữ, số, '-', '_', '.'.".to_string());
    }

    let dir = ssh_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Không tạo được ~/.ssh: {e}"))?;
    let cfg_path = dir.join("config");
    let existing = fs::read_to_string(&cfg_path).unwrap_or_default();

    // Backup before modifying
    if !existing.is_empty() {
        let bak_name = format!("config.bak-projhub-{}", Local::now().format("%Y%m%d-%H%M%S"));
        let _ = fs::write(dir.join(bak_name), &existing);
    }

    let mut block = format!("Host {h}\n    HostName {hn}\n");
    if !u.is_empty() {
        block.push_str(&format!("    User {u}\n"));
    }
    if port != 22 && port > 0 {
        block.push_str(&format!("    Port {port}\n"));
    }
    if !identity_file.trim().is_empty() && clean_token(identity_file) {
        block.push_str(&format!("    IdentityFile {}\n", identity_file.trim()));
        block.push_str("    IdentitiesOnly yes\n");
    }
    if !proxy_jump.trim().is_empty() && clean_token(proxy_jump) {
        block.push_str(&format!("    ProxyJump {}\n", proxy_jump.trim()));
    }

    // Replace existing exact `Host <h>` block if present, else append cleanly
    let mut out_lines: Vec<String> = Vec::new();
    let mut replaced = false;
    let mut skipping = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.to_ascii_lowercase().starts_with("host ") {
            let host_vals: Vec<&str> = trimmed[5..].split_whitespace().collect();
            if host_vals.len() == 1 && host_vals[0] == h {
                if !replaced {
                    out_lines.push(block.trim_end().to_string());
                    replaced = true;
                }
                skipping = true;
                continue;
            } else {
                skipping = false;
            }
        }
        if !skipping {
            out_lines.push(line.to_string());
        }
    }
    if !replaced {
        if !out_lines.is_empty() && !out_lines.last().map(|l| l.is_empty()).unwrap_or(true) {
            out_lines.push(String::new());
        }
        out_lines.push(block.trim_end().to_string());
    }

    let final_text = format!("{}\n", out_lines.join("\n"));
    let tmp = dir.join("config.tmp");
    fs::write(&tmp, final_text).map_err(|e| format!("Không ghi được config tạm: {e}"))?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &cfg_path).map_err(|e| format!("Không lưu được ~/.ssh/config: {e}"))?;
    Ok(if replaced {
        format!("Đã cập nhật Host {h} trong ~/.ssh/config")
    } else {
        format!("Đã thêm Host {h} vào ~/.ssh/config")
    })
}

/// Sinh cặp SSH key Ed25519 mới trong ~/.ssh/ (không ghi đè key có sẵn)
pub fn generate_ed25519_key(name: &str, comment: &str) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty()
        || clean.len() > 48
        || !clean.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err("Tên key chỉ được chứa chữ, số, '_' và '-' (vd: id_ed25519_vps_moi).".to_string());
    }
    let dir = ssh_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Không tạo được ~/.ssh: {e}"))?;
    let key_path = dir.join(clean);
    if key_path.exists() {
        return Err(format!("Key ~/.ssh/{clean} đã tồn tại — từ chối ghi đè."));
    }
    let cmt = if comment.trim().is_empty() {
        format!("{clean}@projhub")
    } else {
        comment.trim().to_string()
    };
    let out = Command::new("ssh-keygen")
        .args([
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            &cmt,
            "-f",
            key_path.to_string_lossy().as_ref(),
        ])
        .output()
        .map_err(|e| format!("Không chạy được ssh-keygen: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ssh-keygen lỗi: {}", err.trim()));
    }
    let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
    Ok(format!("Đã tạo cặp khóa Ed25519 ~/.ssh/{clean}"))
}

/// Tra cứu song song DNS (A + CNAME) cho danh sách domain/subdomain
pub fn probe_dns_parallel(fqdns: Vec<String>) -> HashMap<String, DnsProbeResult> {
    let unique: Vec<String> = fqdns
        .into_iter()
        .filter(|h| h.contains('.') && !h.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    unique
        .into_par_iter()
        .map(|host| {
            let ips = Command::new("dig")
                .args(["+short", "+time=2", "+tries=1", "A", &host])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| l.chars().all(|c| c.is_ascii_digit() || c == '.') && l.contains('.'))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            let cname = Command::new("dig")
                .args(["+short", "+time=2", "+tries=1", "CNAME", &host])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .map(|l| l.trim().trim_end_matches('.').to_string())
                        .find(|l| !l.is_empty())
                });

            let via_cloudflare = ips.iter().any(|ip| is_cloudflare_ip(ip))
                || cname
                    .as_deref()
                    .map(|c| c.contains("cfargotunnel.com") || c.contains("cloudflare"))
                    .unwrap_or(false);

            let ok = !ips.is_empty() || cname.is_some();
            (
                host.clone(),
                DnsProbeResult {
                    host,
                    ips,
                    cname,
                    via_cloudflare,
                    ok,
                },
            )
        })
        .collect()
}

fn is_cloudflare_ip(ip: &str) -> bool {
    ip.starts_with("104.21.")
        || ip.starts_with("104.26.")
        || ip.starts_with("104.18.")
        || ip.starts_with("172.67.")
        || ip.starts_with("188.114.")
        || ip.starts_with("162.159.")
}

/// Dựng toàn bộ kho Hạ tầng (VPS Online + Homelab Proxmox/VM/CT + Workstations + Mac + SSH + Domain/Subdomain)
pub fn build_infra_hub(
    projects: &[ProjectEntry],
    health_map: &HashMap<String, HealthResult>,
    dns_map: &HashMap<String, DnsProbeResult>,
    telemetry: &[VpsTelemetry],
) -> InfraHubPayload {
    let ssh_hosts = parse_ssh_config();
    let ssh_keys = scan_ssh_keys(&ssh_hosts);

    let mut servers = build_known_servers(&ssh_hosts, projects);
    // Append any custom SSH hosts from ~/.ssh/config not yet represented in known servers
    let known_ips_and_aliases: HashSet<String> = servers
        .iter()
        .flat_map(|s| {
            let mut v = vec![s.ip_primary.clone()];
            if let Some(a) = &s.ip_alt { v.push(a.clone()); }
            if let Some(al) = &s.ssh_alias { v.push(al.clone()); }
            v
        })
        .collect();

    for sh in &ssh_hosts {
        let already = sh.aliases.iter().any(|a| known_ips_and_aliases.contains(a))
            || known_ips_and_aliases.contains(&sh.hostname);
        if !already && !sh.hostname.is_empty() {
            let is_local = sh.hostname.starts_with("10.")
                || sh.hostname.starts_with("192.168.")
                || sh.hostname.starts_with("100.");
            servers.push(ServerNode {
                id: format!("ssh-{}", sh.host),
                name: sh.host.clone(),
                zone: if is_local { "workstation".into() } else { "vps_online".into() },
                parent_id: None,
                vmid: None,
                ip_primary: sh.hostname.clone(),
                ip_alt: None,
                ssh_target: Some(sh.host.clone()),
                ssh_alias: Some(sh.host.clone()),
                ssh_key: sh.identity_file.clone(),
                os: "SSH Host".into(),
                specs: format!("User: {} · Port {}", if sh.user.is_empty() { "-" } else { &sh.user }, sh.port),
                gpu: None,
                role: "Từ ~/.ssh/config".into(),
                services: Vec::new(),
                domains: Vec::new(),
                linked_projects: Vec::new(),
                notes: String::new(),
            });
        }
    }

    let domain_groups = build_domain_groups(projects, health_map, dns_map);
    let total_domains = domain_groups.iter().map(|g| g.count).sum();

    InfraHubPayload {
        servers,
        ssh_hosts,
        ssh_keys,
        domain_groups,
        total_domains,
        telemetry: telemetry.to_vec(),
    }
}

fn find_linked_projects(projects: &[ProjectEntry], needles: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for p in projects {
        if p.kind != "dir" || p.is_archived {
            continue;
        }
        let mut hit = false;
        if let Some(card) = &p.card {
            for d in &card.deployments {
                let hay = format!("{} {} {}", d.target, d.service, d.url.as_deref().unwrap_or("")).to_lowercase();
                if needles.iter().any(|n| hay.contains(n)) {
                    hit = true;
                    break;
                }
            }
        }
        if !hit {
            if let Some(deep) = &p.deep {
                for h in &deep.outbound_hosts {
                    let hl = h.to_lowercase();
                    if needles.iter().any(|n| hl.contains(n)) {
                        hit = true;
                        break;
                    }
                }
            }
        }
        if hit && !out.contains(&p.name) {
            out.push(p.name.clone());
        }
    }
    out.sort();
    out
}

fn build_known_servers(ssh_hosts: &[SshHostEntry], projects: &[ProjectEntry]) -> Vec<ServerNode> {
    let key_for = |alias: &str| -> Option<String> {
        ssh_hosts
            .iter()
            .find(|h| h.aliases.iter().any(|a| a == alias))
            .and_then(|h| h.identity_file.clone())
    };

    inventory()
        .servers
        .iter()
        .map(|d| {
            let needles: Vec<&str> = d.link_needles.iter().map(String::as_str).collect();
            ServerNode {
                id: d.id.clone(),
                name: d.name.clone(),
                zone: d.zone.clone(),
                parent_id: d.parent_id.clone(),
                vmid: d.vmid.clone(),
                ip_primary: d.ip_primary.clone(),
                ip_alt: d.ip_alt.clone(),
                ssh_target: d.ssh_target.clone(),
                ssh_alias: d.ssh_alias.clone(),
                ssh_key: d
                    .ssh_alias
                    .as_deref()
                    .and_then(|alias| key_for(alias))
                    .or_else(|| d.ssh_key.clone()),
                os: d.os.clone(),
                specs: d.specs.clone(),
                gpu: d.gpu.clone(),
                role: d.role.clone(),
                services: d.services.clone(),
                domains: d.domains.clone(),
                linked_projects: if needles.is_empty() {
                    Vec::new()
                } else {
                    find_linked_projects(projects, &needles)
                },
                notes: d.notes.clone(),
            }
        })
        .collect()
}

fn build_domain_groups(
    projects: &[ProjectEntry],
    health_map: &HashMap<String, HealthResult>,
    dns_map: &HashMap<String, DnsProbeResult>,
) -> Vec<DomainGroup> {
    let mut by_fqdn: BTreeMap<String, DomainRecord> = BTreeMap::new();

    // 1. Seed the routing table declared in the user's inventory
    let curated = &inventory().domains;

    let name_to_path: HashMap<String, String> = projects
        .iter()
        .map(|p| (p.name.to_lowercase(), p.path.clone()))
        .collect();

    for d in curated {
        let (fqdn, target, svc, routing, status) = (
            d.fqdn.as_str(),
            d.target.as_str(),
            d.service.as_str(),
            d.routing.as_str(),
            d.status.as_str(),
        );
        let proj_opt = d.project.as_deref();
        let root = extract_root_domain(fqdn);
        let url = format!("https://{fqdn}");
        let health = health_map
            .get(&url)
            .or_else(|| health_map.get(&format!("https://{fqdn}/")))
            .cloned();
        let dns = dns_map.get(fqdn).cloned();
        let proj_path = proj_opt.and_then(|n| name_to_path.get(&n.to_lowercase()).cloned());
        by_fqdn.insert(
            fqdn.to_string(),
            DomainRecord {
                fqdn: fqdn.to_string(),
                is_subdomain: fqdn != root,
                root_domain: root,
                target_server: target.to_string(),
                service_port: svc.to_string(),
                routing_via: routing.to_string(),
                status: status.to_string(),
                project_name: proj_opt.map(|s| s.to_string()),
                project_path: proj_path,
                url,
                health,
                dns,
            },
        );
    }

    // 2. Merge any additional deployment URLs from all .projhub.json cards
    for p in projects {
        let Some(card) = &p.card else { continue };
        for dep in &card.deployments {
            let Some(u) = dep.url.as_deref() else { continue };
            let Some(fqdn) = extract_host_from_url(u) else { continue };
            if fqdn.chars().all(|c| c.is_ascii_digit() || c == '.')
                || fqdn.contains("apple.com")
                || fqdn.contains("microsoft.com")
                || fqdn.contains("github.com")
            {
                continue;
            }
            if let Some(existing) = by_fqdn.get_mut(&fqdn) {
                if existing.project_name.is_none() {
                    existing.project_name = Some(p.name.clone());
                    existing.project_path = Some(p.path.clone());
                }
                if existing.health.is_none() {
                    existing.health = health_map.get(u).cloned();
                }
                continue;
            }
            let root = extract_root_domain(&fqdn);
            by_fqdn.insert(
                fqdn.clone(),
                DomainRecord {
                    fqdn: fqdn.clone(),
                    is_subdomain: fqdn != root,
                    root_domain: root,
                    target_server: dep.target.clone(),
                    service_port: dep.service.clone(),
                    routing_via: if inventory().tunnel_domains.iter().any(|t| fqdn.ends_with(t.as_str())) {
                        "Cloudflare Tunnel".into()
                    } else {
                        "Nginx / Reverse Proxy".into()
                    },
                    status: if dep.status.is_empty() { "live".into() } else { dep.status.clone() },
                    project_name: Some(p.name.clone()),
                    project_path: Some(p.path.clone()),
                    url: u.to_string(),
                    health: health_map.get(u).cloned(),
                    dns: dns_map.get(&fqdn).cloned(),
                },
            );
        }
    }

    // Group by root_domain
    let mut grouped: BTreeMap<String, Vec<DomainRecord>> = BTreeMap::new();
    for (_, rec) in by_fqdn {
        grouped.entry(rec.root_domain.clone()).or_default().push(rec);
    }

    let mut groups: Vec<DomainGroup> = grouped
        .into_iter()
        .map(|(root_domain, mut records)| {
            records.sort_by(|a, b| a.is_subdomain.cmp(&b.is_subdomain).then_with(|| a.fqdn.cmp(&b.fqdn)));
            let live_count = records.iter().filter(|r| r.status == "live").count();
            let count = records.len();
            DomainGroup {
                root_domain,
                count,
                live_count,
                records,
            }
        })
        .collect();

    groups.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.root_domain.cmp(&b.root_domain)));
    groups
}

fn extract_host_from_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host_port = rest.split('/').next()?;
    let host = host_port.split(':').next()?.trim().to_lowercase();
    if host.contains('.') {
        Some(host)
    } else {
        None
    }
}

fn extract_root_domain(fqdn: &str) -> String {
    let parts: Vec<&str> = fqdn.split('.').collect();
    if parts.len() >= 2 {
        format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else {
        fqdn.to_string()
    }
}

/// Tự dò IP DHCP hiện tại qua mDNS (.local) và cập nhật thẳng HostName trong ~/.ssh/config (có sao lưu .bak)
pub fn resolve_mdns_and_update_ssh(alias: &str, mdns_host: &str) -> Result<(String, String), String> {
    let clean_alias = alias.trim();
    let clean_mdns = mdns_host.trim();
    if clean_alias.is_empty()
        || clean_mdns.is_empty()
        || !clean_mdns
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        return Err("Tên alias hoặc mDNS host không hợp lệ.".to_string());
    }

    // Try dscacheutil first (instant macOS mDNS resolver), then ping -c 1 -t 2
    let mut found_ip: Option<String> = Command::new("dscacheutil")
        .args(["-q", "host", "-a", "name", clean_mdns])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .find_map(|l| l.trim().strip_prefix("ip_address:").map(|s| s.trim().to_string()))
                .filter(|ip| ip.contains('.') && ip.chars().all(|c| c.is_ascii_digit() || c == '.'))
        });

    if found_ip.is_none() {
        found_ip = Command::new("ping")
            .args(["-c", "1", "-t", "2", clean_mdns])
            .output()
            .ok()
            .and_then(|o| {
                let text = String::from_utf8_lossy(&o.stdout);
                let first = text.lines().next()?;
                let inside = first.split('(').nth(1)?.split(')').next()?.trim();
                if inside.contains('.') && inside.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    Some(inside.to_string())
                } else {
                    None
                }
            });
    }

    let ip = found_ip.ok_or_else(|| {
        format!("Không phân giải được {clean_mdns} (máy đang tắt hoặc khác mạng LAN).")
    })?;

    // Preserve existing user/port/key of this alias in ~/.ssh/config
    let existing = parse_ssh_config()
        .into_iter()
        .find(|h| h.host == clean_alias || h.aliases.iter().any(|a| a == clean_alias));
    let (user, port, key, jump) = match existing {
        Some(h) => (
            h.user,
            h.port,
            h.identity_file.unwrap_or_default(),
            h.proxy_jump.unwrap_or_default(),
        ),
        None => (String::new(), 22, String::new(), String::new()),
    };

    let msg = save_ssh_host_entry(clean_alias, &ip, &user, port, &key, &jump)?;
    Ok((ip, msg))
}
