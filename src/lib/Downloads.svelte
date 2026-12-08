<script lang="ts">
  import { Channel, invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import CircleHelp from "@lucide/svelte/icons/circle-help";
  import Sun from "@lucide/svelte/icons/sun";
  import Moon from "@lucide/svelte/icons/moon";
  import Film from "@lucide/svelte/icons/film";
  import Package from "@lucide/svelte/icons/package";
  import Cog from "@lucide/svelte/icons/cog";
  import Music from "@lucide/svelte/icons/music";
  import FileText from "@lucide/svelte/icons/file-text";
  import ImageIcon from "@lucide/svelte/icons/image";
  import FolderIcon from "@lucide/svelte/icons/folder";
  import { check, type Update } from "@tauri-apps/plugin-updater";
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
    url: string;
    file_exists: boolean;
    downloaded: number;
    total: number | null;
    speed: number;
    status: string;
  };

  type Category = "all" | "video" | "compressed" | "programs" | "music" | "documents" | "other";
  type StatusFilter = "all" | "unfinished" | "completed";

  type Settings = {
    startup_policy_version: number;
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

  type UpdateDownloadEvent =
    | { event: "Started"; data: { contentLength?: number } }
    | { event: "Progress"; data: { chunkLength: number } }
    | { event: "Finished" };

  type PendingUpdateInfo = {
    version: string;
    installOnRestart: boolean;
  };

  type PlaylistEntry = {
    id: string;
    title: string;
    url: string;
    duration: number | null;
    channel: string | null;
    uploader: string | null;
    available: boolean;
  };

  type PlaylistInfo = {
    title: string;
    entries: PlaylistEntry[];
    truncated: boolean;
  };

  let url = $state("");
  let error = $state("");
  let category = $state<Category>("all");
  let statusFilter = $state<StatusFilter>("all");
  let selectedId = $state<number | null>(null);
  let confirmId = $state<number | null>(null);
  let menu = $state<{ id: number; x: number; y: number } | null>(null);
  let helpOpen = $state(false);
  let bulkClearing = $state(false);
  let busy = $state(false);
  let darkTheme = $state(true);

  let showPlaylist = $state(false);
  let playlistLoading = $state(false);
  let playlistQueueing = $state(false);
  let playlistQueueProcessed = $state(0);
  let playlistQueueTotal = $state(0);
  let playlistQueueAdded = $state(0);
  let playlistTitle = $state("");
  let playlistError = $state("");
  let playlistTruncated = $state(false);
  let playlistEntries = $state<PlaylistEntry[]>([]);
  let selectedPlaylistIndexes = $state<number[]>([]);
  let playlistDirectory = $state("");
  let playlistFolderError = $state("");
  let playlistSummary = $state("");
  let playlistRequestId = 0;

  let scheduleAt = $state("");
  let showSettings = $state(false);
  let showScheduler = $state(false);
  let cfg = $state<Settings | null>(null);
  let saved = $state(false);
  let updateBusy = $state(false);
  let updateAvailable = $state(false);
  let updateVersion = $state("");
  let updateMessage = $state("");
  let showUpdatePrompt = $state(false);
  let showUpdateStatus = $state(false);
  let updateDownloaded = $state(false);
  let updateDownloadProgress = $state<number | null>(null);
  let updateDownloadedBytes = $state(0);
  let updateTotalBytes = $state<number | null>(null);
  let updateDownloading = $state(false);
  let updateInstalling = $state(false);
  let installOnRestartScheduledHere = false;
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
  const playlistSelectedCount = $derived(
    selectedPlaylistIndexes.filter((index) => playlistEntries[index]?.available).length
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

  let fileIcons = $state<Record<string, string>>({});
  let iconFailed = $state<Record<string, boolean>>({});
  const iconRequested = new Set<string>();
  const iconAttempts = new Map<string, number>();

  function iconKey(name: string): string {
    if (!name.includes(".")) return "";
    const ext = extOf(name);
    return /^[a-z0-9]{1,10}$/.test(ext) ? ext : "";
  }

  function loadIcon(name: string) {
    const ext = iconKey(name);
    requestIcon(ext);
  }

  function requestIcon(ext: string) {
    if (!ext || iconRequested.has(ext)) return;
    iconRequested.add(ext);
    invoke<string | null>("get_file_icon", { ext })
      .then((dataUrl) => {
        if (dataUrl) {
          fileIcons[ext] = dataUrl;
          delete iconFailed[ext];
          iconAttempts.delete(ext);
        } else {
          throw new Error(`get_file_icon returned null for .${ext}`);
        }
      })
      .catch((error) => {
        if (import.meta.env.DEV) console.warn(`Could not load .${ext} icon`, error);
        const attempts = iconAttempts.get(ext) ?? 0;
        if (attempts < 2) {
          iconAttempts.set(ext, attempts + 1);
          window.setTimeout(() => requestIcon(ext), 500 * (attempts + 1));
        } else {
          iconFailed[ext] = true;
        }
      })
      .finally(() => iconRequested.delete(ext));
  }

  $effect(() => {
    for (const i of all) loadIcon(i.name);
  });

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
    if (!link || showPlaylist) return;
    error = "";
    let filename: string;
    try {
      const parsed = new URL(link);
      if (isYouTubePlaylistUrl(parsed)) {
        if (playlistQueueing) {
          error = "A playlist is already being queued.";
          return;
        }
        void openPlaylist(link);
        return;
      }
      filename = filenameForUrl(link);
    } catch {
      error = "That doesn't look like a valid link";
      return;
    }
    busy = true;
    if (await call("start_download", { url: link, filename })) {
      url = "";
    }
    busy = false;
  }

  function isYouTubePlaylistUrl(parsed: URL): boolean {
    const hosts = ["youtube.com", "www.youtube.com", "music.youtube.com", "m.youtube.com"];
    return hosts.includes(parsed.hostname.toLowerCase()) &&
      parsed.pathname === "/playlist" && parsed.searchParams.has("list");
  }

  function filenameForUrl(link: string): string {
    return decodeURIComponent(new URL(link).pathname.split("/").pop() || "") || "download.bin";
  }

  function playlistFilename(entry: PlaylistEntry, index: number, numberWidth: number): string {
    const clean = (value: string, maxLength: number) => {
      let name = value
        .replace(/[\\/:*?"<>|]/g, " ")
        .replace(/[\u0000-\u001f\u007f-\u009f]/g, " ")
        .replace(/\s+/g, " ")
        .trim()
        .replace(/[. ]+$/g, "");
      name = Array.from(name).slice(0, maxLength).join("").replace(/[. ]+$/g, "").trim();
      return name;
    };

    const prefix = `${String(index + 1).padStart(numberWidth, "0")} - `;
    const maxTitleLength = Math.max(1, 150 - Array.from(prefix).length);
    let stem = clean(entry.title, maxTitleLength) || clean(entry.id, maxTitleLength) || "video";
    if (/^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)/i.test(stem)) {
      stem = clean(`_${stem}`, maxTitleLength) || clean(entry.id, maxTitleLength) || "video";
    }
    // The engine takes Path::file_stem() and appends the extension yt-dlp probes.
    return `${prefix}${stem}.playlist`;
  }

  async function openPlaylist(link: string) {
    const requestId = ++playlistRequestId;
    playlistTitle = "Loading playlist…";
    playlistError = "";
    playlistTruncated = false;
    playlistEntries = [];
    selectedPlaylistIndexes = [];
    playlistDirectory = "";
    playlistFolderError = "";
    playlistSummary = "";
    playlistLoading = true;
    busy = true;
    showPlaylist = true;
    try {
      const result = await invoke<PlaylistInfo>("list_playlist", { url: link });
      if (requestId !== playlistRequestId) return;
      playlistTitle = result.title;
      playlistEntries = result.entries;
      playlistTruncated = result.truncated;
      selectedPlaylistIndexes = result.entries
        .map((entry, index) => (entry.available ? index : -1))
        .filter((index) => index >= 0);
    } catch (e) {
      if (requestId !== playlistRequestId) return;
      playlistTitle = "Playlist unavailable";
      playlistError = String(e);
    } finally {
      if (requestId === playlistRequestId) {
        playlistLoading = false;
        busy = false;
      }
    }
  }

  function closePlaylist() {
    if (playlistQueueing) {
      showPlaylist = false;
      busy = false;
      return;
    }
    playlistRequestId += 1;
    showPlaylist = false;
    playlistLoading = false;
    busy = false;
    url = "";
  }

  function youtubeVideoId(link: string): string | null {
    try {
      const parsed = new URL(link);
      const host = parsed.hostname.toLowerCase();
      if (host === "youtu.be") return parsed.pathname.split("/").filter(Boolean)[0] ?? null;
      if (["youtube.com", "www.youtube.com", "music.youtube.com", "m.youtube.com"].includes(host)) {
        const watchId = parsed.searchParams.get("v");
        if (watchId) return watchId;
        const match = parsed.pathname.match(/^\/(?:shorts|embed|live)\/([^/?]+)/);
        return match?.[1] ?? null;
      }
    } catch {
      return null;
    }
    return null;
  }

  async function queuePlaylist() {
    if (playlistQueueing || playlistSelectedCount === 0) return;
    playlistQueueing = true;
    url = "";
    const selected = playlistEntries
      .map((entry, index) => ({ entry, index }))
      .filter(({ entry, index }) => entry.available && selectedPlaylistIndexes.includes(index));
    let queued = 0;
    let failed = 0;
    let skipped = 0;
    const seenIds = new Set<string>();
    const numberWidth = Math.max(2, String(playlistEntries.length).length);
    playlistQueueProcessed = 0;
    playlistQueueTotal = selected.length;
    playlistQueueAdded = 0;
    let duplicateItems = Object.values(items);
    try {
      duplicateItems = await invoke<Item[]>("list_downloads");
    } catch {
      // Keep the current UI list as a fallback if the refresh fails.
    }

    for (const { entry, index } of selected) {
      const id = entry.id || youtubeVideoId(entry.url) || "";
      const alreadyQueued = duplicateItems.some((item) => {
        const active = ["queued", "downloading", "processing", "paused"].includes(item.status);
        return (active || item.file_exists) &&
          (item.url === entry.url || (!!id && youtubeVideoId(item.url) === id));
      });
      if (alreadyQueued || (id && seenIds.has(id))) {
        skipped += 1;
        playlistQueueProcessed += 1;
        continue;
      }
      if (id) seenIds.add(id);
      try {
        await invoke<number>("start_playlist_download", {
          url: entry.url,
          filename: playlistFilename(entry, index, numberWidth),
          directory: playlistDirectory.trim() || null
        });
        queued += 1;
        playlistQueueAdded = queued;
      } catch {
        failed += 1;
      } finally {
        playlistQueueProcessed += 1;
      }
    }

    const summary = [`Queued ${queued} of ${selected.length}.`];
    if (failed) summary.push(`${failed} failed.`);
    if (skipped) summary.push(`${skipped} already in the list.`);
    playlistSummary = summary.join(" ");
    playlistQueueing = false;
  }

  function togglePlaylistSelection(index: number, checked: boolean) {
    if (checked) {
      if (!selectedPlaylistIndexes.includes(index)) {
        selectedPlaylistIndexes = [...selectedPlaylistIndexes, index];
      }
    } else {
      selectedPlaylistIndexes = selectedPlaylistIndexes.filter((selected) => selected !== index);
    }
  }

  async function browsePlaylistFolder() {
    playlistFolderError = "";
    try {
      const directory = await invoke<string | null>("choose_folder");
      if (directory) playlistDirectory = directory;
    } catch (e) {
      playlistFolderError = `Could not choose that folder: ${String(e)}`;
    }
  }

  function formatPlaylistDuration(seconds: number | null): string {
    if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "";
    const whole = Math.floor(seconds);
    const hours = Math.floor(whole / 3600);
    const minutes = Math.floor((whole % 3600) / 60);
    const remainder = whole % 60;
    return hours > 0
      ? `${hours}:${String(minutes).padStart(2, "0")}:${String(remainder).padStart(2, "0")}`
      : `${minutes}:${String(remainder).padStart(2, "0")}`;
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
      const nextUpdate = await request;
      if (pendingUpdate && pendingUpdate !== nextUpdate) await pendingUpdate.close();
      pendingUpdate = nextUpdate;
      if (pendingUpdate) {
        updateVersion = pendingUpdate.version;
        updateAvailable = true;
        const staged = await invoke<PendingUpdateInfo | null>("get_pending_update_info");
        if (staged && staged.version === updateVersion) {
          updateDownloaded = true;
          updateDownloadProgress = 100;
          updateMessage = staged.installOnRestart
            ? `Version ${updateVersion} is scheduled to install when Veloce starts again.`
            : `Version ${updateVersion} is downloaded and ready to install.`;

          if (staged.installOnRestart && !installOnRestartScheduledHere) {
            updateBusy = true;
            updateInstalling = true;
            updateMessage = `Installing the update scheduled for this restart…`;
            await invoke("install_pending_update");
          } else if (!staged.installOnRestart) {
            showUpdatePrompt = true;
          }
        } else {
          updateDownloaded = false;
          updateMessage = `Version ${updateVersion} is available to download.`;
          if (announce) await announceUpdateAvailable();
        }
      } else {
        updateAvailable = false;
        updateDownloaded = false;
        updateMessage = "Veloce is up to date.";
      }
    } catch (e) {
      updateMessage = `Update check failed: ${String(e)}`;
      updateInstalling = false;
    } finally {
      updateCheckInFlight = null;
      updateBusy = false;
    }
  }

  async function checkForUpdatesFromMenu() {
    helpOpen = false;
    updateAvailable = false;
    await checkForUpdates();
    if (pendingUpdate && updateAvailable && !updateMessage.startsWith("Update check failed:")) {
      showUpdatePrompt = true;
    } else {
      showUpdateStatus = true;
    }
  }

  function deferUpdate() {
    if (updateBusy) return;
    showUpdatePrompt = false;
  }

  async function downloadUpdate() {
    if (!pendingUpdate || updateBusy || updateDownloaded) return;
    updateBusy = true;
    updateDownloading = true;
    updateDownloadProgress = null;
    updateDownloadedBytes = 0;
    updateTotalBytes = null;
    updateMessage = `Downloading Veloce ${updateVersion}…`;
    showUpdatePrompt = true;

    const channel = new Channel<UpdateDownloadEvent>();
    channel.onmessage = (event) => {
      if (event.event === "Started") {
        updateTotalBytes = event.data.contentLength ?? null;
        updateDownloadProgress = updateTotalBytes ? 0 : null;
      } else if (event.event === "Progress") {
        updateDownloadedBytes += event.data.chunkLength;
        if (updateTotalBytes) {
          updateDownloadProgress = Math.min(100, (updateDownloadedBytes / updateTotalBytes) * 100);
        }
      } else if (event.event === "Finished") {
        updateDownloadProgress = 100;
      }
    };

    try {
      const downloadedVersion = await invoke<string>("download_update", { onEvent: channel });
      updateVersion = downloadedVersion;
      updateDownloaded = true;
      updateMessage = `Version ${updateVersion} is downloaded. Install it now or after restarting Veloce.`;
    } catch (e) {
      updateMessage = `Update download failed: ${String(e)}`;
      updateDownloadProgress = null;
    } finally {
      updateDownloading = false;
      updateBusy = false;
    }
  }

  async function installUpdate() {
    if (!updateDownloaded || updateBusy) return;
    updateBusy = true;
    updateInstalling = true;
    updateMessage = `Installing Veloce ${updateVersion}…`;
    try {
      await invoke("install_pending_update");
    } catch (e) {
      updateMessage = `Update installation failed: ${String(e)}`;
      updateInstalling = false;
      updateBusy = false;
    }
  }

  async function installAfterRestart() {
    if (!updateDownloaded || updateBusy) return;
    updateBusy = true;
    try {
      await invoke("defer_update_install");
      installOnRestartScheduledHere = true;
      showUpdatePrompt = false;
      updateMessage = `Version ${updateVersion} will install the next time you start Veloce.`;
    } catch (e) {
      updateMessage = `Couldn't schedule the update: ${String(e)}`;
    } finally {
      updateBusy = false;
    }
  }

  function formatBytes(bytes: number): string {
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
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

  function openMenu(e: MouseEvent, id: number) {
    e.preventDefault();
    selectedId = id;
    menu = {
      id,
      x: Math.max(8, Math.min(e.clientX, window.innerWidth - 194)),
      y: Math.max(8, Math.min(e.clientY, window.innerHeight - 180))
    };
  }

  function menuAction(cmd: string) {
    const target = menu;
    menu = null;
    if (target) call(cmd, { id: target.id });
  }

  const menuItem = $derived(menu ? items[menu.id] ?? null : null);
  const confirmItem = $derived(confirmId !== null ? items[confirmId] ?? null : null);
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape") {
      if (helpOpen) helpOpen = false;
      else if (menu) menu = null;
      else if (showPlaylist) closePlaylist();
      else if (confirmId !== null) confirmId = null;
      else if (showUpdateStatus) showUpdateStatus = false;
      else if (showUpdatePrompt) deferUpdate();
      else if (showScheduler) showScheduler = false;
      else if (showPair) showPair = false;
      else if (showSettings) showSettings = false;
    }
    const target = event.target as HTMLElement | null;
    const typing =
      target?.tagName === "INPUT" || target?.tagName === "SELECT" || target?.tagName === "TEXTAREA";
    if (event.key === "Delete" && selectedItem && !typing && confirmId === null) {
      confirmId = selectedItem.id;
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
        <span>Resume</span>
      </button>

      <button
        class="tool-btn"
        onclick={() => selectedItem && call("pause_download", { id: selectedItem.id })}
        disabled={!selectedItem || (selectedItem.status !== "downloading" && selectedItem.status !== "queued")}
      >
        <span>Stop</span>
      </button>

      <button class="tool-btn" onclick={() => call("pause_all", {})}>
        <span>Stop All</span>
      </button>

      <button class="tool-btn" onclick={() => call("resume_all", {})}>
        <span>Resume All</span>
      </button>

      <button
        class="tool-btn"
        onclick={() => selectedItem && (confirmId = selectedItem.id)}
        disabled={!selectedItem}
        title="Delete the selected download"
      >
        <span>Delete</span>
      </button>

      <button
        class="tool-btn"
        onclick={clearCompleted}
        disabled={bulkClearing || !all.some((item) => item.status === "done")}
        title="Remove completed downloads from the list without deleting files"
      >
        <span>Clear Completed</span>
      </button>

      <button
        class="tool-btn"
        onclick={clearAll}
        disabled={bulkClearing || all.length === 0}
        title="Remove all downloads from the list without deleting files"
      >
        <span>Clear All</span>
      </button>

      <div class="divider"></div>

      <div class="help-wrap">
        <button
          class="tool-btn"
          onclick={() => (helpOpen = !helpOpen)}
          aria-haspopup="menu"
          aria-expanded={helpOpen}
        >
          <CircleHelp class="tool-icon icon-help" size={16} strokeWidth={2.2} aria-hidden="true" />
          <span>Help</span>
          {#if pairRequests.length > 0}
            <span class="pill-count">{pairRequests.length}</span>
          {/if}
        </button>

        {#if helpOpen}
          <button
            class="menu-backdrop"
            type="button"
            aria-label="Close menu"
            onclick={() => (helpOpen = false)}
          ></button>
          <div class="help-menu" role="menu">
            <button
              role="menuitem"
              onclick={() => {
                helpOpen = false;
                showSettings = true;
              }}
            >Options</button>
            <button
              role="menuitem"
              onclick={() => {
                helpOpen = false;
                showPair = true;
              }}
            >
              <span>Extension</span>
              {#if pairRequests.length > 0}
                <span class="pill-count">{pairRequests.length}</span>
              {/if}
            </button>
            <div class="menu-sep"></div>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Help contents</button>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Tutorials</button>
            <button
              role="menuitem"
              onclick={() => {
                helpOpen = false;
                showScheduler = true;
              }}
            >Scheduler and queues</button>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Grabber Help</button>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Tip of the Day...</button>
            <div class="menu-sep"></div>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Veloce Home Page</button>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Contact Veloce Support</button>
            <div class="menu-sep"></div>
            <button role="menuitem" onclick={checkForUpdatesFromMenu}>Check for updates...</button>
            <div class="menu-sep"></div>
            <button role="menuitem" onclick={() => (helpOpen = false)}>About Veloce</button>
            <button role="menuitem" onclick={() => (helpOpen = false)}>Tell a friend</button>
          </div>
        {/if}
      </div>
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
  {#if playlistQueueing && !showPlaylist}
    <div class="playlist-queue-banner" role="status">
      <span>Queuing playlist… ({Math.min(playlistQueueProcessed + 1, playlistQueueTotal)}/{playlistQueueTotal}) · {playlistQueueAdded} added</span>
      <div
        class="playlist-queue-track"
        role="progressbar"
        aria-label="Playlist queue progress"
        aria-valuemin="0"
        aria-valuemax={playlistQueueTotal}
        aria-valuenow={playlistQueueProcessed}
      >
        <span style={`width: ${playlistQueueTotal ? (playlistQueueProcessed / playlistQueueTotal) * 100 : 0}%`}></span>
      </div>
    </div>
  {:else if !showPlaylist && playlistSummary}
    <div class="playlist-queue-banner" role="status">
      <span>{playlistSummary}</span>
      <button class="queue-dismiss" onclick={() => (playlistSummary = "")}>Dismiss</button>
    </div>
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
            </tr>
          </thead>
          <tbody>
            {#each list as item (item.id)}
              {@const progressPct = pct(item)}
              {@const FileIcon = iconFor(item.name)}
              {@const ext = iconKey(item.name)}
              {@const appIcon = fileIcons[ext]}
              {@const showFallback = !ext || iconFailed[ext]}
              <tr
                class:selected={selectedId === item.id}
                onclick={() => (selectedId = item.id)}
                ondblclick={() => item.status === "done" && call("open_download", { id: item.id })}
                oncontextmenu={(e) => openMenu(e, item.id)}
              >
                <td class="col-name">
                  <div class="file-cell">
                    <span class="file-icon">
                      {#if appIcon}
                        <img class="app-icon" src={appIcon} alt="" width="16" height="16" draggable="false" />
                      {:else if showFallback}
                        <FileIcon size={16} />
                      {:else}
                        <span class="icon-loading" aria-hidden="true"></span>
                      {/if}
                    </span>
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
              </tr>
            {:else}
              <tr>
                <td colspan="5" class="empty-cell">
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

  <!-- Row context menu -->
  {#if menu && menuItem}
    <button
      class="menu-backdrop"
      type="button"
      aria-label="Close menu"
      onclick={() => (menu = null)}
      oncontextmenu={(e) => {
        e.preventDefault();
        menu = null;
      }}
    ></button>
    <div class="context-menu" role="menu" style="left: {menu.x}px; top: {menu.y}px">
      <button
        role="menuitem"
        disabled={menuItem.status !== "done"}
        onclick={() => menuAction("open_download")}
      >Open</button>
      <button role="menuitem" onclick={() => menuAction("reveal_download")}>Open folder</button>
      <div class="menu-sep"></div>
      <button
        role="menuitem"
        disabled={menuItem.status !== "paused" && !menuItem.status.startsWith("error")}
        onclick={() => menuAction("resume_download")}
      >Resume</button>
      <button
        role="menuitem"
        disabled={menuItem.status !== "downloading" && menuItem.status !== "queued"}
        onclick={() => menuAction("pause_download")}
      >Stop</button>
      <div class="menu-sep"></div>
      <button
        role="menuitem"
        onclick={() => {
          confirmId = menu?.id ?? null;
          menu = null;
        }}
      >Delete</button>
    </div>
  {/if}

  <!-- Delete confirmation -->
  {#if confirmItem}
    {@const doomed = confirmItem}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Cancel delete"
        onclick={() => (confirmId = null)}
      ></button>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="delete-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="delete-title">Delete download</h2>
          <button class="btn-icon" onclick={() => (confirmId = null)}>✕</button>
        </div>
        <div class="modal-body">
          <p>Do you want to delete this download?</p>
          <code>{doomed.name}</code>
        </div>
        <div class="modal-footer">
          <button onclick={() => (confirmId = null)}>Cancel</button>
          <button onclick={() => remove(doomed.id, false)}>Remove from list</button>
          <button class="btn-danger" onclick={() => remove(doomed.id, true)}>Delete file too</button>
        </div>
      </div>
    </div>
  {/if}

  {#if showPlaylist}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Close playlist dialog"
        onclick={closePlaylist}
      ></button>
      <div class="modal playlist-modal" role="dialog" aria-modal="true" aria-labelledby="playlist-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="playlist-title">{playlistLoading ? "Loading playlist…" : playlistTitle}</h2>
          <button class="btn-icon" onclick={closePlaylist}>✕</button>
        </div>
        <div class="modal-body playlist-modal-body">
          {#if playlistLoading}
            <p class="muted">Loading playlist videos…</p>
          {:else if playlistError}
            <p class="error-banner" role="alert">{playlistError}</p>
          {:else if playlistSummary}
            <p role="status">{playlistSummary}</p>
          {:else}
            <div class="playlist-controls">
              <div>
                <button onclick={() => {
                  selectedPlaylistIndexes = playlistEntries
                    .map((entry, index) => (entry.available ? index : -1))
                    .filter((index) => index >= 0);
                }} disabled={playlistQueueing}>Select all</button>
                <button onclick={() => (selectedPlaylistIndexes = [])} disabled={playlistQueueing}>Select none</button>
              </div>
              <span>{playlistSelectedCount} of {playlistEntries.filter((entry) => entry.available).length} selected</span>
            </div>
            {#if playlistQueueing}
              <div class="playlist-queue-progress" role="status">
                <span>Queuing… ({Math.min(playlistQueueProcessed + 1, playlistQueueTotal)}/{playlistQueueTotal}) · {playlistQueueAdded} added</span>
                <div
                  class="playlist-queue-track"
                  role="progressbar"
                  aria-label="Playlist queue progress"
                  aria-valuemin="0"
                  aria-valuemax={playlistQueueTotal}
                  aria-valuenow={playlistQueueProcessed}
                >
                  <span style={`width: ${playlistQueueTotal ? (playlistQueueProcessed / playlistQueueTotal) * 100 : 0}%`}></span>
                </div>
              </div>
            {/if}
            <label class="playlist-destination">
              Download folder (leave blank for the default)
              <div class="row2">
                <input
                  bind:value={playlistDirectory}
                  placeholder="Default Veloce downloads folder"
                  aria-label="Playlist download folder"
                  disabled={playlistQueueing}
                />
                <button onclick={browsePlaylistFolder} disabled={playlistQueueing}>Browse…</button>
                <button onclick={() => {
                  playlistDirectory = "";
                  playlistFolderError = "";
                }} disabled={playlistQueueing}>Default</button>
              </div>
            </label>
            {#if playlistFolderError}
              <p class="status-note" role="alert">{playlistFolderError}</p>
            {/if}
            {#if playlistTruncated}
              <p class="muted">Only the first 500 videos are listed.</p>
            {/if}
            {#if playlistEntries.length === 0}
              <p class="muted">No videos were found in this playlist.</p>
            {/if}
            <div class="playlist-list">
              {#each playlistEntries as entry, index (index)}
                <label class="playlist-row" class:unavailable={!entry.available} title={entry.title}>
                  <input
                    class="playlist-check"
                    type="checkbox"
                    checked={selectedPlaylistIndexes.includes(index)}
                    disabled={!entry.available || playlistQueueing}
                    onchange={(event) => togglePlaylistSelection(index, event.currentTarget.checked)}
                  />
                  <span class="playlist-index">{index + 1}.</span>
                  <span class="playlist-entry-title">
                    <span>{entry.title}</span>
                    {#if !entry.available}<small>Unavailable</small>{/if}
                  </span>
                  <span class="playlist-duration">{formatPlaylistDuration(entry.duration)}</span>
                </label>
              {/each}
            </div>
          {/if}
        </div>
        <div class="modal-footer">
          {#if playlistQueueing}
            <button onclick={closePlaylist}>Continue in background</button>
            <button class="btn-primary" disabled>
              Queuing… ({Math.min(playlistQueueProcessed + 1, playlistQueueTotal)}/{playlistQueueTotal})
            </button>
          {:else if playlistLoading || playlistError || playlistSummary}
            <button onclick={closePlaylist} disabled={playlistQueueing}>
              {playlistError || playlistSummary ? "Close" : "Cancel"}
            </button>
          {:else}
            <button onclick={closePlaylist} disabled={playlistQueueing}>Cancel</button>
            <button class="btn-primary" onclick={queuePlaylist}
              disabled={playlistQueueing || playlistSelectedCount === 0}>
              {playlistQueueing ? "Queuing…" : `Download ${playlistSelectedCount}`}
            </button>
          {/if}
        </div>
      </div>
    </div>
  {/if}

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

          <label class="check-setting full-span">
            <input type="checkbox" bind:checked={cfg.start_with_windows} />
            <span>Start Veloce in the background when you sign in to Windows</span>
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

  {#if showScheduler && cfg}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Close Scheduler and queues dialog"
        onclick={() => (showScheduler = false)}
      ></button>
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="scheduler-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="scheduler-title">Scheduler and queues</h2>
          <button class="btn-icon" onclick={() => (showScheduler = false)}>✕</button>
        </div>
        <div class="modal-body">
          <label>
            Hold queued downloads until
            <div class="row2">
              <input type="datetime-local" bind:value={scheduleAt} />
              <button onclick={() => (scheduleAt = "")}>Clear</button>
            </div>
          </label>
        </div>
        <div class="modal-footer">
          <button onclick={() => (showScheduler = false)}>Close</button>
          <button class="btn-primary" onclick={saveSettings}>{saved ? "Saved ✓" : "Save"}</button>
        </div>
      </div>
    </div>
  {/if}

  {#if showUpdateStatus}
    <div class="modal-layer">
      <button
        class="modal-backdrop"
        type="button"
        aria-label="Close update status dialog"
        onclick={() => (showUpdateStatus = false)}
      ></button>
      <div class="modal update-status-modal" role="dialog" aria-modal="true" aria-labelledby="update-status-title" tabindex="-1">
        <div class="modal-header">
          <h2 id="update-status-title">Update status</h2>
          <button class="btn-icon" onclick={() => (showUpdateStatus = false)}>✕</button>
        </div>
        <div class="modal-body">
          <p role="status">{updateMessage}</p>
        </div>
        <div class="modal-footer">
          <button class="btn-primary" onclick={() => (showUpdateStatus = false)}>Close</button>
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
          <h2 id="update-title">
            {#if updateDownloaded}Update ready{:else if updateDownloading}Downloading update{:else}Veloce update available{/if}
          </h2>
          <button class="btn-icon" onclick={deferUpdate} disabled={updateBusy}>✕</button>
        </div>
        <div class="modal-body">
          {#if updateDownloading}
            <p>Downloading Veloce {updateVersion}…</p>
            <div
              class="update-progress-track"
              role="progressbar"
              aria-label="Veloce update download progress"
              aria-valuemin="0"
              aria-valuemax="100"
              aria-valuenow={updateDownloadProgress ?? undefined}
              aria-valuetext={updateDownloadProgress === null ? "Downloading" : `${Math.round(updateDownloadProgress)}%`}
            >
              <div
                class="update-progress-fill"
                class:indeterminate={updateDownloadProgress === null}
                style={`width: ${updateDownloadProgress ?? 35}%`}
              ></div>
            </div>
            <p class="muted">
              {#if updateTotalBytes}
                {formatBytes(updateDownloadedBytes)} of {formatBytes(updateTotalBytes)}
                ({Math.round(updateDownloadProgress ?? 0)}%)
              {:else}
                {formatBytes(updateDownloadedBytes)} downloaded
              {/if}
            </p>
          {:else if updateDownloaded}
            <p>Veloce {updateVersion} has downloaded. Install now, or choose to install it the next time Veloce starts.</p>
          {:else}
            <p>Version {updateVersion} is available. Download it now?</p>
          {/if}
          {#if pendingUpdate.body}
            <p class="muted">{pendingUpdate.body}</p>
          {/if}
          {#if updateMessage}
            <p role="status">{updateMessage}</p>
          {/if}
        </div>
        <div class="modal-footer">
          {#if updateDownloaded}
            <button onclick={installAfterRestart} disabled={updateBusy || updateInstalling}>Install after restart</button>
            <button class="btn-primary" onclick={installUpdate} disabled={updateBusy}>
              {updateInstalling ? "Installing…" : "Install now"}
            </button>
          {:else}
            <button onclick={deferUpdate} disabled={updateBusy}>Later</button>
            <button class="btn-primary" onclick={downloadUpdate} disabled={updateBusy}>
              {updateDownloading ? "Downloading…" : "Download update"}
            </button>
          {/if}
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
  :global(html) {
    width: 100%;
    height: 100%;
    overflow: clip;
    overscroll-behavior: none;
    background: #333333;
  }

  :global(body) {
    width: 100%;
    height: 100%;
    margin: 0;
    padding: 0;
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
    font-size: 12px;
    overflow: clip;
    overscroll-behavior: none;
    background: #333333;
  }

  :global(html:has(.app-shell.light)),
  :global(body:has(.app-shell.light)) {
    background: #f6f7f9;
  }

  .app-shell {
    --bg-app: #333333;
    --bg-titlebar: #2b2b2b;
    --bg-surface: #3a3a3a;
    --bg-elevated: #383838;
    --bg-row-hover: #424242;
    --bg-row-selected: #4a4a4a;
    --border-subtle: #484848;
    --border-control: #5a5a5a;
    --text-primary: #f0f0f0;
    --text-secondary: #d0d0d0;
    --text-muted: #7a7a7a;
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
    --progress-track: #2b2b2b;
    --btn-row-bg: #444444;
    --btn-row-text: #f0f0f0;
    --btn-row-border: #5a5a5a;
    --btn-row-hover-bg: #505050;
    --btn-row-hover-text: #ffffff;
    --btn-row-hover-border: #7a7a7a;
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
    width: 100%;
    height: 100vh;
    height: 100dvh;
    min-width: 0;
    min-height: 0;
    overflow: clip;
    box-sizing: border-box;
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
    flex-wrap: nowrap;
  }

  .tool-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: nowrap;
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
    white-space: nowrap;
    flex: none;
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
  .icon-help { color: var(--accent); }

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
    flex: none;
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
    min-width: 0;
    min-height: 0;
    overflow: hidden;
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
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    overscroll-behavior: contain;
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
    min-height: 0;
    overflow: hidden;
    background: var(--bg-surface);
  }

  .table-wrap {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  table {
    width: 100%;
    min-width: 0;
    table-layout: fixed;
    border-collapse: collapse;
    font-size: 0.8rem;
  }

  th:nth-child(1), td:nth-child(1) { width: 54%; }
  th:nth-child(2), td:nth-child(2) { width: 16%; }
  th:nth-child(3), td:nth-child(3) { width: 10%; }
  th:nth-child(4), td:nth-child(4) { width: 10%; }
  th:nth-child(5), td:nth-child(5) { width: 10%; }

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

  .app-icon {
    display: block;
    width: 16px;
    height: 16px;
  }

  .icon-loading {
    width: 16px;
    height: 16px;
  }

  .file-title {
    font-weight: 400;
    font-size: 12px;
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

  .update-progress-track {
    width: 100%;
    height: 9px;
    overflow: hidden;
    background: var(--progress-track);
    border: 1px solid var(--border-control);
  }

  .update-progress-fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.18s ease;
  }

  .update-progress-fill.indeterminate {
    animation: update-progress-pulse 1.1s ease-in-out infinite alternate;
  }

  @keyframes update-progress-pulse {
    from { opacity: 0.45; }
    to { opacity: 1; }
  }

  @media (prefers-reduced-motion: reduce) {
    .update-progress-fill {
      transition: none;
      animation: none;
    }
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
    flex: 0 0 auto;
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

  .update-status-modal {
    max-width: 380px;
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
    min-height: 0;
    max-height: min(70vh, calc(100dvh - 160px));
    overflow-y: auto;
    overflow-x: hidden;
    overscroll-behavior: contain;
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

  .playlist-modal {
    max-width: 680px;
  }

  .playlist-modal-body {
    gap: 10px;
  }

  .playlist-controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    color: var(--muted);
    font-size: 12px;
  }

  .playlist-controls > div {
    display: flex;
    gap: 6px;
  }

  .playlist-queue-banner {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 14px;
    border-bottom: 1px solid var(--border);
    background: var(--panel-2);
    color: var(--text);
    font-size: 12px;
  }

  .playlist-queue-progress {
    display: flex;
    flex-direction: column;
    gap: 5px;
    color: var(--text);
    font-size: 12px;
  }

  .playlist-queue-track {
    flex: 1;
    height: 7px;
    min-width: 72px;
    overflow: hidden;
    background: var(--border-control);
  }

  .playlist-queue-track > span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 120ms ease-out;
  }

  .queue-dismiss {
    padding: 3px 7px;
    border: 1px solid var(--border-control);
    background: transparent;
    color: var(--text);
    font-size: 11px;
    cursor: pointer;
  }

  .playlist-list {
    max-height: 48vh;
    overflow-y: auto;
    overflow-x: hidden;
    overscroll-behavior: contain;
    border: 1px solid var(--border);
  }

  .modal-body label.playlist-row {
    display: grid;
    flex-direction: row;
    grid-template-columns: 16px 30px minmax(0, 1fr) auto;
    align-items: center;
    justify-content: initial;
    gap: 8px;
    height: 26px;
    min-height: 26px;
    padding: 0 8px;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: pointer;
  }

  .playlist-row + .playlist-row {
    border-top: 1px solid var(--border);
  }

  .playlist-row:hover:not(.unavailable) {
    background: var(--panel-2);
  }

  .modal-body label.playlist-row.unavailable {
    color: var(--muted);
    cursor: default;
  }

  .modal-body input.playlist-check {
    width: 14px;
    height: 14px;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
  }

  .playlist-index {
    color: inherit;
    text-align: right;
  }

  .playlist-entry-title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    text-align: left;
  }

  .playlist-entry-title > span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .playlist-entry-title small {
    flex: 0 0 auto;
    color: var(--muted);
  }

  .playlist-duration {
    min-width: 54px;
    color: inherit;
    font-variant-numeric: tabular-nums;
    text-align: right;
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

  /* Context menu */
  .menu-backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: default;
  }

  .context-menu {
    position: fixed;
    z-index: 61;
    min-width: 180px;
    max-width: calc(100vw - 16px);
    max-height: calc(100dvh - 16px);
    padding: 2px;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
    background: var(--bg-surface);
    border: 1px solid var(--border-control);
    box-shadow: 2px 3px 8px rgba(0, 0, 0, 0.5);
  }

  .context-menu button {
    display: block;
    width: 100%;
    padding: 4px 24px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: default;
  }

  .context-menu button:hover:not(:disabled) {
    background: var(--accent);
    color: #ffffff;
  }

  .context-menu button:disabled {
    color: var(--muted);
  }

  .menu-sep {
    height: 1px;
    margin: 3px 2px;
    background: var(--border);
  }

  .modal-footer button.btn-danger {
    background: var(--danger-hover);
    border-color: var(--danger-hover);
    color: #ffffff;
  }

  /* Help dropdown */
  .help-wrap {
    position: relative;
  }

  .help-menu {
    position: absolute;
    top: calc(100% + 2px);
    left: 0;
    z-index: 61;
    min-width: 230px;
    max-width: calc(100vw - 16px);
    max-height: calc(100dvh - 64px);
    padding: 2px;
    overflow-x: hidden;
    overflow-y: auto;
    overscroll-behavior: contain;
    background: var(--bg-surface);
    border: 1px solid var(--border-control);
    box-shadow: 2px 3px 8px rgba(0, 0, 0, 0.5);
  }

  .help-menu button {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 6px 24px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: default;
  }

  .help-menu button:hover {
    background: var(--accent);
    color: #ffffff;
  }

  /* IDM look: square corners everywhere */
  .tool-btn,
  .live-telemetry,
  .theme-toggle,
  .url-prefix,
  .url-bar input,
  .side-item,
  .btn-primary,
  .btn-icon,
  .pill-count,
  .badge,
  .progress-track,
  .progress-fill,
  .modal,
  .modal-body input,
  .modal-body select,
  .modal-body button,
  .modal-footer button,
  .pair-card,
  code {
    border-radius: 0;
  }
</style>
