# Third-party runtime notices

Veloce bundles these Windows x64 runtime tools. Their licenses apply to the tools, not to Veloce itself.

## yt-dlp

- Upstream project: https://github.com/yt-dlp/yt-dlp
- License: The Unlicense. The standalone Windows executable also contains third-party components; yt-dlp publishes their notices with its release/source materials.
- Release information: https://github.com/yt-dlp/yt-dlp/releases

## Deno

- Upstream project: https://github.com/denoland/deno
- License: MIT.
- The bundled Windows x64 runtime reports version 2.9.8.

## FFmpeg

- Upstream project: https://ffmpeg.org/
- Windows build source: https://github.com/FFmpeg-Builds/FFmpeg-Builds
- Build: Windows x64 shared LGPL build, N-129461-ga2c031c450 (2026-12-02).
- The bundled build excludes GPL-only libraries. Its LGPL v3 license text is included in `FFMPEG-LICENSE.txt`.
- The shared FFmpeg DLLs are shipped next to `ffmpeg.exe`; FFmpeg source and build information are available through the upstream projects above.

## WebView2

The Windows installer uses Tauri's `offlineInstaller` mode for Microsoft's Evergreen WebView2 Runtime. Microsoft maintains the runtime updates. See https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution.
