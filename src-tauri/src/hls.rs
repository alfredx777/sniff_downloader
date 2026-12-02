use reqwest::{Client, Url};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;

// ---------- plan: what to download ----------

#[derive(Clone)]
pub struct Enc {
    pub key_uri: Url,
    pub iv: [u8; 16],
}

pub struct Seg {
    pub url: Url,
    pub enc: Option<Enc>,
}

pub struct Track {
    pub init: Option<Url>, // fMP4 init segment
    pub segments: Vec<Seg>,
    pub ext: &'static str, // what the joined file is: "ts" or "mp4"
}

pub struct Plan {
    pub tracks: Vec<Track>, // 1 = muxed stream, 2 = video + separate audio
    pub keys: HashMap<String, [u8; 16]>,
}

#[derive(Clone)]
pub struct Item {
    pub file: String,
    pub url: Url,
    pub enc: Option<Enc>,
}

impl Plan {
    pub fn items(&self) -> Vec<Item> {
        let mut out = Vec::new();
        for (ti, t) in self.tracks.iter().enumerate() {
            if let Some(u) = &t.init {
                out.push(Item {
                    file: format!("t{ti}_init.seg"),
                    url: u.clone(),
                    enc: None,
                });
            }
            for (i, s) in t.segments.iter().enumerate() {
                out.push(Item {
                    file: format!("t{ti}_{i:06}.seg"),
                    url: s.url.clone(),
                    enc: s.enc.clone(),
                });
            }
        }
        out
    }

    fn track_files(&self, ti: usize) -> Vec<String> {
        let t = &self.tracks[ti];
        let mut v = Vec::new();
        if t.init.is_some() {
            v.push(format!("t{ti}_init.seg"));
        }
        for i in 0..t.segments.len() {
            v.push(format!("t{ti}_{i:06}.seg"));
        }
        v
    }
}

// ---------- live progress of a stream download ----------

pub struct StreamState {
    pub bytes: AtomicU64, // bytes of finished segments
    pub done: AtomicU64,  // finished segments
    pub total: AtomicU64, // all segments (0 until planned)
    pub tmp: PathBuf,     // folder holding the segment files
    pub plan: Mutex<Option<Plan>>,
    pub extract: bool,         // true = downloaded by yt-dlp instead of segment by segment
    pub fixed_total: AtomicU64, // known total size for extractor downloads (0 = unknown)
}

impl StreamState {
    pub fn new(tmp: PathBuf) -> Self {
        Self {
            bytes: AtomicU64::new(0),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            tmp,
            plan: Mutex::new(None),
            extract: false,
            fixed_total: AtomicU64::new(0),
        }
    }

    /// Rebuilds progress after an app restart from what is on disk.
    pub fn restore(tmp: PathBuf, final_path: &Path, finished: bool) -> Self {
        let s = Self::new(tmp);
        if finished {
            let size = std::fs::metadata(final_path).map(|m| m.len()).unwrap_or(0);
            s.bytes.store(size, Ordering::Relaxed);
            s.fixed_total.store(size, Ordering::Relaxed);
            s.done.store(1, Ordering::Relaxed);
            s.total.store(1, Ordering::Relaxed);
        } else if let Ok(rd) = std::fs::read_dir(&s.tmp) {
            let (mut b, mut n) = (0u64, 0u64);
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().ends_with(".seg") {
                    if let Ok(m) = e.metadata() {
                        b += m.len();
                        n += 1;
                    }
                }
            }
            s.bytes.store(b, Ordering::Relaxed);
            s.done.store(n, Ordering::Relaxed);
        }
        s
    }

    /// Total size guessed from the segments finished so far.
    pub fn estimate(&self) -> Option<u64> {
        if self.extract {
            let fixed = self.fixed_total.load(Ordering::Relaxed);
            return if fixed > 0 {
                Some(fixed.max(self.bytes.load(Ordering::Relaxed)))
            } else {
                None
            };
        }
        let done = self.done.load(Ordering::Relaxed);
        let total = self.total.load(Ordering::Relaxed);
        if done == 0 || total == 0 {
            return None;
        }
        Some((self.bytes.load(Ordering::Relaxed) as u128 * total as u128 / done as u128) as u64)
    }
}

// ---------- network helpers ----------

async fn get_bytes(client: &Client, url: &Url) -> Result<Vec<u8>, String> {
    let fut = async {
        let r = client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        let b = r.bytes().await.map_err(|e| e.to_string())?;
        Ok::<Vec<u8>, String>(b.to_vec())
    };
    tokio::time::timeout(Duration::from_secs(60), fut)
        .await
        .map_err(|_| format!("timed out: {url}"))?
}

async fn get_text(client: &Client, url: &Url) -> Result<String, String> {
    let b = get_bytes(client, url).await?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

// ---------- playlist parsing ----------

/// Parses `KEY=value,KEY2="quoted,value"` attribute lists.
fn attrs(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let (mut key, mut val) = (String::new(), String::new());
    let (mut in_key, mut quoted) = (true, false);
    for c in s.chars() {
        match c {
            '=' if in_key => in_key = false,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                if !key.is_empty() {
                    out.insert(key.trim().to_string(), val.clone());
                }
                key.clear();
                val.clear();
                in_key = true;
            }
            _ => {
                if in_key {
                    key.push(c)
                } else {
                    val.push(c)
                }
            }
        }
    }
    if !key.is_empty() {
        out.insert(key.trim().to_string(), val);
    }
    out
}

fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let h = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    if h.len() > 32 {
        return None;
    }
    let h = format!("{:0>32}", h);
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

struct Variant {
    uri: Url,
    bandwidth: u64,
    audio: Option<String>,
    height: u32,
}

struct Audio {
    group: String,
    uri: Option<Url>,
    default: bool,
}

fn parse_master(text: &str, base: &Url) -> (Vec<Variant>, Vec<Audio>) {
    let mut variants = Vec::new();
    let mut audios = Vec::new();
    let mut pending: Option<(u64, Option<String>, u32)> = None;

    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attrs(v);
            let bw = a.get("BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            let height = a
                .get("RESOLUTION")
                .and_then(|r| r.split('x').nth(1))
                .and_then(|h| h.trim().parse().ok())
                .unwrap_or(0);
            pending = Some((bw, a.get("AUDIO").cloned(), height));
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = attrs(v);
            if a.get("TYPE").map(String::as_str) == Some("AUDIO") {
                audios.push(Audio {
                    group: a.get("GROUP-ID").cloned().unwrap_or_default(),
                    uri: a.get("URI").and_then(|u| base.join(u).ok()),
                    default: a.get("DEFAULT").map(String::as_str) == Some("YES"),
                });
            }
        } else if !line.starts_with('#') {
            if let Some((bandwidth, audio, height)) = pending.take() {
                if let Ok(uri) = base.join(line) {
                    variants.push(Variant { uri, bandwidth, audio, height });
                }
            }
        }
    }
    (variants, audios)
}

/// Best variant that fits under the height limit (or the smallest one if all are taller).
fn pick(variants: &[Variant], max_height: u32) -> Option<&Variant> {
    variants
        .iter()
        .filter(|v| max_height == 0 || v.height == 0 || v.height <= max_height)
        .max_by_key(|v| v.bandwidth)
        .or_else(|| variants.iter().min_by_key(|v| v.height))
}

fn parse_media(text: &str, base: &Url) -> Result<Track, String> {
    let mut segs: Vec<Seg> = Vec::new();
    let mut init: Option<Url> = None;
    let mut key: Option<(Url, Option<[u8; 16]>)> = None;
    let mut media_seq: u64 = 0;
    let mut ended = false;

    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_seq = v.trim().parse().unwrap_or(0);
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            return Err("byte-range playlists aren't supported yet".into());
        } else if let Some(v) = line.strip_prefix("#EXT-X-MAP:") {
            let a = attrs(v);
            if a.contains_key("BYTERANGE") {
                return Err("byte-range playlists aren't supported yet".into());
            }
            if let Some(u) = a.get("URI") {
                init = Some(base.join(u).map_err(|e| e.to_string())?);
            }
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            let a = attrs(v);
            match a.get("METHOD").map(String::as_str) {
                None | Some("NONE") => key = None,
                Some("AES-128") => {
                    if a.get("KEYFORMAT").map_or(false, |f| f != "identity") {
                        return Err("this stream is DRM-protected".into());
                    }
                    let uri = a.get("URI").ok_or("the encryption key has no address")?;
                    key = Some((
                        base.join(uri).map_err(|e| e.to_string())?,
                        a.get("IV").and_then(|s| parse_iv(s)),
                    ));
                }
                Some(m) => return Err(format!("unsupported encryption: {m}")),
            }
        } else if line.starts_with('#') {
            // other tags aren't needed
        } else {
            let seq = media_seq + segs.len() as u64;
            let enc = key.as_ref().map(|(uri, iv)| Enc {
                key_uri: uri.clone(),
                iv: iv.unwrap_or_else(|| (seq as u128).to_be_bytes()),
            });
            segs.push(Seg {
                url: base.join(line).map_err(|e| e.to_string())?,
                enc,
            });
        }
    }

    if !ended {
        return Err("live streams aren't supported yet".into());
    }
    if segs.is_empty() {
        return Err("the playlist has no segments".into());
    }
    let ext = if init.is_some() { "mp4" } else { "ts" };
    Ok(Track { init, segments: segs, ext })
}

async fn load_track(client: &Client, url: &Url) -> Result<Track, String> {
    let text = get_text(client, url).await?;
    parse_media(&text, url)
}

/// Reads the playlist (picking the best quality) and fetches encryption keys.
pub async fn build_plan(client: &Client, url: &str, max_height: u32) -> Result<Plan, String> {
    let base = Url::parse(url).map_err(|e| e.to_string())?;
    let text = get_text(client, &base).await?;
    if text.contains("<MPD") {
        return crate::dash::build_dash(&text, &base, max_height);
    }
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("that link isn't a stream playlist".into());
    }

    let mut tracks = Vec::new();
    if text.contains("#EXT-X-STREAM-INF") {
        let (variants, audios) = parse_master(&text, &base);
        let best = pick(&variants, max_height).ok_or("the playlist has no streams")?;
        tracks.push(load_track(client, &best.uri).await?);

        if let Some(group) = &best.audio {
            let pick = audios
                .iter()
                .filter(|a| &a.group == group && a.uri.is_some())
                .max_by_key(|a| a.default);
            if let Some(uri) = pick.and_then(|a| a.uri.as_ref()) {
                tracks.push(load_track(client, uri).await?);
            }
        }
    } else {
        tracks.push(parse_media(&text, &base)?);
    }

    let mut keys: HashMap<String, [u8; 16]> = HashMap::new();
    for t in &tracks {
        for s in &t.segments {
            if let Some(e) = &s.enc {
                if !keys.contains_key(e.key_uri.as_str()) {
                    let bytes = get_bytes(client, &e.key_uri).await?;
                    let k: [u8; 16] = bytes
                        .try_into()
                        .map_err(|_| "unexpected encryption key size".to_string())?;
                    keys.insert(e.key_uri.as_str().to_string(), k);
                }
            }
        }
    }
    Ok(Plan { tracks, keys })
}

// ---------- segments ----------

fn decrypt(mut data: Vec<u8>, key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>, String> {
    use aes::Aes128;
    use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    let n = cbc::Decryptor::<Aes128>::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .map_err(|_| "could not decrypt a segment".to_string())?
        .len();
    data.truncate(n);
    Ok(data)
}

pub async fn fetch_segment(client: &Client, plan: &Plan, it: &Item) -> Result<Vec<u8>, String> {
    let data = get_bytes(client, &it.url).await?;
    match &it.enc {
        Some(enc) => {
            let key = plan
                .keys
                .get(enc.key_uri.as_str())
                .ok_or("missing encryption key")?;
            decrypt(data, key, &enc.iv)
        }
        None => Ok(data),
    }
}

// ---------- joining ----------

/// Appends a track's segment files into one file ffmpeg can read.
pub async fn concat_track(plan: &Plan, ti: usize, tmp: &Path) -> Result<PathBuf, String> {
    let ext = plan.tracks[ti].ext;
    let out_path = tmp.join(format!("track{ti}.{ext}"));
    let mut out = tokio::fs::File::create(&out_path)
        .await
        .map_err(|e| e.to_string())?;
    for name in plan.track_files(ti) {
        let mut f = tokio::fs::File::open(tmp.join(&name))
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        tokio::io::copy(&mut f, &mut out)
            .await
            .map_err(|e| e.to_string())?;
    }
    out.flush().await.map_err(|e| e.to_string())?;
    Ok(out_path)
}

pub fn find_ffmpeg() -> PathBuf {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(name);
            if p.exists() {
                return p;
            }
            let resource = dir.join("resources").join("ffmpeg").join(name);
            if resource.is_file() {
                return resource;
            }
        }
    }
    let development_resource = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("ffmpeg")
        .join(name);
    if development_resource.is_file() {
        return development_resource;
    }
    PathBuf::from("ffmpeg") // fall back to PATH
}

/// Copies (never re-encodes) the tracks into a single .mp4.
pub async fn mux(inputs: &[PathBuf], out: &Path) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(find_ffmpeg());
    cmd.args(["-y", "-nostdin", "-v", "error"]);
    for i in inputs {
        cmd.arg("-i").arg(i);
    }
    if inputs.len() > 1 {
        cmd.args(["-map", "0:v:0", "-map", "1:a:0"]);
    } else {
        cmd.args(["-map", "0:v?", "-map", "0:a?"]);
    }
    cmd.args(["-c", "copy", "-movflags", "+faststart"]).arg(out);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window

    let output = cmd.output().await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "FFmpeg is missing. Repair or reinstall Veloce to restore its bundled download tools."
                .to_string()
        } else {
            format!("could not run ffmpeg: {e}")
        }
    })?;

    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        Err(format!("ffmpeg failed: {last}"))
    }
}
