<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount } from "svelte";

  type Item = {
    id: number;
    name: string;
    downloaded: number;
    total: number | null;
    speed: number;
    status: string;
  };
  type Tab = "all" | "unfinished" | "completed";

  let url = $state("");
  let error = $state("");
  let tab = $state<Tab>("all");
  let confirmId = $state<number | null>(null);
  let busy = $state(false);
  type Settings = {
    download_dir: string | null;
    max_active: number;
    connections: number;
    speed_limit_kbps: number;
    max_height: number;
    start_with_windows: boolean;
    schedule_at: number | null;
  };
  let scheduleAt = $state("");
  let showSettings = $state(false);
  let cfg = $state<Settings | null>(null);
  let saved = $state(false);
  let items = $state<Record<number, Item>>({});
  const deleted = new Set<number>();
  let pairing = $state<{ port: number; token: string } | null>(null);
  let showPair = $state(false);
  let copied = $state(false);

  const all = $derived(Object.values(items).sort((a, b) => b.id - a.id));
  const list = $derived(
    all.filter((i) => tab === "all" || (tab === "completed") === (i.status === "done"))
  );
  const active = $derived(all.filter((i) => i.status === "downloading"));
  const totalSpeed = $derived(active.reduce((s, i) => s + i.speed, 0));

  function size(n: number) {
    if (n >= 1e9) return (n / 1e9).toFixed(2) + " GB";
    if (n >= 1e6) return (n / 1e6).toFixed(1) + " MB";
    return (n / 1e3).toFixed(0) + " KB";
  }
  function duration(s: number) {
    if (s >= 3600) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
    if (s >= 60) return `${Math.floor(s / 60)}m ${s % 60}s`;
    return `${s}s`;
  }
  const pct = (i: Item) => (i.total ? (i.downloaded / i.total) * 100 : null);
  const eta = (i: Item) =>
    i.total && i.speed > 0 ? Math.round((i.total - i.downloaded) / i.speed) : null;
  const kind = (s: string) => (s.startsWith("error") ? "error" : s);
  const label = (s: string) =>
    s === "done" ? "Completed" : s.startsWith("error") ? "Error" : s;

  function icon(name: string) {
    const e = name.split(".").pop()?.toLowerCase() ?? "";
    if (["mp4", "mkv", "webm", "avi", "mov", "m4v"].includes(e)) return "🎬";
    if (["mp3", "m4a", "flac", "wav", "aac", "ogg"].includes(e)) return "🎵";
    if (["zip", "rar", "7z", "tar", "gz", "iso"].includes(e)) return "📦";
    if (["exe", "msi", "apk", "dmg"].includes(e)) return "⚙️";
    if (["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt"].includes(e)) return "📄";
    if (["jpg", "jpeg", "png", "gif", "webp", "svg"].includes(e)) return "🖼️";
    return "📁";
  }

  onMount(() => {
    invoke<{ port: number; token: string }>("get_pairing").then((p) => (pairing = p));
    invoke<Settings>("get_settings").then((s) => {
      cfg = s;
      if (s.schedule_at) {
        const date = new Date(s.schedule_at);
        scheduleAt = new Date(date.getTime() - date.getTimezoneOffset() * 60_000)
          .toISOString()
          .slice(0, 16);
      }
    });
    invoke<Item[]>("list_downloads").then((all) => {
      for (const i of all) if (!items[i.id] && !deleted.has(i.id)) items[i.id] = i;
    });
    const unlisten = listen<Item>("download-progress", (e) => {
      if (!deleted.has(e.payload.id)) items[e.payload.id] = e.payload;
    });
    return () => {
      unlisten.then((fn) => fn());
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
    if (await call("start_download", { url: link, filename: name })) url = "";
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

  async function copyToken() {
    if (!pairing) return;
    await navigator.clipboard.writeText(pairing.token);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  async function remove(id: number, deleteFile: boolean) {
    deleted.add(id);
    delete items[id];
    confirmId = null;
    await call("delete_download", { id, deleteFile });
  }
</script>

<main>
  <header>
    <h1>My IDM</h1>
    <span class="stat">
      {active.length} active · {size(totalSpeed)}/s
      <button class="link" onclick={() => (showPair = !showPair)}>🔌 Extension</button>
      <button class="link" onclick={() => (showSettings = !showSettings)}>⚙ Settings</button>
    </span>
  </header>

  {#if showSettings && cfg}
    <div class="pair settings">
      <label>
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
        Maximum video quality (streams and video sites)
        <select bind:value={cfg.max_height}>
          <option value={2160}>4K (2160p)</option>
          <option value={1440}>1440p</option>
          <option value={1080}>1080p</option>
          <option value={720}>720p</option>
          <option value={480}>480p</option>
          <option value={360}>360p</option>
        </select>
      </label>
      <label class="check-setting">
        <input type="checkbox" bind:checked={cfg.start_with_windows} />
        Start My IDM with Windows (keep it in the tray)
      </label>
      <label>
        Hold queued downloads until
        <div class="row2">
          <input type="datetime-local" bind:value={scheduleAt} />
          <button onclick={() => (scheduleAt = "")}>Clear</button>
        </div>
      </label>
      <button class="primary" onclick={saveSettings}>{saved ? "Saved ✓" : "Save"}</button>
    </div>
  {/if}

  {#if showPair && pairing}
    <div class="pair">
      <p>Paste these into the browser extension to connect it to this app:</p>
      <code>http://127.0.0.1:{pairing.port}</code>
      <code>{pairing.token}</code>
      <button onclick={copyToken}>{copied ? "Copied ✓" : "Copy token"}</button>
    </div>
  {/if}

  <form
    class="add"
    onsubmit={(e) => {
      e.preventDefault();
      add();
    }}
  >
    <input bind:value={url} placeholder="Paste a direct download link" />
    <button class="primary" type="submit" disabled={!url.trim() || busy}>
      {busy ? "Checking…" : "Download"}
    </button>
  </form>
  {#if error}<p class="err">{error}</p>{/if}

  <nav>
    {#each ["all", "unfinished", "completed"] as t}
      <button class:on={tab === t} onclick={() => (tab = t as Tab)}>{t}</button>
    {/each}
    <span class="bulk-actions">
      <button onclick={() => call("pause_all", {})}>Pause all</button>
      <button onclick={() => call("resume_all", {})}>Resume all</button>
    </span>
  </nav>

  {#each list as i (i.id)}
    <div class="row">
      <div class="icon">{icon(i.name)}</div>
      <div class="body">
        <div class="top">
          <span class="name" title={i.name}>{i.name}</span>
          <span class="badge {kind(i.status)}">{label(i.status)}</span>
        </div>
        {#if i.status !== "done"}
          <progress value={pct(i) ?? undefined} max="100"></progress>
        {/if}
        <div class="meta">
          {#if i.status.startsWith("error")}
            <span class="err">{i.status.slice(7)}</span>
          {:else}
            {#if i.total}
              {size(i.downloaded)} / {size(i.total)}{#if i.status !== "done"} ({pct(i)?.toFixed(1)}%){/if}
            {:else}
              {size(i.downloaded)}
            {/if}
            {#if i.status === "downloading"}
              · {size(i.speed)}/s{#if eta(i) !== null} · {duration(eta(i)!)} left{/if}
            {/if}
          {/if}
        </div>
      </div>

      <div class="actions">
        {#if confirmId === i.id}
          <button onclick={() => remove(i.id, false)}>Remove from list</button>
          <button class="danger" onclick={() => remove(i.id, true)}>Delete file too</button>
          <button onclick={() => (confirmId = null)}>Cancel</button>
        {:else}
          {#if i.status === "downloading" || i.status === "queued"}
            <button onclick={() => call("pause_download", { id: i.id })}>Pause</button>
          {:else if i.status === "paused" || i.status.startsWith("error")}
            <button onclick={() => call("resume_download", { id: i.id })}>Resume</button>
          {:else if i.status === "done"}
            <button class="primary" onclick={() => call("open_download", { id: i.id })}>Open</button>
          {/if}
          <button title="Show in folder" onclick={() => call("reveal_download", { id: i.id })}>📂</button>
          <button title="Delete" onclick={() => (confirmId = i.id)}>🗑️</button>
        {/if}
      </div>
    </div>
  {:else}
    <p class="empty">No downloads here yet.</p>
  {/each}
</main>

<style>
  :global(:root) {
    --bg: #f5f6f8;
    --card: #ffffff;
    --fg: #1c1e21;
    --muted: #6b7280;
    --line: #e2e4e8;
    --accent: #2563eb;
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #16181c;
      --card: #20232a;
      --fg: #e8eaed;
      --muted: #9aa0a6;
      --line: #32363e;
      --accent: #5b8cff;
    }
  }
  :global(body) {
    margin: 0;
    background: var(--bg);
    color: var(--fg);
    font-family: system-ui, "Segoe UI", sans-serif;
  }
  main {
    max-width: 760px;
    margin: 0 auto;
    padding: 20px 16px 40px;
  }
  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
  }
  h1 {
    margin: 0 0 12px;
    font-size: 1.5rem;
  }
  .stat,
  .meta,
  .empty {
    color: var(--muted);
    font-size: 0.85rem;
  }
  .empty {
    text-align: center;
    margin-top: 40px;
  }
  .add {
    display: flex;
    gap: 8px;
  }
  input {
    flex: 1;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--card);
    color: var(--fg);
    font-size: 0.95rem;
  }
  button {
    padding: 7px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--card);
    color: var(--fg);
    cursor: pointer;
    font-size: 0.85rem;
    white-space: nowrap;
  }
  button:hover:not(:disabled) {
    border-color: var(--accent);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
  }
  button.danger {
    background: #dc2626;
    border-color: #dc2626;
    color: #fff;
  }
  nav {
    display: flex;
    gap: 6px;
    margin: 16px 0 8px;
  }
  .bulk-actions {
    display: flex;
    gap: 6px;
    margin-left: auto;
  }
  nav button {
    border: none;
    background: transparent;
    text-transform: capitalize;
    color: var(--muted);
  }
  nav button.on {
    background: var(--card);
    color: var(--fg);
    box-shadow: 0 0 0 1px var(--line);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 8px;
    padding: 12px;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 10px;
  }
  .icon {
    font-size: 1.6rem;
  }
  .body {
    flex: 1;
    min-width: 0;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    font-size: 0.72rem;
    padding: 2px 8px;
    border-radius: 999px;
    text-transform: capitalize;
    background: var(--line);
    color: var(--muted);
  }
  .badge.downloading {
    background: #dbeafe;
    color: #1d4ed8;
  }
  .badge.done {
    background: #dcfce7;
    color: #15803d;
  }
  .badge.paused {
    background: #fef3c7;
    color: #b45309;
  }
  .badge.error {
    background: #fee2e2;
    color: #b91c1c;
  }
  progress {
    width: 100%;
    height: 6px;
    margin: 8px 0 4px;
  }
  .err {
    color: #dc2626;
    font-size: 0.85rem;
  }
  .actions {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  .pair {
    margin-top: 8px;
    padding: 12px;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: flex-start;
  }
  .pair p {
    margin: 0;
    font-size: 0.85rem;
    color: var(--muted);
  }
  code {
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--bg);
    border: 1px solid var(--line);
    font-size: 0.85rem;
    word-break: break-all;
  }
  button.link {
    border: none;
    background: transparent;
    color: var(--accent);
  }
  .settings label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: 100%;
    font-size: 0.85rem;
    color: var(--muted);
  }
  .settings input,
  .settings select {
    width: 100%;
    box-sizing: border-box;
  }
  .settings label.check-setting {
    flex-direction: row;
    align-items: center;
  }
  .settings .check-setting input {
    width: auto;
  }
  .settings select {
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--card);
    color: var(--fg);
  }
  .row2 {
    display: flex;
    gap: 6px;
  }
</style>
