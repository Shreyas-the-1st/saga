#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::Utc;
use otx_core::{
    AppSettings, Channel, DownloadedItem, HistoryEntry, MediaSource, PlaylistSummary,
    SearchResults, SponsorSegment, TranscriptCue, VideoDetails, VideoItem,
};
use otx_db::Database;
use otx_extractor::Extractor;
use otx_integrations::{IntegrationsClient, VoteCounts};
use otx_player::MpvController;
use otx_sync::{SyncClient, SyncSnapshot};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::State;


use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

async fn start_stream_proxy() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("failed to bind local stream proxy");
    let port = listener.local_addr().unwrap().port();
    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(2)
        .connect_timeout(std::time::Duration::from_secs(5))
        .read_timeout(std::time::Duration::from_secs(15))
        .tcp_nodelay(true)
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let client = client.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = stream.split();
                let mut buf_reader = BufReader::new(reader);
                let mut request_line = String::new();
                if buf_reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
                    return;
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("");
                let mut range_header: Option<String> = None;
                loop {
                    let mut line = String::new();
                    if buf_reader.read_line(&mut line).await.unwrap_or(0) <= 2 {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("range") {
                            range_header = Some(v.trim().to_string());
                        }
                    }
                }

                let encoded_url = path.strip_prefix("/stream?u=").unwrap_or("");
                let target_url = urlencoding_decode(encoded_url);
                if target_url.is_empty() {
                    let _ = writer.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n").await;
                    return;
                }

                let mut req = client.get(&target_url);
                if let Some(r) = range_header {
                    req = req.header("Range", r);
                }

                match req.send().await {
                    Ok(mut resp) => {
                        let status = resp.status().as_u16();
                        let reason = resp.status().canonical_reason().unwrap_or("OK");
                        let mut head = format!("HTTP/1.1 {} {}\r\nAccess-Control-Allow-Origin: *\r\n", status, reason);
                        for name in ["content-type", "content-length", "content-range", "accept-ranges"] {
                            if let Some(val) = resp.headers().get(name).and_then(|v| v.to_str().ok()) {
                                head.push_str(&format!("{}: {}\r\n", name, val));
                            }
                        }
                        head.push_str("Connection: close\r\n\r\n");
                        if writer.write_all(head.as_bytes()).await.is_err() {
                            return;
                        }
                        while let Ok(Some(chunk)) = resp.chunk().await {
                            if writer.write_all(&chunk).await.is_err() {
                                drop(resp);
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        let _ = writer.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await;
                    }
                }
            });
        }
    });

    port
}

fn urlencoding_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn urlencoding_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

struct CachedList {
    fetched_at: std::time::Instant,
    items: Vec<VideoItem>,
}

struct AppState {
    db: Mutex<Database>,
    extractor: Extractor,
    integrations: IntegrationsClient,
    player: Arc<MpvController>,
    feed_cache: Mutex<Option<CachedList>>,
    trending_cache: Mutex<Option<CachedList>>,
    proxy_port: u16,
}

#[derive(Serialize)]
struct WatchPayload {
    details: VideoDetails,
    segments: Vec<SponsorSegment>,
    votes: Option<VoteCounts>,
    is_subscribed: bool,
    resume_secs: u64,
}

#[derive(Serialize)]
struct ChannelPagePayload {
    channel: Channel,
    videos: Vec<VideoItem>,
    is_subscribed: bool,
}

fn db_path() -> PathBuf {
    let mut base = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join(".local/share")
        });
    base.push("opentubex-rs");
    let _ = std::fs::create_dir_all(&base);
    base.push("opentubex.sqlite");
    base
}

fn extract_video_id(input: &str) -> String {
    let trimmed = input.trim();
    if let Some(idx) = trimmed.find("v=") {
        let rest = &trimmed[idx + 2..];
        return rest.split('&').next().unwrap_or(rest).to_string();
    }
    if let Some(idx) = trimmed.find("youtu.be/") {
        let rest = &trimmed[idx + 9..];
        return rest.split('?').next().unwrap_or(rest).to_string();
    }
    if let Some(idx) = trimmed.find("/shorts/") {
        let rest = &trimmed[idx + 8..];
        return rest.split('?').next().unwrap_or(rest).to_string();
    }
    trimmed.to_string()
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.get_settings().map_err(|e| e.to_string())
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.save_settings(&settings).map_err(|e| e.to_string())
}

#[tauri::command]
fn create_playlist(state: State<'_, AppState>, name: String) -> Result<PlaylistSummary, String> {
    if name.trim().is_empty() {
        return Err("Playlist name cannot be empty".into());
    }
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.create_playlist(&name).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_playlist(state: State<'_, AppState>, playlist_id: String) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.delete_playlist(&playlist_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_playlists(state: State<'_, AppState>) -> Result<Vec<PlaylistSummary>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.list_playlists().map_err(|e| e.to_string())
}

#[tauri::command]
fn add_to_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
    video: VideoItem,
) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.add_to_playlist(&playlist_id, &video)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn move_playlist_item(
    state: State<'_, AppState>,
    playlist_id: String,
    video_id: String,
    direction: i32,
) -> Result<(), String> {
    let mut db = state.db.lock().map_err(|e| e.to_string())?;
    db.move_playlist_item(&playlist_id, &video_id, direction)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn export_backup(state: State<'_, AppState>) -> Result<String, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let subs = db.list_subscriptions().map_err(|e| e.to_string())?;
    let playlists = db.list_playlists().map_err(|e| e.to_string())?;
    let mut pl_map = serde_json::Map::new();
    for pl in &playlists {
        let vids = db.get_playlist_videos(&pl.id).map_err(|e| e.to_string())?;
        pl_map.insert(pl.name.clone(), serde_json::to_value(vids).unwrap_or_default());
    }
    let history = db.list_recent_history(500).map_err(|e| e.to_string())?;
    let bundle = serde_json::json!({
        "exported_at": Utc::now().to_rfc3339(),
        "subscriptions": subs,
        "playlists": pl_map,
        "history": history,
    });
    let mut out = db_path();
    out.pop();
    out.push("opentubex-backup.json");
    std::fs::write(&out, serde_json::to_string_pretty(&bundle).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    Ok(out.display().to_string())
}

#[tauri::command]
fn get_startup_target() -> Option<String> {
    std::env::args().nth(1).filter(|a| !a.trim().is_empty())
}

#[tauri::command]
fn remove_from_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
    video_id: String,
) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.remove_from_playlist(&playlist_id, &video_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_playlist_videos(
    state: State<'_, AppState>,
    playlist_id: String,
) -> Result<Vec<VideoItem>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.get_playlist_videos(&playlist_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.clear_history().map_err(|e| e.to_string())
}

#[tauri::command]
fn save_progress(
    state: State<'_, AppState>,
    video_id: String,
    progress_secs: u64,
    duration_secs: Option<u64>,
) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.update_progress(&video_id, progress_secs, duration_secs)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_progress_map(state: State<'_, AppState>) -> Result<HashMap<String, (u64, u64)>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.progress_map().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_downloads() -> Result<Vec<DownloadedItem>, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let mut items = Vec::new();
    for (sub_dir, is_audio) in [("Videos/OpenTubeX", false), ("Music/OpenTubeX", true)] {
        let dir = PathBuf::from(&home).join(sub_dir);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                let stem = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&file_name);
                let mut title = stem.to_string();
                let mut video_id = None;
                if let (Some(open_b), Some(close_b)) = (stem.rfind('['), stem.rfind(']')) {
                    if close_b > open_b + 1 {
                        video_id = Some(stem[open_b + 1..close_b].to_string());
                        title = stem[..open_b].trim().to_string();
                    }
                }
                let size_mb = entry
                    .metadata()
                    .map(|m| (m.len() as f64) / (1024.0 * 1024.0))
                    .unwrap_or(0.0);
                items.push(DownloadedItem {
                    file_name,
                    file_path: path.display().to_string(),
                    title,
                    video_id,
                    is_audio,
                    size_mb,
                });
            }
        }
    }
    items.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(items)
}

#[tauri::command]
fn delete_download(file_path: String) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let vid_root = PathBuf::from(&home).join("Videos/OpenTubeX");
    let mus_root = PathBuf::from(&home).join("Music/OpenTubeX");
    let p = PathBuf::from(&file_path);
    if p.starts_with(&vid_root) || p.starts_with(&mus_root) {
        std::fs::remove_file(&p).map_err(|e| e.to_string())?;
        Ok(())
    } else {
        Err("Refusing to delete file outside OpenTubeX download directories".into())
    }
}

#[tauri::command]
async fn search_suggestions(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<String>, String> {
    state
        .extractor
        .search_suggestions(&query)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_transcript(
    state: State<'_, AppState>,
    vtt_url: String,
) -> Result<Vec<TranscriptCue>, String> {
    state
        .extractor
        .fetch_transcript_cues(&vtt_url)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_subscriptions(state: State<'_, AppState>) -> Result<Vec<Channel>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.list_subscriptions().map_err(|e| e.to_string())
}

#[tauri::command]
fn add_subscription(
    state: State<'_, AppState>,
    channel_id: String,
    name: String,
    avatar_url: Option<String>,
) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let ch = Channel {
        id: channel_id.trim().to_string(),
        name: name.trim().to_string(),
        source: MediaSource::YouTube,
        avatar_url,
        subscriber_count: None,
    };
    db.add_subscription(&ch).map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_subscription(state: State<'_, AppState>, channel_id: String) -> Result<(), String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.remove_subscription(&channel_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn import_ndjson(state: State<'_, AppState>, raw_ndjson: String) -> Result<usize, String> {
    let mut db = state.db.lock().map_err(|e| e.to_string())?;
    db.import_ndjson_subscriptions(&raw_ndjson)
        .map_err(|e| e.to_string())
}

fn home_channels_path() -> std::path::PathBuf {
    let mut p = db_path();
    p.pop();
    p.push("home_channels.json");
    p
}

fn load_home_channels() -> Vec<(String, String)> {
    std::fs::read_to_string(home_channels_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<(String, String)>>(&s).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            vec![
                ("UCBJycsmduvYEL83R_U4JriQ".to_string(), "Marques Brownlee".to_string()),
                ("UCXuqSBlHAE6Xw-yeJA0Tunw".to_string(), "Linus Tech Tips".to_string()),
            ]
        })
}

fn save_home_channels(v: &[(String, String)]) -> Result<(), String> {
    std::fs::write(
        home_channels_path(),
        serde_json::to_string_pretty(v).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_home_channels() -> Vec<(String, String)> {
    load_home_channels()
}

#[tauri::command]
async fn add_home_channel(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<(String, String)>, String> {
    let res = state.extractor.search(query.trim()).await.map_err(|e| e.to_string())?;
    let ch = res.channels.first().ok_or("no channel found")?;
    let mut list = load_home_channels();
    if !list.iter().any(|(id, _)| *id == ch.id) {
        list.push((ch.id.clone(), ch.name.clone()));
        save_home_channels(&list)?;
    }
    if let Ok(mut g) = state.trending_cache.lock() { *g = None; }
    Ok(list)
}

#[tauri::command]
fn remove_home_channel(
    state: State<'_, AppState>,
    channel_id: String,
) -> Result<Vec<(String, String)>, String> {
    let mut list = load_home_channels();
    list.retain(|(id, _)| *id != channel_id);
    save_home_channels(&list)?;
    if let Ok(mut g) = state.trending_cache.lock() { *g = None; }
    Ok(list)
}

#[tauri::command]
async fn get_trending(state: State<'_, AppState>, force: Option<bool>) -> Result<Vec<VideoItem>, String> {
    let force_refresh = force.unwrap_or(false);
    if !force_refresh {
        if let Ok(guard) = state.trending_cache.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed().as_secs() < 300 && !cached.items.is_empty() {
                    return Ok(cached.items.clone());
                }
            }
        }
    }
    let ids: Vec<String> = load_home_channels().into_iter().map(|(id, _)| id).collect();
    let items = state.extractor.multi_channel_feed_rss(ids).await;
    if let Ok(mut guard) = state.trending_cache.lock() {
        *guard = Some(CachedList {
            fetched_at: std::time::Instant::now(),
            items: items.clone(),
        });
    }
    Ok(items)
}

#[tauri::command]
async fn search_youtube(
    state: State<'_, AppState>,
    query: String,
) -> Result<SearchResults, String> {
    state
        .extractor
        .search(query.trim())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_channel_page(
    state: State<'_, AppState>,
    channel_id: String,
) -> Result<ChannelPagePayload, String> {
    let (channel, videos) = state
        .extractor
        .channel_videos(&channel_id)
        .await
        .map_err(|e| e.to_string())?;

    let is_subscribed = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.list_subscriptions().ok())
        .map(|subs| subs.iter().any(|s| s.id == channel.id))
        .unwrap_or(false);

    Ok(ChannelPagePayload {
        channel,
        videos,
        is_subscribed,
    })
}

#[tauri::command]
async fn fetch_feed(state: State<'_, AppState>, force: Option<bool>) -> Result<Vec<VideoItem>, String> {
    let force_refresh = force.unwrap_or(false);
    if !force_refresh {
        if let Ok(guard) = state.feed_cache.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed().as_secs() < 180 && !cached.items.is_empty() {
                    return Ok(cached.items.clone());
                }
            }
        }
    }
    let sub_ids: Vec<String> = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.list_subscriptions()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|c| c.id)
            .collect()
    };

    let all_videos = state.extractor.multi_channel_feed_rss(sub_ids).await;
    if let Ok(mut guard) = state.feed_cache.lock() {
        *guard = Some(CachedList {
            fetched_at: std::time::Instant::now(),
            items: all_videos.clone(),
        });
    }
    Ok(all_videos)
}

#[tauri::command]
async fn get_comments(state: State<'_, AppState>, video_id: String) -> Result<Vec<otx_core::CommentItem>, String> {
    Ok(state.extractor.fetch_comments(&video_id).await)
}

#[tauri::command]
async fn get_votes(state: State<'_, AppState>, video_id: String) -> Result<Option<VoteCounts>, String> {
    Ok(state
        .integrations
        .return_youtube_dislike(&video_id)
        .await
        .unwrap_or(None))
}

#[tauri::command]
fn search_history(state: State<'_, AppState>, query: String) -> Result<Vec<VideoItem>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let q = if query.trim().is_empty() {
        "*".to_string()
    } else {
        format!("{}*", query.trim())
    };
    db.search_history(&q, 50).map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_watch(
    state: State<'_, AppState>,
    target: String,
) -> Result<WatchPayload, String> {
    let vid = extract_video_id(&target);
    let (details_res, sb_res, dearrow_res) = tokio::join!(
        state.extractor.video_details(&vid),
        state.integrations.sponsorblock_segments(&vid),
        state.integrations.dearrow_branding(&vid),
    );
    let ryd_res: Result<Option<VoteCounts>, anyhow::Error> = Ok(None);

    let mut details = details_res.map_err(|e| e.to_string())?;
    if let Ok(Some(branding)) = dearrow_res {
        if let Some(clean_title) = branding.title {
            details.title = clean_title;
        }
    }

    let (is_subscribed, resume_secs) = if let Ok(db) = state.db.lock() {
        let subbed = db
            .list_subscriptions()
            .ok()
            .map(|subs| subs.iter().any(|s| s.id == details.channel_id))
            .unwrap_or(false);
        let resume = db.get_progress(&details.id).unwrap_or(0);
        let _ = db.record_history(&HistoryEntry {
            video: VideoItem {
                id: details.id.clone(),
                title: details.title.clone(),
                channel_id: details.channel_id.clone(),
                channel_name: details.channel_name.clone(),
                source: MediaSource::YouTube,
                duration_secs: None,
                view_count: Some(details.view_count),
                published_at: Some(Utc::now()),
                thumbnail_url: Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", details.id)),
                is_short: false,
            },
            watched_at: Utc::now(),
            progress_secs: resume,
        });
        (subbed, resume)
    } else {
        (false, 0)
    };

    let port = state.proxy_port;
    let wrap_proxy = |u: &str| format!("http://127.0.0.1:{}/stream?u={}", port, urlencoding_encode(u));
    for st in &mut details.video_streams {
        st.url = wrap_proxy(&st.url);
    }
    for st in &mut details.audio_streams {
        st.url = wrap_proxy(&st.url);
    }
    for st in &mut details.muxed_streams {
        st.url = wrap_proxy(&st.url);
    }

    Ok(WatchPayload {
        details,
        segments: sb_res.unwrap_or_default(),
        votes: ryd_res.unwrap_or(None),
        is_subscribed,
        resume_secs,
    })
}

#[tauri::command]
async fn popout_mpv(
    state: State<'_, AppState>,
    video_id: String,
    max_height: u32,
    audio_only: bool,
) -> Result<(), String> {
    let manifest = state
        .extractor
        .resolve_youtube(&video_id, max_height)
        .await
        .map_err(|e| e.to_string())?;
    let segments = state
        .integrations
        .sponsorblock_segments(&video_id)
        .await
        .unwrap_or_default();
    state
        .player
        .play(&manifest, segments, audio_only)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn download_video(
    state: State<'_, AppState>,
    video_id: String,
    audio_only: bool,
) -> Result<String, String> {
    state
        .extractor
        .download_media(&video_id, audio_only)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_push(
    state: State<'_, AppState>,
    server_url: String,
    vault_id: String,
    passphrase: String,
) -> Result<(), String> {
    let snapshot = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        SyncSnapshot {
            updated_at: Utc::now(),
            subscriptions: db.list_subscriptions().map_err(|e| e.to_string())?,
            history: db.list_recent_history(200).map_err(|e| e.to_string())?,
        }
    };
    let client = SyncClient::new(server_url, passphrase);
    client
        .push(&vault_id, &snapshot)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_pull(
    state: State<'_, AppState>,
    server_url: String,
    vault_id: String,
    passphrase: String,
) -> Result<usize, String> {
    let client = SyncClient::new(server_url, passphrase);
    let snapshot = client.pull(&vault_id).await.map_err(|e| e.to_string())?;
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let mut count = 0;
    for ch in &snapshot.subscriptions {
        if db.add_subscription(ch).is_ok() {
            count += 1;
        }
    }
    for entry in &snapshot.history {
        let _ = db.record_history(entry);
    }
    Ok(count)
}

fn main() {
    let proxy_port = tauri::async_runtime::block_on(start_stream_proxy());
    let db = Database::open(db_path()).expect("failed to initialize SQLite database");
    let app_state = AppState {
        db: Mutex::new(db),
        extractor: Extractor::new(),
        integrations: IntegrationsClient::new(),
        player: Arc::new(MpvController::new("main")),
        feed_cache: Mutex::new(None),
        trending_cache: Mutex::new(None),
        proxy_port,
    };

    tauri::Builder::default()
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            create_playlist,
            delete_playlist,
            list_playlists,
            add_to_playlist,
            move_playlist_item,
            export_backup,
            get_startup_target,
            remove_from_playlist,
            get_playlist_videos,
            clear_history,
            save_progress,
            get_progress_map,
            list_downloads,
            delete_download,
            search_suggestions,
            get_transcript,
            list_subscriptions,
            add_subscription,
            remove_subscription,
            import_ndjson,
            get_trending,
            search_youtube,
            get_channel_page,
            fetch_feed,
            get_home_channels,
            add_home_channel,
            remove_home_channel,
            get_votes,
            get_comments,
            search_history,
            open_watch,
            popout_mpv,
            download_video,
            sync_push,
            sync_pull,
        ])
        .run(tauri::generate_context!())
        .expect("error while running OpenTubeX-RS");
}
