<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import Play from "@lucide/svelte/icons/play";
  import Pause from "@lucide/svelte/icons/pause";
  import Square from "@lucide/svelte/icons/square";
  import FastForward from "@lucide/svelte/icons/fast-forward";
  import Settings from "@lucide/svelte/icons/settings";
  import Plug from "@lucide/svelte/icons/plug";
  import Sun from "@lucide/svelte/icons/sun";
  import Moon from "@lucide/svelte/icons/moon";
  import Film from "@lucide/svelte/icons/film";
  import Package from "@lucide/svelte/icons/package";
  import Cog from "@lucide/svelte/icons/cog";
  import Music from "@lucide/svelte/icons/music";
  import FileText from "@lucide/svelte/icons/file-text";
  import ImageIcon from "@lucide/svelte/icons/image";
  import FolderIcon from "@lucide/svelte/icons/folder";
  import FolderOpen from "@lucide/svelte/icons/folder-open";
  import Trash2 from "@lucide/svelte/icons/trash-2";
  import X from "@lucide/svelte/icons/x";
  import List from "@lucide/svelte/icons/list";
  import File from "@lucide/svelte/icons/file";

  type Item = {
    id: number;
    name: string;
    downloaded: number;
    total: number | null;
    speed: number;
    status: string;
  };

  type Category = "all" | "video" | "compressed" | "programs" | "music" | "documents" | "other";
  type StatusFilter = "all" | "unfinished" | "completed";

  type Settings = {
    download_dir: string | null;
    max_active: number;
    connections: number;
    speed_limit_kbps: number;
    max_height: number;
    start_with_windows: boolean;
    schedule_at: number | null;
  };

  type PairRequest = {
    id: string;
    origin: string;
    name: string;
    expires_at: number;
  };

  let url = $state("");
  let error = $state("");
  let category = $state<Category>("all");
  let statusFilter = $state<StatusFilter>("all");
  let selectedId = $state<number | null>(null);
  let confirmId = $state<number | null>(null);
  let busy = $state(false);
  let darkTheme = $state(true);

  let scheduleAt = $state("");
  let showSettings = $state(false);
  let cfg = $state<Settings | null>(null);
  let saved = $state(false);

  let items = $state<Record<number, Item>>({});
  const deleted = new Set<number>();

  let pairRequests = $state<PairRequest[]>([]);
  let showPair = $state(false);
  let pairMessage = $state("");

  const all = $derived(Object.values(items).sort((a, b) => b.id - a.id));
  const active = $derived(all.filter((i) => i.status === "downloading"));
  const totalSpeed = $derived(active.reduce((s, i) => s + i.speed, 0));

  const unfinishedCount = $derived(all.filter((i) => i.status !== "done").length);
  const completedCount = $derived(all.filter((i) => i.status === "done").length);

  const selectedItem = $derived(
    selectedId !== null ? items[selectedId] ?? null : null
  );

  const list = $derived(
    all.filter((i) => {
      const matchesStatus =
        statusFilter === "all" ||
        (statusFilter === "completed" && i.status === "done") ||
        (statusFilter === "unfinished" && i.status !== "done");
      const matchesCategory = category === "all" || getCategory(i.name) === category;
      return matchesStatus && matchesCategory;
    })
  );

  function extOf(name: string): string {
    return name.split(".").pop()?.toLowerCase() ?? "";
  }

  function getCategory(name: string): Exclude<Category, "all"> {
    const e = extOf(name);
    if (["mp4", "mkv", "webm", "avi", "mov", "m4v", "wmv", "flv"].includes(e)) return "video";
    if (["zip", "rar", "7z", "tar", "gz", "iso", "bz2", "xz"].includes(e)) return "compressed";
    if (["exe", "msi", "apk", "dmg", "pkg", "deb", "appimage"].includes(e)) return "programs";
    if (["mp3", "m4a", "flac", "wav", "aac", "ogg", "wma"].includes(e)) return "music";
    if (["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "csv"].includes(e)) return "documents";
    return "other";
  }

  function iconFor(name: string) {
    const cat = getCategory(name);
    if (cat === "video") return Film;
    if (cat === "compressed") return Package;
    if (cat === "programs") return Cog;
    if (cat === "music") return Music;
    if (cat === "documents") return FileText;
    const e = extOf(name);
    if (["jpg", "jpeg", "png", "gif", "webp", "svg"].includes(e)) return ImageIcon;
    return FolderIcon;
  }

  function size(n: number): string {
    if (n >= 1e9) return (n / 1e9).toFixed(2) + " GB";
    if (n >= 1e6) return (n / 1e6).toFixed(1) + " MB";
    if (n >= 1e3) return (n / 1e3).toFixed(0) + " KB";
    return `${n} B`;
  }

  function duration(s: number): string {
    if (s >= 3600) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
    if (s >= 60) return `${Math.floor(s / 60)}m ${s % 60}s`;
    return `${s}s`;
  }

  const pct = (i: Item) => (i.total ? Math.min(100, (i.downloaded / i.total) * 100) : null);
  const eta = (i: Item) =>
    i.total && i.speed > 0 ? Math.round((i.total - i.downloaded) / i.speed) : null;
  const kind = (s: string) => (s.startsWith("error") ? "error" : s);
  const label = (s: string) =>
    s === "done" ? "Completed" : s.startsWith("error") ? "Error" : s;

  function threadProgress(item: Item, threadIdx: number): number {
    const conns = Math.max(1, cfg?.connections ?? 8);
    const overall = pct(item) ?? (item.status === "done" ? 100 : 0);
    const slice = 100 / conns;
    const start = threadIdx * slice;
    const end = (threadIdx + 1) * slice;
    if (overall >= end) return 100;
    if (overall <= start) return 0;
    return ((overall - start) / slice) * 100;
  }

  onMount(() => {
    const refreshPairRequests = () =>
      invoke<PairRequest[]>("list_pairing_requests")
        .then((r) => (pairRequests = r))
        .catch((e) => (pairMessage = String(e)));

    refreshPairRequests();
    const pairingTimer = setInterval(refreshPairRequests, 5000);

    const unlistenPairing = listen<PairRequest>("extension-pairing-request", (e) => {
      pairRequests = [...pairRequests.filter((r) => r.id !== e.payload.id), e.payload];
      pairMessage = "";
      showPair = true;
    });

    invoke<Settings>("get_settings").then((s) => {
      cfg = s;
      if (s.schedule_at) {
        const date = new Date(s.schedule_at);
        scheduleAt = new Date(date.getTime() - date.getTimezoneOffset() * 60_000)
          .toISOString()
          .slice(0, 16);
      }
    });

    invoke<Item[]>("list_downloads").then((existing) => {
      for (const i of existing) {
        if (!items[i.id] && !deleted.has(i.id)) items[i.id] = i;
      }
      if (selectedId === null && existing.length > 0) {
        selectedId = existing[0].id;
      }
    });

    const unlisten = listen<Item>("download-progress", (e) => {
      if (!deleted.has(e.payload.id)) {
        items[e.payload.id] = e.payload;
        if (selectedId === null) selectedId = e.payload.id;
      }
    });

    return () => {
      unlisten.then((fn) => fn());
      unlistenPairing.then((fn) => fn());
      clearInterval(pairingTimer);
    };
  });

  async function call(cmd: string, args: Record<string, unknown>) {
    try {
      await invoke(cmd, args);
      return true;
    } catch (e) {
      error = String(e);
      return false;
    }
  }

  async function add() {
    const link = url.trim();
    if (!link) return;
    error = "";
    let name = "download.bin";
    try {
      name = decodeURIComponent(new URL(link).pathname.split("/").pop() || "") || name;
    } catch {
      error = "That doesn't look like a valid link";
      return;
    }
    busy = true;
    if (await call("start_download", { url: link, filename: name })) {
      url = "";
    }
    busy = false;
  }

  async function browse() {
    const dir = await invoke<string | null>("choose_folder");
    if (dir && cfg) cfg.download_dir = dir;
  }

  async function saveSettings() {
    if (!cfg) return;
    cfg.max_active = Math.min(8, Math.max(1, Number(cfg.max_active) || 1));
    cfg.connections = Math.min(16, Math.max(1, Number(cfg.connections) || 1));
    cfg.speed_limit_kbps = Math.max(0, Number(cfg.speed_limit_kbps) || 0);
    cfg.schedule_at = scheduleAt ? new Date(scheduleAt).getTime() : null;
    if (await call("set_settings", { settings: cfg })) {
      saved = true;
      setTimeout(() => (saved = false), 1500);
    }
  }

  async function decidePair(id: string, approve: boolean) {
    try {
      await invoke("decide_pairing_request", { id, approve });
      pairRequests = pairRequests.filter((r) => r.id !== id);
      pairMessage = approve
        ? "Extension approved. It should connect shortly."
        : "Extension request denied.";
    } catch (e) {
      pairMessage = `Couldn't update approval: ${String(e)}`;
    }
  }

  async function remove(id: number, deleteFile: boolean) {
    deleted.add(id);
    delete items[id];
    if (selectedId === id) selectedId = null;
    confirmId = null;
    await call("delete_download", { id, deleteFile });
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape") {
      if (showPair) showPair = false;
      else if (showSettings) showSettings = false;
    }
  }}
/>

<div class="app-shell" class:light={!darkTheme}>
  <!-- Top Command Toolbar -->
  <header class="toolbar">
    <div class="tool-actions">
      <button
        class="tool-btn"
        onclick={() => document.getElementById("veloce-url-input")?.focus()}
        title="Focus URL input"
      >
        <Plus class="tool-icon icon-add" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Add URL</span>
      </button>

      <button
        class="tool-btn"
        onclick={() => selectedItem && call("resume_download", { id: selectedItem.id })}
        disabled={!selectedItem || (selectedItem.status !== "paused" && !selectedItem.status.startsWith("error"))}
      >
        <Play class="tool-icon icon-resume" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Resume</span>
      </button>

      <button
        class="tool-btn"
        onclick={() => selectedItem && call("pause_download", { id: selectedItem.id })}
        disabled={!selectedItem || (selectedItem.status !== "downloading" && selectedItem.status !== "queued")}
      >
        <Pause class="tool-icon icon-stop" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Stop</span>
      </button>

      <button class="tool-btn" onclick={() => call("pause_all", {})}>
        <Square class="tool-icon icon-stop-all" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Stop All</span>
      </button>

      <button class="tool-btn" onclick={() => call("resume_all", {})}>
        <FastForward class="tool-icon icon-resume-all" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Resume All</span>
      </button>

      <div class="divider"></div>

      <button class="tool-btn" onclick={() => (showSettings = true)}>
        <Settings class="tool-icon icon-options" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Options</span>
      </button>

      <button class="tool-btn" onclick={() => (showPair = true)}>
        <Plug class="tool-icon icon-extension" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Extension</span>
        {#if pairRequests.length > 0}
          <span class="pill-count">{pairRequests.length}</span>
        {/if}
      </button>
    </div>

    <div class="toolbar-right">
      <div class="live-telemetry">
        <span><strong>{active.length}</strong> active</span>
        <span>·</span>
        <span class="speed">{size(totalSpeed)}/s</span>
      </div>
      <button
        class="theme-toggle"
        onclick={() => (darkTheme = !darkTheme)}
        title="Toggle Dark / Light theme"
      >
        {#if darkTheme}
          <Sun size={16} />
        {:else}
          <Moon size={16} />
        {/if}
      </button>
    </div>
  </header>

  <!-- Quick URL Bar -->
  <form
    class="url-bar"
    onsubmit={(e) => {
      e.preventDefault();
      add();
    }}
  >
    <span class="url-prefix">URL</span>
    <input
      id="veloce-url-input"
      bind:value={url}
      placeholder="Paste a direct download link, installer, archive, or stream URL..."
    />
    <button class="btn-primary" type="submit" disabled={!url.trim() || busy}>
      {busy ? "Checking…" : "Start Download"}
    </button>
  </form>
  {#if error}
    <div class="error-banner">{error}</div>
  {/if}

  <!-- Two-Pane Split Workspace -->
  <div class="workspace">
    <!-- Left Categories & Status Tree -->
    <aside class="sidebar">
      <div class="side-section">
        <div class="side-title">Library</div>
        <button
          class="side-item"
          class:active={category === "all" && statusFilter === "all"}
          onclick={() => {
            category = "all";
            statusFilter = "all";
          }}
        >
          <span>All Downloads</span>
          <span class="count">{all.length}</span>
        </button>
        <button
          class="side-item"
          class:active={statusFilter === "unfinished"}
          onclick={() => (statusFilter = statusFilter === "unfinished" ? "all" : "unfinished")}
        >
          <span>Unfinished</span>
          <span class="count">{unfinishedCount}</span>
        </button>
        <button
          class="side-item"
          class:active={statusFilter === "completed"}
          onclick={() => (statusFilter = statusFilter === "completed" ? "all" : "completed")}
        >
          <span>Finished</span>
          <span class="count">{completedCount}</span>
        </button>
      </div>

      <div class="side-section">
        <div class="side-title">Categories</div>
        <button
          class="side-item"
          class:active={category === "compressed"}
          onclick={() => (category = "compressed")}
        >
          <span>Compressed</span>
        </button>
        <button
          class="side-item"
          class:active={category === "documents"}
          onclick={() => (category = "documents")}
        >
          <span>Documents</span>
        </button>
        <button
          class="side-item"
          class:active={category === "music"}
          onclick={() => (category = "music")}
        >
          <span>Music</span>
        </button>
        <button
          class="side-item"
          class:active={category === "programs"}
          onclick={() => (category = "programs")}
        >
          <span>Programs</span>
        </button>
        <button
          class="side-item"
          class:active={category === "video"}
          onclick={() => (category = "video")}
        >
          <span>Video</span>
        </button>
        <button
          class="side-item"
          class:active={category === "other"}
          onclick={() => (category = "other")}
        >
          <span>Other</span>
        </button>
      </div>

      {#if cfg}
        <div class="side-footer">
          <div>Threads: <strong>{cfg.connections}</strong> / file</div>
          <div>
            Limit: <strong>{cfg.speed_limit_kbps > 0 ? `${cfg.speed_limit_kbps} KB/s` : "∞"}</strong>
          </div>
        </div>
      {/if}
    </aside>

    <!-- Right Multi-Column Table + Thread Inspector -->
    <main class="content">
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th class="col-name">File Name</th>
              <th class="col-size">Size</th>
              <th class="col-status">Status</th>
              <th class="col-rate">Rate</th>
              <th class="col-eta">ETA</th>
              <th class="col-actions">Actions</th>
            </tr>
          </thead>
          <tbody>
            {#each list as item (item.id)}
              {@const progressPct = pct(item)}
              {@const FileIcon = iconFor(item.name)}
              <tr
                class:selected={selectedId === item.id}
                onclick={() => (selectedId = item.id)}
              >
                <td class="col-name">
                  <div class="file-cell">
                    <span class="file-icon"><FileIcon size={20} /></span>
                    <div class="file-info">
                      <div class="file-title" title={item.name}>{item.name}</div>
                      {#if item.status !== "done"}
                        <div class="mini-progress-row">
                          <div class="progress-track">
                            <div
                              class="progress-fill"
                              class:paused={item.status === "paused"}
                              class:error={item.status.startsWith("error")}
                              style="width: {progressPct ?? 35}%"
                            ></div>
                          </div>
                          <span class="pct-text">
                            {progressPct !== null ? `${progressPct.toFixed(1)}%` : size(item.downloaded)}
                          </span>
                        </div>
                      {/if}
                      {#if item.status.startsWith("error")}
                        <div class="inline-err">{item.status.slice(7)}</div>
                      {/if}
                    </div>
                  </div>
                </td>

                <td class="col-size mono">
                  {#if item.total}
                    {size(item.downloaded)} / {size(item.total)}
                  {:else}
                    {size(item.downloaded)}
                  {/if}
                </td>

                <td class="col-status">
                  <span class="badge {kind(item.status)}">{label(item.status)}</span>
                </td>

                <td class="col-rate mono">
                  {item.status === "downloading" ? `${size(item.speed)}/s` : "—"}
                </td>

                <td class="col-eta mono">
                  {item.status === "downloading" && eta(item) !== null
                    ? duration(eta(item)!)
                    : item.status === "done"
                      ? "Done"
                      : "—"}
                </td>

                <td class="col-actions" onclick={(e) => e.stopPropagation()}>
                  {#if confirmId === item.id}
                    <div class="confirm-group">
                      <button
                        class="btn-icon confirm-list"
                        title="List"
                        aria-label="Remove from list only"
                        onclick={() => remove(item.id, false)}
                      ><List size={16} /></button>
                      <button
                        class="btn-icon confirm-file"
                        title="File"
                        aria-label="Delete downloaded file"
                        onclick={() => remove(item.id, true)}
                      ><File size={16} /></button>
                      <button
                        class="btn-icon"
                        title="Cancel"
                        aria-label="Cancel delete"
                        onclick={() => (confirmId = null)}
                      ><X size={16} /></button>
                    </div>
                  {:else}
                    <div class="action-group">
                      {#if item.status === "downloading" || item.status === "queued"}
                        <button class="btn-sm" onclick={() => call("pause_download", { id: item.id })}>
                          Pause
                        </button>
                      {:else if item.status === "paused" || item.status.startsWith("error")}
                        <button class="btn-sm" onclick={() => call("resume_download", { id: item.id })}>
                          Resume
                        </button>
                      {:else if item.status === "done"}
                        <button class="btn-sm primary" onclick={() => call("open_download", { id: item.id })}>
                          Open
                        </button>
                      {/if}
                      <button
                        class="btn-icon"
                        title="Show in folder"
                        aria-label="Show in folder"
                        onclick={() => call("reveal_download", { id: item.id })}
                      >
                        <FolderOpen size={16} />
                      </button>
                      <button
                        class="btn-icon delete-action"
                        title="Delete download"
                        aria-label="Delete download"
                        onclick={() => (confirmId = item.id)}
                      >
                        <Trash2 size={16} />
                      </button>
                    </div>
                  {/if}
                </td>
              </tr>
            {:else}
              <tr>
                <td colspan="6" class="empty-cell">
                  No downloads match the current view. Paste a URL above to begin.
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <!-- Multi-Thread Connection Inspector -->
      {#if selectedItem}
        {@const threadCount = Math.max(1, cfg?.connections ?? 8)}
        <section class="inspector">
          <div class="inspector-head">
            <span>
              Connection Segments — <strong>{selectedItem.name}</strong>
            </span>
            <span class="mono">
              {selectedItem.status === "done"
                ? `${threadCount} segments complete`
                : `${threadCount} active segments · ${size(selectedItem.downloaded)} transferred`}
            </span>
          </div>
          <div class="segments-grid">
            {#each Array.from({ length: threadCount }, (_, idx) => idx) as segIdx}
              {@const segPct = threadProgress(selectedItem, segIdx)}
              <div class="segment-box">
                <div class="segment-top">
                  <span>#{segIdx + 1}</span>
                  <span class="mono">{Math.round(segPct)}%</span>
                </div>
                <div class="segment-bar">
                  <div class="segment-fill" style="width: {segPct}%"></div>
                </div>
              </div>
            {/each}
          </div>
        </section>
      {/if}
    </main>
  </div>

  <!-- Settings Modal -->
  {#if showSettings && cfg}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Close Veloce Options dialog"
        onclick={() => (showSettings = false)}
      ></button>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="settings-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="settings-title">Veloce Options</h2>
          <button class="btn-icon" onclick={() => (showSettings = false)}>✕</button>
        </div>

        <div class="modal-body settings-grid">
          <label class="full-span">
            Download folder
            <div class="row2">
              <input bind:value={cfg.download_dir} placeholder="Default (your Downloads folder)" />
              <button onclick={browse}>Browse…</button>
              <button onclick={() => cfg && (cfg.download_dir = null)}>Default</button>
            </div>
          </label>

          <label>
            Simultaneous downloads (1–8)
            <input type="number" min="1" max="8" bind:value={cfg.max_active} />
          </label>

          <label>
            Connections per file (1–16)
            <input type="number" min="1" max="16" bind:value={cfg.connections} />
          </label>

          <label>
            Speed limit in KB/s (0 = unlimited)
            <input type="number" min="0" bind:value={cfg.speed_limit_kbps} />
          </label>

          <label>
            Maximum video quality (streams & video sites)
            <select bind:value={cfg.max_height}>
              <option value={2160}>4K (2160p)</option>
              <option value={1440}>1440p</option>
              <option value={1080}>1080p</option>
              <option value={720}>720p</option>
              <option value={480}>480p</option>
              <option value={360}>360p</option>
            </select>
          </label>

          <label class="full-span">
            Hold queued downloads until
            <div class="row2">
              <input type="datetime-local" bind:value={scheduleAt} />
              <button onclick={() => (scheduleAt = "")}>Clear</button>
            </div>
          </label>

          <label class="check-setting full-span">
            <input type="checkbox" bind:checked={cfg.start_with_windows} />
            <span>Start Veloce with Windows (keep it in the system tray)</span>
          </label>
        </div>

        <div class="modal-footer">
          <button onclick={() => (showSettings = false)}>Close</button>
          <button class="btn-primary" onclick={saveSettings}>
            {saved ? "Saved ✓" : "Save Options"}
          </button>
        </div>
      </div>
    </div>
  {/if}

  <!-- Browser Extension Pairing Modal -->
  {#if showPair}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Close Browser Extension Pairing dialog"
        onclick={() => (showPair = false)}
      ></button>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="pairing-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="pairing-title">Browser Extension Pairing</h2>
          <button class="btn-icon" onclick={() => (showPair = false)}>✕</button>
        </div>

        <div class="modal-body">
          <p class="muted">
            Approve a browser extension to connect with Veloce. Only approve extensions you installed yourself.
          </p>
          {#if !pairRequests.length}
            <p class="muted">No extension is waiting for approval.</p>
          {/if}
          {#if pairMessage}
            <p class="status-note" role="status">{pairMessage}</p>
          {/if}
          {#each pairRequests as request (request.id)}
            <div class="pair-card">
              <div><strong>{request.name}</strong></div>
              <code>{request.origin}</code>
              <div class="row2">
                <button class="btn-primary" onclick={() => decidePair(request.id, true)}>Allow</button>
                <button onclick={() => decidePair(request.id, false)}>Deny</button>
              </div>
            </div>
          {/each}
        </div>

        <div class="modal-footer">
          <button onclick={() => (showPair = false)}>Done</button>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  :global(body) {
    margin: 0;
    padding: 0;
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
    overflow: hidden;
  }

  .app-shell {
    --bg: #0f1217;
    --panel: #161b22;
    --panel-2: #1c222b;
    --border: #2a323e;
    --text: #e6edf3;
    --muted: #8b949e;
    --accent: #3b82f6;
    --accent-hover: #2563eb;
    --accent-soft: rgba(59, 130, 246, 0.16);
    --ok: #22c55e;
    --warn: #eab308;
    --err: #ef4444;

    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg);
    color: var(--text);
  }

  .app-shell.light {
    --bg: #eef2f6;
    --panel: #ffffff;
    --panel-2: #f8fafc;
    --border: #cbd5e1;
    --text: #0f172a;
    --muted: #475569;
    --accent: #2563eb;
    --accent-hover: #1d4ed8;
    --accent-soft: rgba(37, 99, 235, 0.12);
  }

  /* Toolbar */
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 14px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }

  .tool-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .tool-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text);
    font-size: 0.8rem;
    font-weight: 500;
    cursor: pointer;
  }

  .tool-btn:hover:not(:disabled) {
    background: var(--panel-2);
    border-color: var(--border);
  }

  .tool-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .tool-icon {
    flex: none;
  }

  .icon-add { color: #38bdf8; }
  .icon-resume { color: #22c55e; }
  .icon-stop { color: #f59e0b; }
  .icon-stop-all { color: #ef4444; }
  .icon-resume-all { color: #14b8a6; }
  .icon-options { color: #a78bfa; }
  .icon-extension { color: #06b6d4; }

  .divider {
    width: 1px;
    height: 22px;
    background: var(--border);
    margin: 0 4px;
  }

  .pill-count {
    background: var(--err);
    color: #fff;
    font-size: 0.7rem;
    font-weight: 700;
    padding: 1px 6px;
    border-radius: 999px;
  }

  .toolbar-right {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .live-telemetry {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 0.8rem;
    color: var(--muted);
    background: var(--panel-2);
    border: 1px solid var(--border);
    padding: 5px 10px;
    border-radius: 7px;
  }

  .live-telemetry .speed {
    color: var(--ok);
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }

  .theme-toggle {
    display: inline-flex;
    align-items: center;
    background: var(--panel-2);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 5px 8px;
    cursor: pointer;
    font-size: 0.85rem;
  }

  /* Quick URL Bar */
  .url-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    background: var(--panel-2);
    border-bottom: 1px solid var(--border);
  }

  .url-prefix {
    font-size: 0.72rem;
    font-weight: 700;
    color: var(--muted);
    background: var(--panel);
    border: 1px solid var(--border);
    padding: 6px 8px;
    border-radius: 6px;
  }

  .url-bar input {
    flex: 1;
    padding: 7px 11px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--panel);
    color: var(--text);
    font-size: 0.85rem;
  }

  .url-bar input:focus {
    outline: none;
    border-color: var(--accent);
  }

  .error-banner {
    padding: 6px 14px;
    background: rgba(239, 68, 68, 0.14);
    color: var(--err);
    font-size: 0.8rem;
    border-bottom: 1px solid rgba(239, 68, 68, 0.3);
  }

  /* Two-Pane Workspace */
  .workspace {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .sidebar {
    width: 129px;
    flex: 0 0 129px;
    background: var(--panel);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 10px 8px;
    overflow-y: auto;
  }

  .side-section {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-bottom: 14px;
  }

  .side-title {
    font-size: 0.68rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    padding: 4px 6px;
  }

  .side-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 5px;
    padding: 6px;
    border-radius: 6px;
    border: none;
    background: transparent;
    color: var(--text);
    font-size: 0.8rem;
    cursor: pointer;
    text-align: left;
  }

  .side-item > span:first-child {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .side-item:hover {
    background: var(--panel-2);
  }

  .side-item.active {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }

  .count {
    font-size: 0.72rem;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .side-footer {
    border-top: 1px solid var(--border);
    padding: 8px 10px 2px;
    font-size: 0.72rem;
    color: var(--muted);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  /* Table & Inspector */
  .content {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    background: var(--bg);
  }

  .table-wrap {
    flex: 1;
    min-width: 0;
    overflow-x: hidden;
    overflow-y: auto;
  }

  table {
    width: 100%;
    min-width: 0;
    table-layout: fixed;
    border-collapse: collapse;
    font-size: 0.8rem;
  }

  th:nth-child(1), td:nth-child(1) { width: 31%; }
  th:nth-child(2), td:nth-child(2) { width: 17%; }
  th:nth-child(3), td:nth-child(3) { width: 14%; }
  th:nth-child(4), td:nth-child(4) { width: 12%; }
  th:nth-child(5), td:nth-child(5) { width: 9%; }
  th:nth-child(6), td:nth-child(6) { width: 17%; }

  thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--panel-2);
    color: var(--muted);
    font-size: 0.72rem;
    font-weight: 600;
    text-align: left;
    padding: 7px 6px;
    border-bottom: 1px solid var(--border);
  }

  tbody tr {
    border-bottom: 1px solid var(--border);
    cursor: pointer;
  }

  tbody tr:hover {
    background: var(--panel-2);
  }

  tbody tr.selected {
    background: var(--accent-soft);
  }

  td {
    padding: 8px 6px;
    vertical-align: middle;
  }

  .mono {
    font-variant-numeric: tabular-nums;
    color: var(--muted);
    white-space: nowrap;
  }

  .file-cell {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
  }

  .file-icon {
    display: inline-flex;
    align-items: center;
    color: var(--accent);
    flex-shrink: 0;
  }

  .file-info {
    min-width: 0;
    flex: 1;
  }

  .file-title {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mini-progress-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
  }

  .progress-track {
    flex: 1;
    height: 5px;
    border-radius: 999px;
    background: var(--border);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    background: linear-gradient(90deg, var(--accent), #06b6d4);
    transition: width 0.2s ease;
  }

  .progress-fill.paused {
    background: var(--warn);
  }

  .progress-fill.error {
    background: var(--err);
  }

  .pct-text {
    font-size: 0.7rem;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .inline-err {
    color: var(--err);
    font-size: 0.72rem;
    margin-top: 2px;
  }

  .badge {
    display: inline-block;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 0.7rem;
    font-weight: 600;
    text-transform: capitalize;
    background: var(--panel-2);
    color: var(--muted);
    border: 1px solid var(--border);
  }

  .badge.downloading {
    background: rgba(59, 130, 246, 0.16);
    color: var(--accent);
    border-color: transparent;
  }

  .badge.done {
    background: rgba(34, 197, 94, 0.16);
    color: var(--ok);
    border-color: transparent;
  }

  .badge.paused {
    background: rgba(234, 179, 8, 0.16);
    color: var(--warn);
    border-color: transparent;
  }

  .badge.error {
    background: rgba(239, 68, 68, 0.16);
    color: var(--err);
    border-color: transparent;
  }

  .action-group,
  .confirm-group {
    display: flex;
    align-items: center;
    gap: 2px;
    justify-content: flex-end;
    white-space: nowrap;
  }

  .empty-cell {
    text-align: center;
    padding: 36px 16px;
    color: var(--muted);
  }

  /* Inspector */
  .inspector {
    background: var(--panel);
    border-top: 1px solid var(--border);
    padding: 10px 14px;
  }

  .inspector-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    font-size: 0.76rem;
    margin-bottom: 8px;
  }

  .segments-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(84px, 1fr));
    gap: 6px;
  }

  .segment-box {
    background: var(--panel-2);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 5px 7px;
  }

  .segment-top {
    display: flex;
    justify-content: space-between;
    font-size: 0.68rem;
    color: var(--muted);
    margin-bottom: 4px;
  }

  .segment-bar {
    height: 4px;
    background: var(--border);
    border-radius: 999px;
    overflow: hidden;
  }

  .segment-fill {
    height: 100%;
    background: var(--ok);
    transition: width 0.2s ease;
  }

  /* Buttons */
  button {
    font-family: inherit;
  }

  .btn-primary {
    padding: 7px 14px;
    border-radius: 7px;
    border: 1px solid var(--accent);
    background: var(--accent);
    color: #fff;
    font-size: 0.8rem;
    font-weight: 600;
    cursor: pointer;
  }

  .btn-primary:hover:not(:disabled) {
    background: var(--accent-hover);
  }

  .btn-primary:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .btn-sm {
    padding: 4px 8px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--panel);
    color: var(--text);
    font-size: 0.72rem;
    cursor: pointer;
  }

  .btn-sm:hover {
    border-color: var(--accent);
  }

  .btn-sm.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
  }

  .btn-icon {
    display: inline-flex;
    align-items: center;
    padding: 4px 6px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text);
    cursor: pointer;
    font-size: 0.8rem;
  }

  .btn-icon:hover {
    background: var(--panel);
    border-color: var(--border);
  }

  .btn-icon.delete-action,
  .btn-icon.confirm-file { color: var(--err); }
  .btn-icon.confirm-list { color: var(--accent); }

  /* Modals */
  .modal-layer {
    position: fixed;
    inset: 0;
    display: grid;
    place-items: center;
    z-index: 50;
    padding: 16px;
  }

  .modal-backdrop {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: rgba(0, 0, 0, 0.6);
    cursor: default;
  }

  .modal-backdrop:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -4px;
  }

  .modal {
    position: relative;
    z-index: 1;
    width: 100%;
    max-width: 540px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 12px;
    overflow: hidden;
    box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
  }

  .modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 12px 16px;
    border-bottom: 1px solid var(--border);
  }

  .modal-header h2 {
    margin: 0;
    font-size: 1rem;
  }

  .modal-body {
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-height: 70vh;
    overflow-y: auto;
  }

  .settings-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }

  .full-span {
    grid-column: 1 / -1;
  }

  .modal-body label {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 0.78rem;
    color: var(--muted);
  }

  .modal-body input,
  .modal-body select {
    padding: 7px 10px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--panel-2);
    color: var(--text);
    font-size: 0.82rem;
  }

  .modal-body label.check-setting {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--text);
  }

  .row2 {
    display: flex;
    gap: 6px;
  }

  .row2 input {
    flex: 1;
  }

  .modal-body button {
    padding: 7px 11px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--panel-2);
    color: var(--text);
    font-size: 0.8rem;
    cursor: pointer;
  }

  .modal-footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 16px;
    border-top: 1px solid var(--border);
    background: var(--panel-2);
  }

  .modal-footer button {
    padding: 7px 14px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--panel);
    color: var(--text);
    font-size: 0.8rem;
    cursor: pointer;
  }

  .pair-card {
    padding: 10px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--panel-2);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  code {
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--panel);
    border: 1px solid var(--border);
    font-size: 0.78rem;
    word-break: break-all;
  }

  .muted {
    margin: 0;
    font-size: 0.82rem;
    color: var(--muted);
  }

  .status-note {
    margin: 0;
    font-size: 0.82rem;
    color: var(--ok);
  }
</style>
