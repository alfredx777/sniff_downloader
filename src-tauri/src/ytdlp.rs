use serde::Serialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::sync::CancellationToken;

/// Best MP4-friendly video + audio, with fallbacks for sites that offer less.
const FORMAT: &str =
    "bv*[vcodec^=avc1]+ba[acodec^=mp4a]/bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b";

/// One easy-to-parse line per progress update.
const PROGRESS: &str = "download:VELOCE|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.filename)s";

/// yt-dlp format choice capped at `max_height` pixels (0 = default).
/// Up to 1080p it prefers H.264/AAC, which plays everywhere. Above that, YouTube only
/// offers VP9/AV1, so it takes the best of whatever fits.
pub fn format_for(max_height: u32) -> String {
    if max_height == 0 {
        return FORMAT.to_string();
    }
    let h = format!("[height<=?{max_height}]");
    if max_height > 1080 {
        return format!("bv*{h}+ba/b{h}");
    }
    format!(
        "bv*{h}[vcodec^=avc1]+ba[acodec^=mp4a]/bv*{h}[ext=mp4]+ba[ext=m4a]/b{h}[ext=mp4]/bv*{h}+ba/b{h}"
    )
}

pub struct Info {
    pub title: String,
    pub ext: String,
    pub size: Option<u64>,
    pub live: bool,
}

#[derive(Serialize)]
pub struct PlaylistInfo {
    pub title: String,
    pub entries: Vec<PlaylistEntry>,
    pub truncated: bool,
}

#[derive(Serialize)]
pub struct PlaylistEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration: Option<f64>,
    pub channel: Option<String>,
    pub uploader: Option<String>,
    pub available: bool,
}

pub enum Event {
    Progress {
        downloaded: u64,
        total: Option<u64>,
        speed: u64,
    },
    Processing,
}

fn find_ytdlp() -> PathBuf {
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(name);
            if p.exists() {
                return p;
            }
            let resource = dir.join("resources").join(name);
            if resource.is_file() {
                return resource;
            }
        }
    }
    let development_resource = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join(name);
    if development_resource.is_file() {
        return development_resource;
    }
    PathBuf::from("yt-dlp") // fall back to PATH
}

/// Deno's Windows installer may add this directory to PATH after the app was
/// started. Check it directly as well, so a relaunch can still find Deno.
fn find_deno() -> Option<PathBuf> {
    let name = if cfg!(windows) { "deno.exe" } else { "deno" };
    let mut candidates = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(name));
            candidates.push(dir.join("resources").join(name));
        }
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join(name),
    );
    if let Some(home) = std::env::var_os("USERPROFILE") {
        candidates.push(PathBuf::from(home).join(".deno").join("bin").join(name));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let packages = PathBuf::from(local)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Ok(entries) = std::fs::read_dir(packages) {
            candidates.extend(entries.flatten().filter_map(|entry| {
                let folder = entry.file_name();
                folder
                    .to_string_lossy()
                    .starts_with("DenoLand.Deno_")
                    .then(|| entry.path().join(name))
            }));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join(name)));
    }

    candidates.into_iter().find(|p| p.is_file())
}

fn command() -> tokio::process::Command {
    let mut c = tokio::process::Command::new(find_ytdlp());
    if let Some(deno) = find_deno() {
        c.arg("--js-runtimes")
            .arg(format!("deno:{}", deno.display()));
    }
    c.env("PYTHONUNBUFFERED", "1");
    c.env("PYTHONIOENCODING", "utf-8");
    c.kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // no console window
    c
}

fn spawn_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "yt-dlp is missing. Repair or reinstall Veloce to restore its bundled download tools."
            .to_string()
    } else {
        format!("could not run yt-dlp: {e}")
    }
}

/// Turns yt-dlp's stderr into one readable sentence.
fn explain(stderr: &str) -> String {
    let msg = stderr
        .lines()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .map(|l| l.trim_start_matches("ERROR:").trim().to_string())
        .or_else(|| {
            stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string())
        })
        .unwrap_or_else(|| "unknown error".to_string());

    if msg.contains("Unsupported URL") {
        return "no downloadable video found on that page".to_string();
    }
    if msg.contains("Sign in to confirm") {
        return format!("{msg} (this needs a signed-in session, which isn't supported yet)");
    }
    if stderr.contains("JavaScript runtime") {
        return format!("{msg} (the bundled JavaScript runtime may be missing; repair or reinstall Veloce)");
    }
    msg
}

fn size_of(f: &Value) -> Option<u64> {
    ["filesize", "filesize_approx"].iter().find_map(|k| {
        f.get(*k)
            .and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|y| y as u64)))
    })
}

/// Lists the first 500 entries of a YouTube playlist without downloading media.
async fn list_playlist_info(url: &str) -> Result<PlaylistInfo, String> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| "That doesn't look like a valid playlist link".to_string())?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if !["youtube.com", "www.youtube.com", "music.youtube.com", "m.youtube.com"]
        .contains(&host.as_str())
        || parsed.path() != "/playlist"
        || parsed.query_pairs().find(|(key, _)| key == "list").is_none()
    {
        return Err("That link is not a YouTube playlist".to_string());
    }

    // Fetch one extra item to tell the UI whether the list was truncated. This
    // also bounds effectively endless YouTube Mix playlists.
    let mut cmd = command();
    cmd.args([
        "--flat-playlist",
        "--dump-single-json",
        "--no-warnings",
        "--skip-download",
        "--ignore-errors",
        "--playlist-end",
        "501",
        "--",
    ])
    .arg(url);

    let out = tokio::time::timeout(Duration::from_secs(90), cmd.output())
        .await
        .map_err(|_| "yt-dlp took too long to list the playlist".to_string())?
        .map_err(spawn_error)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let message = explain(&stderr);
        if message == "unknown error" {
            return Err("could not read that playlist; it may be private or unavailable".to_string());
        }
        return Err(message);
    }

    let value: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "yt-dlp returned invalid playlist data".to_string())?;
    let is_mix = parsed
        .query_pairs()
        .find(|(key, _)| key == "list")
        .map_or(false, |(_, list_id)| list_id.starts_with("RD"));
    parse_playlist(value, is_mix)
}

fn parse_playlist(value: Value, is_mix: bool) -> Result<PlaylistInfo, String> {
    let raw_entries = value["entries"]
        .as_array()
        .ok_or_else(|| "yt-dlp returned invalid playlist data".to_string())?;
    let truncated = raw_entries.len() > 500 || is_mix;
    let entries = raw_entries
        .iter()
        .take(500)
        .map(|entry| {
            let id = entry["id"].as_str().unwrap_or_default().to_string();
            let title = entry["title"]
                .as_str()
                .unwrap_or("Untitled video")
                .trim()
                .to_string();
            let available = !id.is_empty()
                && !["[Private video]", "[Deleted video]"]
                    .iter()
                    .any(|unavailable| title.eq_ignore_ascii_case(unavailable));
            PlaylistEntry {
                url: format!("https://www.youtube.com/watch?v={id}"),
                id,
                title,
                duration: entry["duration"]
                    .as_f64()
                    .or_else(|| entry["duration"].as_u64().map(|n| n as f64)),
                channel: entry["channel"].as_str().map(str::to_string),
                uploader: entry["uploader"].as_str().map(str::to_string),
                available,
            }
        })
        .collect();

    Ok(PlaylistInfo {
        title: value["title"]
            .as_str()
            .unwrap_or("YouTube playlist")
            .to_string(),
        entries,
        truncated,
    })
}

#[tauri::command]
pub async fn list_playlist(url: String) -> Result<PlaylistInfo, String> {
    list_playlist_info(&url).await
}

#[cfg(test)]
mod playlist_tests {
    use super::*;

    #[test]
    fn unavailable_entries_and_truncation_are_handled() {
        let mut entries = vec![
            serde_json::json!({
                "id": "available1",
                "title": "Available",
                "duration": 65,
                "channel": "NASA"
            }),
            serde_json::json!({"id":"private1", "title":"[Private video]"}),
            serde_json::json!({"id":"deleted1", "title":"[Deleted video]"}),
            serde_json::json!({"title":"Missing id"}),
        ];
        entries.extend((0..497).map(|index| {
            serde_json::json!({"id": format!("id{index}"), "title": "Extra"})
        }));
        let info = parse_playlist(
            serde_json::json!({"title": "Test", "entries": entries}),
            false,
        )
        .unwrap();
        assert_eq!(info.entries.len(), 500);
        assert!(info.truncated);
        assert!(info.entries[0].available);
        assert_eq!(info.entries[0].url, "https://www.youtube.com/watch?v=available1");
        assert!(!info.entries[1].available);
        assert!(!info.entries[2].available);
        assert!(!info.entries[3].available);

        let mix = parse_playlist(
            serde_json::json!({
                "title": "Mix",
                "entries": [{"id": "mix1", "title": "First"}]
            }),
            true,
        )
        .unwrap();
        assert!(mix.truncated);
    }
}

/// Asks yt-dlp what this link is (title, size, container). Can take a few seconds.
pub async fn probe(url: &str, max_height: u32) -> Result<Info, String> {
    let mut cmd = command();
    let fmt = format_for(max_height);
    cmd.args([
        "-J",
        "--no-playlist",
        "-f",
        fmt.as_str(),
        "--merge-output-format",
        "mp4",
        "--",
    ])
    .arg(url);

    let out = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .map_err(|_| "yt-dlp took too long to analyze the link".to_string())?
        .map_err(spawn_error)?;
    if !out.status.success() {
        return Err(explain(&String::from_utf8_lossy(&out.stderr)));
    }

    let v: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "could not read the video information".to_string())?;
    if v["_type"] == "playlist" {
        return Err("that link is a playlist; open a single video".to_string());
    }

    let title = v["title"].as_str().unwrap_or("video").trim().to_string();
    let mut ext: String = v["ext"].as_str().unwrap_or("mp4").to_string();
    ext.retain(|c| c.is_ascii_alphanumeric());
    if ext.is_empty() {
        ext = "mp4".to_string();
    }
    let size = match v["requested_formats"].as_array() {
        Some(fs) => {
            let sizes: Vec<u64> = fs.iter().filter_map(size_of).collect();
            if sizes.is_empty() {
                None
            } else {
                Some(sizes.iter().sum())
            }
        }
        None => size_of(&v),
    };

    Ok(Info {
        title: if title.is_empty() { "video".to_string() } else { title },
        ext,
        size,
        live: v["is_live"].as_bool().unwrap_or(false),
    })
}

/// "None" / "NA" simply fail to parse and become None.
fn num(s: Option<&str>) -> Option<f64> {
    s.and_then(|x| x.trim().parse::<f64>().ok())
}

/// yt-dlp.exe can be a launcher that starts a second process, so pausing kills the whole tree.
async fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            let pid = pid.to_string();
            let mut k = tokio::process::Command::new("taskkill");
            k.args(["/PID", pid.as_str(), "/T", "/F"]);
            k.creation_flags(0x0800_0000);
            let _ = k.output().await;
        }
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

/// Downloads into `tmp` as video.<ext>. Ok(true) = finished, Ok(false) = cancelled (paused).
pub async fn download(
    url: &str,
    tmp: &Path,
    token: &CancellationToken,
    max_height: u32,
    mut on_event: impl FnMut(Event),
) -> Result<bool, String> {
    let fmt = format_for(max_height);
    let mut cmd = command();
    cmd.args([
        "--newline",
        "--no-playlist",
        "--no-mtime",
        "-N",
        "4",
        "-f",
        fmt.as_str(),
        "--merge-output-format",
        "mp4",
        "--progress-template",
        PROGRESS,
    ]);
    let limit = crate::settings::SPEED_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
    if limit > 0 {
        cmd.arg("--limit-rate").arg(limit.to_string());
    }
    let ffmpeg = crate::hls::find_ffmpeg();
    if ffmpeg.is_absolute() {
        cmd.arg("--ffmpeg-location").arg(&ffmpeg);
    }
    cmd.arg("-o").arg(tmp.join("video.%(ext)s"));
    cmd.arg("--").arg(url);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(spawn_error)?;
    let stdout = child.stdout.take().ok_or("could not read yt-dlp's output")?;
    let stderr = child.stderr.take().ok_or("could not read yt-dlp's output")?;

    // keep stderr drained so yt-dlp never blocks on a full pipe
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut s).await;
        s
    });

    let mut lines = BufReader::new(stdout).lines();
    // video and audio download one after the other; this adds them up
    let (mut finished_bytes, mut last_dl, mut last_file) = (0u64, 0u64, String::new());

    loop {
        tokio::select! {
            _ = token.cancelled() => {
                kill_tree(&mut child).await;
                err_task.abort();
                return Ok(false);
            }
            line = lines.next_line() => match line {
                Ok(Some(l)) => {
                    if let Some(rest) = l.strip_prefix("VELOCE|") {
                        let mut p = rest.splitn(5, '|');
                        let dl = num(p.next());
                        let total = num(p.next());
                        let est = num(p.next());
                        let speed = num(p.next());
                        let file = p.next().unwrap_or("").to_string();

                        if file != last_file {
                            if !last_file.is_empty() {
                                finished_bytes += last_dl;
                            }
                            last_file = file;
                        }
                        let dl = dl.unwrap_or(0.0) as u64;
                        last_dl = dl;
                        on_event(Event::Progress {
                            downloaded: finished_bytes + dl,
                            total: total.or(est).map(|t| finished_bytes + t as u64),
                            speed: speed.unwrap_or(0.0) as u64,
                        });
                    } else if l.starts_with("[Merger]")
                        || l.starts_with("[VideoRemuxer]")
                        || l.starts_with("[VideoConvertor]")
                        || l.starts_with("[Fixup")
                    {
                        on_event(Event::Processing);
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
    }

    let status = child.wait().await.map_err(|e| e.to_string())?;
    let err = err_task.await.unwrap_or_default();
    if status.success() {
        Ok(true)
    } else {
        Err(explain(&err))
    }
}

/// After a successful run only the finished file is left (yt-dlp deletes its pieces).
pub fn find_final(tmp: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for e in std::fs::read_dir(tmp).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("video.")
            || name.ends_with(".part")
            || name.ends_with(".ytdl")
            || name.ends_with(".temp")
        {
            continue;
        }
        if let Ok(m) = e.metadata() {
            if best.as_ref().map_or(true, |(s, _)| m.len() > *s) {
                best = Some((m.len(), e.path()));
            }
        }
    }
    best.map(|(_, p)| p)
}
