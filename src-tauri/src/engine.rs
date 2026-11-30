use crate::db::Db;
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
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncSeekExt, AsyncWriteExt},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const MAX_ACTIVE: usize = 3;
const MAX_SEGMENTS: u64 = 8;
const MIN_SEGMENT_SIZE: u64 = 1_000_000;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

#[derive(Clone, Serialize)]
pub struct Progress {
    id: u32,
    name: String,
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
        self.segments
            .iter()
            .map(|s| s.done.load(Ordering::Relaxed))
            .sum()
    }

    fn snapshot(&self, speed: u64) -> Progress {
        Progress {
            id: self.id,
            name: self.name(),
            downloaded: self.downloaded(),
            total: self.total,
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
fn schedule(app: &AppHandle) {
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

    for job in queued {
        if active >= MAX_ACTIVE {
            break;
        }
        if job.running.swap(true, Ordering::SeqCst) {
            continue;
        }
        active += 1;
        let token = CancellationToken::new();
        *job.token.lock().unwrap() = token.clone();
        tauri::async_runtime::spawn(run_job(app.clone(), job, token));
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

/// Returns (total size, server supports ranges).
async fn probe(client: &Client, url: &str) -> Result<(Option<u64>, bool), String> {
    let resp = client
        .get(url)
        .header(header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| e.to_string())?;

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

fn split(total: u64) -> Vec<Arc<Segment>> {
    let n = (total / MIN_SEGMENT_SIZE).clamp(1, MAX_SEGMENTS);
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
    add_download(&app, url, filename, HashMap::new()).await
}

/// Shared by the UI command and the local HTTP server.
pub async fn add_download(
    app: &AppHandle,
    url: String,
    filename: String,
    headers: HashMap<String, String>,
) -> Result<u32, String> {
    let state = app.state::<Downloads>();
    let db = app.state::<Db>();
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = unique_path(&dir, &filename);

    let client = make_client(&headers)?;
    let (total, ranged) = probe(&client, &url).await?;

    let file = File::create(&path).await.map_err(|e| e.to_string())?;
    if let (Some(t), true) = (total, ranged) {
        file.set_len(t).await.map_err(|e| e.to_string())?; // preallocate
    }
    drop(file);

    let segments = match total {
        Some(t) if ranged => split(t),
        _ => vec![Arc::new(Segment {
            start: 0,
            end: total.map_or(u64::MAX, |t| t.saturating_sub(1)),
            done: AtomicU64::new(0),
        })],
    };

    let ranges: Vec<(u64, u64)> = segments.iter().map(|s| (s.start, s.end)).collect();
    let id = db
        .insert_download(&url, &path.to_string_lossy(), total, ranged, &ranges, &headers)
        .map_err(|e| e.to_string())?;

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
        status: Mutex::new("queued".to_string()),
    });
    state.jobs.lock().unwrap().insert(id, job.clone());

    emit(&app, &job, 0);
    schedule(&app);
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
    if !job.path.exists() {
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
        });
        state.jobs.lock().unwrap().insert(row.id, job);
    }
}