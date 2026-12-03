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
  import { check, type Update } from "@tauri-apps/plugin-updater";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    isPermissionGranted,
    onAction,
    requestPermission,
    sendNotification
  } from "@tauri-apps/plugin-notification";

  const UPDATE_NOTIFICATION_ID = 734201;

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
  let bulkClearing = $state(false);
  let busy = $state(false);
  let darkTheme = $state(true);

  let scheduleAt = $state("");
  let showSettings = $state(false);
  let cfg = $state<Settings | null>(null);
  let saved = $state(false);
  let updateBusy = $state(false);
  let updateAvailable = $state(false);
  let updateVersion = $state("");
  let updateMessage = $state("");
  let showUpdatePrompt = $state(false);
  let pendingUpdate = $state.raw<Update | null>(null);
  let updateCheckInFlight: Promise<Update | null> | null = null;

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

    const unlistenUpdateNotification = onAction(async (event) => {
      if (event.actionId !== "tap" || event.notification?.id !== UPDATE_NOTIFICATION_ID) return;
      const appWindow = getCurrentWindow();
      await appWindow.show();
      await appWindow.setFocus();
      if (!pendingUpdate) await checkForUpdates();
      if (pendingUpdate) showUpdatePrompt = true;
    });

    void checkForUpdates(true);
    const updateTimer = setInterval(() => void checkForUpdates(true), 24 * 60 * 60 * 1000);

    return () => {
      unlisten.then((fn) => fn());
      unlistenPairing.then((fn) => fn());
      unlistenUpdateNotification.then((listener) => listener.unregister());
      clearInterval(pairingTimer);
      clearInterval(updateTimer);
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

  async function announceUpdateAvailable() {
    const alreadyAnnounced = localStorage.getItem("veloce-update-notified-version") === updateVersion;
    if (alreadyAnnounced) return;

    localStorage.setItem("veloce-update-notified-version", updateVersion);
    let notificationSent = false;
    try {
      let permissionGranted = await isPermissionGranted();
      if (!permissionGranted) permissionGranted = (await requestPermission()) === "granted";
      if (permissionGranted) {
        sendNotification({
          id: UPDATE_NOTIFICATION_ID,
          title: "Veloce update available",
          body: `Version ${updateVersion} is ready. Click to review the update.`
        });
        notificationSent = true;
      }
    } catch {
      // The in-app update prompt remains available if system notifications are unavailable.
    }

    if (!notificationSent) showUpdatePrompt = true;
  }

  async function checkForUpdates(announce = false) {
    updateBusy = true;
    updateMessage = "Checking for updates…";
    try {
      const request = updateCheckInFlight ?? (updateCheckInFlight = check());
      pendingUpdate = await request;
      if (pendingUpdate) {
        updateVersion = pendingUpdate.version;
        updateAvailable = true;
        updateMessage = `Version ${updateVersion} is ready to install.`;
        if (announce) await announceUpdateAvailable();
      } else {
        updateAvailable = false;
        updateMessage = "Veloce is up to date.";
      }
    } catch (e) {
      updateMessage = `Update check failed: ${String(e)}`;
    } finally {
      updateCheckInFlight = null;
      updateBusy = false;
    }
  }

  function deferUpdate() {
    showUpdatePrompt = false;
  }

  async function installUpdate() {
    if (!pendingUpdate) return;
    updateBusy = true;
    updateMessage = `Downloading Veloce ${updateVersion}…`;
    try {
      await pendingUpdate.downloadAndInstall();
      await relaunch();
    } catch (e) {
      updateMessage = `Update installation failed: ${String(e)}`;
      updateBusy = false;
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

  async function clearEntries(entries: Item[]) {
    if (bulkClearing || entries.length === 0) return;
    bulkClearing = true;
    try {
      await Promise.all(entries.map((item) => remove(item.id, false)));
    } finally {
      bulkClearing = false;
    }
  }

  function clearCompleted() {
    return clearEntries(all.filter((item) => item.status === "done"));
  }

  function clearAll() {
    return clearEntries([...all]);
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape") {
      if (showUpdatePrompt) deferUpdate();
      else if (showPair) showPair = false;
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

      <button
        class="tool-btn"
        onclick={clearCompleted}
        disabled={bulkClearing || !all.some((item) => item.status === "done")}
        title="Remove completed downloads from the list without deleting files"
      >
        <List class="tool-icon icon-clear" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Clear Completed</span>
      </button>

      <button
        class="tool-btn"
        onclick={clearAll}
        disabled={bulkClearing || all.length === 0}
        title="Remove all downloads from the list without deleting files"
      >
        <Trash2 class="tool-icon icon-clear" size={16} strokeWidth={2.2} aria-hidden="true" />
        <span>Clear All</span>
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
                  {#if item.status === "done"}
                    {size(item.downloaded)}
                  {:else if item.total}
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

      <!-- Full filename preview for the selected download -->
      {#if selectedItem}
        <section class="file-preview" aria-live="polite">
          <span class="preview-label">Selected file</span>
          <span class="preview-name" title={selectedItem.name}>{selectedItem.name}</span>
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

          <div class="full-span">
            <strong>Software updates</strong>
            <div class="row2">
              <button onclick={() => checkForUpdates()} disabled={updateBusy}>
                {updateBusy ? "Checking…" : "Check for updates"}
              </button>
              {#if updateAvailable}
                <button class="btn-primary" onclick={installUpdate} disabled={updateBusy}>
                  Install {updateVersion}
                </button>
              {/if}
            </div>
            {#if updateMessage}
              <p role="status">{updateMessage}</p>
            {/if}
          </div>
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

  {#if showUpdatePrompt && pendingUpdate}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Dismiss update prompt"
        onclick={deferUpdate}
      ></button>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="update-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="update-title">Veloce update available</h2>
          <button class="btn-icon" onclick={deferUpdate}>✕</button>
        </div>
        <div class="modal-body">
          <p>Version {updateVersion} is ready. Would you like to update now?</p>
          {#if pendingUpdate.body}
            <p class="muted">{pendingUpdate.body}</p>
          {/if}
          {#if updateMessage}
            <p role="status">{updateMessage}</p>
          {/if}
        </div>
        <div class="modal-footer">
          <button onclick={deferUpdate} disabled={updateBusy}>Later</button>
          <button class="btn-primary" onclick={installUpdate} disabled={updateBusy}>
            {updateBusy ? "Installing…" : "Update now"}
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
    --bg-app: #141619;
    --bg-titlebar: #101215;
    --bg-surface: #191c20;
    --bg-elevated: #20242a;
    --bg-row-hover: #1e2228;
    --bg-row-selected: #222730;
    --border-subtle: #262a32;
    --border-control: #303641;
    --text-primary: #e2e8f0;
    --text-secondary: #94a0b2;
    --text-muted: #5f6978;
    --accent-primary: #4a80bc;
    --accent-primary-hover: #5a90cc;
    --accent-primary-tint: rgba(74, 128, 188, 0.14);
    --accent-primary-border: rgba(90, 144, 204, 0.35);
    --status-complete: #63b385;
    --status-complete-bg: rgba(99, 179, 133, 0.1);
    --status-paused: #cfa044;
    --status-paused-bg: rgba(207, 160, 68, 0.12);
    --status-active: #639ad4;
    --status-active-bg: rgba(99, 154, 212, 0.12);
    --progress-track: #272c35;
    --btn-row-bg: #222730;
    --btn-row-text: #cbd5e1;
    --btn-row-border: #323946;
    --btn-row-hover-bg: #2a3342;
    --btn-row-hover-text: #8ab4e8;
    --btn-row-hover-border: #435570;
    --danger-muted: #646e7d;
    --danger-hover: #e06c6c;
    --danger-hover-bg: rgba(224, 108, 108, 0.12);

    --bg: var(--bg-app);
    --panel: var(--bg-surface);
    --panel-2: var(--bg-elevated);
    --border: var(--border-subtle);
    --text: var(--text-primary);
    --muted: var(--text-muted);
    --accent: var(--accent-primary);
    --accent-hover: var(--accent-primary-hover);
    --accent-soft: var(--accent-primary-tint);
    --ok: var(--status-complete);
    --warn: var(--status-paused);
    --err: var(--danger-hover);

    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg);
    color: var(--text);
  }

  .app-shell.light {
    --bg-app: #f6f7f9;
    --bg-titlebar: #eff1f5;
    --bg-surface: #ffffff;
    --bg-elevated: #f1f3f5;
    --bg-row-hover: #f8fafc;
    --bg-row-selected: #eef2f7;
    --border-subtle: #e5e7eb;
    --border-control: #d8dce3;
    --text-primary: #1a202c;
    --text-secondary: #4a5568;
    --text-muted: #8792a2;
    --accent-primary: #2b6cb0;
    --accent-primary-hover: #2c5282;
    --accent-primary-tint: rgba(43, 108, 176, 0.09);
    --accent-primary-border: rgba(43, 108, 176, 0.28);
    --status-complete: #2f855a;
    --status-complete-bg: rgba(47, 133, 90, 0.08);
    --status-paused: #b7791f;
    --status-paused-bg: rgba(183, 121, 31, 0.1);
    --status-active: #2b6cb0;
    --status-active-bg: rgba(43, 108, 176, 0.09);
    --progress-track: #e2e8f0;
    --btn-row-bg: #f3f4f6;
    --btn-row-text: #2d3748;
    --btn-row-border: #d5dae2;
    --btn-row-hover-bg: #e6ecf5;
    --btn-row-hover-text: #2b6cb0;
    --btn-row-hover-border: #b8c9e0;
    --danger-muted: #9ca3af;
    --danger-hover: #c53030;
    --danger-hover-bg: rgba(197, 48, 48, 0.08);

    --bg: var(--bg-app);
    --panel: var(--bg-surface);
    --panel-2: var(--bg-elevated);
    --border: var(--border-subtle);
    --text: var(--text-primary);
    --muted: var(--text-muted);
    --accent: var(--accent-primary);
    --accent-hover: var(--accent-primary-hover);
    --accent-soft: var(--accent-primary-tint);
    --ok: var(--status-complete);
    --warn: var(--status-paused);
    --err: var(--danger-hover);
  }

  /* Toolbar */
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 14px;
    background: var(--bg-titlebar);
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

  .icon-add,
  .icon-extension { color: var(--accent); }
  .icon-resume,
  .icon-resume-all { color: var(--ok); }
  .icon-stop { color: var(--warn); }
  .icon-stop-all { color: var(--danger-muted); }
  .icon-clear { color: var(--text-secondary); }
  .icon-options { color: var(--text-secondary); }

  .divider {
    width: 1px;
    height: 22px;
    background: var(--border);
    margin: 0 4px;
  }

  .pill-count {
    background: var(--err);
    color: #f8fafc;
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
    background: var(--bg-titlebar);
    border-bottom: 1px solid var(--border);
  }

  .url-prefix {
    font-size: 0.72rem;
    font-weight: 700;
    color: var(--muted);
    background: var(--panel);
    border: 1px solid var(--border-control);
    padding: 6px 8px;
    border-radius: 6px;
  }

  .url-bar input {
    flex: 1;
    padding: 7px 11px;
    border-radius: 7px;
    border: 1px solid var(--border-control);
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
    background: var(--danger-hover-bg);
    color: var(--danger-hover);
    font-size: 0.8rem;
    border-bottom: 1px solid var(--danger-hover-bg);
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
    background: var(--bg-app);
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
    text-decoration: underline;
    text-underline-offset: 4px;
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
    font-size: 0.74rem;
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
    position: relative;
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }

  .side-item.active::before {
    position: absolute;
    inset: 5px auto 5px 0;
    width: 2px;
    border-radius: 2px;
    background: var(--accent);
    content: "";
  }

  .count {
    font-size: 0.68rem;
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
    background: var(--bg-surface);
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

  th:nth-child(1), td:nth-child(1) { width: 70%; }
  th:nth-child(2), td:nth-child(2) { width: 14%; }
  th:nth-child(3), td:nth-child(3) { width: 12%; }
  th:nth-child(4), td:nth-child(4) { width: 8%; }
  th:nth-child(5), td:nth-child(5) { width: 8%; }
  th:nth-child(6), td:nth-child(6) { width: 15%; }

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

  thead th:not(:first-child) {
    padding-right: 4px;
    padding-left: 4px;
    font-size: 0.66rem;
    letter-spacing: 0.015em;
  }

  tbody tr {
    border-bottom: 1px solid var(--border);
    cursor: pointer;
  }

  tbody tr:hover {
    background: var(--bg-row-hover);
  }

  tbody tr.selected {
    background: var(--bg-row-selected);
    box-shadow: inset 2px 0 var(--accent);
  }

  td {
    padding: 8px 4px;
    vertical-align: middle;
  }

  td.col-size,
  td.col-rate,
  td.col-eta {
    font-size: 0.7rem;
    letter-spacing: 0.01em;
  }

  td.col-name {
    padding-right: 16px;
  }

  td.col-status {
    padding-right: 4px;
    padding-left: 4px;
  }

  td.col-actions {
    padding-right: 4px;
    padding-left: 4px;
  }

  .mono {
    font-variant-numeric: tabular-nums;
    color: var(--text-secondary);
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
    background: var(--progress-track);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    background: var(--status-active);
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
    padding: 2px 6px;
    border: 1px solid var(--border-control);
    border-radius: 999px;
    background: var(--bg-elevated);
    font-size: 0.72rem;
    font-weight: 600;
    text-transform: capitalize;
    color: var(--muted);
  }

  .badge.downloading {
    background: var(--status-active-bg);
    color: var(--status-active);
    border-color: var(--accent-primary-border);
  }

  .badge.done {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--status-complete);
  }

  .badge.paused {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--status-paused);
  }

  .badge.error {
    background: var(--danger-hover-bg);
    color: var(--danger-hover);
    border-color: transparent;
  }

  .action-group,
  .confirm-group {
    display: flex;
    align-items: center;
    gap: 4px;
    justify-content: flex-start;
    margin-left: -5px;
    white-space: nowrap;
  }

  .empty-cell {
    text-align: center;
    padding: 36px 16px;
    color: var(--muted);
  }

  /* Full filename preview */
  .file-preview {
    display: flex;
    align-items: baseline;
    gap: 10px;
    background: var(--panel);
    border-top: 1px solid var(--border);
    padding: 8px 14px;
    min-width: 0;
  }

  .preview-label {
    flex: none;
    color: var(--muted);
    font-size: 0.72rem;
    font-weight: 600;
  }

  .preview-name {
    min-width: 0;
    color: var(--text);
    font-size: 0.78rem;
    overflow-wrap: anywhere;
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
    color: #f8fafc;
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
    padding: 4px 4px;
    border-radius: 6px;
    border: 1px solid var(--btn-row-border);
    background: var(--btn-row-bg);
    color: var(--btn-row-text);
    font-size: 0.66rem;
    cursor: pointer;
  }

  .btn-sm:hover {
    border-color: var(--btn-row-hover-border);
    background: var(--btn-row-hover-bg);
    color: var(--btn-row-hover-text);
  }

  .btn-sm.primary {
    background: var(--btn-row-bg);
    border-color: var(--btn-row-border);
    color: var(--btn-row-text);
  }

  .btn-icon {
    display: inline-flex;
    align-items: center;
    padding: 4px 4px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    font-size: 0.8rem;
  }

  .btn-icon:hover {
    background: var(--panel);
    border-color: var(--border);
  }

  .btn-icon.delete-action,
  .btn-icon.confirm-file { color: var(--danger-muted); }
  .btn-icon.confirm-list { color: var(--accent); }

  .btn-icon.delete-action:hover,
  .btn-icon.confirm-file:hover {
    background: var(--danger-hover-bg);
    border-color: transparent;
    color: var(--danger-hover);
  }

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
    background: rgba(10, 12, 15, 0.58);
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
    border: 1px solid var(--border-control);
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
