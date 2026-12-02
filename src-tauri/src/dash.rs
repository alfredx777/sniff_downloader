use crate::hls::{Plan, Seg, Track};
use reqwest::Url;
use roxmltree::{Document, Node};
use std::collections::HashMap;

const MAX_SEGMENTS: u64 = 200_000;
const DRM: &str = "this stream is DRM-protected";

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn children_named<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Vec<Node<'a, 'i>> {
    n.children()
        .filter(|c| c.is_element() && c.tag_name().name() == name)
        .collect()
}

/// A <BaseURL> inside `n` (if any) changes the address everything below it is relative to.
fn base_of(n: Node<'_, '_>, current: &Url) -> Url {
    match child(n, "BaseURL").and_then(|b| b.text()) {
        Some(t) => current.join(t.trim()).unwrap_or_else(|_| current.clone()),
        None => current.clone(),
    }
}

/// "PT1H2M3.5S" -> seconds
fn parse_duration(s: &str) -> Option<f64> {
    let s = s.strip_prefix('P')?;
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let mut total = 0.0;
    for (part, in_time) in [(date, false), (time, true)] {
        let mut num = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                num.push(c);
            } else {
                let v: f64 = num.parse().ok()?;
                num.clear();
                total += match (c, in_time) {
                    ('D', false) => v * 86_400.0,
                    ('H', true) => v * 3_600.0,
                    ('M', true) => v * 60.0,
                    ('S', true) => v,
                    _ => return None,
                };
            }
        }
    }
    Some(total)
}

fn pad(n: u64, fmt: Option<&str>) -> String {
    let width = fmt
        .and_then(|f| f.trim_end_matches('d').trim_start_matches('0').parse::<usize>().ok())
        .unwrap_or(0);
    format!("{n:0>width$}")
}

/// Fills in $Number$, $Time$, $Bandwidth$, $RepresentationID$ (and $Number%05d$ style padding).
fn fill(template: &str, id: &str, bandwidth: u64, number: u64, time: u64) -> String {
    let mut out = String::new();
    for (i, part) in template.split('$').enumerate() {
        if i % 2 == 0 {
            out.push_str(part);
        } else if part.is_empty() {
            out.push('$'); // "$$" is an escaped dollar sign
        } else {
            let (name, fmt) = match part.split_once('%') {
                Some((n, f)) => (n, Some(f)),
                None => (part, None),
            };
            match name {
                "RepresentationID" => out.push_str(id),
                "Bandwidth" => out.push_str(&bandwidth.to_string()),
                "Number" => out.push_str(&pad(number, fmt)),
                "Time" => out.push_str(&pad(time, fmt)),
                _ => {}
            }
        }
    }
    out
}

struct Cand<'a, 'i> {
    rep: Node<'a, 'i>,
    aset: Node<'a, 'i>,
    bandwidth: u64,
    mp4: bool,
    height: u32,
    base: Url,
}

/// Highest bandwidth, preferring MP4 so the result joins cleanly into an .mp4.
fn best<'a, 'i>(mut v: Vec<Cand<'a, 'i>>, max_height: u32) -> Option<Cand<'a, 'i>> {
    if v.iter().any(|c| c.mp4) {
        v.retain(|c| c.mp4);
    }
    if max_height > 0 {
        if v.iter().any(|c| c.height == 0 || c.height <= max_height) {
            v.retain(|c| c.height == 0 || c.height <= max_height);
        } else {
            // everything is taller than the limit: take the smallest
            let min = v.iter().map(|c| c.height).min().unwrap_or(0);
            v.retain(|c| c.height == min);
        }
    }
    v.into_iter().max_by_key(|c| c.bandwidth)
}

fn make_track(c: &Cand<'_, '_>, period_dur: Option<f64>) -> Result<Track, String> {
    let (rep, aset) = (c.rep, c.aset);
    let base = base_of(rep, &c.base);
    let id = rep.attribute("id").unwrap_or("");
    let join = |s: &str| base.join(s).map_err(|e| e.to_string());

    // 1) SegmentTemplate: addresses are built from a pattern
    if let Some(t) = child(rep, "SegmentTemplate").or_else(|| child(aset, "SegmentTemplate")) {
        let media = t
            .attribute("media")
            .ok_or("the manifest has no segment address")?;
        let timescale: f64 = t
            .attribute("timescale")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0);
        let start_number: u64 = t
            .attribute("startNumber")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let init = match t.attribute("initialization") {
            Some(i) => Some(join(&fill(i, id, c.bandwidth, 0, 0))?),
            None => None,
        };

        let mut segments = Vec::new();
        if let Some(tl) = child(t, "SegmentTimeline") {
            let limit = period_dur.map(|d| (d * timescale) as u64);
            let mut number = start_number;
            let mut time: u64 = 0;
            for s in children_named(tl, "S") {
                if let Some(t0) = s.attribute("t").and_then(|v| v.parse::<u64>().ok()) {
                    time = t0;
                }
                let d: u64 = s
                    .attribute("d")
                    .and_then(|v| v.parse().ok())
                    .filter(|d| *d > 0)
                    .ok_or("the manifest has a bad segment timeline")?;
                let r: i64 = s.attribute("r").and_then(|v| v.parse().ok()).unwrap_or(0);
                let count = if r >= 0 {
                    r as u64 + 1
                } else {
                    // repeats until the end of the period
                    let end = limit.ok_or("can't tell how long the stream is")?;
                    if end <= time {
                        1
                    } else {
                        (end - time + d - 1) / d
                    }
                };
                if segments.len() as u64 + count > MAX_SEGMENTS {
                    return Err("the stream has too many segments".into());
                }
                for _ in 0..count {
                    segments.push(Seg {
                        url: join(&fill(media, id, c.bandwidth, number, time))?,
                        enc: None,
                    });
                    number += 1;
                    time += d;
                }
            }
        } else {
            let units: f64 = t
                .attribute("duration")
                .and_then(|v| v.parse().ok())
                .filter(|d: &f64| *d > 0.0)
                .ok_or("the manifest has no segment length")?;
            let total = period_dur.ok_or("can't tell how long the stream is")?;
            let count = (total * timescale / units).ceil() as u64;
            if count > MAX_SEGMENTS {
                return Err("the stream has too many segments".into());
            }
            for i in 0..count {
                let time = (i as f64 * units) as u64;
                segments.push(Seg {
                    url: join(&fill(media, id, c.bandwidth, start_number + i, time))?,
                    enc: None,
                });
            }
        }
        if segments.is_empty() {
            return Err("the manifest has no segments".into());
        }
        return Ok(Track { init, segments, ext: "mp4" });
    }

    // 2) SegmentList: every address is written out
    if let Some(l) = child(rep, "SegmentList").or_else(|| child(aset, "SegmentList")) {
        let init = match child(l, "Initialization").and_then(|n| n.attribute("sourceURL")) {
            Some(u) => Some(join(u)?),
            None => None,
        };
        let mut segments = Vec::new();
        for s in children_named(l, "SegmentURL") {
            if s.attribute("mediaRange").is_some() {
                return Err("byte-range streams aren't supported yet".into());
            }
            let m = s.attribute("media").ok_or("a segment has no address")?;
            segments.push(Seg { url: join(m)?, enc: None });
        }
        if segments.is_empty() {
            return Err("the manifest has no segments".into());
        }
        return Ok(Track { init, segments, ext: "mp4" });
    }

    // 3) a single file (on-demand profile): just download it whole
    if child(rep, "BaseURL").is_some() || child(aset, "BaseURL").is_some() {
        return Ok(Track {
            init: None,
            segments: vec![Seg { url: base.clone(), enc: None }],
            ext: "mp4",
        });
    }
    Err("this manifest layout isn't supported yet".into())
}

pub fn build_dash(text: &str, mpd_url: &Url, max_height: u32) -> Result<Plan, String> {
    let doc = Document::parse(text)
        .map_err(|e| format!("could not read the DASH manifest: {e}"))?;
    let mpd = doc.root_element();
    if mpd.attribute("type") == Some("dynamic") {
        return Err("live streams aren't supported yet".into());
    }

    let periods = children_named(mpd, "Period");
    if periods.is_empty() {
        return Err("the manifest has no content".into());
    }
    if periods.len() > 1 {
        return Err("streams with several periods aren't supported yet".into());
    }
    let period = periods[0];
    let period_dur = period
        .attribute("duration")
        .and_then(parse_duration)
        .or_else(|| {
            mpd.attribute("mediaPresentationDuration")
                .and_then(parse_duration)
        });
    let period_base = base_of(period, &base_of(mpd, mpd_url));

    let mut video = Vec::new();
    let mut audio = Vec::new();
    for aset in children_named(period, "AdaptationSet") {
        if child(aset, "ContentProtection").is_some() {
            return Err(DRM.into());
        }
        let aset_base = base_of(aset, &period_base);
        for rep in children_named(aset, "Representation") {
            if child(rep, "ContentProtection").is_some() {
                return Err(DRM.into());
            }
            let ct = rep
                .attribute("contentType")
                .or(aset.attribute("contentType"))
                .unwrap_or("");
            let mime = rep
                .attribute("mimeType")
                .or(aset.attribute("mimeType"))
                .unwrap_or("");
            let cand = Cand {
                rep,
                aset,
                bandwidth: rep
                    .attribute("bandwidth")
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(0),
                mp4: mime.contains("mp4"),
                height: rep
                    .attribute("height")
                    .or(aset.attribute("height"))
                    .and_then(|h| h.parse().ok())
                    .unwrap_or(0),
                base: aset_base.clone(),
            };
            if ct == "video" || mime.starts_with("video/") {
                video.push(cand);
            } else if ct == "audio" || mime.starts_with("audio/") {
                audio.push(cand);
            }
        }
    }

    let mut tracks = Vec::new();
    for c in [best(video, max_height), best(audio, 0)].into_iter().flatten() {
        tracks.push(make_track(&c, period_dur)?);
    }
    if tracks.is_empty() {
        return Err("no playable video or audio found in the manifest".into());
    }
    Ok(Plan {
        tracks,
        keys: HashMap::new(),
    })
}