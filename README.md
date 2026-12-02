# Veloce

Veloce is a Windows desktop download manager built with Tauri, Rust, and Svelte. It combines a persistent desktop download queue with an optional Chrome extension that can send browser downloads and detected media to the app.

## What it does

### Desktop download manager

- Add a direct HTTP or HTTPS link from the desktop app.
- View download status, progress, transfer rate, estimated time remaining, and completed files.
- Pause, resume, open, reveal, and remove individual downloads; pause or resume all downloads together.
- Resume eligible downloads after restarting the app. Download records and progress are stored in a local SQLite database.
- Split supported ranged downloads into multiple connections. Configure the connection count, maximum number of active downloads, and a global speed limit.
- Choose a default destination folder or select a different folder for an individual browser download.
- Set a maximum video height for supported stream and website downloads.
- Schedule queued downloads to wait until a chosen date and time.
- Filter the download library by status and file category. The interface includes a selected-download inspector with a visual connection-segment progress display.

### Browser extension

The unpacked extension in `extension/` integrates Chrome with the desktop app:

- Detect media requests on web pages and offer a page-level video download action where supported.
- Optionally capture ordinary browser downloads and show a separate **Download File Info** window before sending them to the app.
- Edit a proposed filename, choose a category and destination folder, browse for another folder, and start now, queue for later, or cancel.
- Select video quality for supported website downloads.
- Pass browser cookies and page referrer information for downloads that need them.

The extension needs the desktop app running in the background to hand off downloads. Closing the desktop window hides it in the system tray; choose **Exit** from the tray menu to stop the app and its local API.

### Pairing and background operation

- Connect the extension by choosing **Connect to Veloce** in its popup, then approving the request in the desktop app. No manual token copy is required.
- The app displays the requesting extension's origin and offers **Allow** or **Deny**. Pairing requests expire after three minutes. Once approved, the extension stores the token locally and reconnects automatically.
- The desktop app has a Windows system tray icon. Closing its window hides it in the tray, and the tray menu can reopen or exit the app.
- Enable **Start with Windows** in Settings to start the app in the background at sign-in.
- Queued downloads are checked by the scheduler regularly and can be held until the configured schedule time.

## Install and connect the development extension

The extension is not currently published to the Chrome Web Store. For a local development install:

1. Start Veloce and leave it running (it may be minimized to the system tray).
2. In Chrome, open `chrome://extensions` and turn on **Developer mode**.
3. Choose **Load unpacked** and select this repository's `extension` directory.
4. Open the Veloce Browser Integration popup, select **Connect to Veloce**, then approve the request shown by the desktop app.
5. Enable **Take over browser downloads** in the popup if you want the extension to intercept ordinary browser downloads.

After changing extension files, use the reload button for the extension on `chrome://extensions`. After changing Rust-side desktop code, restart the desktop app.

## Windows distribution

Build a Windows x64 installer with:

```sh
npm run tauri build
```

The installer bundles the yt-dlp, Deno, and LGPL FFmpeg runtime files used by website and stream downloads. Tauri's offline WebView2 installer is also embedded, so installation does not need to download WebView2 separately. The extension source is placed in the install resources under `resources/extension`.

Chrome still requires the user to install and approve an extension. Since Veloce does not have a Chrome Web Store listing, the bundled extension must currently be loaded as an unpacked extension from `resources/extension` with Developer mode enabled. The desktop app and its direct-download features work without installing the extension; browser handoff requires both Chrome's extension and Veloce running in the system tray.

The current bundled runtime assets target Windows x64. The installer is larger because it includes the offline WebView2 installer and the media download tools. Third-party notices for bundled tools are in `src-tauri/resources/THIRD_PARTY_NOTICES.md`.

## Development setup

### Requirements

- Node.js and npm
- Rust and Cargo
- The platform prerequisites for Tauri desktop development. On Windows, this includes the Microsoft C++ build tools and WebView2 runtime.
- `yt-dlp`, Deno, and FFmpeg are bundled for Windows release builds. Development can use these bundled files or find the tools on `PATH`.

Install JavaScript dependencies:

```sh
npm install
```

Run the desktop app in development mode:

```sh
npm run tauri dev
```

Check the Svelte/TypeScript frontend:

```sh
npm run check
```

Build the frontend:

```sh
npm run build
```

Build the desktop application bundle:

```sh
npm run tauri build
```

## Architecture

- `src/` — SvelteKit single-page frontend and download manager interface.
- `src-tauri/src/engine.rs` — direct, segmented, stream, and extractor download jobs; scheduling; pause/resume; progress events.
- `src-tauri/src/hls.rs` and `src-tauri/src/dash.rs` — HLS and DASH playlist parsing, segment handling, and stream assembly support.
- `src-tauri/src/ytdlp.rs` — website extraction integration through the external `yt-dlp` executable.
- `src-tauri/src/db.rs` — SQLite download history and segment progress persistence.
- `src-tauri/src/settings.rs` — saved app preferences, startup behavior, download folders, and speed limiting.
- `src-tauri/src/server.rs` — loopback HTTP API used by the browser extension.
- `extension/` — Chrome Manifest V3 extension, popup, media detector, and download details window.

The desktop app serves its extension API at `http://127.0.0.1:17890`. Its routes include:

| Route | Purpose |
| --- | --- |
| `GET /api/ping` | Check whether Veloce is running |
| `POST /api/pair` | Create an extension connection request |
| `GET /api/pair/{id}` | Check a pairing request; returns the token only after approval |
| `POST /api/add` | Add a download with optional filename, folder, headers, type, and start state |
| `GET /api/downloads` | Read the current download list |
| `GET /api/download-folder` | Read the default download folder |
| `POST /api/choose-folder` | Open the desktop folder picker |
| `POST /api/downloads/{id}/pause` | Pause one download |
| `POST /api/downloads/{id}/resume` | Resume one download |

The API listens on loopback rather than a public network interface. Normal API calls require the app's bearer token. Extension pairing requires a user approval in the app; pairing requests expire after three minutes.

## Current limitations

- The extension is distributed with the Windows installer as source and must be loaded into Chrome as an unpacked extension. There is no Chrome Web Store listing or automatic extension installation prompt yet.
- Windows x64 release builds include yt-dlp, Deno, FFmpeg, and an offline WebView2 installer. Other operating systems and CPU architectures need their own matching runtime bundles.
- Live streams, DRM-protected streams, and HLS byte-range playlists are not supported.
- Browser handoff and scheduled downloads only work while the desktop app process is running. The tray keeps it running when the main window is hidden.

## License

The npm package metadata declares MIT. Add or update a repository-level `LICENSE` file if you want to distribute the project under that license.
