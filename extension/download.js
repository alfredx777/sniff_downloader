const DEFAULT_BASE = "http://127.0.0.1:17890";
const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const requestId = params.get("id");
const itemKey = "download-dialog:" + requestId;
let request;
let base = DEFAULT_BASE;
let token = "";
let rootFolder = "";
let customFolder = false;

async function api(path, { method = "GET", body } = {}) {
  const response = await fetch(base + path, {
    method,
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(data.error || `Veloce replied ${response.status}`);
  return data;
}

function folderForCategory(category) {
  const separator = rootFolder.includes("\\") ? "\\" : "/";
  return rootFolder.replace(/[\\/]+$/, "") + separator + category;
}

function closeDialog() {
  chrome.storage.session.remove(itemKey).finally(() => window.close());
}

async function initialize() {
  const saved = await chrome.storage.local.get({ base: DEFAULT_BASE, token: "" });
  base = saved.base.replace(/\/+$/, "") || DEFAULT_BASE;
  token = saved.token;
  request = (await chrome.storage.session.get(itemKey))[itemKey];
  if (!request) throw new Error("This download request has expired. Try again from the browser.");

  const { item } = request;
  $("url").value = item.url;
  $("filename").value = item.name || "download.bin";
  $("size").textContent = item.size ? `${(item.size / 1_000_000).toFixed(1)} MB` : "Size will be checked when the download starts";
  $("quality-row").hidden = item.kind !== "ytdlp";
  const category = item.kind === "audio" ? "Music" : ["video", "hls", "dash", "ytdlp"].includes(item.kind) ? "Video" : "Other";
  $("category").value = category;

  const ping = await fetch(base + "/api/ping");
  if (!ping.ok) throw new Error("Veloce is not responding. Start the app and try again.");
  if (!token) throw new Error("Connect the browser extension to Veloce before downloading.");
  await api("/api/downloads");
  const folder = await api("/api/download-folder");
  rootFolder = folder.directory;
  $("directory").value = folderForCategory(category);
  $("status").textContent = "Connected to Veloce";
}

async function browse() {
  try {
    const result = await api("/api/choose-folder", { method: "POST", body: {} });
    if (result.directory) {
      $("directory").value = result.directory;
      customFolder = true;
    }
  } catch (error) {
    $("error").textContent = String(error.message || error);
  }
}

async function submit(start) {
  const filename = $("filename").value.trim();
  const directory = $("directory").value.trim();
  const url = $("url").value.trim();
  if (!filename || !directory || !/^https?:\/\//i.test(url)) {
    $("error").textContent = "Enter a valid URL, file name, and destination folder.";
    return;
  }
  for (const button of [$("later"), $("start"), $("cancel")]) button.disabled = true;
  $("error").textContent = "Sending to Veloce…";
  try {
    const result = await chrome.runtime.sendMessage({
      type: "submit-download",
      item: { ...request.item, url },
      referer: request.referer,
      filename,
      directory,
      start,
      maxHeight: Number($("quality").value),
    });
    if (!result?.ok) throw new Error(result?.error || "The download could not be added.");
    await chrome.storage.session.remove(itemKey);
    $("error").textContent = start ? "Download started." : "Added to the paused list.";
    setTimeout(closeDialog, 650);
  } catch (error) {
    $("error").textContent = String(error.message || error);
    for (const button of [$("later"), $("start"), $("cancel")]) button.disabled = false;
  }
}

$("category").addEventListener("change", () => {
  if (!customFolder) $("directory").value = folderForCategory($("category").value);
});
$("directory").addEventListener("input", () => { customFolder = true; });
$("browse").addEventListener("click", browse);
$("later").addEventListener("click", () => submit(false));
$("start").addEventListener("click", () => submit(true));
$("cancel").addEventListener("click", closeDialog);
initialize().catch((error) => {
  $("status").textContent = "Not connected";
  $("error").textContent = String(error.message || error);
  $("start").disabled = true;
  $("later").disabled = true;
});
