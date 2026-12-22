# ProjHub

Ứng dụng quản lý, phân loại và tra cứu dự án viết thuần Rust cho macOS: một binary vừa là app Desktop (`.app`, WKWebView gốc) vừa là CLI. ProjHub quét thư mục dự án (mặc định `~/Desktop/projects`) và kho ghi chú (mặc định `~/brain`), rồi cho bạn một nơi duy nhất để xem dự án nào đang nóng, đang vướng gì, triển khai ở đâu và đang gọi tới máy chủ nào.

## Tính năng chính

- **Dashboard**: độ nóng/nguội của dự án, Git chưa commit/chưa push, dung lượng có thể giải phóng, TODO đang mở.
- **Dự án lớn (suite)**: gom nhiều repo cùng hệ sinh thái, kèm Hub đa repo (`HUB.md`, `DECISIONS.md`) và kênh `BUS.jsonl` để các AI Agent trao đổi với nhau.
- **Hạ tầng & SSH**: danh sách máy chủ, `~/.ssh/config`, metadata khóa SSH (không bao giờ đọc private key), bảng tên miền kèm tra DNS và HTTP, đo RAM/ổ đĩa chỉ-đọc qua SSH.
- **Chỉ mục sâu**: Git đa repo/nhánh/worktree, host và dịch vụ mà mã nguồn đang gọi, cổng, biến môi trường (chỉ tên khóa), tài liệu.
- **Thẻ dự án `.projhub.json`**: tóm tắt một chạm cho người và AI Agent.
- **Tìm kiếm**: mờ, không phân biệt dấu tiếng Việt; gõ `?chuỗi` để tìm xuyên suốt mã nguồn và ghi chú.

## Cài đặt

Yêu cầu macOS và Rust (stable).

```bash
cargo build --release
./scripts/package-macos-app.sh   # đóng gói thành /Applications/ProjHub.app
```

Chạy trực tiếp không cần đóng gói: `cargo run` (mở app Desktop) hoặc `cargo run -- <lệnh>`.

## CLI

```bash
projhub                 # mở app Desktop
projhub index --force   # lập lại chỉ mục sâu
projhub ls [từ-khóa]    # liệt kê / tìm dự án
projhub stats           # thống kê tổng quan
projhub sync-brain      # xuất projects-index.md vào kho ghi chú
projhub card schema     # định dạng thẻ .projhub.json
projhub hub --help      # Hub cho dự án lớn đa repo
projhub bus --help      # kênh liên lạc giữa các AI Agent
```

## Cấu hình

Mọi cấu hình và trạng thái nằm trong `~/.config/projhub/`, không nằm trong repo.

| Tệp | Nội dung |
| --- | --- |
| `config.json` | `projects_root`, `brain_dir` (hoặc dùng biến môi trường `PROJHUB_ROOT`, `PROJHUB_BRAIN`) |
| `inventory.json` | Hạ tầng và quy tắc gom nhóm riêng của bạn (xem bên dưới) |
| `state.json`, `deep-index.json` | Trạng thái cá nhân và bộ đệm chỉ mục, do app tự ghi |

### Kho dữ liệu riêng `inventory.json`

Mã nguồn không chứa địa chỉ máy chủ hay tên dự án của ai cả. Phần đó bạn tự khai báo:

```bash
cp inventory.example.json ~/.config/projhub/inventory.json
```

Các mục trong tệp (mục nào cũng có thể bỏ trống):

- `infra_nodes`: chuỗi nhận diện (IP, alias SSH, tên miền) để biết dự án nào đang gọi tới máy nào.
- `servers`: máy chủ hiển thị ở Trung tâm Hạ tầng; `link_needles` là các chuỗi dùng để tìm dự án liên quan.
- `domains`: bảng định tuyến tên miền; `tunnel_domains`: tên miền gốc đi qua Cloudflare Tunnel.
- `telemetry_targets`: máy Linux được đo RAM/ổ đĩa qua SSH.
- `mdns_hosts`, `remote_sync_targets`, `hub_aliases`, `default_focus_suite`: tiện ích cho SSH và Hub.
- `suite_rules`: quy tắc gom dự án vào Dự án lớn, xét theo thứ tự, viết chữ thường.
- `category_keywords`: từ khóa bổ sung cho phân loại `experiments` (khớp đầu tên), `research-re`, `work-ops`, `products` (khớp bất kỳ đâu trong tên).

Thiếu tệp này app vẫn chạy và tự lấy danh sách máy từ `~/.ssh/config`. Tệp được nạp một lần lúc khởi động, sửa xong cần mở lại app. Có thể trỏ sang tệp khác bằng biến môi trường `PROJHUB_INVENTORY`.

## Bảo mật

- Giao diện được phục vụ qua HTTP loopback (`127.0.0.1`, cổng ngẫu nhiên) và mọi API yêu cầu token ngẫu nhiên sinh mới mỗi phiên.
- Đừng commit `inventory.json` hay `.projhub.json`; cả hai đã nằm trong `.gitignore`.
