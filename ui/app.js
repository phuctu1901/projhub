(() => {
  const TOKEN = window.__PROJHUB_TOKEN__ || "";

  const CAT_LABELS = {
    "work-ops": "Nghiệp vụ & VPS",
    products: "Sản phẩm & App",
    "research-re": "RE / OSINT / Bảo mật",
    experiments: "Thử nghiệm & Nháp",
    loose: "Tệp lẻ & Nén",
    other: "Khác",
  };

  const FRESH_META = {
    hot: { label: "Đang nóng", color: "#ea580c", cls: "age-hot" },
    recent: { label: "Gần đây", color: "#16a34a", cls: "age-recent" },
    cooling: { label: "Tạm nguội", color: "#d97706", cls: "age-cooling" },
    frozen: { label: "Đóng băng", color: "#0891b2", cls: "age-frozen" },
    dormant: { label: "Ngủ đông", color: "#64748b", cls: "age-dormant" },
  };

  const DEP_ENV_LABELS = {
    production: "PROD",
    staging: "STAGING",
    homelab: "HOMELAB",
    store: "STORE",
    device: "DEVICE",
    local: "LOCAL",
  };

  let payloadCache = null;
  let allProjects = [];
  let filteredProjects = [];
  let selectedPath = null;
  let activeMode = "dashboard";
  let activeView = "all";
  let activeCategory = "all";
  let activeTech = "all";
  let sortMode = "recent";
  let searchQuery = "";
  let activeTab = "card";
  let currentPreview = null;
  let selectedTopoKey = null;
  let infraData = null;
  let activeInfraTab = "servers";
  let serverZoneFilter = "all";
  let domainFilterQuery = "";
  let sshTestStatus = {}; // host -> { connected, note }
  let selectedSuiteName = null;
  let activeMegaHub = null;
  let activeMegaPath = null;
  let activeSubRepoDetail = null;
  let activeSubRepoTab = "git";
  let editingNoteFile = null; // { path, file, content }
  let lastRevision = 0;
  let revPollTimer = null;
  let runningServers = [];
  let activeAgents = [];
  let selectedCaches = new Set(); // key: sub_path
  let selectedLoose = new Set();  // key: path
  let selectedDormant = new Set(); // key: path
  let cmdkOpen = false;
  let cmdkIdx = 0;
  let cmdkItems = [];
  let codeSearchTimer = null;
  let codeSearchCache = null; // { query, result }
  let codeSearchLoading = false;
  let pollTimer = null;
  let toastTimer = null;

  const $ = (id) => document.getElementById(id);

  function initTheme() {
    const saved = localStorage.getItem("projhub_theme");
    const prefersDark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    document.documentElement.setAttribute("data-theme", saved || (prefersDark ? "dark" : "light"));
  }
  initTheme();
  $("themeToggleBtn").addEventListener("click", () => {
    const cur = document.documentElement.getAttribute("data-theme") || "light";
    const next = cur === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    localStorage.setItem("projhub_theme", next);
    if (activeMode === "topology") renderTopology();
    if (activeMode === "cleanup") renderCleanupStudio();
  });

  function foldVi(str) {
    return String(str || "")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .replace(/đ/g, "d")
      .replace(/Đ/g, "d")
      .toLowerCase();
  }

  function esc(s) {
    return String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function fmtBytes(bytes) {
    if (bytes === null || bytes === undefined) return "...";
    if (bytes < 1024) return `${bytes} B`;
    const u = ["KB", "MB", "GB", "TB"];
    let v = bytes / 1024;
    let i = 0;
    while (v >= 1024 && i < u.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${u[i]}`;
  }

  function fmtDaysUntouched(days) {
    if (days <= 0) return "Hôm nay";
    if (days === 1) return "Hôm qua";
    if (days < 30) return `${days} ngày`;
    if (days < 365) return `${Math.floor(days / 30)} tháng`;
    return `${(days / 365).toFixed(1)} năm`;
  }

  function fmtDate(secs) {
    if (!secs) return "-";
    try {
      return new Date(secs * 1000).toLocaleDateString("vi-VN", {
        day: "2-digit",
        month: "2-digit",
        year: "numeric",
      });
    } catch {
      return "-";
    }
  }

  function showToast(msg) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.remove("hidden");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.add("hidden"), 2800);
  }

  async function api(path, options = {}) {
    const res = await fetch(path, {
      ...options,
      headers: {
        "Content-Type": "application/json",
        "X-ProjHub-Token": TOKEN,
        ...(options.headers || {}),
      },
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(data.error || `HTTP ${res.status}`);
    return data;
  }

  function setMode(mode) {
    activeMode = mode;
    document.querySelectorAll(".mode-btn").forEach((b) => {
      b.classList.toggle("active", b.getAttribute("data-mode") === mode);
    });
    $("page-dashboard").classList.toggle("hidden", mode !== "dashboard");
    $("page-suites").classList.toggle("hidden", mode !== "suites");
    $("page-explorer").classList.toggle("hidden", mode !== "explorer");
    $("page-topology").classList.toggle("hidden", mode !== "topology");
    $("page-cleanup").classList.toggle("hidden", mode !== "cleanup");
    if (mode === "dashboard") {
      renderDashboard();
      loadRunningServers();
      loadActiveAgents();
    }
    if (mode === "suites") renderSuitesView();
    if (mode === "explorer") renderExplorerList();
    if (mode === "topology") {
      loadInfraHub();
      renderTopology();
    }
    if (mode === "cleanup") renderCleanupStudio();
  }

  function jumpToProject(path, tab = null) {
    activeView = "all";
    activeCategory = "all";
    activeTech = "all";
    searchQuery = "";
    $("searchInput").value = "";
    $("clearSearchBtn").classList.add("hidden");
    $("techFilterSelect").value = "all";
    syncSidebarActive();
    setMode("explorer");
    if (tab) activeTab = tab;
    selectProject(path, tab);
    setTimeout(() => {
      const row = document.querySelector(`.proj-row[data-path="${CSS.escape(path)}"]`);
      row?.scrollIntoView({ block: "center" });
    }, 30);
  }

  function jumpToExplorerFilter({ view = "all", cat = "all", tech = "all", sort = null, query = "" }) {
    activeView = view;
    activeCategory = cat;
    activeTech = tech;
    searchQuery = query;
    if (sort) {
      sortMode = sort;
      $("sortSelect").value = sort;
    }
    $("searchInput").value = query;
    $("clearSearchBtn").classList.toggle("hidden", !query);
    $("techFilterSelect").value = tech;
    syncSidebarActive();
    setMode("explorer");
  }

  function syncSidebarActive() {
    document.querySelectorAll(".nav-item[data-view]").forEach((x) => {
      x.classList.toggle("active", x.getAttribute("data-view") === activeView);
    });
    document.querySelectorAll(".nav-item[data-cat]").forEach((x) => {
      x.classList.toggle("active", x.getAttribute("data-cat") === activeCategory);
    });
  }

  function applyPayload(payload) {
    payloadCache = payload;
    allProjects = payload.projects || [];
    if (payload.revision) lastRevision = payload.revision;
    const st = payload.stats || {};

    const pill = $("indexStatusPill");
    if (payload.deep_indexing) {
      pill.textContent = `Đang quét sâu (${st.indexed_count}/${st.total})...`;
      pill.classList.add("indexing");
      schedulePoll();
    } else {
      const hint = payload.last_sync_hint && payload.last_sync_hint !== "Khởi động"
        ? ` · ${payload.last_sync_hint}`
        : "";
      pill.textContent = `Đã index ${st.indexed_count}/${st.total}${hint}`;
      pill.classList.remove("indexing");
      clearTimeout(pollTimer);
    }

    const hotCount = allProjects.filter((p) => p.kind === "dir" && !p.is_archived && p.days_untouched <= 7).length;
    const stale90Count = allProjects.filter((p) => p.kind === "dir" && !p.is_archived && p.days_untouched > 90).length;
    $("cnt-all").textContent = st.total ?? 0;
    $("cnt-deployed").textContent = st.deployed_count ?? 0;
    if ($("cnt-blocked")) $("cnt-blocked").textContent = st.blocked_projects_count ?? 0;
    if ($("cnt-notes")) $("cnt-notes").textContent = st.notes_projects_count ?? 0;
    if ($("cnt-multibranch")) $("cnt-multibranch").textContent = allProjects.filter((p) => p.git_branch_count > 1 || p.git_worktree_count > 0).length;
    if ($("cnt-insuite")) $("cnt-insuite").textContent = allProjects.filter((p) => !!p.suite).length;
    $("cnt-hot").textContent = hotCount;
    $("cnt-stale90").textContent = stale90Count;
    $("cnt-pinned").textContent = st.pinned ?? 0;
    $("cnt-card").textContent = st.cards_count ?? 0;
    $("cnt-brain").textContent = st.brain_linked ?? 0;
    $("cnt-dirty").textContent = st.git_dirty ?? 0;
    $("cnt-ahead").textContent = st.git_ahead ?? 0;
    $("cnt-archived").textContent = st.archived ?? 0;
    $("cnt-loose").textContent = st.loose ?? 0;

    const dl = $("suiteSuggestions");
    if (dl) {
      const suites = payload.dashboard?.suites || [];
      dl.innerHTML = suites.map((s) => `<option value="${esc(s.name)}"></option>`).join("");
    }

    const cats = { "work-ops": 0, products: 0, "research-re": 0, experiments: 0, other: 0 };
    for (const p of allProjects) {
      if (cats[p.category] !== undefined) cats[p.category]++;
    }
    for (const [k, v] of Object.entries(cats)) {
      const el = $(`cnt-cat-${k}`);
      if (el) el.textContent = v;
    }

    $("diskSummary").textContent = `Tổng: ${fmtBytes(st.total_size_bytes)} · Dọn được: ${fmtBytes(st.reclaimable_bytes)}`;

    const techSelect = $("techFilterSelect");
    const prevTech = techSelect.value || "all";
    const techCounts = payload.dashboard?.tech_counts || [];
    techSelect.innerHTML =
      `<option value="all">Mọi công nghệ</option>` +
      techCounts.map((t) => `<option value="${esc(t.name)}">${esc(t.name)} (${t.count})</option>`).join("");
    techSelect.value = techCounts.some((t) => t.name === prevTech) ? prevTech : "all";

    if (activeMode === "dashboard") renderDashboard();
    if (activeMode === "suites") renderSuitesView();
    if (activeMode === "explorer") {
      renderExplorerList();
      if (selectedPath) {
        const cur = allProjects.find((p) => p.path === selectedPath);
        if (cur) renderInspector(cur, false);
      }
    }
    if (activeMode === "topology") renderTopology();
    if (activeMode === "cleanup") renderCleanupStudio();
  }

  function schedulePoll() {
    clearTimeout(pollTimer);
    pollTimer = setTimeout(async () => {
      try {
        const data = await api("/api/projects");
        applyPayload(data);
      } catch {}
    }, 1500);
  }

  function renderDeployStatusBadge(status) {
    const s = (status || "live").toLowerCase();
    const cls = s === "live" ? "dep-live" : s === "staging" ? "dep-staging" : s === "pending" ? "dep-pending" : "dep-stopped";
    return `<span class="dep-status ${cls}">${esc(s.toUpperCase())}</span>`;
  }

  // =========================================================================
  // DASHBOARD RENDERING
  // =========================================================================
  function renderDashboard() {
    if (!payloadCache) return;
    const st = payloadCache.stats;
    const d = payloadCache.dashboard;
    const fr = d.freshness;

    $("dashSubtitle").textContent = `${payloadCache.root.replace(/^\/Users\/[^/]+/, "~")} · ${st.dirs} dự án · ${st.suites_count || 0} dự án lớn · ${st.deployed_count} đã triển khai · ${st.git_repos_total} Git repo · ${st.open_todos_total || 0} TODO mở`;
    renderFocusSuiteBanner();
    renderFocusBrief();
    renderVpsTelemetry();

    const kpis = [
      {
        cls: "",
        label: "Tổng dự án",
        val: st.total,
        foot: `${st.dirs} thư mục · ${st.loose} tệp lẻ`,
        onClick: () => jumpToExplorerFilter({ view: "all" }),
      },
      {
        cls: "c-infra",
        label: "Đã triển khai",
        val: st.deployed_count,
        foot: `${st.live_deployed_count} đang chạy LIVE · ${st.hosts_total} máy chủ`,
        onClick: () => jumpToExplorerFilter({ view: "deployed", sort: "deployed" }),
      },
      {
        cls: "c-hot",
        label: "Đang nóng (<=7 ngày)",
        val: fr.hot,
        foot: `${fr.recent} dự án 8-30 ngày`,
        onClick: () => jumpToExplorerFilter({ view: "hot", sort: "recent" }),
      },
      {
        cls: "c-frozen",
        label: "Ngủ đông (>90 ngày)",
        val: fr.frozen + fr.dormant,
        foot: `${fr.dormant} quá 6 tháng chưa đụng`,
        onClick: () => jumpToExplorerFilter({ view: "stale90", sort: "stalest" }),
      },
      {
        cls: "c-git",
        label: "Git cần chú ý",
        val: st.git_dirty + st.git_ahead,
        foot: `${st.git_dirty} sửa dở · ${st.git_ahead} chưa push`,
        onClick: () => jumpToExplorerFilter({ view: "dirty", sort: "dirty" }),
      },
      {
        cls: "c-disk",
        label: "Dung lượng đĩa",
        val: fmtBytes(st.total_size_bytes),
        foot: `Cache dọn được: ${fmtBytes(st.reclaimable_bytes)}`,
        onClick: () => jumpToExplorerFilter({ view: "all", sort: "reclaimable" }),
      },
    ];

    const kpiEl = $("kpiGrid");
    kpiEl.innerHTML = kpis
      .map(
        (k, idx) => `
        <div class="kpi-card ${k.cls}" data-kpi="${idx}">
          <div class="kpi-label">${esc(k.label)}</div>
          <div class="kpi-val">${esc(k.val)}</div>
          <div class="kpi-foot">${esc(k.foot)}</div>
        </div>`
      )
      .join("");
    kpiEl.querySelectorAll(".kpi-card").forEach((el) => {
      el.addEventListener("click", () => kpis[Number(el.getAttribute("data-kpi"))].onClick());
    });

    // Deployments table with Live Health badges
    const deps = d.deployments || [];
    const hmap = d.health_map || {};
    $("deployTableCount").textContent = `${deps.length} điểm chạy`;
    $("deployTableBody").innerHTML = deps.length
      ? deps
          .map((dep) => {
            const h = dep.url ? hmap[dep.url] : null;
            let liveCell = dep.url
              ? `<button class="chip-btn" data-url="${esc(dep.url)}">Mở URL</button>`
              : `<span style="color:var(--text-3)">Nội bộ</span>`;
            if (h) {
              const badge = h.ok
                ? `<span class="health-ok">${esc(h.note)} · ${h.latency_ms}ms</span>`
                : `<span class="health-down">${esc(h.note)}</span>`;
              liveCell = `<div style="display:flex;align-items:center;gap:5px;flex-wrap:wrap">${badge}<button class="chip-btn" data-url="${esc(dep.url)}">Mở</button></div>`;
            }
            return `
          <tr data-jpath="${esc(dep.project_path)}">
            <td><strong>${esc(dep.project_name)}</strong><div style="font-size:11px;color:var(--text-3)">${esc(dep.title)}</div></td>
            <td>${renderDeployStatusBadge(dep.status)} <span class="badge">${esc(DEP_ENV_LABELS[dep.env] || dep.env.toUpperCase())}</span></td>
            <td><strong>${esc(dep.target)}</strong></td>
            <td><code style="font-family:var(--font-mono);font-size:11px">${esc(dep.service || "-")}</code></td>
            <td>${liveCell}</td>
          </tr>`;
          })
          .join("")
      : `<tr><td colspan="5" style="text-align:center;color:var(--text-3);padding:14px">Chưa ghi nhận điểm triển khai nào.</td></tr>`;

    $("deployTableBody").querySelectorAll("tr[data-jpath]").forEach((tr) => {
      tr.addEventListener("click", (e) => {
        if (e.target.closest("[data-url]")) return;
        jumpToProject(tr.getAttribute("data-jpath"), "card");
      });
    });
    $("deployTableBody").querySelectorAll("[data-url]").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        openWebUrl(btn.getAttribute("data-url"));
      });
    });

    // 1. Freshness bars
    const freshRows = [
      { key: "hot", label: "<= 7 ngày (Đang nóng)", count: fr.hot, color: "#ea580c", view: "hot" },
      { key: "recent", label: "8 - 30 ngày (Gần đây)", count: fr.recent, color: "#16a34a", view: "all" },
      { key: "cooling", label: "31 - 90 ngày (Tạm nguội)", count: fr.cooling, color: "#d97706", view: "all" },
      { key: "frozen", label: "91 - 180 ngày (Đóng băng)", count: fr.frozen, color: "#0891b2", view: "stale90" },
      { key: "dormant", label: "> 180 ngày (Ngủ đông)", count: fr.dormant, color: "#64748b", view: "stale90" },
    ];
    const maxF = Math.max(1, ...freshRows.map((r) => r.count));
    $("freshnessBars").innerHTML = freshRows
      .map(
        (r) => `
        <div class="bar-row" data-fview="${r.view}" data-fsort="${r.key === "dormant" || r.key === "frozen" ? "stalest" : "recent"}">
          <div class="bar-lbl">${esc(r.label)}</div>
          <div class="bar-track"><div class="bar-fill" style="width:${Math.max(2, (r.count / maxF) * 100)}%;background:${r.color}"></div></div>
          <div class="bar-val">${r.count} dự án</div>
        </div>`
      )
      .join("");
    $("freshnessBars").querySelectorAll(".bar-row").forEach((el) => {
      el.addEventListener("click", () =>
        jumpToExplorerFilter({ view: el.getAttribute("data-fview"), sort: el.getAttribute("data-fsort") })
      );
    });

    // 2. Tech stack bars
    const techSlice = (d.tech_counts || []).slice(0, 8);
    const maxT = Math.max(1, ...techSlice.map((t) => t.count));
    const techColors = ["#2563eb", "#0891b2", "#16a34a", "#7c3aed", "#ea580c", "#d97706", "#db2777", "#64748b"];
    $("techBars").innerHTML = techSlice
      .map(
        (t, i) => `
        <div class="bar-row" data-tech="${esc(t.name)}">
          <div class="bar-lbl">${esc(t.name)}</div>
          <div class="bar-track"><div class="bar-fill" style="width:${Math.max(3, (t.count / maxT) * 100)}%;background:${techColors[i % techColors.length]}"></div></div>
          <div class="bar-val">${t.count} · ${fmtBytes(t.size_bytes)}</div>
        </div>`
      )
      .join("");
    $("techBars").querySelectorAll(".bar-row").forEach((el) => {
      el.addEventListener("click", () => jumpToExplorerFilter({ tech: el.getAttribute("data-tech") }));
    });

    // 3. Top Disk & Reclaimable bars
    const diskSlice = (d.top_disk || []).slice(0, 8);
    const maxD = Math.max(1, ...diskSlice.map((x) => x.size_bytes));
    $("diskBars").innerHTML = diskSlice.length
      ? diskSlice
          .map((x) => {
            const totalPct = Math.max(3, (x.size_bytes / maxD) * 100);
            const reclaimPct = x.size_bytes > 0 ? Math.min(totalPct, (x.reclaimable_bytes / maxD) * 100) : 0;
            const codePct = Math.max(1, totalPct - reclaimPct);
            return `
            <div class="bar-row" data-dpath="${esc(x.path)}" title="Tổng ${fmtBytes(x.size_bytes)} · Cache tái sinh: ${fmtBytes(x.reclaimable_bytes)}">
              <div class="bar-lbl">${esc(x.name)}</div>
              <div class="bar-track">
                <div class="bar-fill" style="width:${codePct}%;background:#3b82f6;border-radius:${reclaimPct > 0.5 ? "999px 0 0 999px" : "999px"}"></div>
                ${reclaimPct > 0.5 ? `<div class="bar-fill reclaim" style="width:${reclaimPct}%"></div>` : ""}
              </div>
              <div class="bar-val">${fmtBytes(x.size_bytes)}</div>
            </div>`;
          })
          .join("")
      : `<div class="preview-empty">Đang tính dung lượng các thư mục...</div>`;
    $("diskBars").querySelectorAll(".bar-row").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-dpath"), "resources"));
    });

    // 4. Infra preview
    const infraItems = [...(d.infra_hosts || []).slice(0, 5), ...(d.infra_services || []).slice(0, 3)];
    $("infraPreview").innerHTML = infraItems.length
      ? infraItems
          .map(
            (g) => `
          <div class="infra-row">
            <div class="infra-row-head" data-topokey="${esc(g.kind + ":" + g.name)}">
              <span>${g.kind === "host" ? "[HOST]" : "[API]"} ${esc(g.name)}</span>
              <span class="badge">${g.projects.length} dự án</span>
            </div>
            <div class="infra-pills">
              ${g.projects
                .slice(0, 8)
                .map((pr) => `<span class="proj-chip" data-jpath="${esc(pr.path)}">${esc(pr.name)}</span>`)
                .join("")}
              ${g.projects.length > 8 ? `<span class="badge">+${g.projects.length - 8}</span>` : ""}
            </div>
          </div>`
          )
          .join("")
      : `<div class="preview-empty">Đang phân tích kết nối hạ tầng &amp; dịch vụ...</div>`;

    $("infraPreview").querySelectorAll("[data-jpath]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-jpath"), "relations"));
    });
    $("infraPreview").querySelectorAll("[data-topokey]").forEach((el) => {
      el.addEventListener("click", () => {
        selectedTopoKey = el.getAttribute("data-topokey");
        setMode("topology");
      });
    });

    // 4a. Recent Session Logs & Blockers
    const rLogs = d.recent_sessions || [];
    if ($("dashBlockedCount")) {
      $("dashBlockedCount").textContent = `${st.blocked_projects_count ?? 0} dự án đang vướng`;
    }
    if ($("dashRecentLogGrid")) {
      $("dashRecentLogGrid").innerHTML = rLogs.length
        ? rLogs
            .slice(0, 10)
            .map(
              (r) => `
            <div class="rlog-card ${r.blockers?.length ? "has-blocker" : ""}" data-rlogjump="${esc(r.project_path)}">
              <div class="rlog-top">
                <span class="rlog-name">${esc(r.project_name)}</span>
                <span class="rlog-date">${esc(r.date || fmtDaysUntouched(r.days_untouched))} · ${esc(r.source)}</span>
              </div>
              ${r.summary ? `<div class="rlog-sum">${esc(r.summary)}</div>` : ""}
              ${r.blockers?.length ? `<div class="rlog-blocker" title="${esc(r.blockers[0])}">Vướng: ${esc(r.blockers[0])}</div>` : ""}
            </div>`
            )
            .join("")
        : `<div class="preview-empty">Chưa có log phiên gần đây. Mở dự án bất kỳ và bấm <strong>+ Ghi log phiên</strong> (Cmd+L).</div>`;
      $("dashRecentLogGrid").querySelectorAll("[data-rlogjump]").forEach((el) => {
        el.addEventListener("click", () => jumpToProject(el.getAttribute("data-rlogjump"), "card"));
      });
    }

    // 4b. Global Open TODOs from project note files
    const gTodos = d.open_todos || [];
    if ($("dashTodoCount")) {
      $("dashTodoCount").textContent = `${st.open_todos_total ?? gTodos.length} việc mở · ${st.notes_projects_count ?? 0} dự án có ghi chú`;
    }
    if ($("dashTodoList")) {
      $("dashTodoList").innerHTML = gTodos.length
        ? gTodos
            .slice(0, 16)
            .map(
              (td) => `
            <div class="todo-item-row">
              <input type="checkbox" data-toggle-todo="${esc(td.project_path)}" data-todo-file="${esc(td.file_rel)}" data-todo-line="${td.line_no}" title="Đánh dấu hoàn thành trực tiếp vào ${esc(td.file_rel)}" />
              <div class="todo-item-main">
                <div class="todo-item-text">${esc(td.text)}</div>
                <div class="todo-item-meta">
                  <button class="chip-btn" data-jumpnote="${esc(td.project_path)}">${esc(td.project_name)}</button>
                  <span>${esc(td.file_rel)}:${td.line_no}</span>
                  ${td.suite ? `<span class="badge suite">${esc(td.suite)}</span>` : ""}
                </div>
              </div>
            </div>`
            )
            .join("")
        : `<div class="preview-empty">Chưa có mục <code>- [ ]</code> nào đang mở trong các file <code>NOTES.md</code> / <code>TODO.md</code>. Mở bất kỳ dự án nào &rarr; tab <strong>Ghi chú</strong> để thêm nhanh!</div>`;

      bindTodoCheckboxes($("dashTodoList"));
      $("dashTodoList").querySelectorAll("[data-jumpnote]").forEach((el) => {
        el.addEventListener("click", () => jumpToProject(el.getAttribute("data-jumpnote"), "notes"));
      });
    }

    // 5. Git Attention Watchlist
    const gw = d.git_attention || [];
    $("gitWatchCount").textContent = gw.length;
    $("gitWatchList").innerHTML = gw.length
      ? gw
          .slice(0, 14)
          .map(
            (g) => `
          <div class="watch-item">
            <div class="watch-left" data-jpath="${esc(g.project_path)}" data-reporel="${esc(g.repo_rel)}">
              <div class="watch-name">
                <span>${esc(g.project_name)}${g.repo_rel !== "." ? ` / ${esc(g.repo_rel)}` : ""}</span>
                <span class="badge git">${esc(g.branch)}</span>
                ${(g.branch_count || 1) > 1 ? `<span class="badge branch-multi">${g.branch_count} nhánh</span>` : ""}
                ${(g.worktree_count || 0) > 0 ? `<span class="badge branch-multi">+${g.worktree_count} wt</span>` : ""}
                ${g.dirty_count > 0 ? `<span class="badge dirty">*${g.dirty_count} chưa commit</span>` : ""}
                ${g.ahead > 0 ? `<span class="badge loose">+${g.ahead} chưa push</span>` : ""}
              </div>
              <div class="watch-meta">${esc(g.last_commit_msg || "Không có commit message")} · ${fmtDaysUntouched(g.days_untouched)}</div>
            </div>
            <div class="watch-actions">
              ${g.web_url ? `<button class="chip-btn" data-url="${esc(g.web_url)}">GitHub</button>` : ""}
              <button class="chip-btn" data-openterm="${esc(g.project_path)}">Terminal</button>
            </div>
          </div>`
          )
          .join("")
      : `<div class="preview-empty">Tất cả Git repo đều sạch và đã đồng bộ.</div>`;

    $("gitWatchList").querySelectorAll("[data-jpath]").forEach((el) => {
      el.addEventListener("click", () => {
        const pPath = el.getAttribute("data-jpath");
        const repoRel = el.getAttribute("data-reporel");
        if (repoRel && repoRel !== ".") {
          openSubRepoDrawer(`${pPath}/${repoRel}`, pPath);
        } else {
          jumpToProject(pPath, "git");
        }
      });
    });
    $("gitWatchList").querySelectorAll("[data-url]").forEach((el) => {
      el.addEventListener("click", () => openWebUrl(el.getAttribute("data-url")));
    });
    $("gitWatchList").querySelectorAll("[data-openterm]").forEach((el) => {
      el.addEventListener("click", () => openWith(el.getAttribute("data-openterm"), "terminal"));
    });

    // 6. Stale & Loose cleanup candidates
    const sc = d.stale_candidates || [];
    $("staleWatchCount").textContent = sc.length;
    $("staleWatchList").innerHTML = sc.length
      ? sc
          .slice(0, 14)
          .map(
            (s) => `
          <div class="watch-item">
            <div class="watch-left" data-jpath="${esc(s.path)}">
              <div class="watch-name">
                <span>${esc(s.name)}</span>
                ${s.kind !== "dir" ? `<span class="badge loose">Tệp lẻ</span>` : `<span class="age-pill age-dormant">${fmtDaysUntouched(s.days_untouched)} chưa đụng</span>`}
                <span class="badge">${fmtBytes(s.size_bytes)}</span>
                ${s.brain_ref_count > 0 ? `<span class="badge dirty">${s.brain_ref_count} ref brain</span>` : ""}
              </div>
              <div class="watch-meta">${CAT_LABELS[s.category] || s.category}${s.reclaimable_bytes > 0 ? ` · Cache dọn được: ${fmtBytes(s.reclaimable_bytes)}` : ""}</div>
            </div>
            <div class="watch-actions">
              <button class="chip-btn" data-quickarch="${esc(s.path)}">Archive</button>
            </div>
          </div>`
          )
          .join("")
      : `<div class="preview-empty">Không có dự án ngủ đông hay tệp lẻ cần dọn.</div>`;

    $("staleWatchList").querySelectorAll("[data-jpath]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-jpath"), "resources"));
    });
    $("staleWatchList").querySelectorAll("[data-quickarch]").forEach((el) => {
      el.addEventListener("click", () => {
        const p = allProjects.find((x) => x.path === el.getAttribute("data-quickarch"));
        if (p) promptArchive(p);
      });
    });
  }

  // =========================================================================
  // EXPLORER RENDERING
  // =========================================================================
  function scoreMatch(p, q) {
    if (!q) return 1;
    const nf = foldVi(p.name);
    if (nf === q) return 1000;
    if (nf.startsWith(q)) return 750;
    if (nf.includes(q)) return 500;
    const tokens = q.split(/\s+/).filter(Boolean);
    let sc = 0;
    for (const t of tokens) {
      if (nf.includes(t)) sc += 180;
      else if ((p.search_blob || "").includes(t)) sc += 95;
      else return 0;
    }
    return sc + (p.pinned ? 30 : 0);
  }

  function computeFiltered() {
    const q = foldVi(searchQuery.trim());
    let list = allProjects.filter((p) => {
      if (activeView === "deployed" && !p.is_deployed) return false;
      if (activeView === "blocked" && !p.has_blockers) return false;
      if (activeView === "notes" && !(p.notes && p.notes.files && p.notes.files.length > 0)) return false;
      if (activeView === "multibranch" && !(p.git_branch_count > 1 || p.git_worktree_count > 0)) return false;
      if (activeView === "in_suite" && !p.suite) return false;
      if (activeView === "hot" && (p.kind !== "dir" || p.is_archived || p.days_untouched > 7)) return false;
      if (activeView === "stale90" && (p.kind !== "dir" || p.is_archived || p.days_untouched <= 90)) return false;
      if (activeView === "pinned" && !p.pinned) return false;
      if (activeView === "card" && !p.has_card) return false;
      if (activeView === "brain" && !p.brain_slug) return false;
      if (activeView === "dirty" && !(p.git_dirty > 0)) return false;
      if (activeView === "ahead" && !(p.git_ahead > 0)) return false;
      if (activeView === "archived" && !p.is_archived) return false;
      if (activeView === "loose" && p.kind === "dir") return false;
      if (activeCategory !== "all" && p.category !== activeCategory) return false;
      if (activeTech !== "all" && !(p.tech_stack || []).includes(activeTech)) return false;
      return true;
    });

    if (q) {
      list = list
        .map((p) => ({ p, score: scoreMatch(p, q) }))
        .filter((x) => x.score > 0)
        .sort((a, b) => b.score - a.score || b.p.last_touched_secs - a.p.last_touched_secs)
        .map((x) => x.p);
    } else {
      list = [...list].sort((a, b) => {
        if (sortMode === "name") return a.name.toLowerCase().localeCompare(b.name.toLowerCase());
        if (sortMode === "deployed") return (Number(b.is_deployed) - Number(a.is_deployed)) || (b.last_touched_secs - a.last_touched_secs);
        if (sortMode === "stalest") return b.days_untouched - a.days_untouched;
        if (sortMode === "size") return (b.size_bytes || 0) - (a.size_bytes || 0);
        if (sortMode === "reclaimable") return (b.reclaimable_bytes || 0) - (a.reclaimable_bytes || 0);
        if (sortMode === "frequent") return (b.open_count - a.open_count) || (b.last_touched_secs - a.last_touched_secs);
        if (sortMode === "dirty") return (b.git_ahead - a.git_ahead) || (b.git_dirty - a.git_dirty) || (b.last_touched_secs - a.last_touched_secs);
        return (Number(b.pinned) - Number(a.pinned)) || (Number(a.is_archived) - Number(b.is_archived)) || (b.last_touched_secs - a.last_touched_secs);
      });
    }
    return list;
  }

  function renderExplorerList() {
    filteredProjects = computeFiltered();
    $("resultMeta").textContent = `Hiển thị ${filteredProjects.length} / ${allProjects.length} mục`;

    const container = $("projectList");
    if (filteredProjects.length === 0) {
      container.innerHTML = `<div class="inspector-empty"><div class="empty-title">Không tìm thấy dự án phù hợp</div><div class="empty-sub">Thử đổi từ khóa (hỗ trợ tên, nơi triển khai, IP, VPS, dịch vụ, cổng, repo)</div></div>`;
      return;
    }

    container.innerHTML = filteredProjects
      .map((p) => {
        const isSel = p.path === selectedPath;
        const fm = FRESH_META[p.freshness] || FRESH_META.dormant;
        const badges = [];
        if (p.is_deployed && p.deploy_summary) {
          const isStg = p.deploy_summary.startsWith("STAGING") || p.deploy_summary.startsWith("PENDING");
          badges.push(`<span class="badge ${isStg ? "deploy-stg" : "deploy"}">${esc(p.deploy_summary)}</span>`);
        }
        if (p.has_blockers) badges.push(`<span class="badge dirty">Đang vướng</span>`);
        if (p.suite) badges.push(`<span class="badge suite">${esc(p.suite)}</span>`);
        if (p.open_todo_count > 0) {
          badges.push(`<span class="badge todo">${p.open_todo_count} TODO</span>`);
        } else if (p.notes && p.notes.files && p.notes.files.length > 0) {
          badges.push(`<span class="badge note-ok">${p.notes.files.length} ghi chú</span>`);
        }
        if (p.is_archived) badges.push(`<span class="badge">_archive</span>`);
        if (p.kind !== "dir") badges.push(`<span class="badge loose">${p.kind === "crash_log" ? "Crash Log" : "Tệp lẻ"}</span>`);
        if (p.brain_slug) badges.push(`<span class="badge brain">Brain: ${esc(p.brain_slug)}</span>`);
        if (p.is_git) {
          const multi = p.git_repo_count > 1 ? ` (${p.git_repo_count})` : "";
          const flags = `${p.git_dirty > 0 ? ` *${p.git_dirty}` : ""}${p.git_ahead > 0 ? ` +${p.git_ahead}` : ""}`;
          badges.push(`<span class="badge ${p.git_dirty > 0 || p.git_ahead > 0 ? "dirty" : "git"}">git:${esc(p.git_branch || "main")}${multi}${flags}</span>`);
          if (p.git_branch_count > 1 || p.git_worktree_count > 0) {
            const parts = [];
            if (p.git_branch_count > 1) parts.push(`${p.git_branch_count} nhánh`);
            if (p.git_worktree_count > 0) parts.push(`+${p.git_worktree_count} wt`);
            badges.push(`<span class="badge branch-multi">${parts.join(" · ")}</span>`);
          }
        }
        const deep = p.deep;
        if (deep && deep.databases.length > 0) {
          badges.push(`<span class="badge">${deep.databases.length} DB</span>`);
        }
        for (const tech of (p.tech_stack || []).slice(0, 2)) {
          badges.push(`<span class="badge">${esc(tech)}</span>`);
        }

        const ll = p.last_log;
        const lastLogLine = ll && ll.blockers && ll.blockers.length
          ? `<div class="proj-lastlog is-blocker" title="${esc(ll.blockers[0])}">Vướng: ${esc(ll.blockers[0])}</div>`
          : ll && ll.summary
          ? `<div class="proj-lastlog" title="${esc(ll.summary)}">Log cuối${ll.date ? ` (${esc(ll.date.slice(0, 10))})` : ""}: ${esc(ll.summary)}</div>`
          : "";

        return `
          <div class="proj-row ${isSel ? "selected" : ""}" data-path="${esc(p.path)}">
            <div class="proj-top">
              <button class="proj-pin-dot ${p.pinned ? "pinned" : ""}" data-pin="${esc(p.path)}" title="Ghim / Bỏ ghim"></button>
              <div class="proj-name">${esc(p.name)}</div>
              <div class="proj-right">
                <span>${fmtBytes(p.size_bytes)}</span>
                <span class="age-pill ${fm.cls}">${fmtDaysUntouched(p.days_untouched)}</span>
              </div>
            </div>
            ${p.summary ? `<div class="proj-summary">${esc(p.summary)}</div>` : ""}
            ${lastLogLine}
            ${badges.length ? `<div class="proj-tags">${badges.join("")}</div>` : ""}
          </div>`;
      })
      .join("");

    if (!selectedPath && filteredProjects.length > 0) {
      selectProject(filteredProjects[0].path);
    }
  }

  function selectProject(path, preferredTab = null) {
    selectedPath = path;
    const p = allProjects.find((x) => x.path === path);
    if (!p) {
      $("inspectorEmpty").classList.remove("hidden");
      $("inspectorContent").classList.add("hidden");
      return;
    }
    document.querySelectorAll(".proj-row").forEach((el) => {
      el.classList.toggle("selected", el.getAttribute("data-path") === path);
    });
    if (preferredTab) activeTab = preferredTab;
    renderInspector(p, true);
  }

  function renderInspector(p, reloadPreview) {
    $("inspectorEmpty").classList.add("hidden");
    $("inspectorContent").classList.remove("hidden");

    const pinBtn = $("inspPinBtn");
    pinBtn.textContent = p.pinned ? "Đã ghim" : "Ghim";
    pinBtn.classList.toggle("pinned", p.pinned);

    $("inspName").textContent = p.name;
    $("inspPath").textContent = p.path;

    const fm = FRESH_META[p.freshness] || FRESH_META.dormant;
    const fp = $("inspFreshPill");
    fp.textContent = `${fm.label} · ${fmtDaysUntouched(p.days_untouched)}`;
    fp.className = `age-pill ${fm.cls}`;

    const deep = p.deep;
    $("inspMetricsStrip").innerHTML = `
      <div class="m-cell"><div class="m-k">Đụng gần nhất</div><div class="m-v">${fmtDate(p.last_touched_secs)}</div></div>
      <div class="m-cell"><div class="m-k">Dung lượng</div><div class="m-v">${fmtBytes(p.size_bytes)}</div></div>
      <div class="m-cell"><div class="m-k">Nhánh / Worktree</div><div class="m-v">${p.is_git ? `${p.git_branch_count} / ${p.git_worktree_count}` : "-"}</div></div>
      <div class="m-cell"><div class="m-k">Ghi chú / TODO</div><div class="m-v" style="color:${p.open_todo_count > 0 ? "#ea580c" : "inherit"}">${(p.notes?.files || []).length} tệp · ${p.open_todo_count || 0} mở</div></div>
    `;

    // Suite Context Strip + Sibling Switcher
    const suiteStrip = $("inspSuiteStrip");
    if (suiteStrip) {
      if (p.suite) {
        const suites = payloadCache?.dashboard?.suites || [];
        const sObj = suites.find((s) => s.name === p.suite);
        const siblings = sObj ? sObj.members : [];
        suiteStrip.classList.remove("hidden");
        suiteStrip.innerHTML = `
          <span class="insp-suite-label" id="btnJumpSuiteView">Dự án lớn: ${esc(p.suite)}</span>
          ${siblings
            .slice(0, 8)
            .map((m) => `<button class="sibling-chip ${m.path === p.path ? "current" : ""}" data-sibpath="${esc(m.path)}">${esc(m.name)}</button>`)
            .join("")}
          ${siblings.length > 8 ? `<span class="badge">+${siblings.length - 8}</span>` : ""}
          <button class="chip-btn" id="btnQuickAssignSuite" style="margin-left:auto">Đổi nhóm</button>
        `;
        $("btnJumpSuiteView")?.addEventListener("click", () => {
          selectedSuiteName = p.suite;
          setMode("suites");
        });
        suiteStrip.querySelectorAll("[data-sibpath]").forEach((el) => {
          el.addEventListener("click", () => {
            const target = el.getAttribute("data-sibpath");
            if (target && target !== p.path) jumpToProject(target, activeTab);
          });
        });
        $("btnQuickAssignSuite")?.addEventListener("click", () => openAssignSuiteModal(p));
      } else if (p.kind === "dir") {
        suiteStrip.classList.remove("hidden");
        suiteStrip.innerHTML = `
          <span style="color:var(--text-3)">Chưa thuộc Dự án lớn nào</span>
          <button class="chip-btn" id="btnQuickAssignSuite" style="margin-left:auto">+ Gán vào Dự án lớn</button>
        `;
        $("btnQuickAssignSuite")?.addEventListener("click", () => openAssignSuiteModal(p));
      } else {
        suiteStrip.classList.add("hidden");
      }
    }

    // Tab count pills
    const notesCntEl = $("tabNotesCnt");
    if (notesCntEl) {
      const nBadge = p.open_todo_count || (p.notes?.files || []).length;
      notesCntEl.textContent = nBadge;
      notesCntEl.classList.toggle("hidden", !nBadge);
    }
    const gitCntEl = $("tabGitCnt");
    if (gitCntEl) {
      const gBadge = p.git_branch_count > 1 ? p.git_branch_count : 0;
      gitCntEl.textContent = gBadge;
      gitCntEl.classList.toggle("hidden", !gBadge);
    }

    $("btnOpenXcode").classList.toggle("hidden", !p.has_xcode);
    $("btnOpenBrain").classList.toggle("hidden", !p.brain_path);

    $("metaStatus").value = p.status || "active";
    $("metaCategory").value = p.category || "other";
    if ($("metaSuite")) $("metaSuite").value = p.suite || "";
    $("metaTags").value = (p.tags || []).join(", ");
    $("metaNote").value = p.custom_note || "";
    $("metaSaveHint").textContent = "";

    $("btnArchive").classList.toggle("hidden", p.is_archived);
    $("btnRestore").classList.toggle("hidden", !p.is_archived);

    const warn = $("brainRefWarn");
    if (p.brain_ref_count > 0 && !p.is_archived) {
      warn.textContent = `Cảnh báo: Có ${p.brain_ref_count} dòng trong ~/brain đang nhắc đường dẫn Desktop/projects/${p.name}.`;
      warn.classList.remove("hidden");
    } else {
      warn.classList.add("hidden");
    }

    updateTabUI();
    renderInspectorTab(p);

    if (reloadPreview) {
      currentPreview = null;
      loadPreview(p.path);
    }
  }

  async function loadPreview(path) {
    try {
      const data = await api(`/api/preview?path=${encodeURIComponent(path)}`);
      if (selectedPath !== path) return;
      currentPreview = data;
      const p = allProjects.find((x) => x.path === path);
      if (p) renderInspectorTab(p);
    } catch {}
  }

  function updateTabUI() {
    document.querySelectorAll(".tab").forEach((t) => {
      t.classList.toggle("active", t.getAttribute("data-tab") === activeTab);
    });
  }

  function renderInspectorTab(p) {
    const body = $("previewBody");
    const deep = p.deep;

    if (activeTab === "card") {
      const c = p.card;
      const parts = [];

      // ALWAYS SHOW LAST LOG & BLOCKERS AT THE VERY TOP OF INSPECTOR!
      parts.push(renderLastLogCardHtml(p));

      if (!c) {
        parts.push(`
          <div class="preview-empty">Chưa có thẻ <code>.projhub.json</code> trong dự án này.</div>
          ${p.kind === "dir" ? `<button class="btn btn-soft btn-sm" id="btnGenOneCard">Tạo .projhub.json tự động</button>` : ""}
        `);
        body.innerHTML = parts.join("");
        $("btnWriteSessionLog")?.addEventListener("click", () => openSessionLogModal(p));
        $("btnGenOneCard")?.addEventListener("click", async () => {
          try {
            const res = await api("/api/card/generate", { method: "POST", body: JSON.stringify({ path: p.path }) });
            applyPayload(res.data);
            showToast(`Đã tạo .projhub.json cho ${p.name}`);
          } catch (err) {
            showToast(`Lỗi: ${err.message}`);
          }
        });
        return;
      }

      parts.push(`
        <div class="card-hero">
          <div class="card-hero-title">${esc(c.title || p.name)}</div>
          ${c.tagline ? `<div class="card-hero-tag">${esc(c.tagline)}</div>` : ""}
        </div>
      `);

      // DEPLOYMENTS BLOCK (WHERE IT IS DEPLOYED) + LIVE HEALTH
      const deps = c.deployments || [];
      const hmap = payloadCache?.dashboard?.health_map || {};
      if (deps.length) {
        parts.push(`<div class="sec-h">Môi trường đã triển khai (${deps.length})</div>`);
        parts.push(
          deps
            .map((dep) => {
              const st = (dep.status || "live").toLowerCase();
              const cardCls = st === "staging" ? "st-staging" : st === "stopped" || st === "archived" ? "st-stopped" : "";
              const h = dep.url ? hmap[dep.url] : null;
              const hHtml = h
                ? h.ok
                  ? `<span class="health-ok">${esc(h.note)} · ${h.latency_ms}ms</span>`
                  : `<span class="health-down">${esc(h.note)}</span>`
                : "";
              return `
              <div class="dep-card ${cardCls}">
                <div class="dep-card-top">
                  <span class="dep-target">${esc(dep.target)}</span>
                  <div style="display:flex;gap:5px;align-items:center">
                    <span class="badge">${esc(DEP_ENV_LABELS[dep.env] || (dep.env || "PROD").toUpperCase())}</span>
                    ${renderDeployStatusBadge(st)}
                  </div>
                </div>
                ${dep.service ? `<div class="dep-svc">${esc(dep.service)}</div>` : ""}
                ${dep.url || hHtml ? `<div style="margin-top:3px;display:flex;align-items:center;gap:6px;flex-wrap:wrap">${hHtml}${dep.url ? `<button class="chip-btn" data-openurl="${esc(dep.url)}">${esc(dep.url)}</button>` : ""}</div>` : ""}
              </div>`;
            })
            .join("")
        );
      }

      if (c.urls && c.urls.length) {
        parts.push(`<div class="sec-h">Liên kết nhanh</div>`);
        parts.push(`<div class="pill-list" style="margin-bottom:8px">${c.urls.map((u) => `<button class="proj-chip" data-openurl="${esc(u.url)}">${esc(u.label)}</button>`).join("")}</div>`);
      }

      const ls = c.last_session || {};
      if (ls.warnings && ls.warnings.length) {
        parts.push(`
          <div class="warn-box">
            <strong>Lưu ý / Bẫy quan trọng:</strong>
            <ul>${ls.warnings.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>
          </div>
        `);
      }

      if (ls.summary || (ls.next_steps && ls.next_steps.length)) {
        parts.push(`
          <div class="session-box">
            <div class="session-head">
              <span>Phiên gần nhất: <strong>${esc(ls.agent || "AI Agent")}</strong></span>
              <span>${esc(ls.date || "")}</span>
            </div>
            ${ls.summary ? `<div class="session-sum">${esc(ls.summary)}</div>` : ""}
            ${
              ls.next_steps && ls.next_steps.length
                ? `<div style="font-size:11.5px;color:var(--text-2);margin-top:2px"><strong>Bước tiếp theo:</strong><ul class="next-list">${ls.next_steps.map((s) => `<li>${esc(s)}</li>`).join("")}</ul></div>`
                : ""
            }
          </div>
        `);
      }

      const cmds = Object.entries(c.commands || {});
      if (cmds.length) {
        parts.push(`<div class="sec-h">Lệnh chạy nhanh</div>`);
        parts.push(
          cmds
            .map(
              ([k, v]) => `
            <div class="cmd-row">
              <span class="cmd-name">${esc(k)}</span>
              <code class="cmd-code" title="${esc(v)}">${esc(v)}</code>
              <button class="chip-btn" data-copycmd="${esc(v)}">Copy</button>
              <button class="chip-btn" data-runcmd="${esc(v)}">Chạy</button>
            </div>`
            )
            .join("")
        );
      }

      if (c.calls && c.calls.length) {
        parts.push(`<div class="sec-h">Đang gọi tới (${c.calls.length})</div>`);
        parts.push(
          c.calls
            .map(
              (x) => `<div class="res-row"><span><strong>${esc(x.target)}</strong>${x.role ? ` <span style="color:var(--text-3)">· ${esc(x.role)}</span>` : ""}</span>${x.url ? `<button class="chip-btn" data-openurl="${esc(x.url)}">Mở</button>` : ""}</div>`
            )
            .join("")
        );
      }

      if (c.key_files && c.key_files.length) {
        parts.push(`<div class="sec-h">Tệp trọng tâm</div>`);
        parts.push(`<div class="pill-list">${c.key_files.map((f) => `<span class="badge">${esc(f)}</span>`).join("")}</div>`);
      }

      parts.push(`<div style="margin-top:10px;display:flex;justify-content:flex-end;gap:6px"><button class="chip-btn" id="btnEditCard">Sửa thẻ AI</button><button class="chip-btn" id="btnRegenOneCard">Làm mới từ Deep Index</button></div>`);

      body.innerHTML = parts.join("");
      $("btnWriteSessionLog")?.addEventListener("click", () => openSessionLogModal(p));
      $("btnEditCard")?.addEventListener("click", () => openCardEditor(p));
      body.querySelectorAll("[data-openurl]").forEach((el) => {
        el.addEventListener("click", () => openWebUrl(el.getAttribute("data-openurl")));
      });
      body.querySelectorAll("[data-openrepo]").forEach((el) => {
        el.addEventListener("click", () => openSubRepoDrawer(el.getAttribute("data-openrepo"), el.getAttribute("data-openmega")));
      });
      body.querySelectorAll("[data-copycmd]").forEach((el) => {
        el.addEventListener("click", () => {
          navigator.clipboard?.writeText(el.getAttribute("data-copycmd"));
          showToast("Đã sao chép lệnh");
        });
      });
      body.querySelectorAll("[data-runcmd]").forEach((el) => {
        el.addEventListener("click", async () => {
          try {
            const res = await api("/api/run-cmd", {
              method: "POST",
              body: JSON.stringify({ path: p.path, command: el.getAttribute("data-runcmd") }),
            });
            showToast(res.message || "Đang chạy trong Terminal");
          } catch (err) {
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      $("btnRegenOneCard")?.addEventListener("click", async () => {
        try {
          const res = await api("/api/card/generate", { method: "POST", body: JSON.stringify({ path: p.path, force: true }) });
          applyPayload(res.data);
          showToast(`Đã làm mới .projhub.json cho ${p.name}`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      });
      return;
    }

    if (activeTab === "notes") {
      renderNotesTab(p, body);
      return;
    }

    if (activeTab === "relations") {
      if (!deep) {
        body.innerHTML = `<div class="preview-empty">Đang quét sâu quan hệ &amp; hạ tầng...</div>`;
        return;
      }
      const parts = [];
      parts.push(`<div class="sec-h">Máy chủ / VPS / Homelab đang gọi (${deep.outbound_hosts.length})</div>`);
      parts.push(
        deep.outbound_hosts.length
          ? `<div class="pill-list">${deep.outbound_hosts.map((h) => `<span class="proj-chip" data-topohost="${esc(h)}">${esc(h)}</span>`).join("")}</div>`
          : `<div class="preview-empty">Chưa phát hiện kết nối tới VPS/Homelab cụ thể.</div>`
      );

      parts.push(`<div class="sec-h">Dịch vụ ngoài &amp; API (${deep.outbound_services.length})</div>`);
      parts.push(
        deep.outbound_services.length
          ? `<div class="pill-list">${deep.outbound_services.map((s) => `<span class="proj-chip" data-toposvc="${esc(s)}">${esc(s)}</span>`).join("")}</div>`
          : `<div class="preview-empty">Không phát hiện API ngoài.</div>`
      );

      if (deep.domains.length || deep.ports.length) {
        parts.push(`<div class="sec-h">Domain &amp; Cổng mạng phát hiện</div>`);
        const dp = [
          ...deep.domains.map((dom) => `<span class="proj-chip" data-openurl="https://${esc(dom)}">${esc(dom)}</span>`),
          ...deep.ports.map((port) => `<span class="badge git">:${port}</span>`),
        ];
        parts.push(`<div class="pill-list">${dp.join("")}</div>`);
      }

      parts.push(`<div class="sec-h">Dự án liên quan / Dùng chung hạ tầng (${(deep.related_projects || []).length})</div>`);
      parts.push(
        deep.related_projects && deep.related_projects.length
          ? deep.related_projects
              .map(
                (r) => `
              <div class="res-row" style="cursor:pointer" data-jumprel="${esc(r.path)}">
                <span><strong>${esc(r.name)}</strong> <span style="color:var(--text-3)">· ${esc(r.detail)}</span></span>
                <span class="chip-btn">Mở</span>
              </div>`
              )
              .join("")
          : `<div class="preview-empty">Chưa phát hiện liên kết chéo với dự án khác.</div>`
      );

      body.innerHTML = parts.join("");
      body.querySelectorAll("[data-jumprel]").forEach((el) => {
        el.addEventListener("click", () => jumpToProject(el.getAttribute("data-jumprel"), "relations"));
      });
      body.querySelectorAll("[data-openurl]").forEach((el) => {
        el.addEventListener("click", () => openWebUrl(el.getAttribute("data-openurl")));
      });
      body.querySelectorAll("[data-openrepo]").forEach((el) => {
        el.addEventListener("click", () => openSubRepoDrawer(el.getAttribute("data-openrepo"), el.getAttribute("data-openmega")));
      });
      body.querySelectorAll("[data-topohost]").forEach((el) => {
        el.addEventListener("click", () => {
          selectedTopoKey = "host:" + el.getAttribute("data-topohost");
          activeInfraTab = "map";
          setMode("topology");
        });
      });
      body.querySelectorAll("[data-toposvc]").forEach((el) => {
        el.addEventListener("click", () => {
          selectedTopoKey = "service:" + el.getAttribute("data-toposvc");
          activeInfraTab = "map";
          setMode("topology");
        });
      });
      return;
    }

    if (activeTab === "resources") {
      if (!deep) {
        body.innerHTML = `<div class="preview-empty">Đang quét tài nguyên...</div>`;
        return;
      }
      const parts = [];

      if (deep.reclaimable_dirs.length) {
        parts.push(`<div class="sec-h">Thư mục Build / Cache tái sinh được (${fmtBytes(deep.reclaimable_bytes)})</div>`);
        parts.push(
          deep.reclaimable_dirs
            .map(
              (r) => `
            <div class="res-row">
              <span class="res-path">${esc(r.rel_path)}</span>
              <span class="res-size">${fmtBytes(r.size_bytes)}</span>
              <button class="chip-btn" data-trashcache="${esc(r.abs_path)}" data-cachename="${esc(r.rel_path)}">Dọn</button>
            </div>`
            )
            .join("")
        );
      }

      parts.push(`<div class="sec-h">Cơ sở dữ liệu đi kèm (${deep.databases.length})</div>`);
      parts.push(
        deep.databases.length
          ? deep.databases.map((r) => `<div class="res-row"><span class="res-path">${esc(r.rel_path)}</span><span class="res-size">${fmtBytes(r.size_bytes)}</span></div>`).join("")
          : `<div class="preview-empty">Không có tệp .db / .sqlite / .sql cục bộ.</div>`
      );

      parts.push(`<div class="sec-h">Cấu hình &amp; Biến môi trường (${deep.configs.length} tệp · ${deep.env_keys.length} key .env)</div>`);
      if (deep.env_keys.length) {
        parts.push(`<div class="pill-list" style="margin-bottom:6px">${deep.env_keys.map((k) => `<span class="badge">${esc(k)}</span>`).join("")}</div>`);
      }
      parts.push(
        deep.configs.length
          ? deep.configs.slice(0, 14).map((r) => `<div class="res-row"><span class="res-path">${esc(r.rel_path)}</span><span class="res-size">${fmtBytes(r.size_bytes)}</span></div>`).join("")
          : `<div class="preview-empty">Không có tệp cấu hình đặc biệt.</div>`
      );

      if (deep.docs.length) {
        parts.push(`<div class="sec-h">Tài liệu / Báo cáo đính kèm (${deep.docs.length})</div>`);
        parts.push(
          deep.docs.map((r) => `<div class="res-row"><span class="res-path">${esc(r.rel_path)}</span><span class="res-size">${fmtBytes(r.size_bytes)}</span></div>`).join("")
        );
      }

      body.innerHTML = parts.join("");
      body.querySelectorAll("[data-trashcache]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const subPath = btn.getAttribute("data-trashcache");
          const label = btn.getAttribute("data-cachename");
          openModal({
            title: `Dọn cache "${label}"?`,
            bodyHtml: `<p>Thư mục <code>${esc(label)}</code> sẽ được đưa vào <strong>Thùng rác macOS</strong>. Đây là thư mục build/dependencies tái sinh được khi cài lại.</p>`,
            confirmText: "Đưa vào Thùng rác",
            danger: true,
            onConfirm: async () => {
              try {
                const res = await api("/api/trash-cache", {
                  method: "POST",
                  body: JSON.stringify({ project_path: p.path, sub_path: subPath }),
                });
                applyPayload(res.data);
                showToast(`Đã đưa ${label} vào Thùng rác`);
              } catch (err) {
                showToast(`Lỗi: ${err.message}`);
              }
            },
          });
        });
      });
      return;
    }

    if (activeTab === "git") {
      const repos = deep?.git_repos || [];
      if (repos.length === 0) {
        body.innerHTML = `<div class="preview-empty">Thư mục này không chứa Git repository nào.</div>`;
        return;
      }
      const parts = repos.map((r) => {
        const branches = r.branches || [];
        const worktrees = r.worktrees || [];
        const branchesHtml = branches.length
          ? `
          <div class="sec-h" style="margin-top:6px">Nhánh cục bộ (${branches.length})</div>
          <div class="branch-list">
            ${branches
              .slice(0, 20)
              .map(
                (b) => `
              <div class="branch-row ${b.is_current ? "current" : ""}">
                <div class="branch-left">
                  <div class="branch-name-line">
                    <span class="branch-name">${esc(b.name)}</span>
                    ${b.is_current ? `<span class="badge git">Đang chọn</span>` : ""}
                    ${b.is_merged ? `<span class="badge">Đã merge</span>` : !b.is_current ? `<span class="badge dirty">Chưa merge</span>` : ""}
                    ${b.track ? `<span class="badge warn">${esc(b.track)}</span>` : ""}
                  </div>
                  ${b.last_msg ? `<div class="branch-msg" title="${esc(b.last_msg)}">${esc(b.last_msg)}</div>` : ""}
                </div>
                <div style="display:flex;align-items:center;gap:4px;flex-shrink:0">
                  <span class="badge">${fmtDaysUntouched(b.days_old)}</span>
                  <button class="chip-btn" data-copybr="${esc(b.name)}" title="Sao chép tên nhánh">Copy</button>
                  ${!b.is_current ? `<button class="chip-btn" data-checkout-repo="${esc(r.abs_path)}" data-checkout-br="${esc(b.name)}">Checkout</button>` : ""}
                </div>
              </div>`
              )
              .join("")}
            ${branches.length > 20 ? `<div class="preview-empty">Còn ${branches.length - 20} nhánh cũ hơn...</div>` : ""}
          </div>`
          : "";

        const wtHtml = worktrees.length > 1
          ? `
          <div class="sec-h" style="margin-top:8px">Git Worktrees (${worktrees.length})</div>
          ${worktrees
            .map(
              (wt) => `
            <div class="wt-row">
              <span class="badge ${wt.is_main ? "git" : "branch-multi"}">${wt.is_main ? "Chính" : "Worktree"}</span>
              <span class="badge">${esc(wt.branch)}</span>
              <span class="wt-path" title="${esc(wt.path)}">${esc(wt.path.replace(/^\/Users\/[^/]+/, "~"))}</span>
              ${wt.is_prunable ? `<span class="badge loose">Mất thư mục</span>` : `
                <button class="chip-btn" data-openterm="${esc(wt.path)}">Terminal</button>
                <button class="chip-btn" data-openvscode="${esc(wt.path)}">VS Code</button>
              `}
            </div>`
            )
            .join("")}`
          : "";

        return `
        <div class="repo-card">
          <div class="repo-top">
            <span class="repo-path clickable" data-openrepo="${esc(r.abs_path)}" data-openmega="${esc(p.path)}" title="Bấm để mở chi tiết repo này">${esc(r.rel_path === "." ? p.name : r.rel_path)}</span>
            <div style="display:flex;gap:4px;align-items:center">
              ${branches.length > 1 ? `<span class="badge branch-multi">${branches.length} nhánh</span>` : ""}
              ${worktrees.length > 1 ? `<span class="badge branch-multi">${worktrees.length} wt</span>` : ""}
              <span class="badge git">${esc(r.branch)}</span>
            </div>
          </div>
          <div class="pill-list">
            ${r.dirty_count > 0 ? `<span class="badge dirty">*${r.dirty_count} chưa commit</span>` : `<span class="badge git">Working tree sạch</span>`}
            ${r.ahead > 0 ? `<span class="badge loose">+${r.ahead} chưa push</span>` : ""}
            ${r.behind > 0 ? `<span class="badge warn">-${r.behind} tụt sau origin</span>` : ""}
            <span class="badge">${r.commits_30d} commit / 30 ngày</span>
          </div>
          ${
            r.last_commit_hash
              ? `<div class="repo-commit"><code>${esc(r.last_commit_hash)}</code> ${esc(r.last_commit_msg || "")} <span style="color:var(--text-3)">· ${esc(r.last_commit_author || "")} · ${fmtDate(r.last_commit_ts)}</span></div>`
              : ""
          }
          <div class="repo-actions">
            ${r.web_url ? `<button class="chip-btn" data-openurl="${esc(r.web_url)}">Mở GitHub</button>` : `<span class="badge">Local-only</span>`}
            <button class="chip-btn" data-fetchrepo="${esc(r.abs_path)}">Fetch --prune</button>
            <button class="chip-btn" data-openterm="${esc(r.abs_path)}">Terminal tại repo</button>
            <button class="chip-btn" data-openvscode="${esc(r.abs_path)}">VS Code</button>
          </div>
          ${branchesHtml}
          ${wtHtml}
        </div>`;
      });
      if (currentPreview?.git_status_lines?.length) {
        parts.push(`<div class="git-box"><strong>git status --short:</strong>\n${esc(currentPreview.git_status_lines.join("\n"))}</div>`);
      }
      body.innerHTML = parts.join("");
      body.querySelectorAll("[data-openurl]").forEach((el) => {
        el.addEventListener("click", () => openWebUrl(el.getAttribute("data-openurl")));
      });
      body.querySelectorAll("[data-openrepo]").forEach((el) => {
        el.addEventListener("click", () => openSubRepoDrawer(el.getAttribute("data-openrepo"), el.getAttribute("data-openmega")));
      });
      body.querySelectorAll("[data-openterm]").forEach((el) => {
        el.addEventListener("click", () => openWith(el.getAttribute("data-openterm"), "terminal"));
      });
      body.querySelectorAll("[data-openvscode]").forEach((el) => {
        el.addEventListener("click", () => openWith(el.getAttribute("data-openvscode"), "vscode"));
      });
      body.querySelectorAll("[data-copybr]").forEach((el) => {
        el.addEventListener("click", () => {
          navigator.clipboard?.writeText(el.getAttribute("data-copybr"));
          showToast(`Đã sao chép nhánh ${el.getAttribute("data-copybr")}`);
        });
      });
      body.querySelectorAll("[data-checkout-br]").forEach((el) => {
        el.addEventListener("click", async () => {
          const repoPath = el.getAttribute("data-checkout-repo");
          const br = el.getAttribute("data-checkout-br");
          el.disabled = true;
          try {
            const res = await api("/api/git/checkout", {
              method: "POST",
              body: JSON.stringify({ project_path: p.path, repo_path: repoPath, branch: br }),
            });
            applyPayload(res.data);
            showToast(res.message || `Đã chuyển sang nhánh ${br}`);
          } catch (err) {
            el.disabled = false;
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      body.querySelectorAll("[data-fetchrepo]").forEach((el) => {
        el.addEventListener("click", async () => {
          const repoPath = el.getAttribute("data-fetchrepo");
          el.disabled = true;
          el.textContent = "Đang fetch...";
          try {
            const res = await api("/api/git/fetch", {
              method: "POST",
              body: JSON.stringify({ project_path: p.path, repo_path: repoPath }),
            });
            applyPayload(res.data);
            showToast(res.message || "Đã chạy git fetch --all --prune");
          } catch (err) {
            el.disabled = false;
            el.textContent = "Fetch --prune";
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      return;
    }

    if (activeTab === "brain") {
      if (!currentPreview) {
        body.innerHTML = `<div class="preview-empty">Đang tải ghi chú...</div>`;
      } else if (!currentPreview.brain_markdown) {
        body.innerHTML = `<div class="preview-empty">Chưa có ghi chú liên kết trong ~/brain/projects/.</div>`;
      } else {
        body.innerHTML = renderSimpleMarkdown(currentPreview.brain_markdown);
      }
      return;
    }

    if (!currentPreview) {
      body.innerHTML = `<div class="preview-empty">Đang tải...</div>`;
      return;
    }
    const fp = [];
    if (currentPreview.readme_markdown) {
      fp.push(`<div class="sec-h">${esc(currentPreview.readme_name || "README.md")}</div>`);
      fp.push(renderSimpleMarkdown(currentPreview.readme_markdown));
    }
    fp.push(`<div class="sec-h">Cấu trúc tầng gốc (${(currentPreview.top_entries || []).length})</div>`);
    fp.push(
      (currentPreview.top_entries || [])
        .map((e) => `<div class="res-row"><span class="res-path">${e.is_dir ? "[DIR]" : "[FILE]"} ${esc(e.name)}</span><span class="res-size">${e.is_dir ? "" : fmtBytes(e.size_bytes)}</span></div>`)
        .join("") || `<div class="preview-empty">Thư mục trống.</div>`
    );
    body.innerHTML = fp.join("");
  }

  function renderSimpleMarkdown(md) {
    const lines = String(md || "").split("\n");
    let out = [];
    let inCode = false;
    let inList = false;
    const inlineFmt = (s) => esc(s).replace(/`([^`]+)`/g, "<code>$1</code>").replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
    for (const line of lines) {
      if (line.trim().startsWith("```")) {
        if (inList) { out.push("</ul>"); inList = false; }
        out.push(inCode ? "</pre>" : "<pre>");
        inCode = !inCode;
        continue;
      }
      if (inCode) { out.push(esc(line) + "\n"); continue; }
      const t = line.trim();
      if (!t) { if (inList) { out.push("</ul>"); inList = false; } continue; }
      if (t.startsWith("### ")) { if (inList) { out.push("</ul>"); inList = false; } out.push(`<h3>${inlineFmt(t.slice(4))}</h3>`); }
      else if (t.startsWith("## ")) { if (inList) { out.push("</ul>"); inList = false; } out.push(`<h2>${inlineFmt(t.slice(3))}</h2>`); }
      else if (t.startsWith("# ")) { if (inList) { out.push("</ul>"); inList = false; } out.push(`<h1>${inlineFmt(t.slice(2))}</h1>`); }
      else if (t.startsWith("- ") || t.startsWith("* ")) { if (!inList) { out.push("<ul>"); inList = true; } out.push(`<li>${inlineFmt(t.slice(2))}</li>`); }
      else { if (inList) { out.push("</ul>"); inList = false; } out.push(`<p>${inlineFmt(t)}</p>`); }
    }
    if (inList) out.push("</ul>");
    if (inCode) out.push("</pre>");
    return `<div class="md">${out.join("")}</div>`;
  }

  // =========================================================================
  // TOPOLOGY & INFRASTRUCTURE MAP
  // =========================================================================
  function renderTopology() {
    if (!payloadCache) return;
    const d = payloadCache.dashboard;
    const hosts = d.infra_hosts || [];
    const svcs = d.infra_services || [];
    const allGroups = [...hosts, ...svcs];

    if (!selectedTopoKey && allGroups.length > 0) {
      selectedTopoKey = `${allGroups[0].kind}:${allGroups[0].name}`;
    }

    const renderGroupNav = (list) =>
      list
        .map((g) => {
          const key = `${g.kind}:${g.name}`;
          return `<button class="nav-item ${key === selectedTopoKey ? "active" : ""}" data-tkey="${esc(key)}">
            <span class="nav-dot ${g.kind === "host" ? "c-blue" : "c-cyan"}"></span>
            <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(g.name)}</span>
            <span class="nav-badge">${g.projects.length}</span>
          </button>`;
        })
        .join("");

    $("topoHostsList").innerHTML = renderGroupNav(hosts) || `<div class="preview-empty" style="padding:8px">Chưa phát hiện máy chủ</div>`;
    $("topoServicesList").innerHTML = renderGroupNav(svcs) || `<div class="preview-empty" style="padding:8px">Chưa phát hiện dịch vụ</div>`;

    document.querySelectorAll("[data-tkey]").forEach((btn) => {
      btn.addEventListener("click", () => {
        selectedTopoKey = btn.getAttribute("data-tkey");
        renderTopology();
      });
    });

    const activeGroup = allGroups.find((g) => `${g.kind}:${g.name}` === selectedTopoKey);
    if (!activeGroup) {
      $("topoTitle").textContent = "Chưa có dữ liệu hạ tầng";
      $("topoSvgWrap").innerHTML = `<div class="preview-empty">Bấm "Index sâu" ở góc trên phải để quét toàn bộ kết nối dự án.</div>`;
      $("topoCards").innerHTML = "";
      return;
    }

    $("topoTitle").textContent = activeGroup.name;
    $("topoSub").textContent = `${activeGroup.projects.length} dự án đang gọi tới hoặc cấu hình kết nối với nút này · Bấm vào dự án để mở chi tiết`;

    const items = activeGroup.projects.slice(0, 18);
    const W = 820;
    const H = Math.max(300, Math.ceil(items.length / 2) * 44 + 70);
    const cx = W / 2;
    const cy = H / 2;
    const isDark = document.documentElement.getAttribute("data-theme") === "dark";
    const strokeCol = isDark ? "rgba(148,163,184,0.3)" : "rgba(15,23,42,0.16)";
    const nodeFill = isDark ? "#1e2633" : "#f8fafc";
    const textCol = isDark ? "#f1f5f9" : "#0f172a";

    const leftItems = items.filter((_, i) => i % 2 === 0);
    const rightItems = items.filter((_, i) => i % 2 === 1);

    const drawSide = (sideItems, isLeft) => {
      const gap = (H - 50) / Math.max(1, sideItems.length);
      return sideItems
        .map((pr, idx) => {
          const y = 30 + gap * idx + gap / 2;
          const x = isLeft ? 18 : W - 218;
          const anchorX = isLeft ? x + 200 : x;
          const hubX = isLeft ? cx - 105 : cx + 105;
          const dotColor = pr.days_untouched <= 7 ? "#ea580c" : pr.days_untouched <= 30 ? "#16a34a" : pr.days_untouched <= 90 ? "#d97706" : "#64748b";
          const label = pr.name.length > 22 ? pr.name.slice(0, 21) + "..." : pr.name;
          return `
            <path d="M ${anchorX} ${y} C ${(anchorX + hubX) / 2} ${y}, ${(anchorX + hubX) / 2} ${cy}, ${hubX} ${cy}" fill="none" stroke="${strokeCol}" stroke-width="1.6"/>
            <g class="svg-node" data-svgpath="${esc(pr.path)}" style="cursor:pointer">
              <rect x="${x}" y="${y - 15}" width="200" height="30" rx="8" fill="${nodeFill}" stroke="${dotColor}" stroke-width="1.3"/>
              <circle cx="${x + 13}" cy="${y}" r="4" fill="${dotColor}"/>
              <text x="${x + 24}" y="${y + 4}" font-size="11.5" font-weight="600" fill="${textCol}" font-family="-apple-system,sans-serif">${esc(label)}</text>
            </g>`;
        })
        .join("");
    };

    const hubTitle = activeGroup.name.length > 26 ? activeGroup.name.slice(0, 25) + "..." : activeGroup.name;
    $("topoSvgWrap").innerHTML = `
      <svg viewBox="0 0 ${W} ${H}" width="100%" style="max-width:860px;height:auto">
        ${drawSide(leftItems, true)}
        ${drawSide(rightItems, false)}
        <rect x="${cx - 105}" y="${cy - 28}" width="210" height="56" rx="14" fill="#2563eb"/>
        <text x="${cx}" y="${cy - 4}" text-anchor="middle" font-size="12" font-weight="700" fill="#ffffff" font-family="-apple-system,sans-serif">${esc(hubTitle)}</text>
        <text x="${cx}" y="${cy + 15}" text-anchor="middle" font-size="11" fill="rgba(255,255,255,0.85)" font-family="-apple-system,sans-serif">${activeGroup.projects.length} dự án kết nối</text>
      </svg>`;

    $("topoSvgWrap").querySelectorAll("[data-svgpath]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-svgpath"), "relations"));
    });

    $("topoCards").innerHTML = activeGroup.projects
      .map(
        (pr) => `
        <div class="topo-card" data-tcard="${esc(pr.path)}">
          <div style="display:flex;justify-content:space-between;align-items:center;gap:6px">
            <strong>${esc(pr.name)}</strong>
            <span class="badge">${fmtDaysUntouched(pr.days_untouched)}</span>
          </div>
          <div class="pill-list">
            ${(pr.ports || []).slice(0, 5).map((pt) => `<span class="badge git">:${pt}</span>`).join("")}
            ${pr.is_archived ? `<span class="badge">_archive</span>` : ""}
          </div>
        </div>`
      )
      .join("");
    $("topoCards").querySelectorAll("[data-tcard]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-tcard"), "relations"));
    });
  }

  // =========================================================================
  // LIVE HEALTH CHECK & LOCAL RUNNING SERVERS
  // =========================================================================
  async function runHealthCheck() {
    const btn = $("btnHealthCheck");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "Đang kiểm tra...";
    }
    showToast("Đang kiểm tra trực tiếp toàn bộ URL triển khai...");
    try {
      const res = await api("/api/health-check", { method: "POST", body: "{}" });
      applyPayload(res.data);
      showToast(`Đã kiểm tra ${res.checked} URL: ${res.up} hoạt động, ${res.down} không phản hồi`);
    } catch (err) {
      showToast(`Lỗi kiểm tra Live: ${err.message}`);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Kiểm tra Live";
      }
    }
  }

  async function loadRunningServers() {
    try {
      const res = await api("/api/running");
      runningServers = res.running || [];
      renderRunningStrip();
    } catch {}
  }

  function renderRunningStrip() {
    const pill = $("runningCountPill");
    const strip = $("runningStrip");
    if (!pill || !strip) return;
    pill.textContent = `${runningServers.length} đang chạy`;
    pill.className = runningServers.length > 0 ? "pill ok" : "pill paused";
    if (runningServers.length === 0) {
      strip.innerHTML = `<div class="preview-empty">Hiện không có dev server cục bộ nào đang mở cổng từ ~/Desktop/projects.</div>`;
      return;
    }
    strip.innerHTML = runningServers
      .map(
        (r) => `
        <div class="run-pill">
          <span class="run-port">:${r.port}</span>
          <div>
            <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap"><strong>${esc(r.project_name || r.command)}</strong> <span class="run-meta">(${esc(r.command)} · PID ${r.pid})</span></div>
            <div class="run-meta" title="${esc(r.cwd)}">${esc(r.cwd.replace(/^\/Users\/[^/]+/, "~"))}</div>
          </div>
          <div class="run-actions">
            <button class="chip-btn" data-runopen="${esc(r.local_url)}">Mở</button>
            ${r.project_path ? `<button class="chip-btn" data-runjump="${esc(r.project_path)}">Xem</button>` : ""}
            <button class="chip-btn" style="color:var(--danger)" data-runstop="${r.pid}">Dừng</button>
          </div>
        </div>`
      )
      .join("");

    strip.querySelectorAll("[data-runopen]").forEach((b) => {
      b.addEventListener("click", () => openWebUrl(b.getAttribute("data-runopen")));
    });
    strip.querySelectorAll("[data-runjump]").forEach((b) => {
      b.addEventListener("click", () => jumpToProject(b.getAttribute("data-runjump"), "card"));
    });
    strip.querySelectorAll("[data-runstop]").forEach((b) => {
      b.addEventListener("click", () => {
        const pid = Number(b.getAttribute("data-runstop"));
        openModal({
          title: `Dừng tiến trình PID ${pid}?`,
          bodyHtml: `<p>Gửi tín hiệu <code>SIGTERM</code> tới tiến trình dev server cục bộ này (PID ${pid}).</p>`,
          confirmText: "Dừng tiến trình",
          danger: true,
          onConfirm: async () => {
            try {
              const res = await api("/api/stop-pid", { method: "POST", body: JSON.stringify({ pid }) });
              showToast(res.message || "Đã dừng tiến trình");
              setTimeout(loadRunningServers, 600);
            } catch (err) {
              showToast(`Lỗi: ${err.message}`);
            }
          },
        });
      });
    });
  }

  // =========================================================================
  // BATCH CLEANUP & HYGIENE STUDIO (MODE 4)
  // =========================================================================
  function renderCleanupStudio() {
    if (!payloadCache) return;
    const st = payloadCache.stats;
    const caches = payloadCache.dashboard?.cleanup_caches || [];
    const loose = allProjects.filter((p) => p.kind !== "dir" && !p.is_archived);
    const dormant = allProjects
      .filter((p) => p.kind === "dir" && !p.is_archived && !p.pinned && (p.days_untouched > 90 || (p.deep && p.deep.total_files === 0)))
      .sort((a, b) => b.days_untouched - a.days_untouched);

    const looseBytes = loose.reduce((acc, x) => acc + (x.size_bytes || 0), 0);
    const dormantBytes = dormant.reduce((acc, x) => acc + (x.size_bytes || 0), 0);

    $("cleanupKpis").innerHTML = `
      <div class="kpi-card c-disk"><div class="kpi-label">Cache build tái sinh được</div><div class="kpi-val">${fmtBytes(st.reclaimable_bytes)}</div><div class="kpi-foot">${caches.length} thư mục lớn (>= 5 MB)</div></div>
      <div class="kpi-card c-git"><div class="kpi-label">Tệp lẻ &amp; Crash Log</div><div class="kpi-val">${loose.length}</div><div class="kpi-foot">${fmtBytes(looseBytes)} tại tầng gốc</div></div>
      <div class="kpi-card c-frozen"><div class="kpi-label">Ngủ đông (&gt; 90d) / Trống</div><div class="kpi-val">${dormant.length}</div><div class="kpi-foot">${fmtBytes(dormantBytes)} gợi ý _archive</div></div>
      <div class="kpi-card"><div class="kpi-label">Tổng dung lượng dự án</div><div class="kpi-val">${fmtBytes(st.total_size_bytes)}</div><div class="kpi-foot">${st.archived} mục đã nằm trong _archive</div></div>
    `;

    // Prune stale selections
    const validCacheSet = new Set(caches.map((c) => c.sub_path));
    selectedCaches = new Set([...selectedCaches].filter((k) => validCacheSet.has(k)));
    const validLooseSet = new Set(loose.map((x) => x.path));
    selectedLoose = new Set([...selectedLoose].filter((k) => validLooseSet.has(k)));
    const validDormantSet = new Set(dormant.map((x) => x.path));
    selectedDormant = new Set([...selectedDormant].filter((k) => validDormantSet.has(k)));

    // Render A: Caches
    $("cleanupCacheList").innerHTML = caches.length
      ? caches
          .map(
            (c) => `
          <label class="clean-row">
            <input type="checkbox" data-chk-cache="${esc(c.sub_path)}" ${selectedCaches.has(c.sub_path) ? "checked" : ""} />
            <div class="clean-main">
              <div class="clean-title">
                <span>${esc(c.project_name)}</span>
                <span class="badge">${esc(c.kind)}</span>
                <span class="age-pill ${c.days_untouched <= 14 ? "age-hot" : c.days_untouched <= 60 ? "age-cooling" : "age-dormant"}">${fmtDaysUntouched(c.days_untouched)} chưa đụng</span>
              </div>
              <div class="clean-sub">${esc(c.rel_path)}</div>
            </div>
            <span class="clean-size">${fmtBytes(c.size_bytes)}</span>
          </label>`
          )
          .join("")
      : `<div class="preview-empty">Không có thư mục build/cache lớn nào cần dọn.</div>`;

    $("cleanupCacheList").querySelectorAll("[data-chk-cache]").forEach((cb) => {
      cb.addEventListener("change", () => {
        const k = cb.getAttribute("data-chk-cache");
        if (cb.checked) selectedCaches.add(k);
        else selectedCaches.delete(k);
        updateCleanupButtons(caches, loose, dormant);
      });
    });

    // Render B: Loose files
    $("cleanupLooseList").innerHTML = loose.length
      ? loose
          .map(
            (l) => `
          <label class="clean-row">
            <input type="checkbox" data-chk-loose="${esc(l.path)}" ${selectedLoose.has(l.path) ? "checked" : ""} />
            <div class="clean-main">
              <div class="clean-title">
                <span>${esc(l.name)}</span>
                <span class="badge ${l.kind === "crash_log" ? "loose" : ""}">${l.kind === "crash_log" ? "Crash Log" : l.kind === "archive_file" ? "File nén" : "Tệp lẻ"}</span>
              </div>
              <div class="clean-sub">${fmtDaysUntouched(l.days_untouched)}</div>
            </div>
            <span class="clean-size">${fmtBytes(l.size_bytes)}</span>
          </label>`
          )
          .join("")
      : `<div class="preview-empty">Tầng gốc đã sạch, không còn tệp lẻ hay crash log.</div>`;

    $("cleanupLooseList").querySelectorAll("[data-chk-loose]").forEach((cb) => {
      cb.addEventListener("change", () => {
        const k = cb.getAttribute("data-chk-loose");
        if (cb.checked) selectedLoose.add(k);
        else selectedLoose.delete(k);
        updateCleanupButtons(caches, loose, dormant);
      });
    });

    // Render C: Dormant projects
    $("cleanupDormantList").innerHTML = dormant.length
      ? dormant
          .map(
            (d) => `
          <label class="clean-row">
            <input type="checkbox" data-chk-dormant="${esc(d.path)}" ${selectedDormant.has(d.path) ? "checked" : ""} />
            <div class="clean-main">
              <div class="clean-title">
                <span>${esc(d.name)}</span>
                <span class="age-pill age-dormant">${fmtDaysUntouched(d.days_untouched)}</span>
                ${d.deep && d.deep.total_files === 0 ? `<span class="badge loose">Thư mục trống</span>` : ""}
                ${d.brain_ref_count > 0 ? `<span class="badge dirty">${d.brain_ref_count} ref brain</span>` : `<span class="badge git">0 ref brain</span>`}
              </div>
              <div class="clean-sub">${esc(d.summary || CAT_LABELS[d.category] || d.category)}</div>
            </div>
            <span class="clean-size">${fmtBytes(d.size_bytes)}</span>
          </label>`
          )
          .join("")
      : `<div class="preview-empty">Không có dự án ngủ đông nào cần lưu trữ.</div>`;

    $("cleanupDormantList").querySelectorAll("[data-chk-dormant]").forEach((cb) => {
      cb.addEventListener("change", () => {
        const k = cb.getAttribute("data-chk-dormant");
        if (cb.checked) selectedDormant.add(k);
        else selectedDormant.delete(k);
        updateCleanupButtons(caches, loose, dormant);
      });
    });

    updateCleanupButtons(caches, loose, dormant);
  }

  function updateCleanupButtons(caches, loose, dormant) {
    const cacheBytes = caches.filter((c) => selectedCaches.has(c.sub_path)).reduce((a, b) => a + b.size_bytes, 0);
    const btnC = $("btnExecCacheClean");
    btnC.disabled = selectedCaches.size === 0;
    btnC.textContent = selectedCaches.size > 0
      ? `Dọn ${selectedCaches.size} cache (${fmtBytes(cacheBytes)})`
      : "Dọn cache đã chọn (0)";

    const btnLA = $("btnExecLooseArchive");
    const btnLT = $("btnExecLooseTrash");
    btnLA.disabled = selectedLoose.size === 0;
    btnLT.disabled = selectedLoose.size === 0;
    btnLA.textContent = `Archive (${selectedLoose.size})`;
    btnLT.textContent = `Thùng rác (${selectedLoose.size})`;

    const btnDA = $("btnExecDormantArchive");
    btnDA.disabled = selectedDormant.size === 0;
    btnDA.textContent = `Chuyển _archive (${selectedDormant.size})`;
  }

  // =========================================================================
  // VISUAL AI CARD EDITOR (.projhub.json)
  // =========================================================================
  function openCardEditor(p) {
    const c = p.card || {};
    const depsText = (c.deployments || [])
      .map((d) => [d.env || "production", d.target || "", d.service || "", d.url || "", d.status || "live"].join(" | "))
      .join("\n");
    const urlsText = (c.urls || []).map((u) => `${u.label} | ${u.url}`).join("\n");
    const cmdsText = Object.entries(c.commands || {}).map(([k, v]) => `${k} = ${v}`).join("\n");
    const nextText = (c.last_session?.next_steps || []).join("\n");
    const warnText = (c.last_session?.warnings || []).join("\n");

    const modalCard = document.querySelector(".modal-card");
    modalCard.classList.add("wide");

    openModal({
      title: `Chỉnh sửa .projhub.json — ${p.name}`,
      bodyHtml: `<div class="editor-form">
        <div class="meta-grid">
          <label class="field"><span>Tiêu đề hiển thị</span><input id="edTitle" type="text" value="${esc(c.title || p.name)}" /></label>
          <label class="field"><span>Trạng thái</span>
            <select id="edStatus">
              <option value="active" ${c.status === "active" ? "selected" : ""}>Đang làm (active)</option>
              <option value="paused" ${c.status === "paused" ? "selected" : ""}>Tạm dừng (paused)</option>
              <option value="archive" ${c.status === "archive" ? "selected" : ""}>Lưu trữ (archive)</option>
            </select>
          </label>
        </div>
        <label class="field"><span>Mô tả ngắn 1 câu (tagline)</span><input id="edTagline" type="text" value="${esc(c.tagline || "")}" /></label>
        <label class="field"><span>Môi trường triển khai — mỗi dòng: env | Máy chủ/Đích | Dịch vụ &amp; Cổng | URL | live/staging/stopped</span><textarea id="edDeps" rows="3" placeholder="production | VPS web (203.0.113.10) | PM2 :3006 | https://... | live">${esc(depsText)}</textarea></label>
        <label class="field"><span>Liên kết nhanh — mỗi dòng: Nhãn | https://...</span><textarea id="edUrls" rows="2">${esc(urlsText)}</textarea></label>
        <label class="field"><span>Lệnh chạy nhanh — mỗi dòng: tên = lệnh shell</span><textarea id="edCmds" rows="2">${esc(cmdsText)}</textarea></label>
        <label class="field"><span>Tóm tắt phiên gần nhất</span><textarea id="edSummary" rows="2">${esc(c.last_session?.summary || "")}</textarea></label>
        <div class="meta-grid">
          <label class="field"><span>Bước tiếp theo (mỗi dòng 1 mục)</span><textarea id="edNext" rows="3">${esc(nextText)}</textarea></label>
          <label class="field"><span>Cảnh báo / Bẫy (mỗi dòng 1 mục)</span><textarea id="edWarn" rows="3">${esc(warnText)}</textarea></label>
        </div>
      </div>`,
      confirmText: "Lưu .projhub.json",
      onConfirm: async () => {
        modalCard.classList.remove("wide");
        const nextCard = JSON.parse(JSON.stringify(c));
        nextCard.schema = 1;
        nextCard.title = $("edTitle").value.trim() || p.name;
        nextCard.status = $("edStatus").value;
        nextCard.tagline = $("edTagline").value.trim();

        nextCard.deployments = $("edDeps").value
          .split("\n")
          .map((l) => l.trim())
          .filter(Boolean)
          .map((l) => {
            const parts = l.split("|").map((s) => s.trim());
            return {
              env: parts[0] || "production",
              target: parts[1] || "",
              service: parts[2] || "",
              url: parts[3] || null,
              status: parts[4] || "live",
            };
          })
          .filter((d) => d.target);

        nextCard.urls = $("edUrls").value
          .split("\n")
          .map((l) => l.trim())
          .filter(Boolean)
          .map((l) => {
            const [lbl, link] = l.split("|").map((s) => s.trim());
            return link ? { label: lbl || link, url: link } : null;
          })
          .filter(Boolean);

        const cmds = {};
        $("edCmds").value.split("\n").forEach((l) => {
          const idx = l.indexOf("=");
          if (idx > 0) {
            const k = l.slice(0, idx).trim();
            const v = l.slice(idx + 1).trim();
            if (k && v) cmds[k] = v;
          }
        });
        nextCard.commands = cmds;

        nextCard.last_session = {
          ...(nextCard.last_session || {}),
          date: new Date().toISOString().slice(0, 10),
          agent: "ProjHub Editor",
          summary: $("edSummary").value.trim(),
          next_steps: $("edNext").value.split("\n").map((s) => s.trim()).filter(Boolean),
          warnings: $("edWarn").value.split("\n").map((s) => s.trim()).filter(Boolean),
        };

        try {
          const res = await api("/api/card/save", {
            method: "POST",
            body: JSON.stringify({ path: p.path, card: nextCard }),
          });
          applyPayload(res.data);
          showToast(`Đã lưu .projhub.json cho ${p.name}`);
        } catch (err) {
          showToast(`Lỗi lưu thẻ AI: ${err.message}`);
        }
      },
    });
  }

  // =========================================================================
  // FLOATING COMMAND PALETTE (Cmd+K)
  // =========================================================================
  const PALETTE_ACTIONS = [
    { kind: "action", title: "Mở Dự án Trọng tâm — Mega-Hub & Agent Bus", sub: "Xem các sub-repo, kênh liên lạc giữa các AI Agent (BUS.jsonl) và Quyết định chung", run: () => { if (payloadCache?.focus_suite) selectedSuiteName = payloadCache.focus_suite; setMode("suites"); } },
    { kind: "action", title: "Mở Hạ tầng, VPS, SSH Keys & Domain (Cmd+4)", sub: "Quản lý toàn bộ VPS online, Homelab Proxmox, ~/.ssh/config, SSH keys và DNS domain/subdomain", run: () => { activeInfraTab = "servers"; setMode("topology"); } },
    { kind: "action", title: "Quản lý SSH Config & SSH Keys (~/.ssh/)", sub: "Test kết nối SSH, thêm/sửa Host, copy Public Key .pub, tạo key Ed25519 mới", run: () => { activeInfraTab = "ssh"; setMode("topology"); } },
    { kind: "action", title: "Tra cứu Domain & Subdomain DNS + Live HTTP", sub: "Xem toàn bộ tên miền trỏ về VPS/Homelab và kiểm tra DNS A/CNAME trực tiếp", run: () => { activeInfraTab = "domains"; setMode("topology"); runInfraDnsCheck(); } },
    { kind: "action", title: "Tìm xuyên suốt mã nguồn & ghi chú mọi dự án (?chuỗi)", sub: "Gõ ?từ-khóa ngay tại đây để tìm tên hàm, domain, biến môi trường, ghi chú (< 200ms)", run: () => { openCmdPalette(); $("cmdkInput").value = "?"; $("cmdkInput").focus(); renderCmdPalette(); } },
    { kind: "action", title: "Kiểm tra sức khỏe VPS & Homelab qua SSH (RAM / Ổ đĩa)", sub: "Đo chỉ-đọc Disk %, RAM, Load, PM2 của các máy chủ Linux khai báo trong inventory.json", run: () => { setMode("dashboard"); runVpsTelemetry(); } },
    { kind: "action", title: "Mở Dự án lớn / Hệ sinh thái (Cmd+2)", sub: "Xem các nhóm dự án con chung hệ sinh thái sản phẩm / nghiệp vụ", run: () => setMode("suites") },
    { kind: "action", title: "Lọc dự án có Ghi chú / TODO đang mở", sub: "Tìm nhanh mọi dự án có NOTES.md, TODO.md, PLAN.md, HANDOFF.md", run: () => jumpToExplorerFilter({ view: "notes" }) },
    { kind: "action", title: "Lọc dự án nhiều nhánh / Git Worktree", sub: "Xem toàn bộ repo đang tách nhiều nhánh hoặc chạy song song worktree", run: () => jumpToExplorerFilter({ view: "multibranch" }) },
    { kind: "action", title: "Kiểm tra trạng thái Live tất cả URL triển khai", sub: "Gửi probe HTTP song song đo trạng thái và độ trễ ms", run: () => { setMode("dashboard"); runHealthCheck(); } },
    { kind: "action", title: "Quét tiến trình & cổng đang chạy trên Mac", sub: "Tìm mọi dev server đang mở cổng trong ~/Desktop/projects", run: () => { setMode("dashboard"); loadRunningServers(); } },
    { kind: "action", title: "Mở Dọn dẹp Ổ đĩa & Tối ưu (67+ GB cache)", sub: "Dọn hàng loạt target, node_modules, .venv, crash log, ngủ đông", run: () => setMode("cleanup") },
    { kind: "action", title: "Xem Bản đồ Hạ tầng & Quan hệ (Topology)", sub: "Xem sơ đồ các dự án gọi tới từng VPS/Homelab và API", run: () => setMode("topology") },
    { kind: "action", title: "Lọc các dự án đã triển khai (LIVE / STAGING)", sub: "Chỉ hiển thị các dự án đang có điểm triển khai", run: () => jumpToExplorerFilter({ view: "deployed", sort: "deployed" }) },
    { kind: "action", title: "Chạy Deep Index toàn bộ dự án", sub: "Quét sâu lại mã nguồn, Git đa repo, nhánh, worktree, CSDL và hạ tầng", run: () => $("btnDeepReindex").click() },
    { kind: "action", title: "Xuất ~/brain/projects-index.md", sub: "Đồng bộ danh mục mới nhất cho cả bạn và AI Agent", run: () => $("btnSyncBrain").click() },
    { kind: "action", title: "Tạo thư mục nháp trong _scratch/", sub: "Giữ tầng gốc ~/Desktop/projects luôn gọn", run: () => $("btnNewScratch").click() },
  ];

  function openCmdPalette() {
    cmdkOpen = true;
    cmdkIdx = 0;
    $("cmdkBackdrop").classList.remove("hidden");
    $("cmdkInput").value = "";
    renderCmdPalette();
    setTimeout(() => $("cmdkInput").focus(), 20);
  }
  function closeCmdPalette() {
    cmdkOpen = false;
    $("cmdkBackdrop").classList.add("hidden");
  }

  function renderCmdPalette() {
    const raw = $("cmdkInput").value.trim();
    const listEl = $("cmdkList");

    // Cross-project full-text code & notes search mode: starts with "?"
    if (raw.startsWith("?")) {
      const term = raw.slice(1).trim();
      if (term.length < 2) {
        cmdkItems = [];
        listEl.innerHTML = `<div class="preview-empty" style="padding:16px;text-align:center">Gõ ít nhất 2 ký tự sau dấu <code>?</code> để tìm xuyên suốt mã nguồn, cấu hình và ghi chú của mọi dự án + <code>~/brain</code> (vd: <code>?nginx</code>, <code>?TELEGRAM</code>, <code>?8080</code>).</div>`;
        return;
      }
      if (!codeSearchCache || codeSearchCache.query !== term) {
        clearTimeout(codeSearchTimer);
        codeSearchLoading = true;
        listEl.innerHTML = `<div class="preview-empty" style="padding:16px;text-align:center">Đang quét song song mã nguồn &amp; ghi chú cho "<strong>${esc(term)}</strong>"...</div>`;
        codeSearchTimer = setTimeout(async () => {
          try {
            const res = await api("/api/search-code", { method: "POST", body: JSON.stringify({ query: term }) });
            codeSearchCache = { query: term, result: res.result };
          } catch {
            codeSearchCache = { query: term, result: { query: term, elapsed_ms: 0, total_hits: 0, hits: [] } };
          } finally {
            codeSearchLoading = false;
            if (cmdkOpen) renderCmdPalette();
          }
        }, 180);
        return;
      }
      const res = codeSearchCache.result;
      const hits = res.hits || [];
      cmdkItems = hits.map((h) => ({ kind: "codehit", hit: h }));
      if (cmdkIdx >= cmdkItems.length) cmdkIdx = Math.max(0, cmdkItems.length - 1);
      if (!hits.length) {
        listEl.innerHTML = `<div class="preview-empty" style="padding:16px;text-align:center">Không tìm thấy "${esc(term)}" trong mã nguồn hay ghi chú (${res.elapsed_ms}ms).</div>`;
        return;
      }
      listEl.innerHTML =
        `<div style="padding:4px 10px;font-size:11px;color:var(--text-3);display:flex;justify-content:space-between"><span>Tìm thấy ${res.total_hits} kết quả (hiển thị ${hits.length}) trong ${res.elapsed_ms}ms</span><span>Enter: Mở đúng dòng trong VS Code · Cmd+Enter: Xem dự án</span></div>` +
        hits
          .map(
            (h, i) => `
          <div class="cmdk-item ${i === cmdkIdx ? "active" : ""}" data-cmdk="${i}">
            <div style="min-width:0;flex:1">
              <div class="cmdk-item-title">${esc(h.project_name)} <span style="font-weight:500;color:var(--text-3)">· ${esc(h.rel_file)}:${h.line_no}</span></div>
              <div class="cmdk-snippet">${esc(h.snippet)}</div>
            </div>
            <span class="badge ${h.is_note ? "note-ok" : ""}">${h.is_note ? "Ghi chú" : "Mã nguồn"}</span>
          </div>`
          )
          .join("");
      listEl.querySelectorAll("[data-cmdk]").forEach((el) => {
        el.addEventListener("click", () => executeCmdkItem(Number(el.getAttribute("data-cmdk")), false, false));
      });
      return;
    }

    const q = foldVi(raw);
    const matchedActions = PALETTE_ACTIONS.filter((a) => !q || foldVi(`${a.title} ${a.sub}`).includes(q));
    const matchedProjects = allProjects
      .map((p) => ({ p, score: scoreMatch(p, q) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score || b.p.last_touched_secs - a.p.last_touched_secs)
      .slice(0, 18)
      .map((x) => ({
        kind: "project",
        project: x.p,
        title: x.p.name,
        sub: x.p.deploy_summary ? `${x.p.deploy_summary} · ${x.p.summary}` : (x.p.summary || x.p.rel_path),
      }));

    cmdkItems = q ? [...matchedProjects, ...matchedActions.slice(0, 4)] : [...matchedActions.slice(0, 6), ...matchedProjects.slice(0, 10)];
    if (cmdkIdx >= cmdkItems.length) cmdkIdx = Math.max(0, cmdkItems.length - 1);

    if (!cmdkItems.length) {
      listEl.innerHTML = `<div class="preview-empty" style="padding:14px;text-align:center">Không tìm thấy dự án hoặc lệnh phù hợp. Thử gõ <code>?${esc(raw)}</code> để tìm bên trong mã nguồn!</div>`;
      return;
    }
    listEl.innerHTML = cmdkItems
      .map(
        (it, i) => `
        <div class="cmdk-item ${i === cmdkIdx ? "active" : ""}" data-cmdk="${i}">
          <div style="min-width:0">
            <div class="cmdk-item-title">${esc(it.title)}</div>
            <div class="cmdk-item-sub">${esc(it.sub)}</div>
          </div>
          <span class="badge ${it.kind === "action" ? "tag" : it.project?.is_deployed ? "deploy" : ""}">${it.kind === "action" ? "Lệnh" : fmtDaysUntouched(it.project.days_untouched)}</span>
        </div>`
      )
      .join("");

    listEl.querySelectorAll("[data-cmdk]").forEach((el) => {
      el.addEventListener("click", () => executeCmdkItem(Number(el.getAttribute("data-cmdk")), false, false));
    });
  }

  async function executeCmdkItem(index, metaKey, shiftKey) {
    const it = cmdkItems[index];
    if (!it) return;
    closeCmdPalette();
    if (it.kind === "action") {
      it.run();
      return;
    }
    if (it.kind === "codehit") {
      if (metaKey && it.hit.project_name !== "~/brain") {
        jumpToProject(it.hit.project_path, it.hit.is_note ? "notes" : "card");
        return;
      }
      try {
        const res = await api("/api/open-file", {
          method: "POST",
          body: JSON.stringify({ file: it.hit.abs_file, line: it.hit.line_no }),
        });
        showToast(res.message || "Đã mở tệp trong VS Code");
      } catch (err) {
        showToast(`Lỗi mở tệp: ${err.message}`);
      }
      return;
    }
    if (metaKey) openWith(it.project.path, "terminal");
    else if (shiftKey) openWith(it.project.path, "vscode");
    else jumpToProject(it.project.path, "card");
  }

  // =========================================================================
  // ACTIONS & MODALS
  // =========================================================================
  let modalHandler = null;
  function openModal({ title, bodyHtml, extraHtml = "", confirmText = "Xác nhận", danger = false, onConfirm }) {
    $("modalTitle").textContent = title;
    $("modalBody").innerHTML = bodyHtml;
    const extra = $("modalExtra");
    if (extraHtml) { extra.innerHTML = extraHtml; extra.classList.remove("hidden"); }
    else { extra.innerHTML = ""; extra.classList.add("hidden"); }
    const btn = $("modalConfirm");
    btn.textContent = confirmText;
    btn.className = danger ? "btn btn-danger-soft" : "btn btn-primary";
    modalHandler = onConfirm;
    $("modalBackdrop").classList.remove("hidden");
  }
  function closeModal() {
    $("modalBackdrop").classList.add("hidden");
    document.querySelector(".modal-card")?.classList.remove("wide");
    modalHandler = null;
  }
  $("modalCancel").addEventListener("click", closeModal);
  $("modalBackdrop").addEventListener("click", (e) => { if (e.target === $("modalBackdrop")) closeModal(); });
  $("modalConfirm").addEventListener("click", async () => {
    if (!modalHandler) return closeModal();
    const fn = modalHandler;
    closeModal();
    await fn();
  });

  async function openWith(path, target) {
    if (!path) return;
    try {
      const res = await api("/api/open", { method: "POST", body: JSON.stringify({ path, target }) });
      showToast(res.message || "Đã mở");
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  }

  async function openWebUrl(url) {
    try {
      const res = await api("/api/open-url", { method: "POST", body: JSON.stringify({ url }) });
      showToast(res.message || "Đã mở trình duyệt");
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  }

  async function togglePin(p) {
    try {
      const payload = await api("/api/meta", {
        method: "POST",
        body: JSON.stringify({ path: p.path, pinned: !p.pinned }),
      });
      applyPayload(payload);
      showToast(!p.pinned ? `Đã ghim ${p.name}` : `Đã bỏ ghim ${p.name}`);
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  }

  function promptArchive(p) {
    const warn = p.brain_ref_count > 0
      ? `<p style="color:var(--warn)"><strong>Lưu ý:</strong> Có ${p.brain_ref_count} dòng trong <code>~/brain</code> nhắc đường dẫn gốc của thư mục này.</p>`
      : "";
    openModal({
      title: `Chuyển "${p.name}" vào _archive?`,
      bodyHtml: `<p>Mục sẽ được chuyển sang <code>_archive/${esc(p.category)}/${esc(p.name)}</code> và có thể bấm <strong>Khôi phục</strong> bất kỳ lúc nào.</p>${warn}`,
      confirmText: "Chuyển vào _archive",
      onConfirm: async () => {
        try {
          const res = await api("/api/archive", {
            method: "POST",
            body: JSON.stringify({ path: p.path, category: p.category }),
          });
          selectedPath = res.new_path;
          applyPayload(res.data);
          showToast(`Đã lưu trữ ${p.name}`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  }

  document.querySelectorAll(".mode-btn").forEach((b) => {
    b.addEventListener("click", () => setMode(b.getAttribute("data-mode")));
  });
  $("btnOpenTopologyFromDash").addEventListener("click", () => setMode("topology"));
  $("btnFilterDeployed").addEventListener("click", () => jumpToExplorerFilter({ view: "deployed", sort: "deployed" }));
  $("btnHealthCheck").addEventListener("click", runHealthCheck);
  $("btnRefreshRunning").addEventListener("click", loadRunningServers);
  $("btnOpenCmdPalette").addEventListener("click", openCmdPalette);

  $("cmdkBackdrop").addEventListener("click", (e) => { if (e.target === $("cmdkBackdrop")) closeCmdPalette(); });
  $("cmdkInput").addEventListener("input", () => { cmdkIdx = 0; renderCmdPalette(); });
  $("cmdkInput").addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (cmdkItems.length) { cmdkIdx = (cmdkIdx + 1) % cmdkItems.length; renderCmdPalette(); }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (cmdkItems.length) { cmdkIdx = (cmdkIdx - 1 + cmdkItems.length) % cmdkItems.length; renderCmdPalette(); }
    } else if (e.key === "Enter") {
      e.preventDefault();
      executeCmdkItem(cmdkIdx, e.metaKey || e.ctrlKey, e.shiftKey);
    } else if (e.key === "Escape") {
      e.preventDefault();
      closeCmdPalette();
    }
  });

  // Cleanup studio preset & batch buttons
  $("btnSelCache14").addEventListener("click", () => {
    const caches = payloadCache?.dashboard?.cleanup_caches || [];
    selectedCaches = new Set(caches.filter((c) => c.days_untouched > 14).map((c) => c.sub_path));
    renderCleanupStudio();
  });
  $("btnSelCache60").addEventListener("click", () => {
    const caches = payloadCache?.dashboard?.cleanup_caches || [];
    selectedCaches = new Set(caches.filter((c) => c.days_untouched > 60).map((c) => c.sub_path));
    renderCleanupStudio();
  });
  $("btnSelCacheNone").addEventListener("click", () => {
    selectedCaches.clear();
    renderCleanupStudio();
  });
  $("btnExecCacheClean").addEventListener("click", () => {
    const caches = (payloadCache?.dashboard?.cleanup_caches || []).filter((c) => selectedCaches.has(c.sub_path));
    if (!caches.length) return;
    const totalB = caches.reduce((a, b) => a + b.size_bytes, 0);
    openModal({
      title: `Dọn ${caches.length} thư mục cache (${fmtBytes(totalB)})?`,
      bodyHtml: `<p>Toàn bộ <strong>${caches.length} thư mục build/dependencies</strong> đã chọn sẽ được đưa vào <strong>Thùng rác macOS</strong> (giải phóng khoảng ${fmtBytes(totalB)}). Mã nguồn không bị ảnh hưởng.</p>`,
      confirmText: "Đưa vào Thùng rác",
      danger: true,
      onConfirm: async () => {
        try {
          const res = await api("/api/batch-trash-cache", {
            method: "POST",
            body: JSON.stringify({ items: caches.map((c) => ({ project_path: c.project_path, sub_path: c.sub_path })) }),
          });
          selectedCaches.clear();
          applyPayload(res.data);
          showToast(`Đã đưa ${res.cleaned} thư mục cache vào Thùng rác`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  });

  $("btnSelCrash").addEventListener("click", () => {
    selectedLoose = new Set(allProjects.filter((p) => p.kind === "crash_log" && !p.is_archived).map((p) => p.path));
    renderCleanupStudio();
  });
  $("btnExecLooseArchive").addEventListener("click", () => {
    const paths = [...selectedLoose];
    if (!paths.length) return;
    openModal({
      title: `Chuyển ${paths.length} tệp lẻ vào _archive/loose?`,
      bodyHtml: `<p>Các tệp sẽ được gom gọn vào <code>~/Desktop/projects/_archive/loose/</code> và có thể khôi phục bất kỳ lúc nào.</p>`,
      confirmText: "Chuyển vào _archive",
      onConfirm: async () => {
        try {
          const res = await api("/api/batch-archive", { method: "POST", body: JSON.stringify({ paths }) });
          selectedLoose.clear();
          applyPayload(res.data);
          showToast(`Đã chuyển ${res.moved} tệp vào _archive`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  });
  $("btnExecLooseTrash").addEventListener("click", () => {
    const paths = [...selectedLoose];
    if (!paths.length) return;
    openModal({
      title: `Đưa ${paths.length} tệp lẻ vào Thùng rác macOS?`,
      bodyHtml: `<p>Các tệp đã chọn sẽ được chuyển vào <strong>Thùng rác macOS (Trash)</strong>.</p>`,
      confirmText: "Đưa vào Thùng rác",
      danger: true,
      onConfirm: async () => {
        try {
          const res = await api("/api/batch-trash", { method: "POST", body: JSON.stringify({ paths }) });
          selectedLoose.clear();
          applyPayload(res.data);
          showToast(`Đã đưa ${res.trashed} tệp vào Thùng rác`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  });

  $("btnSelDormantSafe").addEventListener("click", () => {
    selectedDormant = new Set(
      allProjects
        .filter((p) => p.kind === "dir" && !p.is_archived && !p.pinned && p.brain_ref_count === 0 && (p.days_untouched > 90 || (p.deep && p.deep.total_files === 0)))
        .map((p) => p.path)
    );
    renderCleanupStudio();
  });
  $("btnExecDormantArchive").addEventListener("click", () => {
    const paths = [...selectedDormant];
    if (!paths.length) return;
    openModal({
      title: `Chuyển ${paths.length} dự án ngủ đông vào _archive/?`,
      bodyHtml: `<p>Toàn bộ <strong>${paths.length} thư mục</strong> sẽ được xếp gọn theo nhóm trong <code>~/Desktop/projects/_archive/</code> và luôn có nút Khôi phục 1 chạm.</p>`,
      confirmText: "Chuyển vào _archive",
      onConfirm: async () => {
        try {
          const res = await api("/api/batch-archive", { method: "POST", body: JSON.stringify({ paths }) });
          selectedDormant.clear();
          applyPayload(res.data);
          showToast(`Đã lưu trữ ${res.moved} dự án vào _archive`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  });

  $("dashSearchInput").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      jumpToExplorerFilter({ query: e.target.value.trim() });
      $("searchInput").focus();
    }
  });

  document.querySelectorAll(".nav-item[data-view]").forEach((btn) => {
    btn.addEventListener("click", () => {
      activeView = btn.getAttribute("data-view");
      syncSidebarActive();
      renderExplorerList();
    });
  });
  document.querySelectorAll(".nav-item[data-cat]").forEach((btn) => {
    btn.addEventListener("click", () => {
      activeCategory = btn.getAttribute("data-cat");
      syncSidebarActive();
      renderExplorerList();
    });
  });

  $("searchInput").addEventListener("input", (e) => {
    searchQuery = e.target.value;
    $("clearSearchBtn").classList.toggle("hidden", !searchQuery);
    renderExplorerList();
  });
  $("clearSearchBtn").addEventListener("click", () => {
    searchQuery = "";
    $("searchInput").value = "";
    $("clearSearchBtn").classList.add("hidden");
    renderExplorerList();
    $("searchInput").focus();
  });
  $("sortSelect").addEventListener("change", (e) => { sortMode = e.target.value; renderExplorerList(); });
  $("techFilterSelect").addEventListener("change", (e) => { activeTech = e.target.value; renderExplorerList(); });

  $("projectList").addEventListener("click", async (e) => {
    const pinTarget = e.target.closest("[data-pin]");
    if (pinTarget) {
      e.stopPropagation();
      const p = allProjects.find((x) => x.path === pinTarget.getAttribute("data-pin"));
      if (p) await togglePin(p);
      return;
    }
    const row = e.target.closest(".proj-row");
    if (row) selectProject(row.getAttribute("data-path"));
  });
  $("projectList").addEventListener("dblclick", (e) => {
    const row = e.target.closest(".proj-row");
    if (row) openWith(row.getAttribute("data-path"), "finder");
  });

  $("inspPinBtn").addEventListener("click", () => {
    const p = allProjects.find((x) => x.path === selectedPath);
    if (p) togglePin(p);
  });
  document.querySelectorAll("[data-open]").forEach((btn) => {
    btn.addEventListener("click", () => openWith(selectedPath, btn.getAttribute("data-open")));
  });
  $("btnCopyPath").addEventListener("click", () => openWith(selectedPath, "copy"));

  document.querySelectorAll(".tab").forEach((tab) => {
    tab.addEventListener("click", () => {
      activeTab = tab.getAttribute("data-tab");
      updateTabUI();
      const p = allProjects.find((x) => x.path === selectedPath);
      if (p) renderInspectorTab(p);
    });
  });

  $("btnSaveMeta").addEventListener("click", async () => {
    if (!selectedPath) return;
    const tags = $("metaTags").value.split(",").map((s) => s.trim()).filter(Boolean);
    try {
      const payload = await api("/api/meta", {
        method: "POST",
        body: JSON.stringify({
          path: selectedPath,
          status: $("metaStatus").value,
          category: $("metaCategory").value,
          suite: $("metaSuite") ? $("metaSuite").value.trim() : undefined,
          tags,
          note: $("metaNote").value,
        }),
      });
      applyPayload(payload);
      $("metaSaveHint").textContent = "Đã lưu";
      showToast("Đã lưu ghi chú & phân loại");
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  });

  $("btnArchive").addEventListener("click", () => {
    const p = allProjects.find((x) => x.path === selectedPath);
    if (p) promptArchive(p);
  });

  $("btnRestore").addEventListener("click", async () => {
    const p = allProjects.find((x) => x.path === selectedPath);
    if (!p) return;
    try {
      const res = await api("/api/restore", { method: "POST", body: JSON.stringify({ path: p.path }) });
      selectedPath = res.new_path;
      applyPayload(res.data);
      showToast(`Đã khôi phục ${p.name}`);
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  });

  $("btnTrash").addEventListener("click", () => {
    const p = allProjects.find((x) => x.path === selectedPath);
    if (!p) return;
    openModal({
      title: `Đưa "${p.name}" vào Thùng rác macOS?`,
      bodyHtml: `<p>Mục <code>${esc(p.rel_path)}</code> (${fmtBytes(p.size_bytes)}) sẽ được đưa vào <strong>Thùng rác (Trash)</strong> của macOS.</p>`,
      confirmText: "Chuyển vào Thùng rác",
      danger: true,
      onConfirm: async () => {
        try {
          const res = await api("/api/trash", { method: "POST", body: JSON.stringify({ path: p.path }) });
          selectedPath = null;
          applyPayload(res.data);
          showToast(`Đã đưa ${p.name} vào Thùng rác`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
  });

  $("btnNewScratch").addEventListener("click", () => {
    openModal({
      title: "Tạo thư mục nháp trong _scratch/",
      bodyHtml: `<p>Thư mục thử nghiệm sẽ nằm gọn trong <code>~/Desktop/projects/_scratch/</code> để không làm rối tầng gốc.</p>`,
      extraHtml: `<label class="field"><span>Tên thư mục</span><input id="scratchNameInput" type="text" placeholder="vd: test-ocr-2026" /></label>`,
      confirmText: "Tạo & Mở Finder",
      onConfirm: async () => {
        const name = ($("scratchNameInput")?.value || "").trim();
        if (!name) return showToast("Vui lòng nhập tên");
        try {
          const res = await api("/api/scratch", { method: "POST", body: JSON.stringify({ name, open_with: "finder" }) });
          selectedPath = res.new_path;
          applyPayload(res.data);
          showToast(`Đã tạo _scratch/${name}`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("scratchNameInput")?.focus(), 40);
  });

  $("btnRescan").addEventListener("click", async () => {
    try {
      const data = await api("/api/rescan", { method: "POST", body: "{}" });
      applyPayload(data);
      showToast("Đã quét nhanh thư mục");
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  });

  $("btnDeepReindex").addEventListener("click", async () => {
    try {
      showToast("Đang chạy Deep Index toàn bộ dự án...");
      const data = await api("/api/deep-reindex", { method: "POST", body: "{}" });
      applyPayload(data);
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  });

  $("btnSyncBrain").addEventListener("click", async () => {
    try {
      const res = await api("/api/sync-brain", { method: "POST", body: "{}" });
      showToast(`Đã xuất ${res.count} mục ra ~/brain/projects-index.md`);
    } catch (err) {
      showToast(`Lỗi: ${err.message}`);
    }
  });

  document.addEventListener("keydown", (e) => {
    const tag = (e.target?.tagName || "").toLowerCase();
    const typing = tag === "input" || tag === "textarea" || tag === "select";

    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (cmdkOpen) closeCmdPalette();
      else openCmdPalette();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key === "1") { e.preventDefault(); setMode("dashboard"); return; }
    if ((e.metaKey || e.ctrlKey) && e.key === "2") { e.preventDefault(); setMode("suites"); return; }
    if ((e.metaKey || e.ctrlKey) && e.key === "3") { e.preventDefault(); setMode("explorer"); return; }
    if ((e.metaKey || e.ctrlKey) && e.key === "4") { e.preventDefault(); setMode("topology"); return; }
    if ((e.metaKey || e.ctrlKey) && e.key === "5") { e.preventDefault(); setMode("cleanup"); return; }

    if (e.key === "Escape") {
      if (cmdkOpen) { closeCmdPalette(); return; }
      if (!$("modalBackdrop").classList.contains("hidden")) { closeModal(); return; }
      if (!$("subrepoDrawerBackdrop").classList.contains("hidden")) { closeSubRepoDrawer(); return; }
    }

    if (activeMode === "explorer" && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      if (tag === "textarea" || tag === "select") return;
      e.preventDefault();
      if (!filteredProjects.length) return;
      const curIdx = filteredProjects.findIndex((p) => p.path === selectedPath);
      const nextIdx = e.key === "ArrowDown"
        ? Math.min(filteredProjects.length - 1, curIdx + 1)
        : Math.max(0, curIdx <= 0 ? 0 : curIdx - 1);
      const next = filteredProjects[nextIdx];
      if (next) {
        selectProject(next.path);
        document.querySelector(`.proj-row[data-path="${CSS.escape(next.path)}"]`)?.scrollIntoView({ block: "nearest" });
      }
      return;
    }

    if (activeMode === "explorer" && !typing && selectedPath) {
      if (e.key === "/") { e.preventDefault(); $("searchInput").focus(); }
      else if (e.key === "Enter") { e.preventDefault(); openWith(selectedPath, "terminal"); }
      else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "o") { e.preventDefault(); openWith(selectedPath, "finder"); }
      else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "e") { e.preventDefault(); openWith(selectedPath, "vscode"); }
      else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "l") {
        e.preventDefault();
        const p = allProjects.find((x) => x.path === selectedPath);
        if (p && p.kind === "dir") openSessionLogModal(p);
      }
      else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        activeTab = "notes";
        updateTabUI();
        const p = allProjects.find((x) => x.path === selectedPath);
        if (p) {
          renderInspectorTab(p);
          setTimeout(() => $("quickNoteInput")?.focus(), 20);
        }
      }
      else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        const p = allProjects.find((x) => x.path === selectedPath);
        if (p) togglePin(p);
      }
    }
  });

  // =========================================================================
  // V4.0: AUTO-PARSED NOTES TAB, INLINE MARKDOWN EDITOR & TODO CHECKBOXES
  // =========================================================================
  function bindTodoCheckboxes(container) {
    if (!container) return;
    container.querySelectorAll("[data-toggle-todo]").forEach((cb) => {
      cb.addEventListener("change", async () => {
        const projPath = cb.getAttribute("data-toggle-todo");
        const file = cb.getAttribute("data-todo-file");
        const lineNo = Number(cb.getAttribute("data-todo-line"));
        cb.disabled = true;
        try {
          const res = await api("/api/notes/toggle-todo", {
            method: "POST",
            body: JSON.stringify({ path: projPath, file, line_no: lineNo }),
          });
          applyPayload(res.data);
          showToast(res.done ? `Đã đánh dấu xong trong ${file}` : `Đã mở lại việc trong ${file}`);
        } catch (err) {
          cb.checked = !cb.checked;
          cb.disabled = false;
          showToast(`Lỗi: ${err.message}`);
        }
      });
    });
  }

  function renderNotesTab(p, body) {
    if (p.kind !== "dir") {
      body.innerHTML = `<div class="preview-empty">Tệp đơn lẻ không có thư mục ghi chú riêng.</div>`;
      return;
    }
    const notes = p.notes || { files: [], open_todo_count: 0, done_todo_count: 0 };
    const files = notes.files || [];
    const targetOptions = ["NOTES.md", "TODO.md", ...files.map((f) => f.rel_path)]
      .filter((v, i, a) => a.indexOf(v) === i);

    const parts = [];

    // Inline Markdown Editor if user clicked "Sửa tệp"
    if (editingNoteFile && editingNoteFile.path === p.path) {
      parts.push(`
        <div class="note-editor-box">
          <div class="note-file-head">
            <span class="note-file-name">Đang sửa: ${esc(editingNoteFile.file)}</span>
            <div style="display:flex;gap:5px">
              <button class="btn btn-primary btn-sm" id="btnSaveFullNote">Lưu tệp</button>
              <button class="chip-btn" id="btnCancelFullNote">Đóng</button>
            </div>
          </div>
          <textarea id="fullNoteTextarea" spellcheck="false">${esc(editingNoteFile.content)}</textarea>
        </div>
      `);
    }

    // Quick Take-Note Composer
    parts.push(`
      <div class="note-composer">
        <textarea id="quickNoteInput" placeholder="Ghi nhanh ghi chú hoặc việc cần làm cho ${esc(p.name)}... (Cmd+Enter để lưu vào tệp Markdown, ProjHub tự đọc hiểu ngay)"></textarea>
        <div class="note-composer-bar">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <select id="quickNoteTarget" title="Tệp ghi chú đích">
              ${targetOptions.map((f) => `<option value="${esc(f)}">${esc(f)}</option>`).join("")}
            </select>
            <label><input type="checkbox" id="quickNoteAsTodo" /> Dạng TODO (- [ ])</label>
            <label title="Tự thêm tên file vào .git/info/exclude để không làm bẩn git status"><input type="checkbox" id="quickNoteGitExclude" checked /> Ẩn khỏi git status</label>
          </div>
          <button class="btn btn-primary btn-sm" id="btnAppendQuickNote">Ghi nhanh</button>
        </div>
      </div>
    `);

    // Open TODOs across all note files in this project
    const allTodos = files.flatMap((f) => f.open_todos || []);
    if (allTodos.length > 0 || notes.done_todo_count > 0) {
      parts.push(`<div class="sec-h">Việc cần làm trong ghi chú (${allTodos.length} đang mở · ${notes.done_todo_count || 0} đã xong)</div>`);
      if (allTodos.length) {
        parts.push(
          allTodos
            .map(
              (td) => `
            <div class="todo-item-row">
              <input type="checkbox" data-toggle-todo="${esc(p.path)}" data-todo-file="${esc(td.file_rel)}" data-todo-line="${td.line_no}" />
              <div class="todo-item-main">
                <div class="todo-item-text">${esc(td.text)}</div>
                <div class="todo-item-meta"><span>${esc(td.file_rel)}:${td.line_no}</span></div>
              </div>
            </div>`
            )
            .join("")
        );
      } else {
        parts.push(`<div class="preview-empty">Tất cả TODO trong ghi chú đã hoàn thành.</div>`);
      }
    }

    // Highlights / Warnings / Decisions auto-extracted
    const allHighlights = files.flatMap((f) => (f.highlights || []).map((h) => ({ file: f.rel_path, text: h })));
    if (allHighlights.length) {
      parts.push(`<div class="sec-h">Lưu ý &amp; Quyết định tự trích xuất (${allHighlights.length})</div>`);
      parts.push(
        allHighlights
          .slice(0, 8)
          .map((hl) => `<div class="res-row"><span>${esc(hl.text)}</span><span class="badge">${esc(hl.file)}</span></div>`)
          .join("")
      );
    }

    // Discovered note files list
    parts.push(`<div class="sec-h">Tệp ghi chú tự phát hiện (${files.length})</div>`);
    if (files.length) {
      parts.push(
        files
          .map(
            (f) => `
          <div class="note-file-card">
            <div class="note-file-head">
              <div>
                <span class="note-file-name">${esc(f.rel_path)}</span>
                <span class="badge" style="margin-left:5px">${esc(f.kind.toUpperCase())}</span>
                ${f.open_todos?.length ? `<span class="badge todo" style="margin-left:4px">${f.open_todos.length} mở</span>` : ""}
              </div>
              <div style="display:flex;gap:5px;align-items:center">
                <span style="font-size:10.5px;color:var(--text-3)">${fmtDate(f.mtime_secs)}</span>
                <button class="chip-btn" data-editnote="${esc(f.rel_path)}">Đọc / Sửa</button>
              </div>
            </div>
            ${f.latest_heading ? `<div style="font-size:11px;color:var(--accent);font-weight:600">Mục gần nhất: ${esc(f.latest_heading)}</div>` : ""}
            ${f.excerpt ? `<div class="note-file-excerpt">${esc(f.excerpt)}</div>` : ""}
            ${
              f.mentioned_urls?.length
                ? `<div class="pill-list">${f.mentioned_urls.map((u) => `<button class="chip-btn" data-openurl="${esc(u)}">${esc(u)}</button>`).join("")}</div>`
                : ""
            }
          </div>`
          )
          .join("")
      );
    } else {
      parts.push(`<div class="preview-empty">Chưa có tệp ghi chú nào (<code>NOTES.md</code>, <code>TODO.md</code>, <code>PLAN.md</code>, <code>HANDOFF.md</code>...). Bạn chỉ cần gõ vào ô trên hoặc tạo bất kỳ file <code>NOTES.md</code> nào khi đang code — ProjHub sẽ tự động phát hiện và đọc hiểu!</div>`);
    }

    body.innerHTML = parts.join("");
    bindTodoCheckboxes(body);

    const doAppend = async () => {
      const text = ($("quickNoteInput")?.value || "").trim();
      if (!text) return showToast("Hãy nhập nội dung ghi chú");
      const file = $("quickNoteTarget")?.value || "NOTES.md";
      const asTodo = !!$("quickNoteAsTodo")?.checked;
      const gitExclude = !!$("quickNoteGitExclude")?.checked;
      try {
        const res = await api("/api/notes/append", {
          method: "POST",
          body: JSON.stringify({ path: p.path, file, text, as_todo: asTodo, git_exclude: gitExclude }),
        });
        applyPayload(res.data);
        showToast(`Đã ghi vào ${file}`);
      } catch (err) {
        showToast(`Lỗi: ${err.message}`);
      }
    };

    $("btnAppendQuickNote")?.addEventListener("click", doAppend);
    $("quickNoteInput")?.addEventListener("keydown", (e) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
        e.preventDefault();
        doAppend();
      }
    });

    body.querySelectorAll("[data-editnote]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const rel = btn.getAttribute("data-editnote");
        try {
          const res = await api(`/api/notes/read?path=${encodeURIComponent(p.path)}&file=${encodeURIComponent(rel)}`);
          editingNoteFile = { path: p.path, file: rel, content: res.content || "" };
          renderNotesTab(p, body);
          $("fullNoteTextarea")?.focus();
        } catch (err) {
          showToast(`Lỗi đọc tệp: ${err.message}`);
        }
      });
    });

    $("btnCancelFullNote")?.addEventListener("click", () => {
      editingNoteFile = null;
      renderNotesTab(p, body);
    });
    $("btnSaveFullNote")?.addEventListener("click", async () => {
      if (!editingNoteFile) return;
      const content = $("fullNoteTextarea")?.value ?? "";
      try {
        const res = await api("/api/notes/save", {
          method: "POST",
          body: JSON.stringify({ path: p.path, file: editingNoteFile.file, content }),
        });
        editingNoteFile = null;
        applyPayload(res.data);
        showToast("Đã lưu tệp ghi chú & tự đọc lại");
      } catch (err) {
        showToast(`Lỗi lưu tệp: ${err.message}`);
      }
    });

    body.querySelectorAll("[data-openurl]").forEach((el) => {
      el.addEventListener("click", () => openWebUrl(el.getAttribute("data-openurl")));
    });
  }

  // =========================================================================
  // V4.0: UMBRELLA PROGRAMS / SUITES WORKBENCH (MODE 2)
  // =========================================================================
  function renderSuitesView() {
    if (!payloadCache) return;
    const suites = payloadCache.dashboard?.suites || [];
    const listEl = $("suitesSidebarList");
    if (!listEl) return;

    if (!suites.length) {
      listEl.innerHTML = `<div class="preview-empty">Chưa có Dự án lớn nào. Bấm "+ Tạo mới" để gom các repo liên quan.</div>`;
      $("suiteTitle").textContent = "Chưa có Dự án lớn";
      $("suiteKpiGrid").innerHTML = "";
      $("suiteMembersWrap").innerHTML = "";
      $("suiteTodosCard").classList.add("hidden");
      return;
    }

    if (!selectedSuiteName || !suites.some((s) => s.name === selectedSuiteName)) {
      selectedSuiteName = suites[0].name;
    }

    listEl.innerHTML = suites
      .map(
        (s) => `
        <button class="nav-item ${s.name === selectedSuiteName ? "active" : ""}" data-suitename="${esc(s.name)}">
          <span class="nav-dot ${s.deployed_count > 0 ? "c-green" : s.freshest_days <= 7 ? "c-orange" : "c-blue"}"></span>
          <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(s.name)}</span>
          <span class="nav-badge ${s.open_todo_count > 0 ? "warn" : ""}">${s.member_count}</span>
        </button>`
      )
      .join("");

    listEl.querySelectorAll("[data-suitename]").forEach((btn) => {
      btn.addEventListener("click", () => {
        selectedSuiteName = btn.getAttribute("data-suitename");
        renderSuitesView();
      });
    });

    const suite = suites.find((s) => s.name === selectedSuiteName) || suites[0];
    $("suiteTitle").textContent = suite.name;
    $("suiteSub").textContent = `${suite.member_count} dự án con · ${suite.repo_count} Git repo (${suite.branch_count} nhánh, ${suite.worktree_count} worktree) · ${suite.source === "manual" ? "Nhóm tùy chỉnh" : "Tự động gom từ cấu trúc & Brain"}${suite.hosts.length ? ` · Hạ tầng: ${suite.hosts.slice(0, 3).join(", ")}` : ""}`;

    // Load Mega-Project Hub if suite has a multi-repo umbrella member (a monorepo-style parent folder) or initialized .projhub-hub
    const umbrellaMember = suite.members.find((m) => {
      const full = allProjects.find((p) => p.path === m.path);
      return full && full.git_repo_count >= 2;
    }) || suite.members[0];
    if (umbrellaMember) {
      loadMegaHubForSuite(umbrellaMember.path, suite.name);
    } else {
      $("megaHubSection")?.classList.add("hidden");
    }

    const isFocused = payloadCache?.focus_suite === suite.name;
    $("suiteHeadActions").innerHTML = `
      <button class="btn ${isFocused ? "btn-primary" : "btn-soft"} btn-sm" id="btnPinFocusSuite">${isFocused ? "Đang là Trọng tâm" : "Đặt làm Trọng tâm"}</button>
      <button class="btn btn-soft btn-sm" id="btnAddMembersToSuite">+ Thêm dự án vào nhóm</button>
      <button class="btn btn-ghost btn-sm" id="btnRenameSuite">Đổi tên nhóm</button>
      <button class="btn btn-ghost btn-sm" id="btnExploreSuite">Lọc trong Tra cứu</button>
    `;
    $("btnPinFocusSuite").addEventListener("click", async () => {
      try {
        const res = await api("/api/focus", {
          method: "POST",
          body: JSON.stringify({ suite: isFocused ? "" : suite.name }),
        });
        applyPayload(res.data);
        showToast(isFocused ? "Đã bỏ ghim trọng tâm" : `Đã đặt "${suite.name}" làm Dự án Trọng tâm`);
      } catch (err) {
        showToast(`Lỗi: ${err.message}`);
      }
    });
    $("btnAddMembersToSuite").addEventListener("click", () => openAddMembersToSuiteModal(suite.name));
    $("btnRenameSuite").addEventListener("click", () => openRenameSuiteModal(suite));
    $("btnExploreSuite").addEventListener("click", () => jumpToExplorerFilter({ query: suite.name }));

    $("suiteKpiGrid").innerHTML = `
      <div class="kpi-card"><div class="kpi-label">Dự án con</div><div class="kpi-val">${suite.member_count}</div><div class="kpi-foot">Mới nhất: ${fmtDaysUntouched(suite.freshest_days)}</div></div>
      <div class="kpi-card c-infra"><div class="kpi-label">Đang triển khai</div><div class="kpi-val">${suite.deployed_count}</div><div class="kpi-foot">${suite.hosts.length} máy chủ/hạ tầng</div></div>
      <div class="kpi-card c-git"><div class="kpi-label">Git Repo / Nhánh</div><div class="kpi-val">${suite.repo_count} / ${suite.branch_count}</div><div class="kpi-foot">${suite.dirty_count} tệp chưa commit · ${suite.worktree_count} wt</div></div>
      <div class="kpi-card c-hot"><div class="kpi-label">TODO đang mở</div><div class="kpi-val">${suite.open_todo_count}</div><div class="kpi-foot">Gộp từ ghi chú các dự án con</div></div>
      <div class="kpi-card c-disk"><div class="kpi-label">Tổng dung lượng</div><div class="kpi-val">${fmtBytes(suite.total_size_bytes)}</div><div class="kpi-foot">Toàn bộ dự án trong nhóm</div></div>
    `;

    $("suiteMembersWrap").innerHTML = suite.members
      .map((m) => {
        const fullProj = allProjects.find((x) => x.path === m.path);
        const snippet = fullProj?.notes?.latest_snippet || "";
        return `
        <div class="suite-member-card">
          <div class="suite-member-head">
            <span class="suite-member-name" data-smjump="${esc(m.path)}">${esc(m.name)}</span>
            <span class="age-pill ${m.days_untouched <= 7 ? "age-hot" : m.days_untouched <= 30 ? "age-recent" : m.days_untouched <= 90 ? "age-cooling" : "age-dormant"}">${fmtDaysUntouched(m.days_untouched)}</span>
          </div>
          ${m.summary ? `<div class="suite-member-sum">${esc(m.summary)}</div>` : ""}
          ${snippet ? `<div style="font-size:11px;color:var(--accent);background:var(--accent-soft);padding:4px 7px;border-radius:6px">Ghi chú: ${esc(snippet)}</div>` : ""}
          <div class="pill-list">
            ${m.is_deployed ? `<span class="badge deploy">${esc(m.deploy_summary || "DEPLOYED")}</span>` : ""}
            ${m.git_branch ? `<span class="badge ${m.git_dirty > 0 ? "dirty" : "git"}">${esc(m.git_branch)}${m.git_dirty > 0 ? ` *${m.git_dirty}` : ""}</span>` : ""}
            ${m.git_branch_count > 1 ? `<span class="badge branch-multi">${m.git_branch_count} nhánh</span>` : ""}
            ${m.git_worktree_count > 1 ? `<span class="badge branch-multi">${m.git_worktree_count} wt</span>` : ""}
            ${m.open_todos > 0 ? `<span class="badge todo">${m.open_todos} TODO</span>` : ""}
            <span class="badge">${fmtBytes(m.size_bytes)}</span>
          </div>
          <div class="suite-member-foot">
            <div style="display:flex;gap:5px">
              <button class="chip-btn" data-smjump="${esc(m.path)}">Chi tiết</button>
              <button class="chip-btn" data-smnote="${esc(m.path)}">Ghi chú</button>
              <button class="chip-btn" data-smterm="${esc(m.path)}">Terminal</button>
              <button class="chip-btn" data-smcode="${esc(m.path)}">VS Code</button>
            </div>
            <button class="chip-btn" style="color:var(--text-3)" data-smremove="${esc(m.path)}" title="Tách dự án này khỏi Dự án lớn">Gỡ</button>
          </div>
        </div>`;
      })
      .join("");

    $("suiteMembersWrap").querySelectorAll("[data-smjump]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-smjump"), "card"));
    });
    $("suiteMembersWrap").querySelectorAll("[data-smnote]").forEach((el) => {
      el.addEventListener("click", () => jumpToProject(el.getAttribute("data-smnote"), "notes"));
    });
    $("suiteMembersWrap").querySelectorAll("[data-smterm]").forEach((el) => {
      el.addEventListener("click", () => openWith(el.getAttribute("data-smterm"), "terminal"));
    });
    $("suiteMembersWrap").querySelectorAll("[data-smcode]").forEach((el) => {
      el.addEventListener("click", () => openWith(el.getAttribute("data-smcode"), "vscode"));
    });
    $("suiteMembersWrap").querySelectorAll("[data-smremove]").forEach((el) => {
      el.addEventListener("click", async () => {
        const targetPath = el.getAttribute("data-smremove");
        try {
          const res = await api("/api/suite/assign", {
            method: "POST",
            body: JSON.stringify({ paths: [targetPath], suite: "-" }),
          });
          applyPayload(res.data);
          showToast("Đã tách dự án khỏi nhóm");
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      });
    });

    // Unified Suite TODOs across all member projects
    const memberPathSet = new Set(suite.members.map((m) => m.path));
    const suiteTodos = [];
    for (const p of allProjects) {
      if (!memberPathSet.has(p.path)) continue;
      for (const nf of p.notes?.files || []) {
        for (const td of nf.open_todos || []) {
          suiteTodos.push({ project_name: p.name, project_path: p.path, ...td });
        }
      }
    }
    const todoCard = $("suiteTodosCard");
    if (suiteTodos.length > 0) {
      todoCard.classList.remove("hidden");
      $("suiteTodosCount").textContent = `${suiteTodos.length} việc mở`;
      $("suiteTodosList").innerHTML = suiteTodos
        .map(
          (td) => `
          <div class="todo-item-row">
            <input type="checkbox" data-toggle-todo="${esc(td.project_path)}" data-todo-file="${esc(td.file_rel)}" data-todo-line="${td.line_no}" />
            <div class="todo-item-main">
              <div class="todo-item-text">${esc(td.text)}</div>
              <div class="todo-item-meta">
                <button class="chip-btn" data-stjump="${esc(td.project_path)}">${esc(td.project_name)}</button>
                <span>${esc(td.file_rel)}:${td.line_no}</span>
              </div>
            </div>
          </div>`
        )
        .join("");
      bindTodoCheckboxes($("suiteTodosList"));
      $("suiteTodosList").querySelectorAll("[data-stjump]").forEach((el) => {
        el.addEventListener("click", () => jumpToProject(el.getAttribute("data-stjump"), "notes"));
      });
    } else {
      todoCard.classList.add("hidden");
    }
  }

  function openAssignSuiteModal(p) {
    const suites = payloadCache?.dashboard?.suites || [];
    openModal({
      title: `Gán "${p.name}" vào Dự án lớn`,
      bodyHtml: `<p>Gom nhiều thư mục / repo con thuộc cùng một dự án lớn để xem tập trung. Để trống để dùng gom tự động, hoặc nhập <code>-</code> để tách riêng.</p>`,
      extraHtml: `
        <label class="field">
          <span>Tên Dự án lớn / Hệ sinh thái</span>
          <input id="assignSuiteInput" type="text" list="suiteSuggestions" value="${esc(p.suite || "")}" placeholder="vd: Hệ sinh thái My Shop" />
        </label>
        ${
          suites.length
            ? `<div style="margin-top:8px"><div style="font-size:11px;color:var(--text-3);margin-bottom:4px">Chọn nhanh nhóm hiện có:</div><div class="pill-list">${suites.slice(0, 12).map((s) => `<button type="button" class="chip-btn" data-picksuite="${esc(s.name)}">${esc(s.name)} (${s.member_count})</button>`).join("")}</div></div>`
            : ""
        }`,
      confirmText: "Lưu phân nhóm",
      onConfirm: async () => {
        const val = ($("assignSuiteInput")?.value || "").trim();
        try {
          const res = await api("/api/suite/assign", {
            method: "POST",
            body: JSON.stringify({ paths: [p.path], suite: val }),
          });
          applyPayload(res.data);
          showToast(val && val !== "-" ? `Đã gán ${p.name} vào "${val}"` : `Đã cập nhật nhóm cho ${p.name}`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
    setTimeout(() => {
      document.querySelectorAll("[data-picksuite]").forEach((b) => {
        b.addEventListener("click", () => {
          const inp = $("assignSuiteInput");
          if (inp) inp.value = b.getAttribute("data-picksuite");
        });
      });
      $("assignSuiteInput")?.focus();
    }, 30);
  }

  function openAddMembersToSuiteModal(presetSuiteName = "") {
    const dirs = allProjects.filter((p) => p.kind === "dir" && !p.is_archived);
    const chosen = new Set();
    openModal({
      title: presetSuiteName ? `Thêm dự án vào "${presetSuiteName}"` : "Tạo Dự án lớn mới",
      bodyHtml: `<p>Chọn các thư mục dự án con thuộc cùng hệ sinh thái hoặc sản phẩm này.</p>`,
      extraHtml: `
        <label class="field">
          <span>Tên Dự án lớn</span>
          <input id="newSuiteNameInput" type="text" value="${esc(presetSuiteName)}" placeholder="vd: Hệ sinh thái Mobile Apps" />
        </label>
        <label class="field" style="margin-top:6px">
          <span>Lọc nhanh danh sách dự án</span>
          <input id="suitePickerFilter" type="text" placeholder="Gõ để lọc..." />
        </label>
        <div class="suite-picker-list" id="suitePickerList"></div>
      `,
      confirmText: "Gom vào Dự án lớn",
      onConfirm: async () => {
        const name = ($("newSuiteNameInput")?.value || "").trim();
        const paths = [...chosen];
        if (!name) return showToast("Vui lòng nhập tên Dự án lớn");
        if (!paths.length) return showToast("Hãy tích chọn ít nhất 1 dự án con");
        try {
          const res = await api("/api/suite/assign", {
            method: "POST",
            body: JSON.stringify({ paths, suite: name }),
          });
          selectedSuiteName = name;
          applyPayload(res.data);
          showToast(`Đã gom ${res.updated} dự án vào "${name}"`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
    const renderPicker = () => {
      const q = foldVi(($("suitePickerFilter")?.value || "").trim());
      const box = $("suitePickerList");
      if (!box) return;
      const list = dirs.filter((d) => (!q || foldVi(`${d.name} ${d.summary || ""} ${d.suite || ""}`).includes(q)) && d.suite !== presetSuiteName);
      box.innerHTML = list
        .slice(0, 60)
        .map(
          (d) => `
          <label class="suite-picker-row">
            <input type="checkbox" data-spick="${esc(d.path)}" ${chosen.has(d.path) ? "checked" : ""} />
            <strong>${esc(d.name)}</strong>
            ${d.suite ? `<span class="badge">${esc(d.suite)}</span>` : ""}
            <span style="margin-left:auto;font-size:11px;color:var(--text-3)">${fmtDaysUntouched(d.days_untouched)}</span>
          </label>`
        )
        .join("");
      box.querySelectorAll("[data-spick]").forEach((cb) => {
        cb.addEventListener("change", () => {
          const p = cb.getAttribute("data-spick");
          if (cb.checked) chosen.add(p);
          else chosen.delete(p);
        });
      });
    };
    setTimeout(() => {
      renderPicker();
      $("suitePickerFilter")?.addEventListener("input", renderPicker);
      if (!presetSuiteName) $("newSuiteNameInput")?.focus();
      else $("suitePickerFilter")?.focus();
    }, 30);
  }

  function openRenameSuiteModal(suite) {
    openModal({
      title: `Đổi tên "${suite.name}"`,
      bodyHtml: `<p>Cập nhật tên mới cho toàn bộ ${suite.member_count} dự án con đang nằm trong nhóm này.</p>`,
      extraHtml: `<label class="field"><span>Tên mới</span><input id="renameSuiteInput" type="text" value="${esc(suite.name)}" /></label>`,
      confirmText: "Đổi tên",
      onConfirm: async () => {
        const nextName = ($("renameSuiteInput")?.value || "").trim();
        if (!nextName || nextName === suite.name) return;
        try {
          const res = await api("/api/suite/assign", {
            method: "POST",
            body: JSON.stringify({ paths: suite.members.map((m) => m.path), suite: nextName }),
          });
          selectedSuiteName = nextName;
          applyPayload(res.data);
          showToast(`Đã đổi tên thành "${nextName}"`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("renameSuiteInput")?.focus(), 30);
  }

  // =========================================================================
  // V4.1: SSH LIVE VPS & HOMELAB TELEMETRY
  // =========================================================================
  async function runVpsTelemetry() {
    const btn = $("btnVpsTelemetry");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "Đang đo SSH...";
    }
    showToast("Đang kết nối SSH chỉ-đọc tới các máy chủ VPS & Homelab...");
    try {
      const res = await api("/api/vps-telemetry", { method: "POST", body: "{}" });
      applyPayload(res.data);
      showToast(`Đã đo ${res.online}/${res.total} máy chủ trực tuyến`);
    } catch (err) {
      showToast(`Lỗi đo SSH: ${err.message}`);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Kiểm tra VPS (SSH)";
      }
    }
  }

  function renderVpsTelemetry() {
    const grid = $("vpsTelemetryGrid");
    const pill = $("vpsTelemetryPill");
    if (!grid || !pill) return;
    const list = payloadCache?.dashboard?.vps_telemetry || [];
    if (!list.length) {
      pill.textContent = "Chưa quét";
      pill.className = "pill";
      return;
    }
    const online = list.filter((x) => x.ok).length;
    const alerts = list.filter((x) => x.ok && (x.disk_pct >= 80 || x.ram_pct >= 85)).length;
    pill.textContent = alerts > 0 ? `${online}/${list.length} online · ${alerts} cảnh báo` : `${online}/${list.length} online`;
    pill.className = alerts > 0 ? "pill warn" : online > 0 ? "pill ok" : "pill paused";

    grid.innerHTML = list
      .map((v) => {
        if (!v.ok) {
          return `
          <div class="vps-card offline">
            <div class="vps-top">
              <div><div class="vps-name">${esc(v.label)}</div><div class="vps-role">${esc(v.role)}</div></div>
              <span class="badge loose">Offline</span>
            </div>
            <div style="font-size:11px;color:var(--text-3)">${esc(v.error || "Không kết nối được")}</div>
            <div class="vps-foot"><span>${esc(v.ssh_target)}</span><button class="chip-btn" data-openssh="${esc(v.ssh_target)}">SSH</button></div>
          </div>`;
        }
        const dCls = v.disk_pct >= 90 ? "danger" : v.disk_pct >= 80 ? "warn" : "";
        const rCls = v.ram_pct >= 90 ? "danger" : v.ram_pct >= 80 ? "warn" : "";
        const cardAlert = v.disk_pct >= 90 || v.ram_pct >= 90 ? "alert-danger" : v.disk_pct >= 80 || v.ram_pct >= 80 ? "alert-warn" : "";
        return `
        <div class="vps-card ${cardAlert}">
          <div class="vps-top">
            <div><div class="vps-name">${esc(v.label)}</div><div class="vps-role">${esc(v.role)}</div></div>
            <span class="health-ok">Online</span>
          </div>
          <div class="vps-meter">
            <div class="vps-meter-row"><span>Ổ đĩa (/)</span><span>${v.disk_pct}% · ${esc(v.disk_text)}</span></div>
            <div class="vps-bar"><div class="vps-fill ${dCls}" style="width:${Math.min(100, v.disk_pct)}%"></div></div>
          </div>
          <div class="vps-meter">
            <div class="vps-meter-row"><span>RAM</span><span>${v.ram_pct}% · ${esc(v.ram_text)}</span></div>
            <div class="vps-bar"><div class="vps-fill ${rCls}" style="width:${Math.min(100, v.ram_pct)}%"></div></div>
          </div>
          <div class="vps-foot">
            <span>Load ${esc(v.load_1m)}${v.pm2_online && v.pm2_online !== "-" ? ` · PM2: ${esc(v.pm2_online)}` : ""}</span>
            <button class="chip-btn" data-openssh="${esc(v.ssh_target)}">SSH</button>
          </div>
        </div>`;
      })
      .join("");

    grid.querySelectorAll("[data-openssh]").forEach((b) => {
      b.addEventListener("click", async () => {
        try {
          const res = await api("/api/open-ssh", {
            method: "POST",
            body: JSON.stringify({ target: b.getAttribute("data-openssh") }),
          });
          showToast(res.message || "Đang mở SSH");
        } catch (err) {
          showToast(`Lỗi SSH: ${err.message}`);
        }
      });
    });
  }

  // =========================================================================
  // V4.2: LAST SESSION LOG & BLOCKERS CARD + QUICK SESSION LOG MODAL (Cmd+L)
  // =========================================================================
  function renderLastLogCardHtml(p) {
    if (p.kind !== "dir") return "";
    const ll = p.last_log;
    if (!ll) {
      return `
        <div class="lastlog-box">
          <div class="lastlog-head">
            <div class="lastlog-meta"><span class="lastlog-label">Log cuối cùng</span><span>Chưa có nhật ký phiên</span></div>
            <button class="chip-btn" id="btnWriteSessionLog">+ Ghi log phiên</button>
          </div>
          <div style="font-size:11.5px;color:var(--text-3)">Ghi nhanh 1 dòng đã làm gì &amp; đang vướng ở đâu (Cmd+L) để lần sau quay lại nắm ngay ngữ cảnh.</div>
        </div>`;
    }
    const hasBlk = ll.blockers && ll.blockers.length > 0;
    const hist = ll.recent_entries || [];
    return `
      <div class="lastlog-box ${hasBlk ? "has-blocker" : ""}">
        <div class="lastlog-head">
          <div class="lastlog-meta">
            <span class="lastlog-label">Log cuối cùng</span>
            <span class="badge">${esc(ll.source || "Phiên")}</span>
            ${ll.date ? `<span style="font-family:var(--font-mono)">${esc(ll.date)}</span>` : ""}
          </div>
          <button class="chip-btn" id="btnWriteSessionLog" title="Ghi log cuối phiên (Cmd+L)">+ Ghi log</button>
        </div>
        ${ll.summary ? `<div class="lastlog-sum">${esc(ll.summary)}</div>` : ""}
        ${
          hasBlk
            ? `<div class="lastlog-blockers"><strong>Đang vướng / Chưa xong (${ll.blockers.length}):</strong><ul>${ll.blockers.map((b) => `<li>${esc(b)}</li>`).join("")}</ul></div>`
            : ""
        }
        ${
          ll.next_steps && ll.next_steps.length
            ? `<div style="font-size:11.5px;color:var(--text-2)"><strong>Làm tiếp:</strong><ul class="next-list">${ll.next_steps.map((s) => `<li>${esc(s)}</li>`).join("")}</ul></div>`
            : ""
        }
        ${
          hist.length > 1
            ? `<details class="lastlog-history">
                <summary>Lịch sử ${hist.length} log gần nhất (Brain / Phiên / Git)</summary>
                <div class="log-tl-list">
                  ${hist
                    .map(
                      (it) => `
                    <div class="log-tl-row">
                      <div class="log-tl-head"><span>${esc(it.source)}${it.detail ? ` · ${esc(it.detail)}` : ""}</span><span>${esc(it.date || "-")}</span></div>
                      <div style="color:var(--text-2)">${esc(it.text)}</div>
                    </div>`
                    )
                    .join("")}
                </div>
              </details>`
            : ""
        }
      </div>`;
  }

  function openSessionLogModal(p) {
    const ll = p.last_log || {};
    const curWarn = (p.card?.last_session?.warnings || []).join("\n");
    const curNext = (p.card?.last_session?.next_steps || []).join("\n");
    openModal({
      title: `Ghi log cuối phiên — ${p.name}`,
      bodyHtml: `<p>Lưu ngay vào <code>.projhub.json</code> và <code>WORKLOG.md</code> để lần sau mở lại (hoặc AI Agent vào làm) biết ngay đã làm gì và đang vướng ở đâu.</p>`,
      extraHtml: `
        <div class="editor-form">
          <label class="field">
            <span>Vừa làm được gì?</span>
            <textarea id="slogDone" rows="2" placeholder="vd: Hoàn thiện API xuất PDF và kiểm thử 10/10 pass..."></textarea>
          </label>
          <label class="field">
            <span>Đang vướng / Chưa xong / Chờ gì? (để trống nếu đã thông)</span>
            <textarea id="slogBlocker" rows="2" placeholder="vd: Chưa chạy thử trên máy Pixel thật do mất kết nối ADB...">${esc(curWarn)}</textarea>
          </label>
          <label class="field">
            <span>Bước tiếp theo cần làm</span>
            <textarea id="slogNext" rows="2" placeholder="vd: Kết nối lại Pixel và test thực địa...">${esc(curNext)}</textarea>
          </label>
          <div style="display:flex;gap:14px;flex-wrap:wrap;font-size:11.5px;color:var(--text-2)">
            <label style="display:inline-flex;align-items:center;gap:5px;cursor:pointer">
              <input type="checkbox" id="slogAlsoBrain" ${p.brain_slug ? "checked" : ""} /> Ghi thêm 1 dòng vào ~/brain/log/
            </label>
            <label style="display:inline-flex;align-items:center;gap:5px;cursor:pointer">
              <input type="checkbox" id="slogGitExclude" checked /> Ẩn WORKLOG.md khỏi git status
            </label>
          </div>
        </div>`,
      confirmText: "Lưu log phiên",
      onConfirm: async () => {
        const done = ($("slogDone")?.value || "").trim();
        const blocker = ($("slogBlocker")?.value || "").trim();
        const nextStep = ($("slogNext")?.value || "").trim();
        const alsoBrain = !!$("slogAlsoBrain")?.checked;
        const gitExclude = !!$("slogGitExclude")?.checked;
        if (!done && !blocker && !nextStep) return showToast("Hãy nhập ít nhất 1 mục");
        try {
          const res = await api("/api/session-log", {
            method: "POST",
            body: JSON.stringify({
              path: p.path,
              done,
              blocker,
              next_step: nextStep,
              also_brain_log: alsoBrain,
              git_exclude: gitExclude,
            }),
          });
          applyPayload(res.data);
          showToast(res.message || `Đã lưu log phiên cho ${p.name}`);
        } catch (err) {
          showToast(`Lỗi lưu log: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("slogDone")?.focus(), 30);
  }

  // =========================================================================
  // V5.0: ACTION-FIRST DASHBOARD FOCUS BRIEF + INFRASTRUCTURE & SSH HUB
  // =========================================================================
  function renderFocusBrief() {
    if (!payloadCache) return;
    const d = payloadCache.dashboard;

    // Col 1: Resume Hot Projects (top 4 active recently touched dirs)
    const resumeList = allProjects
      .filter((p) => p.kind === "dir" && !p.is_archived)
      .sort((a, b) => (Number(b.pinned) - Number(a.pinned)) || (a.days_untouched - b.days_untouched) || (b.last_touched_secs - a.last_touched_secs))
      .slice(0, 4);
    const resumeEl = $("focusResumeList");
    if (resumeEl) {
      resumeEl.innerHTML = resumeList
        .map((p) => {
          const ll = p.last_log;
          const line = ll?.summary || p.summary || "Mở dự án để tiếp tục";
          return `
          <div class="focus-item">
            <div class="focus-item-top">
              <span class="focus-item-name" data-fjump="${esc(p.path)}">${esc(p.name)}</span>
              <div class="focus-item-acts">
                <button class="chip-btn" data-fterm="${esc(p.path)}">Term</button>
                <button class="chip-btn" data-fcode="${esc(p.path)}">Code</button>
              </div>
            </div>
            <div class="focus-item-sub" title="${esc(line)}">${esc(line)}</div>
          </div>`;
        })
        .join("");
      resumeEl.querySelectorAll("[data-fjump]").forEach((el) => el.addEventListener("click", () => jumpToProject(el.getAttribute("data-fjump"), "card")));
      resumeEl.querySelectorAll("[data-fterm]").forEach((el) => el.addEventListener("click", () => openWith(el.getAttribute("data-fterm"), "terminal")));
      resumeEl.querySelectorAll("[data-fcode]").forEach((el) => el.addEventListener("click", () => openWith(el.getAttribute("data-fcode"), "vscode")));
    }

    // Col 2: Blockers / Needs Attention (top 4 blocked projects, sorted freshest first)
    const blockedList = allProjects
      .filter((p) => p.kind === "dir" && !p.is_archived && p.has_blockers)
      .sort((a, b) => a.days_untouched - b.days_untouched)
      .slice(0, 4);
    const blkEl = $("focusBlockerList");
    if (blkEl) {
      blkEl.innerHTML = blockedList.length
        ? blockedList
            .map((p) => {
              const firstBlk = p.last_log?.blockers?.[0] || "Cần kiểm tra";
              return `
              <div class="focus-item">
                <div class="focus-item-top">
                  <span class="focus-item-name" data-fjump="${esc(p.path)}">${esc(p.name)}</span>
                  <span class="badge dirty">${(p.last_log?.blockers || []).length} vướng</span>
                </div>
                <div class="focus-item-sub warn" title="${esc(firstBlk)}">${esc(firstBlk)}</div>
              </div>`;
            })
            .join("")
        : `<div class="preview-empty">Không có dự án nào đang báo vướng hoặc kẹt.</div>`;
      blkEl.querySelectorAll("[data-fjump]").forEach((el) => el.addEventListener("click", () => jumpToProject(el.getAttribute("data-fjump"), "card")));
    }

    // Col 3: Top 4 Actionable Open TODOs
    const todos = (d.open_todos || []).slice(0, 4);
    const tdEl = $("focusTodoList");
    if (tdEl) {
      tdEl.innerHTML = todos.length
        ? todos
            .map(
              (td) => `
            <div class="todo-item-row" style="margin-bottom:0;background:var(--bg)">
              <input type="checkbox" data-toggle-todo="${esc(td.project_path)}" data-todo-file="${esc(td.file_rel)}" data-todo-line="${td.line_no}" />
              <div class="todo-item-main">
                <div class="todo-item-text" style="-webkit-line-clamp:1">${esc(td.text)}</div>
                <div class="todo-item-meta">
                  <button class="chip-btn" data-fjumpnote="${esc(td.project_path)}">${esc(td.project_name)}</button>
                  <span>${esc(td.file_rel)}</span>
                </div>
              </div>
            </div>`
            )
            .join("")
        : `<div class="preview-empty">Không có TODO nào đang mở trong ghi chú dự án.</div>`;
      bindTodoCheckboxes(tdEl);
      tdEl.querySelectorAll("[data-fjumpnote]").forEach((el) => el.addEventListener("click", () => jumpToProject(el.getAttribute("data-fjumpnote"), "notes")));
    }
  }

  function setInfraTab(tab) {
    activeInfraTab = tab;
    document.querySelectorAll(".infra-subtab").forEach((b) => {
      b.classList.toggle("active", b.getAttribute("data-infratab") === tab);
    });
    ["servers", "ssh", "domains", "map"].forEach((t) => {
      $(`infra-pane-${t}`)?.classList.toggle("hidden", t !== tab);
    });
    renderInfraHub();
    if (tab === "map") renderTopology();
  }

  async function loadInfraHub() {
    try {
      const res = await api("/api/infra");
      infraData = res.infra;
      setInfraTab(activeInfraTab);
    } catch (err) {
      showToast(`Lỗi tải dữ liệu hạ tầng: ${err.message}`);
    }
  }

  function renderInfraHub() {
    if (!infraData) return;
    if (activeInfraTab === "servers") renderInfraServers();
    if (activeInfraTab === "ssh") renderInfraSsh();
    if (activeInfraTab === "domains") renderInfraDomains();
    if (activeInfraTab === "map") renderHomelabTree();
  }

  function renderInfraServers() {
    const wrap = $("infraServersWrap");
    if (!wrap || !infraData) return;
    const all = infraData.servers || [];
    const teleByTarget = {};
    for (const t of infraData.telemetry || payloadCache?.dashboard?.vps_telemetry || []) {
      teleByTarget[t.id] = t;
      teleByTarget[t.ssh_target] = t;
    }

    const filtered = all.filter((s) => {
      if (serverZoneFilter === "all") return true;
      if (serverZoneFilter === "vps_online") return s.zone === "vps_online";
      if (serverZoneFilter === "homelab") return s.zone === "homelab_pve" || s.zone === "homelab_vm";
      if (serverZoneFilter === "workstation") return s.zone === "workstation" || s.zone === "local_mac";
      return true;
    });

    if ($("serverCountMeta")) {
      $("serverCountMeta").textContent = `Hiển thị ${filtered.length} / ${all.length} máy chủ & nút hạ tầng`;
    }

    const zones = [
      { key: "vps_online", title: "VPS Public (Online)", cls: "zone-vps", match: (s) => s.zone === "vps_online" },
      { key: "homelab_pve", title: "Homelab Proxmox Hypervisors (Local / Tailscale)", cls: "zone-pve", match: (s) => s.zone === "homelab_pve" },
      { key: "homelab_vm", title: "Homelab VMs & LXC Containers", cls: "zone-vm", match: (s) => s.zone === "homelab_vm" },
      { key: "workstation", title: "Workstations / Build & Mac Local", cls: "zone-ws", match: (s) => s.zone === "workstation" || s.zone === "local_mac" },
    ];

    const parts = [];
    for (const z of zones) {
      const items = filtered.filter(z.match);
      if (!items.length) continue;
      parts.push(`<div class="server-zone-title"><span>${z.title}</span><span class="badge">${items.length}</span></div>`);
      parts.push(`<div class="server-grid">${items.map((s) => renderServerCardHtml(s, z.cls, teleByTarget)).join("")}</div>`);
    }

    wrap.innerHTML = parts.join("") || `<div class="preview-empty">Không có máy chủ nào trong nhóm lọc này.</div>`;

    wrap.querySelectorAll("[data-srv-ssh]").forEach((btn) => {
      btn.addEventListener("click", () => openSshTarget(btn.getAttribute("data-srv-ssh")));
    });
    wrap.querySelectorAll("[data-srv-copy]").forEach((btn) => {
      btn.addEventListener("click", () => {
        navigator.clipboard?.writeText(`ssh ${btn.getAttribute("data-srv-copy")}`);
        showToast(`Đã sao chép: ssh ${btn.getAttribute("data-srv-copy")}`);
      });
    });
    wrap.querySelectorAll("[data-srv-proj]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const name = btn.getAttribute("data-srv-proj");
        const found = allProjects.find((p) => p.name.toLowerCase() === name.toLowerCase());
        if (found) jumpToProject(found.path, "card");
      });
    });
    wrap.querySelectorAll("[data-srv-dom]").forEach((btn) => {
      btn.addEventListener("click", () => openWebUrl(`https://${btn.getAttribute("data-srv-dom")}`));
    });
  }

  function renderServerCardHtml(s, zoneCls, teleByTarget) {
    const t = teleByTarget[s.id] || (s.ssh_target ? teleByTarget[s.ssh_target] : null);
    const teleHtml = t && t.ok
      ? `<div class="vps-meter">
          <div class="vps-meter-row"><span>Ổ đĩa ${t.disk_pct}% (${esc(t.disk_text)})</span><span>RAM ${t.ram_pct}%</span></div>
          <div class="vps-bar"><div class="vps-fill ${t.disk_pct >= 90 ? "danger" : t.disk_pct >= 80 ? "warn" : ""}" style="width:${Math.min(100, t.disk_pct)}%"></div></div>
        </div>`
      : "";

    return `
      <div class="server-card ${zoneCls}">
        <div class="server-head">
          <div style="min-width:0;flex:1">
            <div class="server-name" title="${esc(s.name)}">${esc(s.name)}</div>
            <div class="server-ip">${esc(s.ip_primary)}${s.ip_alt ? ` · ${esc(s.ip_alt)}` : ""}</div>
          </div>
          <div style="display:flex;gap:4px;flex-shrink:0">
            ${s.vmid ? `<span class="badge tag">${esc(s.vmid)}</span>` : ""}
            ${t ? (t.ok ? `<span class="health-ok">Online</span>` : `<span class="badge loose">Offline</span>`) : ""}
          </div>
        </div>
        <div class="server-specs">${esc(s.os)}${s.gpu ? ` · <strong>${esc(s.gpu)}</strong>` : ""}</div>
        <div class="server-role">${esc(s.role)}</div>
        ${teleHtml}
        ${s.services?.length ? `<div class="pill-list">${s.services.slice(0, 5).map((sv) => `<span class="badge">${esc(sv)}</span>`).join("")}</div>` : ""}
        ${s.domains?.length ? `<div class="pill-list">${s.domains.slice(0, 4).map((dm) => `<button class="chip-btn" data-srv-dom="${esc(dm)}">${esc(dm)}</button>`).join("")}${s.domains.length > 4 ? `<span class="badge">+${s.domains.length - 4}</span>` : ""}</div>` : ""}
        ${s.linked_projects?.length ? `<div class="pill-list">${s.linked_projects.slice(0, 5).map((pr) => `<button class="proj-chip" data-srv-proj="${esc(pr)}">${esc(pr)}</button>`).join("")}</div>` : ""}
        ${s.notes ? `<div style="font-size:11px;color:var(--text-3)">${esc(s.notes)}</div>` : ""}
        <div class="server-foot">
          <span style="font-size:10.5px;color:var(--text-3);font-family:var(--font-mono);overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(s.ssh_key || s.specs)}</span>
          <div style="display:flex;gap:5px;flex-shrink:0">
            ${s.ssh_target ? `<button class="chip-btn" data-srv-copy="${esc(s.ssh_target)}">Copy</button><button class="chip-btn" data-srv-ssh="${esc(s.ssh_target)}">SSH</button>` : ""}
          </div>
        </div>
      </div>`;
  }

  function renderInfraSsh() {
    if (!infraData) return;
    const hosts = infraData.ssh_hosts || [];
    const keys = infraData.ssh_keys || [];
    if ($("sshHostCountPill")) $("sshHostCountPill").textContent = `${hosts.length} host`;
    if ($("sshKeyCountPill")) $("sshKeyCountPill").textContent = `${keys.length} key`;

    const tbody = $("sshHostsTableBody");
    if (tbody) {
      tbody.innerHTML = hosts.length
        ? hosts
            .map((h) => {
              const st = sshTestStatus[h.host];
              const stHtml = st
                ? st.connected
                  ? `<span class="health-ok">${esc(st.note)}</span>`
                  : `<span class="health-down" title="${esc(st.note)}">${esc(st.note)}</span>`
                : `<span style="color:var(--text-3)">Chưa test</span>`;
              return `
              <tr>
                <td title="${esc(h.aliases.join(" "))}"><strong>${esc(h.host)}</strong>${h.aliases.length > 1 ? ` <span class="badge">+${h.aliases.length - 1}</span>` : ""}</td>
                <td style="font-family:var(--font-mono)" title="${esc(h.hostname)}">${esc(h.hostname || "-")}</td>
                <td style="font-family:var(--font-mono)">${esc(h.user || "-")}${h.port !== 22 ? `:${h.port}` : ""}</td>
                <td style="font-family:var(--font-mono);color:var(--text-2)" title="${esc(h.identity_file || "Mặc định")}">${esc(h.identity_file || "Mặc định (~/.ssh/id_*)")}</td>
                <td>${stHtml}</td>
                <td>
                  <div style="display:flex;gap:4px">
                    <button class="chip-btn" data-sshtest="${esc(h.host)}">Test</button>
                    <button class="chip-btn" data-sshopen="${esc(h.host)}">SSH</button>
                    <button class="chip-btn" data-sshedit="${esc(h.host)}">Sửa</button>
                    ${h.mdns_host ? `<button class="chip-btn" data-mdns-alias="${esc(h.host)}" data-mdns-host="${esc(h.mdns_host)}" title="Tự dò IP DHCP mới qua mDNS và cập nhật ~/.ssh/config">mDNS</button>` : ""}
                  </div>
                </td>
              </tr>`;
            })
            .join("")
        : `<tr><td colspan="6" style="text-align:center;color:var(--text-3)">Chưa có Host nào trong ~/.ssh/config.</td></tr>`;

      tbody.querySelectorAll("[data-sshopen]").forEach((b) => b.addEventListener("click", () => openSshTarget(b.getAttribute("data-sshopen"))));
      tbody.querySelectorAll("[data-sshedit]").forEach((b) => {
        b.addEventListener("click", () => {
          const found = hosts.find((x) => x.host === b.getAttribute("data-sshedit"));
          openSshHostModal(found || null);
        });
      });
      tbody.querySelectorAll("[data-sshtest]").forEach((b) => {
        b.addEventListener("click", async () => {
          const target = b.getAttribute("data-sshtest");
          b.disabled = true;
          b.textContent = "...";
          try {
            const res = await api("/api/ssh/test", { method: "POST", body: JSON.stringify({ target }) });
            sshTestStatus[target] = { connected: res.connected, note: res.note };
            renderInfraSsh();
          } catch (err) {
            sshTestStatus[target] = { connected: false, note: err.message };
            renderInfraSsh();
          }
        });
      });
      tbody.querySelectorAll("[data-mdns-alias]").forEach((b) => {
        b.addEventListener("click", async () => {
          const alias = b.getAttribute("data-mdns-alias");
          const mdns_host = b.getAttribute("data-mdns-host");
          b.disabled = true;
          b.textContent = "...";
          try {
            const res = await api("/api/ssh/resolve-mdns", {
              method: "POST",
              body: JSON.stringify({ alias, mdns_host }),
            });
            infraData = res.infra;
            renderInfraSsh();
            showToast(`Đã cập nhật ${alias} -> ${res.ip} (${mdns_host})`);
          } catch (err) {
            b.disabled = false;
            b.textContent = "mDNS";
            showToast(`Lỗi dò mDNS: ${err.message}`);
          }
        });
      });
    }

    const keysGrid = $("sshKeysGrid");
    if (keysGrid) {
      keysGrid.innerHTML = keys.length
        ? keys
            .map(
              (k) => `
            <div class="ssh-key-card">
              <div class="server-head">
                <div style="min-width:0;flex:1">
                  <div class="server-name">${esc(k.name)}</div>
                  <div style="font-size:11px;color:var(--text-3)">${esc(k.path)}${k.comment ? ` · ${esc(k.comment)}` : ""}</div>
                </div>
                <div style="display:flex;gap:4px;flex-shrink:0">
                  <span class="badge tag">${esc(k.algorithm)} ${esc(k.bits)}</span>
                  <span class="badge ${k.perm_ok ? "deploy" : "dirty"}">chmod ${esc(k.perm_octal)}</span>
                </div>
              </div>
              <div class="ssh-fp" title="${esc(k.fingerprint)}">${esc(k.fingerprint)}</div>
              <div class="server-foot">
                <div class="pill-list">${k.used_by_hosts?.length ? k.used_by_hosts.map((u) => `<span class="badge">${esc(u)}</span>`).join("") : `<span style="font-size:11px;color:var(--text-3)">Chưa gắn riêng trong config</span>`}</div>
                ${k.public_key ? `<button class="chip-btn" data-copypub="${esc(k.public_key)}">Copy .pub</button>` : `<span class="badge">Không có .pub</span>`}
              </div>
            </div>`
            )
            .join("")
        : `<div class="preview-empty">Không tìm thấy cặp khóa SSH nào trong ~/.ssh/.</div>`;

      keysGrid.querySelectorAll("[data-copypub]").forEach((b) => {
        b.addEventListener("click", () => {
          navigator.clipboard?.writeText(b.getAttribute("data-copypub"));
          showToast("Đã sao chép Public Key (.pub) vào Clipboard");
        });
      });
    }
  }

  function renderInfraDomains() {
    const wrap = $("infraDomainsWrap");
    if (!wrap || !infraData) return;
    const groups = infraData.domain_groups || [];
    const q = foldVi(domainFilterQuery.trim());
    let totalShown = 0;

    const html = groups
      .map((g) => {
        const recs = g.records.filter((r) => !q || foldVi(`${r.fqdn} ${r.target_server} ${r.service_port} ${r.routing_via} ${r.project_name || ""}`).includes(q));
        if (!recs.length) return "";
        totalShown += recs.length;
        return `
        <section class="card domain-group-card">
          <div class="card-head">
            <div>
              <div class="card-title">${esc(g.root_domain)}</div>
              <div class="card-desc">${recs.length} bản ghi (${recs.filter((r) => r.is_subdomain).length} subdomain) · ${recs.filter((r) => r.status === "live").length} LIVE</div>
            </div>
            <span class="pill ok">${recs.length}</span>
          </div>
          <div class="deploy-table-wrap" style="max-height:none">
            <table class="infra-table domain-table">
              <thead>
                <tr>
                  <th>Domain / Subdomain</th>
                  <th>Trỏ về Máy chủ</th>
                  <th>Dịch vụ &amp; Cổng</th>
                  <th>DNS thực tế</th>
                  <th>Live HTTP</th>
                  <th>Mở</th>
                </tr>
              </thead>
              <tbody>
                ${recs
                  .map((r) => {
                    const dnsHtml = r.dns
                      ? r.dns.ok
                        ? `<span style="font-family:var(--font-mono);font-size:11px" title="${esc((r.dns.ips || []).join(", "))}">${r.dns.via_cloudflare ? `<span class="badge tag">CF</span> ` : ""}${esc(r.dns.ips?.[0] || r.dns.cname || "OK")}</span>`
                        : `<span class="health-down">Chưa có DNS</span>`
                      : `<span style="font-size:11px;color:var(--text-3)">${esc(r.routing_via)}</span>`;
                    const hHtml = r.health
                      ? r.health.ok
                        ? `<span class="health-ok">${esc(r.health.note)} · ${r.health.latency_ms}ms</span>`
                        : `<span class="health-down">${esc(r.health.note)}</span>`
                      : renderDeployStatusBadge(r.status);
                    return `
                    <tr>
                      <td title="${esc(r.fqdn)}"><strong>${esc(r.fqdn)}</strong>${r.project_name ? ` <button class="chip-btn" data-domproj="${esc(r.project_path || "")}">${esc(r.project_name)}</button>` : ""}</td>
                      <td title="${esc(r.target_server)}">${esc(r.target_server)}</td>
                      <td style="font-family:var(--font-mono);font-size:11px;color:var(--text-2)" title="${esc(r.service_port)}">${esc(r.service_port)}</td>
                      <td>${dnsHtml}</td>
                      <td>${hHtml}</td>
                      <td><button class="chip-btn" data-domurl="${esc(r.url)}">Mở</button></td>
                    </tr>`;
                  })
                  .join("")}
              </tbody>
            </table>
          </div>
        </section>`;
      })
      .filter(Boolean)
      .join("");

    if ($("domainCountMeta")) {
      $("domainCountMeta").textContent = `Tổng ${totalShown} domain & subdomain trên ${groups.length} tên miền gốc`;
    }
    wrap.innerHTML = html || `<div class="preview-empty">Không tìm thấy domain/subdomain khớp bộ lọc.</div>`;
    wrap.querySelectorAll("[data-domurl]").forEach((b) => b.addEventListener("click", () => openWebUrl(b.getAttribute("data-domurl"))));
    wrap.querySelectorAll("[data-domproj]").forEach((b) => {
      b.addEventListener("click", () => {
        const p = b.getAttribute("data-domproj");
        if (p) jumpToProject(p, "card");
      });
    });
  }

  function renderHomelabTree() {
    const grid = $("homelabTreeGrid");
    if (!grid || !infraData) return;
    const servers = infraData.servers || [];
    const pves = servers.filter((s) => s.zone === "homelab_pve");
    grid.innerHTML = pves
      .map((pve) => {
        const guests = servers.filter((s) => s.parent_id === pve.id);
        return `
        <div class="pve-cluster-box">
          <div class="server-head">
            <div>
              <div class="server-name">${esc(pve.name)}</div>
              <div class="server-ip">${esc(pve.ip_primary)}${pve.ip_alt ? ` · ${esc(pve.ip_alt)}` : ""}</div>
            </div>
            ${pve.gpu ? `<span class="badge tag">${esc(pve.gpu)}</span>` : ""}
          </div>
          <div class="pve-guests-list">
            ${guests
              .map(
                (g) => `
              <div class="pve-guest-row">
                <div style="min-width:0;flex:1">
                  <div><span class="badge">${esc(g.vmid || "VM")}</span> <strong>${esc(g.name)}</strong> <span style="font-family:var(--font-mono);color:var(--text-3)">${esc(g.ip_primary)}</span></div>
                  <div style="font-size:11px;color:var(--text-2);overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${esc(g.role)}</div>
                </div>
                ${g.ssh_target ? `<button class="chip-btn" data-treesSH="${esc(g.ssh_target)}">SSH</button>` : ""}
              </div>`
              )
              .join("")}
          </div>
        </div>`;
      })
      .join("");
    grid.querySelectorAll("[data-treesSH]").forEach((b) => b.addEventListener("click", () => openSshTarget(b.getAttribute("data-treesSH"))));
  }

  async function openSshTarget(target) {
    if (!target) return;
    try {
      const res = await api("/api/open-ssh", { method: "POST", body: JSON.stringify({ target }) });
      showToast(res.message || `Đang mở SSH tới ${target}`);
    } catch (err) {
      showToast(`Lỗi SSH: ${err.message}`);
    }
  }

  async function runInfraDnsCheck() {
    const btn = $("btnInfraDnsCheck");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "Đang tra DNS...";
    }
    showToast("Đang tra song song DNS (A/CNAME) và Live HTTP cho toàn bộ domain/subdomain...");
    try {
      const res = await api("/api/dns-check", { method: "POST", body: "{}" });
      infraData = res.infra;
      renderInfraHub();
      showToast(`Đã tra ${res.checked} domain: ${res.resolved} phân giải DNS thành công`);
    } catch (err) {
      showToast(`Lỗi tra DNS: ${err.message}`);
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Tra DNS & Live HTTP";
      }
    }
  }

  function openSshHostModal(existing = null) {
    const keys = infraData?.ssh_keys || [];
    openModal({
      title: existing ? `Sửa Host SSH: ${existing.host}` : "Thêm Host SSH mới vào ~/.ssh/config",
      bodyHtml: `<p>Tự động sao lưu <code>~/.ssh/config.bak-projhub-*</code> trước khi ghi và giữ chuẩn quyền <code>600</code>.</p>`,
      extraHtml: `
        <div class="editor-form">
          <div class="meta-grid">
            <label class="field"><span>Tên Host Alias *</span><input id="sshInHost" type="text" value="${esc(existing?.host || "")}" placeholder="vd: vps-moi" /></label>
            <label class="field"><span>IP hoặc HostName *</span><input id="sshInHostName" type="text" value="${esc(existing?.hostname || "")}" placeholder="vd: 203.0.113.10" /></label>
          </div>
          <div class="meta-grid">
            <label class="field"><span>User</span><input id="sshInUser" type="text" value="${esc(existing?.user || "root")}" placeholder="root / ubuntu / deploy" /></label>
            <label class="field"><span>Port</span><input id="sshInPort" type="number" value="${esc(existing?.port || 22)}" /></label>
          </div>
          <label class="field">
            <span>IdentityFile (đường dẫn khóa)</span>
            <input id="sshInKey" type="text" list="sshKeyPathList" value="${esc(existing?.identity_file || "~/.ssh/id_ed25519")}" placeholder="~/.ssh/id_ed25519" />
            <datalist id="sshKeyPathList">${keys.map((k) => `<option value="${esc(k.path)}"></option>`).join("")}</datalist>
          </label>
          <label class="field"><span>ProxyJump (tùy chọn)</span><input id="sshInJump" type="text" value="${esc(existing?.proxy_jump || "")}" placeholder="vd: bastion" /></label>
        </div>`,
      confirmText: existing ? "Cập nhật ~/.ssh/config" : "Thêm vào ~/.ssh/config",
      onConfirm: async () => {
        const host = ($("sshInHost")?.value || "").trim();
        const hostname = ($("sshInHostName")?.value || "").trim();
        const user = ($("sshInUser")?.value || "").trim();
        const port = Number($("sshInPort")?.value || 22) || 22;
        const identity_file = ($("sshInKey")?.value || "").trim();
        const proxy_jump = ($("sshInJump")?.value || "").trim();
        if (!host || !hostname) return showToast("Vui lòng nhập Host Alias và IP/HostName");
        try {
          const res = await api("/api/ssh/host-save", {
            method: "POST",
            body: JSON.stringify({ host, hostname, user, port, identity_file, proxy_jump }),
          });
          infraData = res.infra;
          activeInfraTab = "ssh";
          setInfraTab("ssh");
          showToast(res.message || "Đã lưu ~/.ssh/config");
        } catch (err) {
          showToast(`Lỗi lưu SSH config: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("sshInHost")?.focus(), 30);
  }

  function openKeygenModal() {
    openModal({
      title: "Tạo cặp khóa SSH Ed25519 mới",
      bodyHtml: `<p>Sinh cặp khóa chuẩn <code>ed25519</code> mới trong <code>~/.ssh/</code> (quyền 600, tuyệt đối không ghi đè khóa cũ).</p>`,
      extraHtml: `
        <div class="editor-form">
          <label class="field"><span>Tên tệp khóa (không khoảng trắng)</span><input id="kgName" type="text" placeholder="vd: id_ed25519_vps_moi" /></label>
          <label class="field"><span>Ghi chú (comment trên .pub)</span><input id="kgComment" type="text" placeholder="vd: me@macbook-vps" /></label>
        </div>`,
      confirmText: "Tạo cặp khóa Ed25519",
      onConfirm: async () => {
        const name = ($("kgName")?.value || "").trim();
        const comment = ($("kgComment")?.value || "").trim();
        if (!name) return showToast("Vui lòng nhập tên khóa");
        try {
          const res = await api("/api/ssh/keygen", { method: "POST", body: JSON.stringify({ name, comment }) });
          infraData = res.infra;
          activeInfraTab = "ssh";
          setInfraTab("ssh");
          showToast(res.message || "Đã tạo SSH key mới");
        } catch (err) {
          showToast(`Lỗi tạo key: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("kgName")?.focus(), 30);
  }

  document.querySelectorAll(".infra-subtab").forEach((b) => {
    b.addEventListener("click", () => setInfraTab(b.getAttribute("data-infratab")));
  });
  document.querySelectorAll("[data-szone]").forEach((b) => {
    b.addEventListener("click", () => {
      serverZoneFilter = b.getAttribute("data-szone");
      document.querySelectorAll("[data-szone]").forEach((x) => x.classList.toggle("active-chip", x === b));
      renderInfraServers();
    });
  });
  $("domainSearchInput")?.addEventListener("input", (e) => {
    domainFilterQuery = e.target.value;
    renderInfraDomains();
  });
  $("btnInfraTelemetry")?.addEventListener("click", async () => {
    await runVpsTelemetry();
    await loadInfraHub();
  });
  $("btnInfraDnsCheck")?.addEventListener("click", runInfraDnsCheck);
  $("btnInfraAddHost")?.addEventListener("click", () => openSshHostModal(null));
  $("btnInfraKeygen")?.addEventListener("click", openKeygenModal);
  $("btnFocusHotAll")?.addEventListener("click", () => jumpToExplorerFilter({ view: "hot" }));
  $("btnFocusBlockedAll")?.addEventListener("click", () => jumpToExplorerFilter({ view: "blocked" }));
  $("btnFocusNotesAll")?.addEventListener("click", () => jumpToExplorerFilter({ view: "notes" }));

  // =========================================================================
  // V6.0: MEGA-PROJECT HUB, SUB-REPOS, INTER-AGENT BUS & DECISIONS
  // =========================================================================
  async function loadMegaHubForSuite(megaPath, suiteName) {
    activeMegaPath = megaPath;
    try {
      const res = await api(`/api/hub?path=${encodeURIComponent(megaPath)}`);
      if (activeMegaPath !== megaPath) return;
      activeMegaHub = res.hub;
      renderMegaHubSection(res.hub, suiteName);
    } catch {
      $("megaHubSection")?.classList.add("hidden");
    }
  }

  function renderMegaHubSection(hub, suiteName) {
    const sec = $("megaHubSection");
    if (!sec || !hub) return;
    // Show Mega-Hub if initialized OR contains >= 2 sub-repos
    if (!hub.initialized && (hub.sub_repos || []).length < 2) {
      sec.classList.add("hidden");
      return;
    }
    sec.classList.remove("hidden");

    $("megaHubTitle").textContent = `Mega-Project Hub: ${hub.mega_name} (${(hub.sub_repos || []).length} sub-repo)`;
    $("megaHubSub").textContent = hub.initialized
      ? `Đã kích hoạt .projhub-hub/ · ${hub.sub_repos.filter((r) => r.has_link).length}/${hub.sub_repos.length} sub-repo đã liên kết · ${hub.open_messages_count} tin Agent đang mở`
      : `Phát hiện ${hub.sub_repos.length} sub-repo con — bấm "Khởi tạo & Liên kết Sub-Repo" để nối toàn bộ vào .projhub-hub/ (không làm bẩn git status)`;

    $("megaHubActions").innerHTML = `
      <button class="btn ${hub.initialized ? "btn-soft" : "btn-primary"} btn-sm" id="btnHubInitLink">${hub.initialized ? "Liên kết lại toàn bộ Sub-Repo" : "Khởi tạo & Liên kết Sub-Repo"}</button>
      ${hub.initialized ? `<button class="btn btn-ghost btn-sm" id="btnHubSyncMd">Đồng bộ HUB.md</button>` : ""}
      ${hub.initialized ? `<button class="btn btn-ghost btn-sm" id="btnHubSyncRemote">Đẩy Bus sang máy xa (SSH)</button>` : ""}
      ${hub.initialized ? `<button class="btn btn-ghost btn-sm" id="btnHubOpenFolder">Mở .projhub-hub</button>` : ""}
    `;
    $("btnHubInitLink")?.addEventListener("click", async () => {
      try {
        const res = await api("/api/hub/init", {
          method: "POST",
          body: JSON.stringify({ path: hub.mega_path, suite: suiteName }),
        });
        activeMegaHub = res.hub;
        renderMegaHubSection(res.hub, suiteName);
        showToast(res.message || "Đã khởi tạo & liên kết Mega-Project Hub");
      } catch (err) {
        showToast(`Lỗi: ${err.message}`);
      }
    });
    $("btnHubSyncMd")?.addEventListener("click", async () => {
      try {
        const res = await api("/api/hub/sync", {
          method: "POST",
          body: JSON.stringify({ path: hub.mega_path, suite: suiteName }),
        });
        activeMegaHub = res.hub;
        renderMegaHubSection(res.hub, suiteName);
        showToast("Đã đồng bộ .projhub-hub/HUB.md");
      } catch (err) {
        showToast(`Lỗi: ${err.message}`);
      }
    });
    $("btnHubOpenFolder")?.addEventListener("click", () => openWith(hub.hub_dir, "finder"));
    $("btnHubSyncRemote")?.addEventListener("click", () => openSyncRemoteHubModal(hub));

    // 1. Sub-repos grid (click card or title to open Sub-Repo Deep Drawer!)
    const subGrid = $("megaSubReposGrid");
    subGrid.innerHTML = (hub.sub_repos || []).length
      ? hub.sub_repos
          .map(
            (sr) => `
          <div class="subrepo-card ${sr.open_inbox_count > 0 ? "has-inbox" : ""}" data-srdetail="${esc(sr.abs_path)}">
            <div class="subrepo-top">
              <span class="subrepo-name" title="Bấm để xem chi tiết ${esc(sr.name)}">${esc(sr.name)}</span>
              <div style="display:flex;gap:4px;flex-shrink:0">
                ${sr.open_inbox_count > 0 ? `<span class="badge dirty">${sr.open_inbox_count} inbox</span>` : ""}
                ${sr.has_link ? `<span class="badge deploy">Linked</span>` : ""}
              </div>
            </div>
            <div class="pill-list">
              ${sr.is_git ? `<span class="badge ${sr.dirty_count > 0 ? "dirty" : "git"}">${esc(sr.branch)}${sr.dirty_count > 0 ? ` *${sr.dirty_count}` : ""}${sr.ahead > 0 ? ` +${sr.ahead}` : ""}</span>` : `<span class="badge">Non-git</span>`}
              ${sr.branch_count > 1 ? `<span class="badge branch-multi">${sr.branch_count} nhánh</span>` : ""}
              ${sr.aliases?.length ? `<span class="badge">alias: ${esc(sr.aliases.join(", "))}</span>` : ""}
            </div>
            ${sr.last_commit_msg ? `<div class="subrepo-commit" title="${esc(sr.last_commit_msg)}">${esc(sr.last_commit_date || "")} · ${esc(sr.last_commit_msg)}</div>` : `<div class="subrepo-commit" style="color:var(--text-3)">Chưa có commit gần đây</div>`}
            <div class="subrepo-acts">
              <button class="chip-btn" data-srdetail-btn="${esc(sr.abs_path)}">Chi tiết</button>
              <button class="chip-btn" data-sropen="${esc(sr.abs_path)}" data-srtool="terminal">Term</button>
              <button class="chip-btn" data-sropen="${esc(sr.abs_path)}" data-srtool="vscode">Code</button>
              <button class="chip-btn" data-sropen="${esc(sr.abs_path)}" data-srtool="claude">Claude</button>
              <button class="chip-btn" data-srprompt="${esc(sr.name)}" title="Sao chép prompt khởi đầu cho AI Agent mở sub-repo này">Prompt</button>
            </div>
          </div>`
          )
          .join("")
      : `<div class="preview-empty">Không phát hiện sub-repo con nào.</div>`;

    subGrid.querySelectorAll("[data-srdetail]").forEach((card) => {
      card.addEventListener("click", (e) => {
        if (e.target.closest("button")) return;
        openSubRepoDrawer(card.getAttribute("data-srdetail"), hub.mega_path);
      });
    });
    subGrid.querySelectorAll("[data-srdetail-btn]").forEach((b) => {
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        openSubRepoDrawer(b.getAttribute("data-srdetail-btn"), hub.mega_path);
      });
    });
    subGrid.querySelectorAll("[data-sropen]").forEach((b) => {
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        openWith(b.getAttribute("data-sropen"), b.getAttribute("data-srtool"));
      });
    });
    subGrid.querySelectorAll("[data-srprompt]").forEach((b) => {
      b.addEventListener("click", (e) => {
        e.stopPropagation();
        const subName = b.getAttribute("data-srprompt");
        const prompt = `Trước khi làm việc trong module "${subName}" (thuộc ${hub.mega_name}):\n1. Đọc ../.projhub-hub/HUB.md và ../.projhub-hub/DECISIONS.md để nắm chuẩn chung và trạng thái các repo anh em.\n2. Chạy lệnh: projhub bus inbox ${hub.mega_name} --for ${subName} để xem yêu cầu từ các Agent khác.\n3. Khi thay đổi định dạng/API/quy tắc ảnh hưởng repo khác, gửi lên Bus bằng: projhub bus post ${hub.mega_name} --from "<Agent>/${subName}" --to "<repo-đích|all>" --kind request --title "..." --body "..."`;
        navigator.clipboard?.writeText(prompt);
        showToast(`Đã sao chép Agent Prompt cho ${subName}`);
      });
    });

    // 2. Agent Bus messages
    const msgs = hub.messages || [];
    $("busOpenCountPill").textContent = `${hub.open_messages_count} tin mở`;
    $("megaBusList").innerHTML = msgs.length
      ? msgs
          .map(
            (m) => `
          <div class="bus-item kind-${esc(m.kind)} ${m.status === "resolved" ? "is-resolved" : ""}">
            <div class="bus-head">
              <div>
                <span class="badge ${m.kind === "blocker" ? "loose" : m.kind === "request" ? "dirty" : "tag"}">${esc(m.kind.toUpperCase())}</span>
                <strong>${esc(m.from_agent)}</strong> &rarr; <strong>${esc(m.to_repo)}</strong>
              </div>
              <span style="font-family:var(--font-mono)">${esc(m.id)} · ${esc(m.ts)}</span>
            </div>
            <div class="bus-title">${esc(m.title)}</div>
            ${m.body ? `<div class="bus-body">${esc(m.body)}</div>` : ""}
            ${m.ack_by ? `<div style="font-size:11px;color:var(--ok)">Xử lý bởi <strong>${esc(m.ack_by)}</strong> (${esc(m.ack_at || "")})${m.ack_note ? `: ${esc(m.ack_note)}` : ""}</div>` : ""}
            <div class="bus-foot">
              <span class="badge ${m.status === "resolved" ? "deploy" : m.status === "ack" ? "tag" : "dirty"}">${m.status === "resolved" ? "ĐÃ XONG" : m.status === "ack" ? "ĐÃ NHẬN" : "ĐANG MỞ"}</span>
              <div style="display:flex;gap:5px">
                <button class="chip-btn" data-buscopy="${esc(m.id)}">Copy Prompt</button>
                ${m.status === "open" ? `<button class="chip-btn" data-busack="${esc(m.id)}" data-busst="ack">Đã nhận</button>` : ""}
                ${m.status !== "resolved" ? `<button class="chip-btn" data-busack="${esc(m.id)}" data-busst="resolved">Hoàn tất</button>` : `<button class="chip-btn" data-busack="${esc(m.id)}" data-busst="open">Mở lại</button>`}
              </div>
            </div>
          </div>`
          )
          .join("")
      : `<div class="preview-empty">Chưa có tin nhắn nào trên Agent Bus. Bấm <strong>+ Nhắn Agent</strong> hoặc để AI Agent chạy <code>projhub bus post ${esc(hub.mega_name)} ...</code>.</div>`;

    $("megaBusList").querySelectorAll("[data-busack]").forEach((b) => {
      b.addEventListener("click", async () => {
        const id = b.getAttribute("data-busack");
        const st = b.getAttribute("data-busst");
        try {
          const res = await api("/api/bus/ack", {
            method: "POST",
            body: JSON.stringify({ path: hub.mega_path, id, status: st, by: "Chủ dự án", note: "" }),
          });
          activeMegaHub = res.hub;
          renderMegaHubSection(res.hub, suiteName);
          showToast(`Đã cập nhật tin ${id} -> ${st}`);
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      });
    });
    $("megaBusList").querySelectorAll("[data-buscopy]").forEach((b) => {
      b.addEventListener("click", () => {
        const m = msgs.find((x) => x.id === b.getAttribute("data-buscopy"));
        if (!m) return;
        const txt = `Xử lý yêu cầu Agent Bus [${m.id}] từ ${m.from_agent} gửi tới ${m.to_repo}:\nTiêu đề: ${m.title}\nChi tiết: ${m.body}\nSau khi xong hãy chạy: projhub bus ack ${hub.mega_name} ${m.id} --by "<Agent>" --status resolved --note "<tóm tắt>"`;
        navigator.clipboard?.writeText(txt);
        showToast(`Đã sao chép prompt cho tin ${m.id}`);
      });
    });

    // 3. Shared Decisions
    $("decCountPill").textContent = `${hub.decisions_count} mục`;
    $("megaDecisionsBox").innerHTML = hub.decisions_markdown
      ? renderSimpleMarkdown(hub.decisions_markdown)
      : `<div class="preview-empty">Chưa có Quyết định chung nào trong <code>DECISIONS.md</code>. Bấm <strong>+ Quyết định</strong> để chốt chuẩn dùng chung giữa các nền tảng.</div>`;
  }

  function openBusPostModal(presetTo = "all") {
    if (!activeMegaHub) return;
    const subs = (activeMegaHub.sub_repos || []).map((r) => r.name);
    openModal({
      title: `Gửi tin nhắn Agent Bus — ${activeMegaHub.mega_name}`,
      bodyHtml: `<p>Tin nhắn sẽ ghi vào <code>.projhub-hub/BUS.jsonl</code> và hiện ngay trong <code>HUB.md</code> để mọi AI Agent đang làm trên các sub-repo đọc được.</p>`,
      extraHtml: `
        <div class="editor-form">
          <div class="meta-grid">
            <label class="field"><span>Từ (Người / Agent)</span><input id="busInFrom" type="text" value="Chủ dự án" /></label>
            <label class="field"><span>Gửi tới module</span>
              <select id="busInTo">
                <option value="all" ${presetTo === "all" ? "selected" : ""}>Tất cả Agent (all)</option>
                ${subs.map((s) => `<option value="${esc(s)}" ${presetTo === s ? "selected" : ""}>${esc(s)}</option>`).join("")}
              </select>
            </label>
          </div>
          <label class="field"><span>Loại tin</span>
            <select id="busInKind">
              <option value="request">Yêu cầu đồng bộ / Làm việc (request)</option>
              <option value="handoff">Bàn giao giữa phiên (handoff)</option>
              <option value="blocker">Cảnh báo / Điểm vướng (blocker)</option>
              <option value="decision">Thông báo quyết định mới (decision)</option>
              <option value="sync">Đồng bộ trạng thái (sync)</option>
            </select>
          </label>
          <label class="field"><span>Tiêu đề *</span><input id="busInTitle" type="text" placeholder="vd: Đồng bộ quy tắc tên tệp NFC từ macOS sang Windows & Pro" /></label>
          <label class="field"><span>Chi tiết / Yêu cầu cụ thể</span><textarea id="busInBody" rows="3" placeholder="Nêu rõ commit, định dạng, file liên quan và tiêu chí xong..."></textarea></label>
        </div>`,
      confirmText: "Gửi lên Agent Bus",
      onConfirm: async () => {
        const title = ($("busInTitle")?.value || "").trim();
        if (!title) return showToast("Vui lòng nhập tiêu đề");
        try {
          const res = await api("/api/bus/post", {
            method: "POST",
            body: JSON.stringify({
              path: activeMegaHub.mega_path,
              from_agent: ($("busInFrom")?.value || "Chủ dự án").trim(),
              from_repo: "",
              to_repo: $("busInTo")?.value || "all",
              kind: $("busInKind")?.value || "request",
              title,
              body: ($("busInBody")?.value || "").trim(),
              files: [],
            }),
          });
          activeMegaHub = res.hub;
          renderMegaHubSection(res.hub, selectedSuiteName);
          showToast(res.message || "Đã gửi tin lên Agent Bus");
        } catch (err) {
          showToast(`Lỗi gửi tin: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("busInTitle")?.focus(), 30);
  }

  function openHubDecisionModal() {
    if (!activeMegaHub) return;
    openModal({
      title: `Thêm Quyết định chung — ${activeMegaHub.mega_name}`,
      bodyHtml: `<p>Ghi vào <code>.projhub-hub/DECISIONS.md</code> để toàn bộ AI Agent trên mọi sub-repo tuân thủ đồng nhất.</p>`,
      extraHtml: `
        <div class="editor-form">
          <label class="field"><span>Tiêu đề quyết định *</span><input id="decInTitle" type="text" placeholder="vd: Trần miễn phí .skvault = 8 GB, tên tệp chuẩn NFC" /></label>
          <div class="meta-grid">
            <label class="field"><span>Phạm vi áp dụng</span><input id="decInScope" type="text" value="Toàn hệ sinh thái" /></label>
            <label class="field"><span>Người chốt</span><input id="decInAuthor" type="text" value="Chủ dự án" /></label>
          </div>
          <label class="field"><span>Nội dung chi tiết / Ràng buộc</span><textarea id="decInBody" rows="3" placeholder="Mô tả ngắn gọn quy tắc, điều CẤM và lý do..."></textarea></label>
        </div>`,
      confirmText: "Lưu vào DECISIONS.md",
      onConfirm: async () => {
        const title = ($("decInTitle")?.value || "").trim();
        if (!title) return showToast("Vui lòng nhập tiêu đề quyết định");
        try {
          const res = await api("/api/hub/decision", {
            method: "POST",
            body: JSON.stringify({
              path: activeMegaHub.mega_path,
              title,
              scope: ($("decInScope")?.value || "").trim(),
              body: ($("decInBody")?.value || "").trim(),
              author: ($("decInAuthor")?.value || "Chủ dự án").trim(),
            }),
          });
          activeMegaHub = res.hub;
          renderMegaHubSection(res.hub, selectedSuiteName);
          showToast("Đã ghi quyết định chung vào DECISIONS.md");
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      },
    });
    setTimeout(() => $("decInTitle")?.focus(), 30);
  }

  // =========================================================================
  // V6.1: FOCUS SUITE BANNER, LIVE AI AGENTS MONITOR & REMOTE BUS SYNC
  // =========================================================================
  function renderFocusSuiteBanner() {
    const banner = $("focusSuiteBanner");
    if (!banner || !payloadCache) return;
    const focusName = payloadCache.focus_suite;
    const suites = payloadCache.dashboard?.suites || [];
    const suite = focusName ? suites.find((s) => s.name === focusName) : null;
    if (!suite) {
      banner.classList.add("hidden");
      return;
    }
    banner.classList.remove("hidden");
    banner.innerHTML = `
      <div class="focus-suite-left">
        <div class="focus-suite-title">
          <span class="badge tag">TRỌNG TÂM</span>
          <span>${esc(suite.name)}</span>
          <span class="badge">${suite.repo_count} repo · ${suite.branch_count} nhánh</span>
          ${suite.dirty_count > 0 ? `<span class="badge dirty">*${suite.dirty_count} chưa commit</span>` : ""}
        </div>
        <div class="focus-suite-sub">Tập trung điều phối toàn bộ sub-repo, Quyết định chung (DECISIONS.md) và Kênh liên lạc giữa các AI Agent (BUS.jsonl)</div>
      </div>
      <div class="focus-suite-right">
        <button class="btn btn-primary btn-sm" id="btnOpenFocusHub">Mở Phòng điều phối</button>
        <button class="btn btn-soft btn-sm" id="btnFocusOpenInfra">Xem máy build &amp; VPS</button>
      </div>
    `;
    $("btnOpenFocusHub")?.addEventListener("click", () => {
      selectedSuiteName = suite.name;
      setMode("suites");
    });
    $("btnFocusOpenInfra")?.addEventListener("click", () => {
      activeInfraTab = "servers";
      setMode("topology");
    });
  }

  async function loadActiveAgents() {
    try {
      const res = await api("/api/agents");
      activeAgents = res.agents || [];
      renderActiveAgentsStrip();
    } catch {}
  }

  function renderActiveAgentsStrip() {
    const pill = $("activeAgentsCountPill");
    const strip = $("activeAgentsStrip");
    if (!pill || !strip) return;
    pill.textContent = `${activeAgents.length} phiên`;
    pill.className = activeAgents.length > 0 ? "pill ok" : "pill paused";
    if (!activeAgents.length) {
      strip.innerHTML = `<div class="preview-empty">Hiện chưa phát hiện phiên Claude Code, Codex hoặc Antigravity nào đang chạy trong ~/Desktop/projects.</div>`;
      return;
    }
    strip.innerHTML = activeAgents
      .map((a) => {
        const cls = a.agent === "Claude Code" ? "a-claude" : a.agent === "Codex" ? "a-codex" : "a-agy";
        const where = a.project_name
          ? `${a.project_name}${a.sub_repo ? ` / ${a.sub_repo}` : ""}`
          : a.cwd.replace(/^\/Users\/[^/]+/, "~");
        return `
        <div class="agent-pill ${cls}">
          <span class="badge tag">${esc(a.agent)}</span>
          <div>
            <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap"><strong>${esc(where)}</strong> <span class="run-meta">· PID ${a.pid} · ${esc(a.elapsed)}</span></div>
            <div class="run-meta" title="${esc(a.cwd)}">${esc(a.cwd.replace(/^\/Users\/[^/]+/, "~"))}</div>
          </div>
          <div class="run-actions">
            ${a.sub_repo ? `<button class="chip-btn" data-agsub="${esc(a.cwd)}" data-agmega="${esc(a.project_path || "")}">Xem repo</button>` : a.project_path ? `<button class="chip-btn" data-agjump="${esc(a.project_path)}">Xem</button>` : ""}
            <button class="chip-btn" data-agterm="${esc(a.cwd)}">Term</button>
          </div>
        </div>`;
      })
      .join("");
    strip.querySelectorAll("[data-agjump]").forEach((b) => b.addEventListener("click", () => jumpToProject(b.getAttribute("data-agjump"), "card")));
    strip.querySelectorAll("[data-agsub]").forEach((b) => b.addEventListener("click", () => openSubRepoDrawer(b.getAttribute("data-agsub"), b.getAttribute("data-agmega"))));
    strip.querySelectorAll("[data-agterm]").forEach((b) => b.addEventListener("click", () => openWith(b.getAttribute("data-agterm"), "terminal")));
  }

  function openSyncRemoteHubModal(hub) {
    const remoteTargets = payloadCache?.remote_sync_targets || [];
    const firstTarget = remoteTargets[0]?.alias || "";
    openModal({
      title: `Đồng bộ Hub "${hub.mega_name}" sang máy xa qua SSH`,
      bodyHtml: `<p>Đẩy nhanh <code>HUB.md</code>, <code>DECISIONS.md</code> và <code>BUS.jsonl</code> sang máy build/test từ xa để các AI Agent ở máy đó đọc cùng chuẩn &amp; hộp thư.</p>`,
      extraHtml: `
        <div class="editor-form">
          <label class="field">
            <span>Host SSH đích (alias trong ~/.ssh/config)</span>
            <input id="syncRemTarget" type="text" value="${esc(firstTarget)}" placeholder="alias trong ~/.ssh/config" />
          </label>
          <div class="pill-list">
            ${remoteTargets.map((t) => `<button type="button" class="chip-btn" data-pickrem="${esc(t.alias)}">${esc(t.label || t.alias)}</button>`).join("")}
          </div>
          <label class="field">
            <span>Thư mục đích trên máy xa (để trống = .projhub-hub-${esc(hub.mega_name)})</span>
            <input id="syncRemDir" type="text" placeholder=".projhub-hub-${esc(hub.mega_name)}" />
          </label>
        </div>`,
      confirmText: "Đồng bộ qua SSH/SCP",
      onConfirm: async () => {
        const ssh_target = ($("syncRemTarget")?.value || "").trim();
        const remote_dir = ($("syncRemDir")?.value || "").trim() || null;
        if (!ssh_target) return showToast("Vui lòng nhập Host SSH đích");
        showToast(`Đang đồng bộ .projhub-hub sang ${ssh_target}...`);
        try {
          const res = await api("/api/hub/sync-remote", {
            method: "POST",
            body: JSON.stringify({ path: hub.mega_path, ssh_target, remote_dir }),
          });
          showToast(res.message || `Đã đồng bộ sang ${ssh_target}`);
        } catch (err) {
          showToast(`Lỗi đồng bộ: ${err.message}`);
        }
      },
    });
    setTimeout(() => {
      document.querySelectorAll("[data-pickrem]").forEach((b) => {
        b.addEventListener("click", () => {
          const inp = $("syncRemTarget");
          if (inp) inp.value = b.getAttribute("data-pickrem");
        });
      });
    }, 30);
  }

  // =========================================================================
  // V6.2: SUB-REPO DEEP INSPECTOR SLIDE-OVER DRAWER
  // =========================================================================
  async function openSubRepoDrawer(subPath, megaPath = "", tab = "git") {
    if (!subPath) return;
    activeSubRepoTab = tab;
    $("subrepoDrawerBackdrop").classList.remove("hidden");
    $("srDrawerTitle").textContent = subPath.split("/").pop() || subPath;
    $("srDrawerPath").textContent = subPath;
    $("srDrawerBody").innerHTML = `<div class="preview-empty">Đang tải chi tiết repo...</div>`;
    $("srDrawerActions").innerHTML = "";
    try {
      const q = `/api/subrepo?path=${encodeURIComponent(subPath)}${megaPath ? `&mega=${encodeURIComponent(megaPath)}` : ""}`;
      const res = await api(q);
      activeSubRepoDetail = res.detail;
      renderSubRepoDrawer();
    } catch (err) {
      $("srDrawerBody").innerHTML = `<div class="warn-box">Lỗi tải repo: ${esc(err.message)}</div>`;
    }
  }

  function closeSubRepoDrawer() {
    $("subrepoDrawerBackdrop").classList.add("hidden");
    activeSubRepoDetail = null;
  }

  function renderSubRepoDrawer() {
    const d = activeSubRepoDetail;
    if (!d) return;
    $("srDrawerTitle").textContent = d.name;
    $("srDrawerPath").textContent = d.abs_path;

    const megaPill = $("srDrawerMegaPill");
    if (d.mega_name) {
      megaPill.textContent = `Hub: ${d.mega_name}`;
      megaPill.classList.remove("hidden");
    } else {
      megaPill.classList.add("hidden");
    }

    const webUrl = d.git_info?.web_url || null;
    $("srDrawerActions").innerHTML = `
      <button class="btn btn-soft btn-sm" data-sract="finder">Finder</button>
      <button class="btn btn-soft btn-sm" data-sract="terminal">Terminal</button>
      <button class="btn btn-soft btn-sm" data-sract="vscode">VS Code</button>
      <button class="btn btn-ghost btn-sm" data-sract="antigravity">Antigravity</button>
      <button class="btn btn-ghost btn-sm" data-sract="claude">Claude</button>
      <button class="btn btn-ghost btn-sm" data-sract="codex">Codex</button>
      ${webUrl ? `<button class="btn btn-ghost btn-sm" id="srActGithub">GitHub</button>` : ""}
      ${d.is_git ? `<button class="btn btn-ghost btn-sm" id="srActFetch">Fetch</button>` : ""}
      ${d.mega_path ? `<button class="btn btn-primary btn-sm" id="srActMsgBus">+ Nhắn Agent</button>` : ""}
    `;
    $("srDrawerActions").querySelectorAll("[data-sract]").forEach((b) => {
      b.addEventListener("click", () => openWith(d.abs_path, b.getAttribute("data-sract")));
    });
    $("srActGithub")?.addEventListener("click", () => openWebUrl(webUrl));
    $("srActFetch")?.addEventListener("click", async () => {
      const btn = $("srActFetch");
      if (btn) { btn.disabled = true; btn.textContent = "Đang fetch..."; }
      try {
        await api("/api/git/fetch", {
          method: "POST",
          body: JSON.stringify({ project_path: d.mega_path || d.abs_path, repo_path: d.abs_path }),
        });
        showToast(`Đã fetch ${d.name}`);
        openSubRepoDrawer(d.abs_path, d.mega_path || "", activeSubRepoTab);
      } catch (err) {
        if (btn) { btn.disabled = false; btn.textContent = "Fetch"; }
        showToast(`Lỗi fetch: ${err.message}`);
      }
    });
    $("srActMsgBus")?.addEventListener("click", async () => {
      if (!d.mega_path) return;
      if (!activeMegaHub || activeMegaHub.mega_path !== d.mega_path) {
        const res = await api(`/api/hub?path=${encodeURIComponent(d.mega_path)}`);
        activeMegaHub = res.hub;
      }
      openBusPostModal(d.name);
    });

    $("srDrawerTabs").querySelectorAll(".tab").forEach((t) => {
      t.classList.toggle("active", t.getAttribute("data-srtab") === activeSubRepoTab);
    });
    renderSubRepoDrawerBody();
  }

  function renderSubRepoDrawerBody() {
    const d = activeSubRepoDetail;
    const body = $("srDrawerBody");
    if (!d || !body) return;

    if (activeSubRepoTab === "git") {
      if (!d.is_git || !d.git_info) {
        body.innerHTML = `<div class="preview-empty">Thư mục con này không phải Git repository.</div>`;
        return;
      }
      const r = d.git_info;
      const branches = r.branches || [];
      const worktrees = r.worktrees || [];
      const parts = [];

      parts.push(`
        <div class="pill-list" style="margin-bottom:8px">
          <span class="badge git">Nhánh: ${esc(r.branch)}</span>
          ${r.dirty_count > 0 ? `<span class="badge dirty">*${r.dirty_count} chưa commit</span>` : `<span class="badge deploy">Working tree sạch</span>`}
          ${r.ahead > 0 ? `<span class="badge loose">+${r.ahead} chưa push</span>` : ""}
          ${r.behind > 0 ? `<span class="badge warn">-${r.behind} tụt sau origin</span>` : ""}
          <span class="badge">${r.commits_30d} commit / 30d</span>
        </div>
      `);

      if (d.git_status_lines?.length) {
        parts.push(`<div class="sec-h">Thay đổi chưa commit (${d.git_status_lines.length})</div>`);
        parts.push(`<div class="git-box">${esc(d.git_status_lines.join("\n"))}</div>`);
      }

      if (branches.length) {
        parts.push(`<div class="sec-h">Nhánh cục bộ (${branches.length})</div>`);
        parts.push(
          `<div class="branch-list">${branches
            .map(
              (b) => `
            <div class="branch-row ${b.is_current ? "current" : ""}">
              <div class="branch-left">
                <div class="branch-name-line">
                  <span class="branch-name">${esc(b.name)}</span>
                  ${b.is_current ? `<span class="badge git">Đang chọn</span>` : ""}
                  ${b.is_merged ? `<span class="badge">Đã merge</span>` : !b.is_current ? `<span class="badge dirty">Chưa merge</span>` : ""}
                  ${b.track ? `<span class="badge warn">${esc(b.track)}</span>` : ""}
                </div>
                ${b.last_msg ? `<div class="branch-msg">${esc(b.last_msg)}</div>` : ""}
              </div>
              <div style="display:flex;gap:4px;align-items:center;flex-shrink:0">
                <span class="badge">${fmtDaysUntouched(b.days_old)}</span>
                <button class="chip-btn" data-srcopybr="${esc(b.name)}">Copy</button>
                ${!b.is_current ? `<button class="chip-btn" data-srcheckout="${esc(b.name)}">Checkout</button>` : ""}
              </div>
            </div>`
            )
            .join("")}</div>`
        );
      }

      if (worktrees.length > 1) {
        parts.push(`<div class="sec-h">Git Worktrees (${worktrees.length})</div>`);
        parts.push(
          worktrees
            .map(
              (wt) => `
            <div class="wt-row">
              <span class="badge ${wt.is_main ? "git" : "branch-multi"}">${wt.is_main ? "Chính" : "Worktree"}</span>
              <span class="badge">${esc(wt.branch)}</span>
              <span class="wt-path" title="${esc(wt.path)}">${esc(wt.path.replace(/^\/Users\/[^/]+/, "~"))}</span>
              ${wt.is_prunable ? `<span class="badge loose">Mất thư mục</span>` : `<button class="chip-btn" data-srwt="${esc(wt.path)}">Mở repo</button>`}
            </div>`
            )
            .join("")
        );
      }

      if (d.recent_commits?.length) {
        parts.push(`<div class="sec-h">10 Commit gần nhất</div>`);
        parts.push(
          d.recent_commits
            .map(
              (c) => `
            <div class="commit-row">
              <div class="commit-left">
                <span class="commit-hash">${esc(c.hash)}</span>
                <span class="commit-msg" title="${esc(c.subject)}">${esc(c.subject)}</span>
              </div>
              <span class="commit-date">${esc(c.date)}</span>
            </div>`
            )
            .join("")
        );
      }

      body.innerHTML = parts.join("");
      body.querySelectorAll("[data-srcopybr]").forEach((b) => {
        b.addEventListener("click", () => {
          navigator.clipboard?.writeText(b.getAttribute("data-srcopybr"));
          showToast(`Đã sao chép nhánh ${b.getAttribute("data-srcopybr")}`);
        });
      });
      body.querySelectorAll("[data-srcheckout]").forEach((b) => {
        b.addEventListener("click", async () => {
          const br = b.getAttribute("data-srcheckout");
          b.disabled = true;
          try {
            const res = await api("/api/git/checkout", {
              method: "POST",
              body: JSON.stringify({ project_path: d.mega_path || d.abs_path, repo_path: d.abs_path, branch: br }),
            });
            showToast(res.message || `Đã chuyển sang nhánh ${br}`);
            openSubRepoDrawer(d.abs_path, d.mega_path || "", "git");
            if (d.mega_path) loadMegaHubForSuite(d.mega_path, selectedSuiteName);
          } catch (err) {
            b.disabled = false;
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      body.querySelectorAll("[data-srwt]").forEach((b) => {
        b.addEventListener("click", () => openSubRepoDrawer(b.getAttribute("data-srwt"), d.mega_path || "", "git"));
      });
      return;
    }

    if (activeSubRepoTab === "bus") {
      const msgs = d.inbox_messages || [];
      const parts = [];
      parts.push(`<div class="sec-h">Tin nhắn Agent Bus liên quan tới ${esc(d.name)} (${msgs.length})</div>`);
      if (msgs.length) {
        parts.push(
          msgs
            .map(
              (m) => `
            <div class="bus-item kind-${esc(m.kind)} ${m.status === "resolved" ? "is-resolved" : ""}" style="margin-bottom:7px">
              <div class="bus-head">
                <div><span class="badge tag">${esc(m.kind.toUpperCase())}</span> <strong>${esc(m.from_agent)}</strong> &rarr; <strong>${esc(m.to_repo)}</strong></div>
                <span style="font-family:var(--font-mono)">${esc(m.id)} · ${esc(m.ts)}</span>
              </div>
              <div class="bus-title">${esc(m.title)}</div>
              ${m.body ? `<div class="bus-body">${esc(m.body)}</div>` : ""}
              <div class="bus-foot">
                <span class="badge ${m.status === "resolved" ? "deploy" : "dirty"}">${esc(m.status.toUpperCase())}</span>
                <div style="display:flex;gap:5px">
                  ${m.status !== "resolved" && d.mega_path ? `<button class="chip-btn" data-srbusack="${esc(m.id)}">Hoàn tất</button>` : ""}
                </div>
              </div>
            </div>`
            )
            .join("")
        );
      } else {
        parts.push(`<div class="preview-empty">Chưa có tin nhắn Agent Bus nào gửi tới <code>${esc(d.name)}</code>.</div>`);
      }
      body.innerHTML = parts.join("");
      body.querySelectorAll("[data-srbusack]").forEach((b) => {
        b.addEventListener("click", async () => {
          const id = b.getAttribute("data-srbusack");
          try {
            await api("/api/bus/ack", {
              method: "POST",
              body: JSON.stringify({ path: d.mega_path, id, status: "resolved", by: "Chủ dự án", note: "" }),
            });
            showToast(`Đã hoàn tất tin ${id}`);
            openSubRepoDrawer(d.abs_path, d.mega_path || "", "bus");
            if (d.mega_path) loadMegaHubForSuite(d.mega_path, selectedSuiteName);
          } catch (err) {
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      return;
    }

    if (activeSubRepoTab === "notes") {
      const notes = d.notes || { files: [], open_todo_count: 0 };
      const files = notes.files || [];
      const todos = files.flatMap((f) => f.open_todos || []);
      const parts = [];
      parts.push(`
        <div class="note-composer">
          <textarea id="srQuickNoteInput" placeholder="Ghi nhanh ghi chú / TODO riêng cho ${esc(d.name)} vào NOTES.md..."></textarea>
          <div class="note-composer-bar">
            <label><input type="checkbox" id="srQuickNoteTodo" /> Dạng TODO (- [ ])</label>
            <button class="btn btn-primary btn-sm" id="btnSrAppendNote">Ghi vào NOTES.md</button>
          </div>
        </div>
      `);
      if (todos.length) {
        parts.push(`<div class="sec-h">TODO đang mở (${todos.length})</div>`);
        parts.push(
          todos
            .map(
              (td) => `
            <div class="todo-item-row">
              <input type="checkbox" data-srtodo-file="${esc(td.file_rel)}" data-srtodo-line="${td.line_no}" />
              <div class="todo-item-main">
                <div class="todo-item-text">${esc(td.text)}</div>
                <div class="todo-item-meta"><span>${esc(td.file_rel)}:${td.line_no}</span></div>
              </div>
            </div>`
            )
            .join("")
        );
      }
      parts.push(`<div class="sec-h">Tệp ghi chú trong ${esc(d.name)} (${files.length})</div>`);
      parts.push(
        files.length
          ? files
              .map(
                (f) => `
              <div class="note-file-card">
                <div class="note-file-head"><span class="note-file-name">${esc(f.rel_path)}</span><span class="badge">${esc(f.kind.toUpperCase())}</span></div>
                ${f.excerpt ? `<div class="note-file-excerpt">${esc(f.excerpt)}</div>` : ""}
              </div>`
              )
              .join("")
          : `<div class="preview-empty">Chưa có file ghi chú trong sub-repo này.</div>`
      );
      body.innerHTML = parts.join("");
      $("btnSrAppendNote")?.addEventListener("click", async () => {
        const text = ($("srQuickNoteInput")?.value || "").trim();
        if (!text) return showToast("Nhập nội dung ghi chú");
        try {
          await api("/api/notes/append", {
            method: "POST",
            body: JSON.stringify({ path: d.abs_path, file: "NOTES.md", text, as_todo: !!$("srQuickNoteTodo")?.checked, git_exclude: true }),
          });
          showToast(`Đã ghi vào ${d.name}/NOTES.md`);
          openSubRepoDrawer(d.abs_path, d.mega_path || "", "notes");
        } catch (err) {
          showToast(`Lỗi: ${err.message}`);
        }
      });
      body.querySelectorAll("[data-srtodo-file]").forEach((cb) => {
        cb.addEventListener("change", async () => {
          try {
            await api("/api/notes/toggle-todo", {
              method: "POST",
              body: JSON.stringify({ path: d.abs_path, file: cb.getAttribute("data-srtodo-file"), line_no: Number(cb.getAttribute("data-srtodo-line")) }),
            });
            openSubRepoDrawer(d.abs_path, d.mega_path || "", "notes");
          } catch (err) {
            showToast(`Lỗi: ${err.message}`);
          }
        });
      });
      return;
    }

    // Tab: files & README
    const fp = [];
    if (d.readme_markdown) {
      fp.push(`<div class="sec-h">README.md</div>`);
      fp.push(`<div class="md" style="margin-bottom:10px">${renderSimpleMarkdown(d.readme_markdown)}</div>`);
    }
    fp.push(`<div class="sec-h">Tệp tầng gốc (${(d.top_entries || []).length})</div>`);
    fp.push(
      (d.top_entries || [])
        .map((e) => `<div class="res-row"><span class="res-path">${e.is_dir ? "[DIR]" : "[FILE]"} ${esc(e.name)}</span><span class="res-size">${e.is_dir ? "" : fmtBytes(e.size_bytes)}</span></div>`)
        .join("") || `<div class="preview-empty">Thư mục trống.</div>`
    );
    body.innerHTML = fp.join("");
  }

  $("srDrawerClose")?.addEventListener("click", closeSubRepoDrawer);
  $("subrepoDrawerBackdrop")?.addEventListener("click", (e) => { if (e.target === $("subrepoDrawerBackdrop")) closeSubRepoDrawer(); });
  $("srDrawerCopyPath")?.addEventListener("click", () => {
    if (!activeSubRepoDetail) return;
    navigator.clipboard?.writeText(activeSubRepoDetail.abs_path);
    showToast("Đã sao chép đường dẫn repo");
  });
  $("srDrawerTabs")?.querySelectorAll(".tab").forEach((t) => {
    t.addEventListener("click", () => {
      activeSubRepoTab = t.getAttribute("data-srtab");
      renderSubRepoDrawer();
    });
  });

  $("btnRefreshAgents")?.addEventListener("click", loadActiveAgents);
  $("btnPostBusMsg")?.addEventListener("click", () => openBusPostModal("all"));
  $("btnAddHubDecision")?.addEventListener("click", openHubDecisionModal);

  $("btnFilterBlocked")?.addEventListener("click", () => jumpToExplorerFilter({ view: "blocked" }));
  $("btnVpsTelemetry")?.addEventListener("click", runVpsTelemetry);
  $("btnFilterNotes")?.addEventListener("click", () => jumpToExplorerFilter({ view: "notes" }));
  $("btnNewSuite")?.addEventListener("click", () => openAddMembersToSuiteModal(""));

  // Silent live file-watcher sync: polls lightweight /api/revision every 3s
  function startRevisionWatcher() {
    clearInterval(revPollTimer);
    revPollTimer = setInterval(async () => {
      if (document.hidden) return;
      try {
        const rev = await api("/api/revision");
        if (rev.revision && lastRevision && rev.revision !== lastRevision) {
          lastRevision = rev.revision;
          const data = await api("/api/projects");
          applyPayload(data);
          if (rev.last_sync_hint && rev.last_sync_hint.startsWith("Tự đồng bộ")) {
            showToast(rev.last_sync_hint);
          }
        }
      } catch {}
    }, 3000);
  }

  (async () => {
    try {
      const data = await api("/api/projects");
      applyPayload(data);
      loadRunningServers();
      loadActiveAgents();
      startRevisionWatcher();
    } catch (err) {
      $("dashSubtitle").textContent = `Lỗi tải dữ liệu: ${err.message}`;
    }
  })();
})();
