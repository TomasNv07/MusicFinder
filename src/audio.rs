//! System-audio (WASAPI loopback) capture + Shazam recognition worker.
//!
//! The stream stays open and we try to identify on a rolling buffer: first after
//! ~3.5 s, then every ~3 s with up to 12 s of audio, so a match usually lands in
//! a few seconds instead of waiting for a fixed long recording.

use crate::{Phase, Shared, Track};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use songrec::fingerprinting::algorithm::SignatureGenerator;
use songrec::fingerprinting::communication::recognize_song_from_signature;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};


/// Below this level (about -70 dBFS) we treat the output as silent. Very low, so quiet music still counts.
const SILENCE_RMS: f32 = 0.0003;

fn set(shared: &Mutex<Shared>, ctx: &eframe::egui::Context, f: impl FnOnce(&mut Shared)) {
    f(&mut shared.lock().unwrap());
    ctx.request_repaint();
}

/// `timing` = (first attempt after s, retry every s, max audio kept s) — see `Speed::timing`.
///
/// Attempts run on their own threads, so a new one can start while an earlier request is still
/// waiting on the network. The first match wins.
pub fn run(shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>, ctx: eframe::egui::Context, timing: (f32, f32, f32), quiet: bool) {
    // `quiet` (Fast mode): only ever show "Listening…", "Identifying…" and then the song.
    let (first_try, retry_every, max_buffer) = timing;
    let min_secs = first_try * 0.8;
    const MAX_IN_FLIGHT: usize = 3;

    while !stop.load(Ordering::SeqCst) {
        set(&shared, &ctx, |s| {
            s.phase = Phase::Listening;
            s.status = "Listening…".into();
        });

        let (stream, buf, rate) = match open_stream() {
            Ok(v) => v,
            Err(e) => {
                set(&shared, &ctx, |s| s.status = format!("Audio error: {e}"));
                sleep_unless_stopped(&stop, 3000);
                continue;
            }
        };

        let done = Arc::new(AtomicBool::new(false));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let mut next_try = first_try;
        while !stop.load(Ordering::SeqCst) && !done.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
            if start.elapsed().as_secs_f32() < next_try {
                continue;
            }
            next_try += retry_every;

            // Snapshot the rolling buffer (and trim it to the last `max_buffer` seconds).
            let snapshot = {
                let mut b = buf.lock().unwrap();
                let max = (rate as f32 * max_buffer) as usize;
                if b.len() > max {
                    let cut = b.len() - max;
                    b.drain(..cut);
                }
                b.clone()
            };

            if snapshot.len() < (rate as f32 * min_secs) as usize || rms(&snapshot) < SILENCE_RMS {
                if in_flight.load(Ordering::SeqCst) == 0 {
                    set(&shared, &ctx, |s| s.status = if quiet { "Listening…".into() } else { "No sound playing… waiting".into() });
                }
                continue;
            }
            if in_flight.load(Ordering::SeqCst) >= MAX_IN_FLIGHT {
                continue;
            }

            in_flight.fetch_add(1, Ordering::SeqCst);
            set(&shared, &ctx, |s| {
                s.phase = Phase::Identifying;
                s.status = "Identifying…".into();
            });
            let (shared, stop, ctx, done, in_flight) =
                (shared.clone(), stop.clone(), ctx.clone(), done.clone(), in_flight.clone());
            std::thread::spawn(move || {
                let pcm = to_16k_mono_i16(&snapshot, rate);
                let sig = SignatureGenerator::make_signature_from_buffer(&pcm);
                let result = recognize_song_from_signature(&sig);
                let left = in_flight.fetch_sub(1, Ordering::SeqCst) - 1;
                if stop.load(Ordering::SeqCst) || done.load(Ordering::SeqCst) {
                    return;
                }
                match result {
                    Ok(json) => {
                        if let (Some(title), Some(artist)) =
                            (json["track"]["title"].as_str(), json["track"]["subtitle"].as_str())
                        {
                            if done.swap(true, Ordering::SeqCst) {
                                return; // another attempt already won
                            }
                            let t = Track { title: title.into(), artist: artist.into(), youtube: None };
                            // Show the song immediately; the direct YouTube link is filled in afterwards.
                            set(&shared, &ctx, |s| {
                                s.phase = Phase::Found;
                                s.status = "Song found".into();
                                s.track = Some(t);
                            });
                            if let Some(url) = direct_youtube(&json) {
                                set(&shared, &ctx, |s| {
                                    if let Some(t) = s.track.as_mut() {
                                        if t.title == title && t.artist == artist {
                                            t.youtube = Some(url);
                                        }
                                    }
                                });
                            }
                        } else if left == 0 {
                            set(&shared, &ctx, |s| {
                                s.phase = Phase::Listening;
                                s.status = if quiet { "Listening…".into() } else { "Not recognized yet… still listening".into() };
                            });
                        }
                    }
                    Err(e) => {
                        if left == 0 {
                            set(&shared, &ctx, |s| {
                                s.phase = Phase::Listening;
                                s.status = if quiet { "Listening…".into() } else { format!("Network error, retrying… ({e})") };
                            });
                        }
                    }
                }
            });
        }
        drop(stream);
        return; // found or stopped
    }
}

fn sleep_unless_stopped(stop: &AtomicBool, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

type Buf = Arc<Mutex<Vec<f32>>>;

/// Opens a loopback stream on the default output device (mono f32 into `buf`).
fn open_stream() -> Result<(cpal::Stream, Buf, u32), String> {
    let host = cpal::default_host();
    // On Windows, building an *input* stream on an *output* device = WASAPI loopback.
    let device = host.default_output_device().ok_or("no output device")?;
    let cfg = device.default_output_config().map_err(|e| e.to_string())?;
    let rate = cfg.sample_rate();
    let channels = cfg.channels() as usize;
    let format = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();

    let buf: Buf = Arc::new(Mutex::new(Vec::new()));
    let err_fn = |e| eprintln!("stream error: {e}");

    let stream = match format {
        SampleFormat::F32 => {
            let b = buf.clone();
            device.build_input_stream(
                &config,
                move |d: &[f32], _: &_| push_mono(&b, d.iter().copied(), channels),
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let b = buf.clone();
            device.build_input_stream(
                &config,
                move |d: &[i16], _: &_| push_mono(&b, d.iter().map(|s| *s as f32 / 32768.0), channels),
                err_fn,
                None,
            )
        }
        other => return Err(format!("unsupported sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, buf, rate))
}

fn push_mono(buf: &Mutex<Vec<f32>>, data: impl Iterator<Item = f32>, channels: usize) {
    let mut b = buf.lock().unwrap();
    let mut acc = 0.0;
    let mut n = 0;
    for s in data {
        acc += s;
        n += 1;
        if n == channels {
            b.push(acc / channels as f32);
            acc = 0.0;
            n = 0;
        }
    }
}

fn rms(s: &[f32]) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
}

/// Box-filter downsample to 16 kHz mono i16 (what the Shazam fingerprinter expects),
/// with automatic gain: quiet audio is boosted (up to 300x) so it can still be recognized.
fn to_16k_mono_i16(s: &[f32], rate: u32) -> Vec<i16> {
    let ratio = rate as f32 / 16000.0;
    let out_len = (s.len() as f32 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let a = (i as f32 * ratio) as usize;
        let b = (((i + 1) as f32 * ratio) as usize).clamp(a + 1, s.len());
        out.push(s[a..b].iter().sum::<f32>() / (b - a) as f32);
    }

    // Auto gain: aim for a healthy RMS level, never clip, only ever boost.
    const TARGET_RMS: f32 = 0.12;
    let level = rms(&out);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let gain = if level > 0.0 && peak > 0.0 {
        (TARGET_RMS / level).min(0.95 / peak).clamp(1.0, 300.0)
    } else {
        1.0
    };
    out.iter().map(|x| ((x * gain).clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}

/// Shazam's VIDEO section holds a `youtubeurl` that points to a small JSON document that
/// contains the real video link. We also scan the main response itself for a direct link.
fn direct_youtube(json: &serde_json::Value) -> Option<String> {
    let dir = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("MusicFinder"));
    let dump = |name: &str, text: String| {
        if let Some(d) = &dir {
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(d.join(name), text);
        }
    };
    // Debug dumps so a failure can be inspected.
    dump("last_response.json", serde_json::to_string_pretty(json).unwrap_or_default());

    if let Some(u) = find_youtube(&json["track"]) {
        return Some(u);
    }
    let info_url = find_key(&json["track"], "youtubeurl")?;
    dump("last_youtube_url.txt", info_url.clone());
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(6)).build().ok()?;
    let body = match client.get(&info_url).send().and_then(|r| r.text()) {
        Ok(t) => t,
        Err(e) => {
            dump("last_youtube_info.txt", format!("request failed: {e}"));
            return None;
        }
    };
    dump("last_youtube_info.txt", body.clone());
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    find_youtube(&v)
}

/// First string value stored under `key` anywhere in the JSON.
fn find_key(v: &serde_json::Value, key: &str) -> Option<String> {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(s) = m.get(key).and_then(|x| x.as_str()) {
                return Some(s.to_string());
            }
            m.values().find_map(|x| find_key(x, key))
        }
        serde_json::Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

/// First string that is a YouTube video link (watch / youtu.be / embed), normalized to a watch URL.
fn find_youtube(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => {
            if let Some(p) = s.find("youtube.com/watch?v=") {
                return Some(format!("https://www.{}", &s[p..]));
            }
            if let Some(p) = s.find("youtu.be/") {
                let id: String = s[p + 9..].chars().take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
                return (!id.is_empty()).then(|| format!("https://www.youtube.com/watch?v={id}"));
            }
            if let Some(p) = s.find("youtube.com/embed/") {
                let id: String = s[p + 18..].chars().take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
                return (!id.is_empty()).then(|| format!("https://www.youtube.com/watch?v={id}"));
            }
            None
        }
        serde_json::Value::Object(m) => m.values().find_map(find_youtube),
        serde_json::Value::Array(a) => a.iter().find_map(find_youtube),
        _ => None,
    }
}
