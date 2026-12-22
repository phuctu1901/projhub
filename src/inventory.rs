//! Kho dữ liệu riêng của từng người dùng: máy chủ, tên miền, đích đo SSH và quy tắc gom nhóm dự án.
//!
//! Mã nguồn không chứa dữ liệu hạ tầng thật. Mọi thứ được nạp một lần lúc khởi động từ
//! `~/.config/projhub/inventory.json` (hoặc đường dẫn trong biến môi trường `PROJHUB_INVENTORY`).
//! Thiếu tệp thì ứng dụng vẫn chạy, chỉ còn các máy chủ tự dò từ `~/.ssh/config`.
//! Xem `inventory.example.json` ở gốc repo để biết định dạng.

use crate::analyzer::InfraNodeDef;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Inventory {
    /// Nút hạ tầng dùng để nhận diện dự án nào đang gọi tới máy nào (khớp chuỗi trong mã nguồn/cấu hình).
    pub infra_nodes: Vec<InfraNodeDef>,
    /// Danh sách máy chủ hiển thị ở Trung tâm Hạ tầng.
    pub servers: Vec<ServerDef>,
    /// Bảng định tuyến tên miền / subdomain đã biết.
    pub domains: Vec<DomainDef>,
    /// Máy Linux được đo RAM / ổ đĩa chỉ-đọc qua SSH.
    pub telemetry_targets: Vec<TelemetryTarget>,
    /// Tên miền gốc đi qua Cloudflare Tunnel (để gắn nhãn định tuyến).
    pub tunnel_domains: Vec<String>,
    /// Alias SSH -> tên mDNS (`.local`) cho máy có IP DHCP hay đổi.
    pub mdns_hosts: BTreeMap<String, String>,
    /// Gợi ý máy đích khi đồng bộ Hub sang máy build/test từ xa.
    pub remote_sync_targets: Vec<RemoteSyncTarget>,
    /// Tên gọi tắt của dự án lớn -> tên thư mục thật trong projects_root.
    pub hub_aliases: BTreeMap<String, String>,
    /// Dự án lớn được ghim làm Trọng tâm khi người dùng chưa chọn.
    pub default_focus_suite: Option<String>,
    /// Quy tắc gom dự án vào Dự án lớn, xét theo thứ tự, quy tắc khớp đầu tiên thắng.
    pub suite_rules: Vec<SuiteRule>,
    /// Từ khóa bổ sung cho từng phân loại ("experiments" | "research-re" | "work-ops" | "products").
    pub category_keywords: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ServerDef {
    pub id: String,
    pub name: String,
    /// "vps_online" | "homelab_pve" | "homelab_vm" | "workstation" | "local_mac"
    pub zone: String,
    pub parent_id: Option<String>,
    pub vmid: Option<String>,
    pub ip_primary: String,
    pub ip_alt: Option<String>,
    pub ssh_target: Option<String>,
    pub ssh_alias: Option<String>,
    /// Khóa dự phòng; khi có `ssh_alias` thì ưu tiên IdentityFile khai báo trong `~/.ssh/config`.
    pub ssh_key: Option<String>,
    pub os: String,
    pub specs: String,
    pub gpu: Option<String>,
    pub role: String,
    pub services: Vec<String>,
    pub domains: Vec<String>,
    /// Chuỗi (chữ thường) để tìm dự án liên quan trong thẻ triển khai và host đang gọi.
    pub link_needles: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DomainDef {
    pub fqdn: String,
    pub target: String,
    pub service: String,
    pub routing: String,
    pub status: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TelemetryTarget {
    pub id: String,
    pub label: String,
    pub ssh_target: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct RemoteSyncTarget {
    pub alias: String,
    pub label: String,
}

/// Mọi chuỗi so khớp viết chữ thường; tên dự án và brain slug được hạ chữ thường trước khi so.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SuiteRule {
    pub suite: String,
    pub name_equals: Vec<String>,
    pub name_contains: Vec<String>,
    pub name_starts_with: Vec<String>,
    pub brain_equals: Vec<String>,
    pub brain_contains: Vec<String>,
}

impl SuiteRule {
    pub fn matches(&self, name_lower: &str, brain_lower: &str) -> bool {
        self.name_equals.iter().any(|v| name_lower == v)
            || self.name_contains.iter().any(|v| name_lower.contains(v.as_str()))
            || self.name_starts_with.iter().any(|v| name_lower.starts_with(v.as_str()))
            || self.brain_equals.iter().any(|v| brain_lower == v)
            || self.brain_contains.iter().any(|v| brain_lower.contains(v.as_str()))
    }
}

impl Inventory {
    /// Từ khóa bổ sung của một phân loại (rỗng nếu người dùng không khai báo).
    pub fn extra_keywords(&self, category: &str) -> &[String] {
        self.category_keywords.get(category).map(Vec::as_slice).unwrap_or(&[])
    }
}

fn inventory_path() -> Option<PathBuf> {
    if let Some(p) = env::var_os("PROJHUB_INVENTORY") {
        return Some(PathBuf::from(p));
    }
    dirs::home_dir().map(|h| h.join(".config").join("projhub").join("inventory.json"))
}

fn parse(text: &str) -> Result<Inventory, serde_json::Error> {
    serde_json::from_str(text)
}

fn load() -> Inventory {
    let Some(path) = inventory_path() else {
        return Inventory::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return Inventory::default();
    };
    match parse(&text) {
        Ok(inv) => inv,
        Err(err) => {
            eprintln!("[WARN] Bỏ qua {} vì JSON không hợp lệ: {err}", path.display());
            Inventory::default()
        }
    }
}

/// Kho dữ liệu riêng, nạp một lần cho cả tiến trình (sửa tệp xong cần mở lại ứng dụng).
pub fn inventory() -> &'static Inventory {
    static INVENTORY: OnceLock<Inventory> = OnceLock::new();
    INVENTORY.get_or_init(load)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_file_parses_and_covers_every_section() {
        let inv = parse(include_str!("../inventory.example.json")).expect("inventory.example.json hợp lệ");
        assert!(!inv.infra_nodes.is_empty());
        assert!(!inv.servers.is_empty());
        assert!(!inv.domains.is_empty());
        assert!(!inv.telemetry_targets.is_empty());
        assert!(!inv.tunnel_domains.is_empty());
        assert!(!inv.mdns_hosts.is_empty());
        assert!(!inv.remote_sync_targets.is_empty());
        assert!(!inv.hub_aliases.is_empty());
        assert!(inv.default_focus_suite.is_some());
        assert!(!inv.suite_rules.is_empty());
        assert!(!inv.extra_keywords("products").is_empty());
    }

    #[test]
    fn missing_sections_fall_back_to_empty() {
        let inv = parse("{}").unwrap();
        assert!(inv.servers.is_empty());
        assert!(inv.extra_keywords("products").is_empty());
    }

    #[test]
    fn suite_rule_matches_each_kind_of_condition() {
        let rule = SuiteRule {
            suite: "Demo".into(),
            name_equals: vec!["exact".into()],
            name_contains: vec!["mid".into()],
            name_starts_with: vec!["pre".into()],
            brain_equals: vec!["note".into()],
            brain_contains: vec!["frag".into()],
        };
        assert!(rule.matches("exact", ""));
        assert!(rule.matches("a-mid-b", ""));
        assert!(rule.matches("prefix", ""));
        assert!(rule.matches("other", "note"));
        assert!(rule.matches("other", "a-frag-b"));
        assert!(!rule.matches("exactly-not", "notes"));
    }
}
