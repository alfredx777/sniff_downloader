use crate::db::Db;
use crate::settings::SettingsState;
use crate::hls::{self, StreamState};
use crate::ytdlp;
use futures_util::StreamExt;
use reqwest::{header, Client, StatusCode};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::SeekFrom,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncSeekExt, AsyncWriteExt},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const WEBPAGE: &str = "__webpage__";
const MIN_SEGMENT_SIZE: u64 = 1_000_000;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

#[derive(Clone, Serialize)]
pub struct Progress {
    id: u32,
    name: String,
    url: String,
    file_exists: bool,
    downloaded: u64,
    total: Option<u64>,
    speed: u64,
    status: String,
}

struct Segment {
    start: u64,
    end: u64, // inclusive
    done: AtomicU64,
}

struct Job {
    id: u32,
    url: String,
    path: PathBuf,
    total: Option<u64>,
    ranged: bool,
    segments: Vec<Arc<Segment>>,
    client: Client,
    token: Mutex<CancellationToken>,
    running: AtomicBool,
    status: Mutex<String>,
    stream: Option<Arc<StreamState>>,
    max_height: Option<u32>,
}

impl Job {
    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn done_vec(&self) -> Vec<u64> {
        self.segments
            .iter()
            .map(|s| s.done.load(Ordering::Relaxed))
            .collect()
    }

    fn downloaded(&self) -> u64 {
        if let Some(s) = &self.stream {
            return s.bytes.load(Ordering::Relaxed);
        }
        self.segments
            .iter()
            .map(|s| s.done.load(Ordering::Relaxed))
            .sum()
    }

    fn snapshot(&self, speed: u64) -> Progress {
        Progress {
            id: self.id,
            name: self.name(),
            url: self.url.clone(),
            file_exists: self.path.exists(),
            downloaded: self.downloaded(),
            total: match &self.stream {
                Some(s) => s.estimate(),
                None => self.total,
            },
            speed,
            status: self.status.lock().unwrap().clone(),
        }
    }
}

#[derive(Default)]
pub struct Downloads {
    jobs: Mutex<HashMap<u32, Arc<Job>>>,
}

impl Downloads {
    fn get(&self, id: u32) -> Result<Arc<Job>, String> {
        self.jobs
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| "unknown download".to_string())
    }
}

fn emit(app: &AppHandle, job: &Job, speed: u64) {
    app.emit("download-progress", job.snapshot(speed)).ok();
}

/// Starts queued downloads while there is room for more active ones.
pub fn schedule(app: &AppHandle) {
    let settings = app.state::<SettingsState>().get();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if settings.schedule_at.map_or(false, |start| now_ms < start) {
        return;
    }
    let state = app.state::<Downloads>();
    let (mut active, mut queued) = {
        let jobs = state.jobs.lock().unwrap();
        let active = jobs
            .values()
            .filter(|j| j.running.load(Ordering::SeqCst))
            .count();
        let queued: Vec<Arc<Job>> = jobs
            .values()
            .filter(|j| {
                !j.running.load(Ordering::SeqCst) && *j.status.lock().unwrap() == "queued"
            })
            .cloned()
            .collect();
        (active, queued)
    };
    queued.sort_by_key(|j| j.id);
    let max_active = settings.max_active as usize;

    for job in queued {
        if active >= max_active {
            break;
        }
        if job.running.swap(true, Ordering::SeqCst) {
            continue;
        }
        active += 1;
        let token = CancellationToken::new();
        *job.token.lock().unwrap() = token.clone();
        let extract = job.stream.as_ref().map_or(false, |s| s.extract);
        if extract {
            tauri::async_runtime::spawn(run_extract_job(app.clone(), job, token));
        } else if job.stream.is_some() {
            tauri::async_runtime::spawn(run_stream_job(app.clone(), job, token));
        } else {
            tauri::async_runtime::spawn(run_job(app.clone(), job, token));
        }
    }
}

fn make_client(headers: &HashMap<String, String>) -> Result<Client, String> {
    let mut map = header::HeaderMap::new();
    let mut ua = USER_AGENT.to_string();
    for (k, v) in headers {
        let lk = k.to_ascii_lowercase();
        if lk == "user-agent" {
            ua = v.clone();
            continue;
        }
        // headers we control ourselves, or that would break segmented downloads
        if ["range", "host", "content-length", "accept-encoding", "connection"]
            .contains(&lk.as_str())
        {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            header::HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    Client::builder()
        .user_agent(ua)
        .default_headers(map)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

/// Cleans a filename and avoids overwriting existing files.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .map(|c| {
            if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = if clean.trim().is_empty() || clean.chars().all(|c| c == '.') {
        "download.bin".to_string()
    } else {
        clean
    };

    let p = Path::new(&clean);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| clean.clone());
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    let mut path = dir.join(&clean);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

fn download_dir_for(app: &AppHandle, directory: Option<&str>) -> Result<PathBuf, String> {
    if let Some(directory) = directory.map(str::trim).filter(|d| !d.is_empty()) {
        let path = PathBuf::from(directory);
        std::fs::create_dir_all(&path).map_err(|e| format!("can't use that folder: {e}"))?;
        Ok(path)
    } else {
        crate::settings::download_dir(app)
    }
}

/// Returns (total size, server supports ranges).
async fn probe(client: &Client, url: &str) -> Result<(Option<u64>, bool), String> {
    let resp = client
        .get(url)
        .header(header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let is_html = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map_or(false, |v| v.to_ascii_lowercase().starts_with("text/html"));
    if is_html {
        return Err(WEBPAGE.to_string());
    }

    if resp.status() == StatusCode::PARTIAL_CONTENT {
        let total = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.rsplit('/').next())
            .and_then(|s| s.trim().parse::<u64>().ok());
        return Ok((total, total.is_some()));
    }

    let resp = resp.error_for_status().map_err(|e| e.to_string())?;
    Ok((resp.content_length(), false))
}

fn split(total: u64, max_segments: u64) -> Vec<Arc<Segment>> {
    let n = (total / MIN_SEGMENT_SIZE).clamp(1, max_segments);
    let size = total / n;
    (0..n)
        .map(|i| {
            let start = i * size;
            let end = if i == n - 1 { total - 1 } else { start + size - 1 };
            Arc::new(Segment {
                start,
                end,
                done: AtomicU64::new(0),
            })
        })
        .collect()
}

async fn run_segment(job: &Job, seg: &Segment, token: &CancellationToken) -> Result<(), String> {
    if !job.ranged {
        seg.done.store(0, Ordering::Relaxed); // can't resume, start over
    }
    let pos = seg.start + seg.done.load(Ordering::Relaxed);
    if job.ranged && pos > seg.end {
        return Ok(()); // segment already finished
    }

    let mut req = job.client.get(&job.url);
    if job.ranged {
        req = req.header(header::RANGE, format!("bytes={}-{}", pos, seg.end));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    if job.ranged && resp.status() != StatusCode::PARTIAL_CONTENT {
        return Err("server ignored the range request".into());
    }

    let mut file = OpenOptions::new()
        .write(true)
        .open(&job.path)
        .await
        .map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(pos))
        .await
        .map_err(|e| e.to_string())?;

    let mut stream = resp.bytes_stream();
    let mut result: Result<(), String> = Ok(());
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            next = tokio::time::timeout(Duration::from_secs(30), stream.next()) => {
                match next {
                    Err(_) => { result = Err("connection stalled".to_string()); break; }
                    Ok(None) => break,
                    Ok(Some(Err(e))) => { result = Err(e.to_string()); break; }
                    Ok(Some(Ok(chunk))) => {
                        if let Err(e) = file.write_all(&chunk).await {
                            result = Err(e.to_string());
                            break;
                        }
                        seg.done.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                        crate::settings::throttle(chunk.len() as u64).await;
                    }
                }
            }
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    result
}

async fn segment_with_retry(
    job: Arc<Job>,
    seg: Arc<Segment>,
    token: CancellationToken,
) -> Result<(), String> {
    let mut attempt = 0u64;
    loop {
        match run_segment(&job, &seg, &token).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                attempt += 1;
                if attempt > 3 || token.is_cancelled() {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(2 * attempt)).await;
            }
        }
    }
}

async fn run_job(app: AppHandle, job: Arc<Job>, token: CancellationToken) {
    *job.status.lock().unwrap() = "downloading".to_string();
    emit(&app, &job, 0);

    let mut set = JoinSet::new();
    for seg in &job.segments {
        set.spawn(segment_with_retry(job.clone(), seg.clone(), token.clone()));
    }

    let mut error: Option<String> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    let mut last_bytes = job.downloaded();
    let mut last_time = Instant::now();
    let mut last_save = Instant::now();

    loop {
        tokio::select! {
            res = set.join_next() => {
                match res {
                    None => break,
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(e))) => { error.get_or_insert(e); token.cancel(); }
                    Some(Err(e)) => { error.get_or_insert(e.to_string()); token.cancel(); }
                }
            }
            _ = ticker.tick() => {
                let now = job.downloaded();
                let secs = last_time.elapsed().as_secs_f64().max(0.001);
                let speed = (now.saturating_sub(last_bytes) as f64 / secs) as u64;
                last_bytes = now;
                last_time = Instant::now();
                emit(&app, &job, speed);

                if last_save.elapsed() >= Duration::from_secs(1) {
                    app.state::<Db>()
                        .save_progress(job.id, "downloading", &job.done_vec())
                        .ok();
                    last_save = Instant::now();
                }
            }
        }
    }

    let status = if let Some(e) = error {
        format!("error: {e}")
    } else if job
        .total
        .map_or(!token.is_cancelled(), |t| job.downloaded() >= t)
    {
        "done".to_string()
    } else {
        "paused".to_string()
    };

    *job.status.lock().unwrap() = status.clone();
    job.running.store(false, Ordering::SeqCst);
    app.state::<Db>()
        .save_progress(job.id, &status, &job.done_vec())
        .ok();
    emit(&app, &job, 0);
    schedule(&app);
}

#[tauri::command]
pub async fn start_download(
    app: AppHandle,
    url: String,
    filename: String,
) -> Result<u32, String> {
    add_download(&app, url, filename, HashMap::new(), None).await
}

#[tauri::command]
pub async fn start_playlist_download(
    app: AppHandle,
    url: String,
    filename: String,
    directory: Option<String>,
) -> Result<u32, String> {
    add_download_with_options(
        &app,
        url,
        filename,
        HashMap::new(),
        None,
        directory,
        true,
        None,
    )
    .await
}

// ---------- HLS streams ----------

const STREAM_WORKERS: usize = 8;

enum StreamEnd {
    Done,
    Paused,
}

async fn add_stream(
    app: &AppHandle,
    url: String,
    filename: String,
    headers: HashMap<String, String>,
    directory: Option<String>,
    start_now: bool,
) -> Result<u32, String> {
    let state = app.state::<Downloads>();
    let db = app.state::<Db>();
    let dir = download_dir_for(app, directory.as_deref())?;

    // streams always end up as .mp4
    let mut name = filename.trim().to_string();
    let lc = name.to_ascii_lowercase();
    if lc.ends_with(".m3u8") {
        name.truncate(name.len() - 5);
    } else if lc.ends_with(".mpd") {
        name.truncate(name.len() - 4);
    }
    if !name.to_ascii_lowercase().ends_with(".mp4") {
        name.push_str(".mp4");
    }
    let path = unique_path(&dir, &name);

    let client = make_client(&headers)?;
    // fail early (live stream, DRM, bad link) before anything is created
    let plan = hls::build_plan(&client, &url, app.state::<SettingsState>().get().max_height).await?;

    let id = db
        .insert_download(&url, &path.to_string_lossy(), None, false, &[], &headers, "hls")
        .map_err(|e| e.to_string())?;
    let initial_status = if start_now { "queued" } else { "paused" };
    db.save_progress(id, initial_status, &[]).ok();

    let st = Arc::new(StreamState::new(dir.join(format!(".veloce-temp-{id}"))));
    st.total
        .store(plan.items().len() as u64, Ordering::Relaxed);
    *st.plan.lock().unwrap() = Some(plan);

    let job = Arc::new(Job {
        id,
        url,
        path,
        total: None,
        ranged: false,
        segments: Vec::new(),
        client,
        token: Mutex::new(CancellationToken::new()),
        running: AtomicBool::new(false),
        status: Mutex::new(initial_status.to_string()),
        stream: Some(st),
        max_height: None,
    });
    state.jobs.lock().unwrap().insert(id, job.clone());
    emit(app, &job, 0);
    if start_now {
        schedule(app);
    }
    Ok(id)
}

async fn fetch_item(
    client: &Client,
    plan: &hls::Plan,
    st: &StreamState,
    it: hls::Item,
) -> Result<(), String> {
    let mut attempt = 0u64;
    loop {
        match hls::fetch_segment(client, plan, &it).await {
            Ok(data) => {
                // write under a temporary name so a half-written file never counts as done
                let part = st.tmp.join(format!("{}.part", it.file));
                tokio::fs::write(&part, &data)
                    .await
                    .map_err(|e| e.to_string())?;
                tokio::fs::rename(&part, st.tmp.join(&it.file))
                    .await
                    .map_err(|e| e.to_string())?;
                st.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
                st.done.fetch_add(1, Ordering::Relaxed);
                crate::settings::throttle(data.len() as u64).await;
                return Ok(());
            }
            Err(e) => {
                attempt += 1;
                if attempt > 3 {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(2 * attempt)).await;
            }
        }
    }
}

async fn stream_download(
    app: &AppHandle,
    job: &Arc<Job>,
    st: &Arc<StreamState>,
    token: &CancellationToken,
) -> Result<StreamEnd, String> {
    // the first run reuses the plan made when the download was added
    let cached = st.plan.lock().unwrap().take();
    let plan = Arc::new(match cached {
        Some(p) => p,
        None => {
            let max_height = app.state::<SettingsState>().get().max_height;
            hls::build_plan(&job.client, &job.url, max_height).await?
        }
    });
    tokio::fs::create_dir_all(&st.tmp)
        .await
        .map_err(|e| e.to_string())?;

    // skip segments that are already on disk (resume)
    let items = plan.items();
    st.total.store(items.len() as u64, Ordering::Relaxed);
    let (mut bytes, mut done) = (0u64, 0u64);
    let mut todo = Vec::new();
    for it in items {
        match std::fs::metadata(st.tmp.join(&it.file)) {
            Ok(m) => {
                bytes += m.len();
                done += 1;
            }
            Err(_) => todo.push(it),
        }
    }
    st.bytes.store(bytes, Ordering::Relaxed);
    st.done.store(done, Ordering::Relaxed);

    let mut error: Option<String> = None;
    let mut paused = false;
    {
        let mut results = futures_util::stream::iter(todo)
            .map(|it| {
                let client = job.client.clone();
                let plan = plan.clone();
                let st = st.clone();
                async move { fetch_item(&client, &plan, &st, it).await }
            })
            .buffer_unordered(STREAM_WORKERS);

        let mut ticker = tokio::time::interval(Duration::from_millis(250));
        let mut last_bytes = st.bytes.load(Ordering::Relaxed);
        let mut last_time = Instant::now();

        loop {
            tokio::select! {
                _ = token.cancelled() => { paused = true; break; }
                r = results.next() => match r {
                    None => break,
                    Some(Ok(())) => {}
                    Some(Err(e)) => { error = Some(e); break; }
                },
                _ = ticker.tick() => {
                    let now = st.bytes.load(Ordering::Relaxed);
                    let secs = last_time.elapsed().as_secs_f64().max(0.001);
                    let speed = (now.saturating_sub(last_bytes) as f64 / secs) as u64;
                    last_bytes = now;
                    last_time = Instant::now();
                    emit(app, job, speed);
                }
            }
        }
    } // leaving this block drops the stream, which cancels in-flight requests

    if let Some(e) = error {
        return Err(e);
    }
    if paused {
        return Ok(StreamEnd::Paused);
    }

    // all segments are on disk: join them into one playable file
    *job.status.lock().unwrap() = "processing".to_string();
    emit(app, job, 0);

    let mut inputs = Vec::new();
    for ti in 0..plan.tracks.len() {
        inputs.push(hls::concat_track(&plan, ti, &st.tmp).await?);
    }
    hls::mux(&inputs, &job.path).await?;

    let size = std::fs::metadata(&job.path).map(|m| m.len()).unwrap_or(0);
    std::fs::remove_dir_all(&st.tmp).ok();
    st.bytes.store(size, Ordering::Relaxed);
    st.done.store(1, Ordering::Relaxed);
    st.total.store(1, Ordering::Relaxed);
    Ok(StreamEnd::Done)
}

// ---------- extractor (yt-dlp) ----------

async fn add_extract(
    app: &AppHandle,
    url: String,
    filename: Option<String>,
    directory: Option<String>,
    start_now: bool,
    max_height: Option<u32>,
) -> Result<u32, String> {
    let state = app.state::<Downloads>();
    let db = app.state::<Db>();
    let dir = download_dir_for(app, directory.as_deref())?;

    // ask yt-dlp what this link is; fails early if it's unsupported, private, live...
    let max_height = max_height.unwrap_or(app.state::<SettingsState>().get().max_height);
    let info = ytdlp::probe(&url, max_height).await?;
    if info.live {
        return Err("live streams aren't supported yet".into());
    }
    let title = filename
        .and_then(|name| {
            let stem = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            (!stem.trim().is_empty()).then_some(stem)
        })
        .unwrap_or_else(|| info.title.chars().take(150).collect());
    let path = unique_path(&dir, &format!("{title}.{}", info.ext));

    let client = make_client(&HashMap::new())?;
    let id = db
        .insert_download(
            &url,
            &path.to_string_lossy(),
            None,
            false,
            &[],
            &HashMap::new(),
            "ytdlp",
        )
        .map_err(|e| e.to_string())?;
    let initial_status = if start_now { "queued" } else { "paused" };
    db.save_progress(id, initial_status, &[]).ok();

    let mut s = StreamState::new(dir.join(format!(".veloce-temp-{id}")));
    s.extract = true;
    s.fixed_total
        .store(info.size.unwrap_or(0), Ordering::Relaxed);
    let st = Arc::new(s);

    let job = Arc::new(Job {
        id,
        url,
        path,
        total: None,
        ranged: false,
        segments: Vec::new(),
        client,
        token: Mutex::new(CancellationToken::new()),
        running: AtomicBool::new(false),
        status: Mutex::new(initial_status.to_string()),
        stream: Some(st),
        max_height: Some(max_height),
    });
    state.jobs.lock().unwrap().insert(id, job.clone());
    emit(app, &job, 0);
    if start_now {
        schedule(app);
    }
    Ok(id)
}

async fn extract_download(
    app: &AppHandle,
    job: &Arc<Job>,
    st: &Arc<StreamState>,
    token: &CancellationToken,
) -> Result<bool, String> {
    tokio::fs::create_dir_all(&st.tmp)
        .await
        .map_err(|e| e.to_string())?;

    let max_height = job
        .max_height
        .unwrap_or(app.state::<SettingsState>().get().max_height);
    let (app2, job2, st2) = (app.clone(), job.clone(), st.clone());
    let finished = ytdlp::download(&job.url, &st.tmp, token, max_height, move |ev| match ev {
        ytdlp::Event::Progress {
            downloaded,
            total,
            speed,
        } => {
            st2.bytes.store(downloaded, Ordering::Relaxed);
            if let Some(t) = total {
                if t > st2.fixed_total.load(Ordering::Relaxed) {
                    st2.fixed_total.store(t, Ordering::Relaxed);
                }
            }
            emit(&app2, &job2, speed);
        }
        ytdlp::Event::Processing => {
            *job2.status.lock().unwrap() = "processing".to_string();
            emit(&app2, &job2, 0);
        }
    })
    .await?;
    if !finished {
        return Ok(false);
    }

    let fin = ytdlp::find_final(&st.tmp)
        .ok_or("the download finished but the file wasn't found")?;
    if std::fs::rename(&fin, &job.path).is_err() {
        std::fs::copy(&fin, &job.path).map_err(|e| e.to_string())?;
    }
    let size = std::fs::metadata(&job.path).map(|m| m.len()).unwrap_or(0);
    std::fs::remove_dir_all(&st.tmp).ok();
    st.bytes.store(size, Ordering::Relaxed);
    st.fixed_total.store(size, Ordering::Relaxed);
    st.done.store(1, Ordering::Relaxed);
    st.total.store(1, Ordering::Relaxed);
    Ok(true)
}

async fn run_extract_job(app: AppHandle, job: Arc<Job>, token: CancellationToken) {
    let st = job.stream.clone().expect("extract job");
    *job.status.lock().unwrap() = "downloading".to_string();
    emit(&app, &job, 0);

    let status = match extract_download(&app, &job, &st, &token).await {
        Ok(true) => "done".to_string(),
        Ok(false) => "paused".to_string(),
        Err(e) => format!("error: {e}"),
    };

    *job.status.lock().unwrap() = status.clone();
    job.running.store(false, Ordering::SeqCst);
    app.state::<Db>().save_progress(job.id, &status, &[]).ok();
    emit(&app, &job, 0);
    schedule(&app);
}

async fn run_stream_job(app: AppHandle, job: Arc<Job>, token: CancellationToken) {
    let st = job.stream.clone().expect("stream job");
    *job.status.lock().unwrap() = "downloading".to_string();
    emit(&app, &job, 0);

    let status = match stream_download(&app, &job, &st, &token).await {
        Ok(StreamEnd::Done) => "done".to_string(),
        Ok(StreamEnd::Paused) => "paused".to_string(),
        Err(e) => format!("error: {e}"),
    };

    *job.status.lock().unwrap() = status.clone();
    job.running.store(false, Ordering::SeqCst);
    app.state::<Db>().save_progress(job.id, &status, &[]).ok();
    emit(&app, &job, 0);
    schedule(&app);
}

/// Shared by the UI command and the local HTTP server.
pub async fn add_download(
    app: &AppHandle,
    url: String,
    filename: String,
    headers: HashMap<String, String>,
    kind: Option<String>,
) -> Result<u32, String> {
    add_download_with_options(app, url, filename, headers, kind, None, true, None).await
}

pub async fn add_download_with_options(
    app: &AppHandle,
    url: String,
    filename: String,
    headers: HashMap<String, String>,
    kind: Option<String>,
    directory: Option<String>,
    start_now: bool,
    max_height: Option<u32>,
) -> Result<u32, String> {
    let path_lc = reqwest::Url::parse(&url)
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_default();
    if kind.as_deref() == Some("ytdlp") {
        return add_extract(app, url, Some(filename), directory, start_now, max_height).await;
    }
    let is_stream = matches!(kind.as_deref(), Some("hls") | Some("dash"))
        || path_lc.ends_with(".m3u8")
        || path_lc.ends_with(".mpd");
    if is_stream {
        return add_stream(app, url, filename, headers, directory, start_now).await;
    }
    let state = app.state::<Downloads>();
    let db = app.state::<Db>();
    let dir = download_dir_for(app, directory.as_deref())?;
    let path = unique_path(&dir, &filename);

    let client = make_client(&headers)?;
    // a web page (not a file): hand it to the extractor
    let (total, ranged) = match probe(&client, &url).await {
        Err(e) if e == WEBPAGE => {
            return add_extract(app, url, Some(filename), directory, start_now, max_height).await
        }
        other => other?,
    };

    let file = File::create(&path).await.map_err(|e| e.to_string())?;
    if let (Some(t), true) = (total, ranged) {
        file.set_len(t).await.map_err(|e| e.to_string())?; // preallocate
    }
    drop(file);

    let segments = match total {
        Some(t) if ranged => split(t, app.state::<SettingsState>().get().connections as u64),
        _ => vec![Arc::new(Segment {
            start: 0,
            end: total.map_or(u64::MAX, |t| t.saturating_sub(1)),
            done: AtomicU64::new(0),
        })],
    };

    let ranges: Vec<(u64, u64)> = segments.iter().map(|s| (s.start, s.end)).collect();
    let id = db
        .insert_download(&url, &path.to_string_lossy(), total, ranged, &ranges, &headers, "file")
        .map_err(|e| e.to_string())?;
    let initial_status = if start_now { "queued" } else { "paused" };
    db.save_progress(id, initial_status, &[]).ok();

    let job = Arc::new(Job {
        id,
        url,
        path,
        total,
        ranged,
        segments,
        client,
        token: Mutex::new(CancellationToken::new()),
        running: AtomicBool::new(false),
        status: Mutex::new(initial_status.to_string()),
        stream: None,
        max_height: None,
    });
    state.jobs.lock().unwrap().insert(id, job.clone());

    emit(&app, &job, 0);
    if start_now {
        schedule(&app);
    }
    Ok(id)
}

#[tauri::command]
pub fn pause_download(
    app: AppHandle,
    state: State<'_, Downloads>,
    id: u32,
) -> Result<(), String> {
    let job = state.get(id)?;
    if job.running.load(Ordering::SeqCst) {
        job.token.lock().unwrap().cancel();
    } else if *job.status.lock().unwrap() == "queued" {
        *job.status.lock().unwrap() = "paused".to_string();
        app.state::<Db>()
            .save_progress(id, "paused", &job.done_vec())
            .ok();
        emit(&app, &job, 0);
    }
    Ok(())
}

#[tauri::command]
pub fn resume_download(
    app: AppHandle,
    state: State<'_, Downloads>,
    id: u32,
) -> Result<(), String> {
    let job = state.get(id)?;
    if *job.status.lock().unwrap() == "done" {
        return Ok(());
    }

    // if the file was deleted while paused, the saved progress is useless
    if job.stream.is_none() && !job.path.exists() {
        for s in &job.segments {
            s.done.store(0, Ordering::Relaxed);
        }
        let f = std::fs::File::create(&job.path).map_err(|e| e.to_string())?;
        if let (Some(t), true) = (job.total, job.ranged) {
            f.set_len(t).map_err(|e| e.to_string())?;
        }
    }

    if job.running.load(Ordering::SeqCst) {
        return Err("download is still running".into());
    }
    *job.status.lock().unwrap() = "queued".to_string();
    emit(&app, &job, 0);
    schedule(&app);
    Ok(())
}

#[tauri::command]
pub fn pause_all(app: AppHandle, state: State<'_, Downloads>) {
    let jobs: Vec<Arc<Job>> = state.jobs.lock().unwrap().values().cloned().collect();
    for job in jobs {
        if job.running.load(Ordering::SeqCst) {
            job.token.lock().unwrap().cancel();
        } else if *job.status.lock().unwrap() == "queued" {
            *job.status.lock().unwrap() = "paused".to_string();
            app.state::<Db>()
                .save_progress(job.id, "paused", &job.done_vec())
                .ok();
            emit(&app, &job, 0);
        }
    }
}

#[tauri::command]
pub fn resume_all(app: AppHandle, state: State<'_, Downloads>) {
    let jobs: Vec<Arc<Job>> = state.jobs.lock().unwrap().values().cloned().collect();
    for job in jobs {
        let status = job.status.lock().unwrap().clone();
        if !(status == "paused" || status.starts_with("error"))
            || job.running.load(Ordering::SeqCst)
        {
            continue;
        }

        if job.stream.is_none() && !job.path.exists() {
            for segment in &job.segments {
                segment.done.store(0, Ordering::Relaxed);
            }
            if let Ok(file) = std::fs::File::create(&job.path) {
                if let (Some(total), true) = (job.total, job.ranged) {
                    let _ = file.set_len(total);
                }
            }
        }

        *job.status.lock().unwrap() = "queued".to_string();
        app.state::<Db>()
            .save_progress(job.id, "queued", &job.done_vec())
            .ok();
        emit(&app, &job, 0);
    }
    schedule(&app);
}

#[tauri::command]
pub async fn delete_download(
    state: State<'_, Downloads>,
    db: State<'_, Db>,
    id: u32,
    delete_file: bool,
) -> Result<(), String> {
    let job = state
        .jobs
        .lock()
        .unwrap()
        .remove(&id)
        .ok_or_else(|| "unknown download".to_string())?;

    job.token.lock().unwrap().cancel();
    // wait (up to 5s) for the workers to release the file
    for _ in 0..50 {
        if !job.running.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    db.delete_download(id).map_err(|e| e.to_string())?;
    if let Some(s) = &job.stream {
        std::fs::remove_dir_all(&s.tmp).ok();
    }
    if delete_file {
        std::fs::remove_file(&job.path).ok();
    }
    Ok(())
}

#[tauri::command]
pub fn open_download(
    app: AppHandle,
    state: State<'_, Downloads>,
    id: u32,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let job = state.get(id)?;
    app.opener()
        .open_path(job.path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_download(state: State<'_, Downloads>, id: u32) -> Result<(), String> {
    let job = state.get(id)?;
    tauri_plugin_opener::reveal_item_in_dir(&job.path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_downloads(state: State<'_, Downloads>) -> Vec<Progress> {
    let mut all: Vec<Progress> = state
        .jobs
        .lock()
        .unwrap()
        .values()
        .map(|j| j.snapshot(0))
        .collect();
    all.sort_by_key(|p| p.id);
    all
}

/// Called once at startup: loads saved downloads as paused jobs.
pub fn restore_downloads(app: &AppHandle) {
    let rows = match app.state::<Db>().load_all() {
        Ok(r) => r,
        Err(_) => return,
    };
    let state = app.state::<Downloads>();

    for row in rows {
        let segments: Vec<Arc<Segment>> = row
            .segments
            .iter()
            .map(|&(start, end, done)| {
                Arc::new(Segment {
                    start,
                    end,
                    done: AtomicU64::new(done),
                })
            })
            .collect();
        let status = if row.status == "done" { "done" } else { "paused" };
        let stream = if matches!(row.kind.as_deref(), Some("hls") | Some("ytdlp")) {
            let dir = Path::new(&row.path)
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_default();
            let temp_dir = dir.join(format!(".veloce-temp-{}", row.id));
            let legacy_temp_dir = dir.join(format!(".myidm-{}", row.id));
            if !temp_dir.exists() && legacy_temp_dir.exists() {
                let _ = std::fs::rename(&legacy_temp_dir, &temp_dir);
            }
            let mut s = StreamState::restore(
                temp_dir,
                Path::new(&row.path),
                status == "done",
            );
            s.extract = row.kind.as_deref() == Some("ytdlp");
            Some(Arc::new(s))
        } else {
            None
        };
        let job = Arc::new(Job {
            id: row.id,
            url: row.url,
            path: PathBuf::from(row.path),
            total: row.total,
            ranged: row.ranged,
            segments,
            client: match make_client(&row.headers) {
                Ok(c) => c,
                Err(_) => continue,
            },
            token: Mutex::new(CancellationToken::new()),
            running: AtomicBool::new(false),
            status: Mutex::new(status.to_string()),
            stream,
            max_height: None,
        });
        state.jobs.lock().unwrap().insert(row.id, job);
    }
}
