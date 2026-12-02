const DEFAULT_BASE = "http://127.0.0.1:17890";
const STREAM_KINDS = ["hls", "dash"];

const SEGMENT_EXT = /\.(ts|m4s|m4f|cmfv|cmfa|mts)$/;
const SEGMENT_CT = new Set(["video/mp2t", "video/iso.segment"]);
const MIN_MEDIA_SIZE = 200_000; // ignore tiny fragments and ad pings
const MAX_PER_TAB = 30;
const CT_EXT = {
  "video/mp4": ".mp4",
  "video/webm": ".webm",
  "video/x-matroska": ".mkv",
  "audio/mpeg": ".mp3",
  "audio/mp4": ".m4a",
  "audio/ogg": ".ogg",
  "audio/webm": ".weba",
};

// ---------- settings & app API ----------

async function getSettings() {
  return chrome.storage.local.get({ base: DEFAULT_BASE, token: "", capture: true, pairingId: "" });
}

const PAIR_ALARM = "veloce-pairing";
// Clear the pre-rebrand alarm left by an existing unpacked install.
chrome.alarms.clear("my-idm-pairing");

async function checkPairing() {
  const { base, pairingId } = await getSettings();
  if (!pairingId) { await chrome.alarms.clear(PAIR_ALARM); return; }
  try {
    const response = await fetch(`${base}/api/pair/${encodeURIComponent(pairingId)}`);
    if (!response.ok) throw new Error(`Veloce pairing check failed (${response.status})`);
    const result = await response.json();
    if (result.status === "approved" && result.token) {
      await chrome.storage.local.set({ token: result.token, pairingId: "", pairingError: "", pairingResult: "connected" });
      await chrome.alarms.clear(PAIR_ALARM);
    } else if (result.status === "denied" || result.status === "expired") {
      await chrome.storage.local.set({ pairingId: "", pairingError: "", pairingResult: result.status });
      await chrome.alarms.clear(PAIR_ALARM);
    } else {
      await chrome.storage.local.set({ pairingError: "" });
    }
  } catch (error) {
    await chrome.storage.local.set({ pairingError: String(error.message || error) });
  }
}

async function startPairing() {
  const { base } = await getSettings();
  const response = await fetch(`${base}/api/pair`, {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name: chrome.runtime.getManifest().name }),
  });
  if (!response.ok) throw new Error(response.status === 403 ? "Could not verify the extension origin" : "Could not reach Veloce");
  const { id } = await response.json();
  await chrome.storage.local.set({ pairingId: id, pairingError: "", pairingResult: "waiting" });
  await chrome.alarms.create(PAIR_ALARM, { periodInMinutes: 0.5 });
  await checkPairing();
}

chrome.alarms.onAlarm.addListener((alarm) => { if (alarm.name === PAIR_ALARM) checkPairing(); });
chrome.runtime.onStartup.addListener(checkPairing);
chrome.runtime.onInstalled.addListener(checkPairing);

async function api(path, { method = "GET", body } = {}) {
  const { base, token } = await getSettings();
  const res = await fetch(base + path, {
    method,
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
    body: body ? JSON.stringify(body) : undefined,
  });
  if (!res.ok) {
    const e = await res.json().catch(() => ({}));
    throw new Error(e.error || `App replied ${res.status}`);
  }
  return res.json();
}

async function status() {
  const { base, token } = await getSettings();
  try {
    const ping = await fetch(base + "/api/ping");
    if (!ping.ok) return { running: false, authed: false };
    if (!token) return { running: true, authed: false };
    const r = await fetch(base + "/api/downloads", {
      headers: { Authorization: `Bearer ${token}` },
    });
    return { running: true, authed: r.ok };
  } catch {
    return { running: false, authed: false };
  }
}

async function cookieHeader(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

async function sendToApp({ url, filename, referer, kind, directory, start, maxHeight }) {
  const headers = { "User-Agent": navigator.userAgent };
  const cookie = await cookieHeader(url);
  if (cookie) headers.Cookie = cookie;
  if (referer) {
    headers.Referer = referer;
    if (kind) {
      try {
        headers.Origin = new URL(referer).origin; // stream players fetch with CORS
      } catch {}
    }
  }
  return api("/api/add", {
    method: "POST",
    body: { url, filename, headers, kind, directory, start, max_height: maxHeight },
  });
}

async function openDownloadDialog(item, referer) {
  const requestId = crypto.randomUUID();
  await chrome.storage.session.set({
    ["download-dialog:" + requestId]: { item, referer },
  });
  await chrome.windows.create({
    url: chrome.runtime.getURL("download.html?id=" + encodeURIComponent(requestId)),
    type: "popup",
    width: 620,
    height: 590,
    focused: true,
  });
  return { ok: true };
}

// ---------- capturing the browser's own downloads ----------

async function maybeCapture(item) {
  const { capture, token } = await getSettings();
  const url = item.finalUrl || item.url;
  if (!capture || !token || !/^https?:/i.test(url)) return;

  const connection = await status();
  if (!connection.running || !connection.authed) return;
  const filename = (item.filename || "").split(/[\\/]/).pop() || undefined;
  await openDownloadDialog(
    { url, kind: "file", name: filename || nameFromUrl(url) || "download.bin", size: item.fileSize || 0 },
    item.referrer || undefined
  );
  // Only take over after the details dialog has opened successfully.
  await chrome.downloads.cancel(item.id);
  await chrome.downloads.erase({ id: item.id });
}

chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
  maybeCapture(item)
    .catch(() => {}) // app closed or refused: let the browser download normally
    .finally(() => suggest());
  return true; // we answer asynchronously
});

// ---------- media sniffing ----------

function nameFromUrl(url) {
  try {
    return decodeURIComponent(new URL(url).pathname.split("/").pop() || "");
  } catch {
    return "";
  }
}

function classify(url, contentType) {
  const ct = (contentType || "").split(";")[0].trim().toLowerCase();
  let path = "";
  try {
    const parsed = new URL(url);
    if (isGoogleVideoHost(parsed.hostname)) return null;
    path = parsed.pathname.toLowerCase();
  } catch {
    return null;
  }
  if (SEGMENT_EXT.test(path) || SEGMENT_CT.has(ct)) return null;
  if (
    path.endsWith(".m3u8") ||
    ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl"].includes(ct)
  )
    return "hls";
  if (path.endsWith(".mpd") || ct === "application/dash+xml") return "dash";
  if (ct.startsWith("video/") || /\.(mp4|m4v|webm|mkv|mov|avi|flv)$/.test(path)) return "video";
  if (ct.startsWith("audio/") || /\.(mp3|m4a|flac|ogg|opus|wav)$/.test(path)) return "audio";
  return null;
}

function isGoogleVideoHost(hostname) {
  return hostname === "googlevideo.com" || hostname.endsWith(".googlevideo.com");
}

// storage writes are queued so simultaneous requests can't overwrite each other
let chain = Promise.resolve();
const enqueue = (fn) => (chain = chain.then(fn).catch(() => {}));

function addMedia(tabId, m) {
  enqueue(async () => {
    const key = "media:" + tabId;
    const list = (await chrome.storage.session.get(key))[key] || [];
    if (list.some((x) => x.url === m.url)) return;

    let name = nameFromUrl(m.url);
    const generic = m.kind === "hls" || m.kind === "dash";
    if (generic || !/\.[a-z0-9]{2,5}$/i.test(name)) {
      const tab = await chrome.tabs.get(tabId).catch(() => null);
      const title =
        (tab?.title || "video").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 100) || "video";
      const ext = m.kind === "hls" ? ".m3u8" : m.kind === "dash" ? ".mpd" : CT_EXT[m.ct] || "";
      name = title + ext;
    }

    list.push({ ...m, name });
    if (list.length > MAX_PER_TAB) list.shift();
    await chrome.storage.session.set({ [key]: list });
    chrome.action.setBadgeBackgroundColor({ tabId, color: "#2563eb" });
    chrome.action.setBadgeText({ tabId, text: String(list.length) });
  });
}

chrome.webRequest.onHeadersReceived.addListener(
  (d) => {
    if (d.tabId < 0 || (d.statusCode !== 200 && d.statusCode !== 206)) return;
    try {
      if (isGoogleVideoHost(new URL(d.url).hostname)) return;
    } catch {}
    const header = (n) =>
      d.responseHeaders?.find((h) => h.name.toLowerCase() === n)?.value;
    const ct = (header("content-type") || "").split(";")[0].trim().toLowerCase();
    const kind = classify(d.url, ct);
    if (!kind) return;

    const range = header("content-range");
    const size = range ? Number(range.split("/")[1]) : Number(header("content-length"));
    const known = Number.isFinite(size) && size > 0;
    if ((kind === "video" || kind === "audio") && known && size < MIN_MEDIA_SIZE) return;

    addMedia(d.tabId, { url: d.url, kind, ct, size: known ? size : 0, time: Date.now() });
  },
  { urls: ["<all_urls>"], types: ["media", "xmlhttprequest", "other"] },
  ["responseHeaders"]
);

chrome.webNavigation.onCommitted.addListener((d) => {
  if (d.frameId !== 0) return;
  enqueue(() => chrome.storage.session.remove("media:" + d.tabId));
  chrome.action.setBadgeText({ tabId: d.tabId, text: "" });
});
chrome.tabs.onRemoved.addListener((id) => {
  enqueue(() => chrome.storage.session.remove("media:" + id));
});

async function mediaFor(tabId) {
  if (tabId == null) return [];
  const key = "media:" + tabId;
  const items = (await chrome.storage.session.get(key))[key] || [];
  return items.filter((item) => {
    try {
      return !isGoogleVideoHost(new URL(item.url).hostname);
    } catch {
      return false;
    }
  });
}

// ---------- messages from the popup and the page button ----------

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  (async () => {
    try {
      if (msg.type === "pair") {
        await startPairing();
        sendResponse({ ok: true });
      } else if (msg.type === "pair-status") {
        await checkPairing();
        const { token, pairingId, pairingError, pairingResult } = await chrome.storage.local.get({ token: "", pairingId: "", pairingError: "", pairingResult: "" });
        sendResponse({ connected: !!token, waiting: !!pairingId, error: pairingError, result: pairingResult });
      } else if (msg.type === "media") {
        const tabId = msg.tabId ?? sender.tab?.id;
        sendResponse({
          ...(await status()),
          items: await mediaFor(tabId),
          streams: STREAM_KINDS,
        });
      } else if (msg.type === "download-page") {
        const title = sender.tab?.title || "video";
        sendResponse(
          await openDownloadDialog(
            { url: msg.url, kind: "ytdlp", name: title + ".mp4", size: 0 },
            sender.tab?.url || msg.url
          )
        );
      } else if (msg.type === "download") {
        const it = msg.item;
        const stream = it.kind === "hls" || it.kind === "dash";
        if (stream && !STREAM_KINDS.includes(it.kind)) {
          throw new Error("DASH downloads arrive in the next step");
        }
        sendResponse(await openDownloadDialog(it, msg.referer || sender.tab?.url));
      } else if (msg.type === "submit-download") {
        const it = msg.item;
        const res = await sendToApp({
          url: it.url,
          filename: msg.filename,
          referer: msg.referer,
          kind: it.kind === "ytdlp" || it.kind === "hls" || it.kind === "dash" ? it.kind : undefined,
          directory: msg.directory,
          start: msg.start,
          maxHeight: msg.maxHeight,
        });
        sendResponse({ ok: true, id: res.id });
      }
    } catch (e) {
      sendResponse({ error: String(e.message || e) });
    }
  })();
  return true;
});
