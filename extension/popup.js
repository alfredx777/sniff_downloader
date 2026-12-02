const DEFAULT_BASE = "http://127.0.0.1:17890";
const ICON = { video: "🎞️", audio: "🎵", hls: "📺", dash: "📺" };
const $ = (id) => document.getElementById(id);
const fmt = (n) => !n ? "" : n >= 1e9 ? (n / 1e9).toFixed(2) + " GB" : n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : Math.round(n / 1e3) + " KB";

async function saveSettings() {
  const previous = await chrome.storage.local.get({ base: DEFAULT_BASE });
  await chrome.storage.local.set({
    base: $("base").value.trim().replace(/\/+$/, "") || DEFAULT_BASE,
    token: previous.token,
    capture: $("capture").checked,
  });
}

async function refresh() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const s = await chrome.storage.local.get({ base: DEFAULT_BASE, token: "", capture: true });
  $("base").value = s.base;
  $("capture").checked = s.capture;
  const pairing = await chrome.runtime.sendMessage({ type: "pair-status" });
  const res = await chrome.runtime.sendMessage({ type: "media", tabId: tab?.id });
  const st = $("status");
  const pairStatus = $("pairing-status");
  if (pairStatus) {
    pairStatus.textContent = pairing?.error
      ? `Can't check approval: ${pairing.error}`
      : pairing?.waiting
        ? "Waiting for approval in Veloce…"
        : pairing?.result === "expired"
          ? "That request expired. Click Connect to try again."
          : pairing?.result === "denied"
            ? "The request was denied. Click Connect to try again."
            : "";
  }
  $("connect").textContent = pairing?.waiting ? "Request sent" : pairing?.connected ? "Connected" : "Connect to Veloce";
  $("connect").disabled = !!pairing?.waiting || !!pairing?.connected;

  if (!res || res.error) {
    st.textContent = "Extension error"; st.className = "status bad"; return;
  }
  if (!res.running) {
    st.textContent = "App not running"; st.className = "status bad";
  } else if (!res.authed) {
    st.textContent = pairing?.waiting ? "Waiting for the app to approve this extension" : "App found. Connect and approve it in the app.";
    st.className = "status warn";
    $("pair").open = true;
  } else {
    st.textContent = "Connected"; st.className = "status ok";
  }

  const list = $("list");
  list.replaceChildren();
  if (!res.items.length) {
    const d = document.createElement("div"); d.className = "empty";
    d.textContent = "Nothing detected yet. Play a video on the page."; list.append(d); return;
  }
  for (const it of res.items.slice().reverse()) {
    const stream = it.kind === "hls" || it.kind === "dash";
    const row = document.createElement("div"); row.className = "row";
    const name = document.createElement("span"); name.className = "name"; name.title = it.url;
    name.textContent = `${ICON[it.kind] || "📄"} ${it.name}`;
    const meta = document.createElement("small"); meta.textContent = stream ? it.kind.toUpperCase() : fmt(it.size);
    const send = document.createElement("button");
    const supported = !stream || res.streams.includes(it.kind);
    send.textContent = supported ? "Send" : "Soon"; send.disabled = !res.authed || !supported;
    send.addEventListener("click", async () => {
      send.disabled = true;
      const r = await chrome.runtime.sendMessage({ type: "download", item: it, referer: tab?.url });
      send.textContent = r && r.ok ? "Sent ✓" : "Failed";
      if (r?.error) send.title = r.error;
    });
    row.append(name, meta, send); list.append(row);
  }
}

$("save-address").addEventListener("click", async () => { await saveSettings(); refresh(); });
$("connect").addEventListener("click", async () => {
  const button = $("connect"); button.disabled = true; button.textContent = "Requesting…";
  try {
    await saveSettings();
    const result = await chrome.runtime.sendMessage({ type: "pair" });
    if (result?.error) throw new Error(result.error);
  } catch (error) {
    $("pairing-status").textContent = String(error.message || error);
  }
  await refresh();
});
$("capture").addEventListener("change", saveSettings);
$("page").addEventListener("click", async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const button = $("page"); button.disabled = true; button.textContent = "Checking…";
  const r = await chrome.runtime.sendMessage({ type: "download-page", url: tab?.url });
  button.textContent = r && r.ok ? "Sent ✓" : (r && r.error) || "Failed"; button.disabled = false;
});
refresh();
setInterval(refresh, 5000);
