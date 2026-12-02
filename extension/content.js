(() => {
  if (window.__veloceExtension) return;
  window.__veloceExtension = true;

  const ICON = { video: "🎬", audio: "🎵", hls: "📺", dash: "📺" };

  // on these sites only the extractor works, so sniffed items would just be noise
  const YT_ONLY = /(^|\.)(youtube\.com|youtu\.be|youtube-nocookie\.com)$/;

  function pageButton() {
    const b = document.createElement("button");
    b.className = "it";
    b.textContent = "🌐 Download this video";
    const s = document.createElement("small");
    s.textContent = "best quality";
    b.append(s);
    b.addEventListener("click", async (e) => {
      e.stopPropagation();
      b.disabled = true;
      s.textContent = "checking…";
      const r = await chrome.runtime
        .sendMessage({ type: "download-page", url: location.href })
        .catch(() => null);
      s.textContent = r && r.ok ? "Sent ✓" : (r && r.error) || "Failed";
      if (r && r.ok) setTimeout(() => (menu.style.display = "none"), 1200);
      else b.disabled = false;
    });
    return b;
  }

  const host = document.createElement("div");
  host.style.cssText = "all:initial;position:fixed;top:0;left:0;z-index:2147483647;";
  const root = host.attachShadow({ mode: "open" });
  root.innerHTML = `
    <style>
      button { font: 600 12px system-ui, sans-serif; cursor: pointer; }
      #btn { position: fixed; display: none; padding: 6px 10px; border: 0; border-radius: 6px;
             background: #4a80bc; color: #f8fafc; box-shadow: 0 2px 8px rgba(0,0,0,.28); }
      #menu { position: fixed; display: none; min-width: 240px; max-width: 340px; padding: 6px;
              border: 1px solid #303641; border-radius: 8px; background: #191c20; color: #e2e8f0; font: 12px system-ui, sans-serif;
              box-shadow: 0 4px 16px rgba(0,0,0,.38); }
      .it { display: block; width: 100%; text-align: left; padding: 7px 8px; border: 0;
            border-radius: 6px; background: transparent; color: #e2e8f0; }
      .it:hover:not([disabled]) { background: #1e2228; }
      .it[disabled] { opacity: .55; cursor: default; }
      .msg { padding: 8px; color: #cbd5e1; }
      small { color: #94a0b2; margin-left: 6px; font-weight: 400; }
      @media (prefers-color-scheme: light) {
        #btn { background: #2b6cb0; }
        #menu { border-color: #d8dce3; background: #fff; color: #1a202c; }
        .it { color: #1a202c; }
        .it:hover:not([disabled]) { background: #f8fafc; }
        .msg, small { color: #4a5568; }
      }
    </style>
    <button id="btn">⬇ Download</button>
    <div id="menu"></div>`;
  document.documentElement.appendChild(host);

  const btn = root.getElementById("btn");
  const menu = root.getElementById("menu");
  let video = null;
  let hideTimer = 0;
  let lastMove = 0;

  const fmt = (n) =>
    !n ? "" : n >= 1e9 ? (n / 1e9).toFixed(2) + " GB" : n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : Math.round(n / 1e3) + " KB";
  const nameOf = (u) => {
    try {
      return decodeURIComponent(new URL(u).pathname.split("/").pop() || "video");
    } catch {
      return "video";
    }
  };

  function hide() {
    btn.style.display = "none";
    menu.style.display = "none";
    video = null;
  }

  function place() {
    if (!video || !video.isConnected) return hide();
    const r = video.getBoundingClientRect();
    if (r.width < 200 || r.height < 120 || r.bottom < 0 || r.top > innerHeight) return hide();
    const top = Math.max(r.top, 0) + 8;
    const left = Math.max(Math.min(r.right, innerWidth) - 120, 0);
    btn.style.top = top + "px";
    btn.style.left = left + "px";
    btn.style.display = "block";
    if (menu.style.display === "block") {
      menu.style.top = top + 34 + "px";
      menu.style.left = Math.max(left + 110 - menu.offsetWidth, 0) + "px";
    }
  }

  function scheduleHide() {
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (menu.style.display !== "block") hide();
    }, 1200);
  }

  document.addEventListener(
    "mousemove",
    (e) => {
      if (e.target === host) return clearTimeout(hideTimer);
      const now = Date.now();
      if (now - lastMove < 100) return;
      lastMove = now;
      const v = document.elementsFromPoint(e.clientX, e.clientY).find((el) => el instanceof HTMLVideoElement);
      if (v) {
        clearTimeout(hideTimer);
        if (v !== video) {
          video = v;
          menu.style.display = "none";
        }
        place();
      } else {
        scheduleHide();
      }
    },
    { passive: true }
  );
  addEventListener("scroll", place, true);
  addEventListener("resize", place);
  document.addEventListener(
    "click",
    (e) => {
      if (e.target !== host) menu.style.display = "none";
    },
    true
  );

  const note = (text) => {
    const d = document.createElement("div");
    d.className = "msg";
    d.textContent = text;
    return d;
  };

  function render(res) {
    menu.replaceChildren();
    if (!res || res.error) return menu.append(note("Extension not responding. Reload this page."));
    if (!res.running) return menu.append(note("Veloce isn't running. Open the app and try again."));
    if (!res.authed)
      return menu.append(note("Not paired yet. Click the extension icon and paste the token from the app."));

    menu.append(pageButton());
    if (YT_ONLY.test(location.hostname)) return;
    let items = res.items;
    if (!items.length && video && /^https?:/.test(video.currentSrc)) {
      items = [{ url: video.currentSrc, kind: "video", name: nameOf(video.currentSrc), size: 0 }];
    }
    if (!items.length)
      return menu.append(note("Nothing detected yet. Play the video for a few seconds, then try again."));

    for (const it of items.slice().reverse()) {
      const stream = it.kind === "hls" || it.kind === "dash";
      const b = document.createElement("button");
      b.className = "it";
      b.disabled = stream && !res.streams.includes(it.kind);
      b.textContent = `${ICON[it.kind] || "📁"} ${it.name}`;
      const s = document.createElement("small");
      s.textContent = stream
        ? `${it.kind.toUpperCase()} stream${res.streams.includes(it.kind) ? "" : " · coming soon"}`
        : fmt(it.size);
      b.append(s);
      b.addEventListener("click", async (e) => {
        e.stopPropagation();
        b.disabled = true;
        const r = await chrome.runtime
          .sendMessage({ type: "download", item: it, referer: location.href })
          .catch(() => null);
        s.textContent = r && r.ok ? "Sent ✓" : (r && r.error) || "Failed";
        setTimeout(() => (menu.style.display = "none"), 1200);
      });
      menu.append(b);
    }
  }

  btn.addEventListener("click", async (e) => {
    e.stopPropagation();
    if (menu.style.display === "block") {
      menu.style.display = "none";
      return;
    }
    menu.replaceChildren(note("Looking for media…"));
    menu.style.display = "block";
    place();
    let res = null;
    try {
      res = await chrome.runtime.sendMessage({ type: "media" });
    } catch {}
    render(res);
    place();
  });
})();
