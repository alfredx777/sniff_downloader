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

  let url = $state("");
  let error = $state("");
  let items = $state<Record<number, Item>>({});

  const list = $derived(Object.values(items).sort((a, b) => b.id - a.id));
  const mb = (n: number) => (n / 1e6).toFixed(1);
  const pct = (i: Item) => (i.total ? (i.downloaded / i.total) * 100 : null);
  const eta = (i: Item) =>
    i.total && i.speed > 0 ? Math.round((i.total - i.downloaded) / i.speed) : null;

  onMount(() => {
    invoke<Item[]>("list_downloads").then((all) => {
      for (const i of all) if (!items[i.id]) items[i.id] = i;
    });
    const unlisten = listen<Item>("download-progress", (e) => {
      items[e.payload.id] = e.payload;
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  });

  async function start() {
    error = "";
    try {
      const name = decodeURIComponent(
        url.split("?")[0].split("/").pop() || "download.bin"
      );
      await invoke("start_download", { url, filename: name });
      url = "";
    } catch (e) {
      error = String(e);
    }
  }

  async function pause(id: number) {
    await invoke("pause_download", { id });
  }

  async function resume(id: number) {
    try {
      await invoke("resume_download", { id });
    } catch (e) {
      error = String(e);
    }
  }
</script>

<main style="max-width: 640px; margin: 2rem auto; font-family: sans-serif;">
  <h1>My IDM</h1>
  <div style="display: flex; gap: 8px;">
    <input
      bind:value={url}
      placeholder="Paste a direct download link"
      style="flex: 1; padding: 8px;"
    />
    <button onclick={start}>Download</button>
  </div>
  {#if error}<p style="color: crimson;">{error}</p>{/if}

  {#each list as i (i.id)}
    <div style="margin-top: 16px; padding: 12px; border: 1px solid #ccc; border-radius: 6px;">
      <strong>{i.name}</strong>
      <span style="float: right; color: #666;">{i.status}</span>
      <progress value={pct(i) ?? undefined} max="100" style="width: 100%; margin-top: 8px;"></progress>
      <div style="display: flex; justify-content: space-between; align-items: center;">
        <small>
          {mb(i.downloaded)} MB{#if i.total} / {mb(i.total)} MB ({pct(i)?.toFixed(1)}%){/if}
          {#if i.status === "downloading"} · {mb(i.speed)} MB/s{#if eta(i) !== null} · {eta(i)}s left{/if}{/if}
        </small>
        {#if i.status === "downloading"}
          <button onclick={() => pause(i.id)}>Pause</button>
        {:else if i.status === "paused" || i.status.startsWith("error")}
          <button onclick={() => resume(i.id)}>Resume</button>
        {/if}
      </div>
    </div>
  {/each}
</main>