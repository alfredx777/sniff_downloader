const DEFAULT_BASE = "http://127.0.0.1:17890";
const ICON = { video: "🎬", audio: "🎵", hls: "📺", dash: "📺" };
const $ = (id) => document.getElementById(id);
const fmt = (n) =>
  !n ? "" : n >= 1e9 ? (n / 1e9).toFixed(2) + " GB" : n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : Math.round(n / 1e3) + " KB";

async function saveSettings() {
  await chrome.storage.local.set({
    base: $("base").value.trim().replace(/\/+$/, "") || DEFAULT_BASE,
    token: $("token").value.trim(),
    capture: $("capture").checked,
  });
}

async function refresh() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const s = await chrome.storage.local.get({ base: DEFAULT_BASE, token: "", capture: true });
  $("base").value = s.base;
  $("token").value = s.token;
  $("capture").checked = s.capture;

  const res = await chrome.runtime.sendMessage({ type: "media", tabId: tab?.id });
  const st = $("status");
  if (!res || res.error) {
    st.textContent = "Extension error";
    st.className = "status bad";
    return;
  }
  if (!res.running) {
    st.textContent = "○ App not running";
    st.className = "status bad";
  } else if (!res.authed) {
    st.textContent = "⚠ App found, but the token is missing or wrong";
    st.className = "status warn";
    $("pair").open = true;
  } else {
    st.textContent = "● Connected";
    st.className = "status ok";
  }

  const list = $("list");
  list.replaceChildren();
  if (!res.items.length) {
    const d = document.createElement("div");
    d.className = "empty";
    d.textContent = "Nothing detected yet. Play a video on the page.";
    list.append(d);
    return;
  }
  for (const it of res.items.slice().reverse()) {
    const stream = it.kind === "hls" || it.kind === "dash";
    const row = document.createElement("div");
    row.className = "row";

    const name = document.createElement("span");
    name.className = "name";
    name.title = it.url;
    name.textContent = `${ICON[it.kind] || "📁"} ${it.name}`;

    const meta = document.createElement("small");
    meta.textContent = stream ? it.kind.toUpperCase() : fmt(it.size);

    const send = document.createElement("button");
    const supported = !stream || res.streams.includes(it.kind);
    send.textContent = supported ? "Send" : "Soon";
    send.disabled = !res.authed || !supported;
    send.addEventListener("click", async () => {
      send.disabled = true;
      const r = await chrome.runtime.sendMessage({ type: "download", item: it, referer: tab?.url });
      send.textContent = r && r.ok ? "Sent ✓" : "Failed";
      if (r && r.error) send.title = r.error;
    });

    row.append(name, meta, send);
    list.append(row);
  }
}

$("save").addEventListener("click", async () => {
  await saveSettings();
  refresh();
});
$("capture").addEventListener("change", saveSettings);
$("page").addEventListener("click", async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const b = $("page");
  b.disabled = true;
  b.textContent = "Checking…";
  const r = await chrome.runtime.sendMessage({ type: "download-page", url: tab?.url });
  b.textContent = r && r.ok ? "Sent ✓" : (r && r.error) || "Failed";
  b.disabled = false;
});
refresh();