use anyhow::{anyhow, Context, Result};
use chrono::DateTime;
use otx_core::{
    Channel, ChapterItem, CommentItem, MediaSource, SearchResults, StreamManifest, StreamOption,
    SubtitleOption, VideoDetails, VideoItem,
};
use rustypipe::{
    client::{ClientType, RustyPipe},
    model::{ChannelItem, VideoItem as RpVideoItem, YouTubeItem},
    param::StreamFilter,
};
use serde::Deserialize;
use std::path::PathBuf;
use tokio::process::Command;

pub struct Extractor {
    rp: RustyPipe,
}

#[derive(Deserialize)]
struct YtDlpDump {
    id: String,
    title: String,
    url: Option<String>,
    is_live: Option<bool>,
    requested_formats: Option<Vec<YtDlpFormat>>,
}

#[derive(Deserialize)]
struct YtDlpFormat {
    url: String,
    vcodec: Option<String>,
    acodec: Option<String>,
    height: Option<u32>,
}

impl Default for Extractor {
    fn default() -> Self {
        Self::new()
    }
}

fn map_rp_video(v: RpVideoItem) -> VideoItem {
    VideoItem {
        id: v.id,
        title: v.name,
        channel_id: v.channel.as_ref().map(|c| c.id.clone()).unwrap_or_default(),
        channel_name: v
            .channel
            .as_ref()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "YouTube".into()),
        source: MediaSource::YouTube,
        duration_secs: v.duration.map(|d| d as u64),
        view_count: v.view_count,
        published_at: v
            .publish_date
            .and_then(|d| DateTime::from_timestamp(d.unix_timestamp(), 0)),
        thumbnail_url: v.thumbnail.first().map(|t| t.url.clone()),
        is_short: v.is_short,
    }
}

fn map_rp_channel(c: ChannelItem) -> Channel {
    Channel {
        id: c.id,
        name: c.name,
        source: MediaSource::YouTube,
        avatar_url: c.avatar.first().map(|a| a.url.clone()),
        subscriber_count: c.subscriber_count,
    }
}

fn parse_chapters(description: &str) -> Vec<ChapterItem> {
    let mut chapters = Vec::new();
    for line in description.lines() {
        let trimmed = line.trim();
        let Some(first_word) = trimmed.split_whitespace().next() else {
            continue;
        };
        let clean_ts = first_word.trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']');
        let parts: Vec<&str> = clean_ts.split(':').collect();
        if parts.len() == 2 || parts.len() == 3 {
            if let Ok(nums) = parts
                .iter()
                .map(|p| p.parse::<u64>())
                .collect::<std::result::Result<Vec<_>, _>>()
            {
                let secs = if nums.len() == 2 {
                    nums[0] * 60 + nums[1]
                } else {
                    nums[0] * 3600 + nums[1] * 60 + nums[2]
                };
                let title = trimmed[first_word.len()..]
                    .trim_start_matches(|c: char| {
                        c.is_whitespace() || c == '-' || c == '•' || c == ':'
                    })
                    .trim();
                if !title.is_empty() {
                    chapters.push(ChapterItem {
                        title: title.to_string(),
                        start_secs: secs,
                        label: clean_ts.to_string(),
                    });
                }
            }
        }
    }
    chapters
}

impl Extractor {
    pub fn new() -> Self {
        Self {
            rp: RustyPipe::new(),
        }
    }

    pub async fn home_feed(&self, topics_query: &str) -> Result<Vec<VideoItem>> {
        let q = if topics_query.trim().is_empty() {
            "tech programming documentary"
        } else {
            topics_query.trim()
        };
        let fallback = self.search(q).await?;
        Ok(fallback.videos)
    }

    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let q = self.rp.query();
        let mut res = q
            .search::<YouTubeItem, _>(query)
            .await
            .context("YouTube search failed")?;

        // Page one often holds few videos; pull continuation pages (best effort).
        let _ = res.items.extend_limit(&q, 30).await;

        let mut videos = Vec::new();
        let mut channels = Vec::new();

        for item in res.items.items {
            match item {
                YouTubeItem::Video(v) => videos.push(map_rp_video(v)),
                YouTubeItem::Channel(c) => channels.push(map_rp_channel(c)),
                _ => {}
            }
        }

        Ok(SearchResults { videos, channels })
    }

    pub async fn channel_videos(&self, channel_id: &str) -> Result<(Channel, Vec<VideoItem>)> {
        let ch = self
            .rp
            .query()
            .channel_videos(channel_id)
            .await
            .context("failed to fetch channel videos")?;

        let channel = Channel {
            id: ch.id,
            name: ch.name,
            source: MediaSource::YouTube,
            avatar_url: ch.avatar.first().map(|a| a.url.clone()),
            subscriber_count: ch.subscriber_count,
        };
        let videos = ch.content.items.into_iter().map(map_rp_video).collect();
        Ok((channel, videos))
    }

    pub async fn multi_channel_feed_rss(&self, channel_ids: Vec<String>) -> Vec<VideoItem> {
        let tasks: Vec<_> = channel_ids
            .into_iter()
            .map(|cid| {
                let q = self.rp.query();
                tokio::spawn(async move {
                    let feed = q.channel_rss(&cid).await.ok()?;
                    let items: Vec<VideoItem> = feed
                        .videos
                        .into_iter()
                        .map(|v| VideoItem {
                            id: v.id,
                            title: v.name,
                            channel_id: feed.id.clone(),
                            channel_name: feed.name.clone(),
                            source: MediaSource::YouTube,
                            duration_secs: None,
                            view_count: Some(v.view_count),
                            published_at: DateTime::from_timestamp(v.publish_date.unix_timestamp(), 0),
                            thumbnail_url: Some(v.thumbnail.url),
                            is_short: false,
                        })
                        .collect();
                    Some(items)
                })
            })
            .collect();

        let mut all_videos = Vec::new();
        for task in tasks {
            if let Ok(Some(mut items)) = task.await {
                all_videos.append(&mut items);
            }
        }
        all_videos.sort_by(|a, b| b.published_at.cmp(&a.published_at));
        all_videos
    }

    pub async fn channel_feed_rss(&self, channel_id: &str) -> Result<Vec<VideoItem>> {
        let feed = self
            .rp
            .query()
            .channel_rss(channel_id)
            .await
            .context("failed to fetch channel RSS feed")?;

        Ok(feed
            .videos
            .into_iter()
            .map(|v| VideoItem {
                id: v.id,
                title: v.name,
                channel_id: feed.id.clone(),
                channel_name: feed.name.clone(),
                source: MediaSource::YouTube,
                duration_secs: None,
                view_count: Some(v.view_count),
                published_at: DateTime::from_timestamp(v.publish_date.unix_timestamp(), 0),
                thumbnail_url: Some(v.thumbnail.url),
                is_short: false,
            })
            .collect())
    }

    pub async fn video_details(&self, video_id: &str) -> Result<VideoDetails> {
        let q1 = self.rp.query();
        let q2 = self.rp.query();
        let (player_res, meta_res) = tokio::join!(
            q1.player_from_clients(video_id, &[ClientType::Tv, ClientType::Desktop]),
            q2.video_details(video_id),
        );

        let meta = meta_res.context("failed to fetch watch-page video details")?;

        let (mut video_streams, mut audio_streams, mut muxed_streams, subtitles) = match player_res {
            Ok(player) => {
                let mut vs: Vec<(u32, StreamOption)> = player
                    .video_only_streams
                    .into_iter()
                    .filter(|s| s.mime.contains("mp4") || s.mime.contains("webm"))
                    .map(|s| {
                        (
                            s.height,
                            StreamOption {
                                url: s.url,
                                quality: format!(
                                    "{}p{}",
                                    s.height,
                                    if s.fps > 30 {
                                        s.fps.to_string()
                                    } else {
                                        String::new()
                                    }
                                ),
                                mime: s.mime,
                                is_audio_only: false,
                            },
                        )
                    })
                    .collect();
                vs.sort_by(|a, b| b.0.cmp(&a.0));
                let vs_clean: Vec<StreamOption> = vs.into_iter().map(|(_, opt)| opt).collect();

                let mut aus: Vec<(u32, StreamOption)> = player
                    .audio_streams
                    .into_iter()
                    .map(|s| {
                        (
                            s.bitrate,
                            StreamOption {
                                url: s.url,
                                quality: format!("{} kbps", s.bitrate / 1000),
                                mime: s.mime,
                                is_audio_only: true,
                            },
                        )
                    })
                    .collect();
                aus.sort_by(|a, b| b.0.cmp(&a.0));
                let aus_clean: Vec<StreamOption> = aus.into_iter().map(|(_, opt)| opt).collect();

                let mut ms: Vec<(u32, StreamOption)> = player
                    .video_streams
                    .into_iter()
                    .map(|s| {
                        (
                            s.height,
                            StreamOption {
                                url: s.url,
                                quality: format!("{}p", s.height),
                                mime: s.mime,
                                is_audio_only: false,
                            },
                        )
                    })
                    .collect();
                ms.sort_by(|a, b| b.0.cmp(&a.0));
                let ms_clean: Vec<StreamOption> = ms.into_iter().map(|(_, opt)| opt).collect();

                let subs = player
                    .subtitles
                    .into_iter()
                    .map(|sub| {
                        let vtt_url = if sub.url.contains("fmt=") {
                            sub.url
                        } else if sub.url.contains('?') {
                            format!("{}&fmt=vtt", sub.url)
                        } else {
                            format!("{}?fmt=vtt", sub.url)
                        };
                        SubtitleOption {
                            lang: sub.lang,
                            label: sub.lang_name,
                            url: vtt_url,
                        }
                    })
                    .collect();

                (vs_clean, aus_clean, ms_clean, subs)
            }
            Err(_) => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        };

        // Reliable yt-dlp fallback: extract direct HTTP MP4 video streams (1080p, 720p, 480p, 360p) + M4A audio
        if video_streams.is_empty() && muxed_streams.is_empty() {
            let watch_url = format!("https://www.youtube.com/watch?v={}", video_id);
            if let Ok(out) = tokio::process::Command::new("yt-dlp")
                .env("PATH", format!("{}:/usr/local/bin:/usr/bin:/bin", std::env::var("PATH").unwrap_or_default()))
                .args([
                    "--no-playlist",
                    "--no-warnings",
                    "-j",
                    &watch_url,
                ])
                .output()
                .await
            {
                if let Ok(info) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    if let Some(formats) = info.get("formats").and_then(|f| f.as_array()) {
                        let mut best_audio: Option<(f64, String)> = None;
                        let mut by_height: std::collections::BTreeMap<u64, (String, String)> = std::collections::BTreeMap::new();

                        for f in formats {
                            let proto = f.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
                            if !proto.starts_with("http") {
                                continue;
                            }
                            let url = match f.get("url").and_then(|v| v.as_str()) {
                                Some(u) if u.starts_with("http") => u.to_string(),
                                _ => continue,
                            };
                            let ext = f.get("ext").and_then(|v| v.as_str()).unwrap_or("");
                            let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
                            let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");

                            if vcodec == "none" && acodec != "none" && (ext == "m4a" || ext == "mp4" || ext == "webm") {
                                let abr = f.get("abr").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                if best_audio.as_ref().map(|(b, _)| abr > *b).unwrap_or(true) {
                                    best_audio = Some((abr, url));
                                }
                            } else if vcodec != "none" && acodec == "none" && (ext == "mp4" || ext == "webm") {
                                let h = f.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                                if matches!(h, 360 | 480 | 720 | 1080) {
                                    let is_avc = vcodec.starts_with("avc1");
                                    let is_vp9 = vcodec.starts_with("vp9") || vcodec.starts_with("vp09");
                                    if is_avc || (is_vp9 && !by_height.contains_key(&h)) || !by_height.contains_key(&h) {
                                        let mime = if ext == "mp4" { "video/mp4" } else { "video/webm" };
                                        if is_avc || !by_height.contains_key(&h) {
                                            by_height.insert(h, (url, mime.to_string()));
                                        }
                                    }
                                }
                            } else if vcodec != "none" && acodec != "none" && ext == "mp4" {
                                let h = f.get("height").and_then(|v| v.as_u64()).unwrap_or(360);
                                muxed_streams.push(StreamOption {
                                    url,
                                    quality: format!("{}p", h),
                                    mime: "video/mp4".to_string(),
                                    is_audio_only: false,
                                });
                            }
                        }

                        if let Some((abr, aurl)) = best_audio {
                            if audio_streams.is_empty() {
                                audio_streams.push(StreamOption {
                                    url: aurl,
                                    quality: format!("{} kbps", abr.round() as u32),
                                    mime: "audio/mp4".to_string(),
                                    is_audio_only: true,
                                });
                            }
                            for (h, (vurl, mime)) in by_height.into_iter().rev() {
                                video_streams.push(StreamOption {
                                    url: vurl,
                                    quality: format!("{}p", h),
                                    mime,
                                    is_audio_only: false,
                                });
                            }
                        }
                    }
                }
            }
        }

        let related_videos = meta
            .recommended
            .items
            .into_iter()
            .map(map_rp_video)
            .collect();

        let raw_comments = meta.top_comments.items;

        let comments = raw_comments
            .into_iter()
            .take(25)
            .map(|c| CommentItem {
                author: c
                    .author
                    .map(|a| a.name)
                    .unwrap_or_else(|| "User".to_string()),
                text: c
                    .text
                    .0
                    .into_iter()
                    .map(|seg| seg.get_text().to_owned())
                    .collect::<Vec<_>>()
                    .join(""),
                likes: c.like_count.unwrap_or(0),
                published: c.publish_date_txt,
            })
            .collect();

        let description = meta
            .description
            .0
            .into_iter()
            .map(|c| c.get_text().to_owned())
            .collect::<Vec<_>>()
            .join("");

        let chapters = parse_chapters(&description);

        Ok(VideoDetails {
            id: meta.id,
            title: meta.name,
            description,
            channel_id: meta.channel.id,
            channel_name: meta.channel.name,
            channel_avatar: meta.channel.avatar.first().map(|a| a.url.clone()),
            view_count: meta.view_count,
            like_count: meta.like_count.map(u64::from),
            upload_date: meta.publish_date.map(|d| d.date().to_string()),
            video_streams,
            audio_streams,
            muxed_streams,
            subtitles,
            related_videos,
            chapters,
            comments,
        })
    }

    pub async fn download_media(&self, video_id: &str, audio_only: bool) -> Result<String> {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let mut out_dir = PathBuf::from(home);
        if audio_only {
            out_dir.push("Music/OpenTubeX");
        } else {
            out_dir.push("Videos/OpenTubeX");
        }
        std::fs::create_dir_all(&out_dir)?;

        let url = format!("https://www.youtube.com/watch?v={video_id}");
        let out_template = format!("{}/%(title)s [%(id)s].%(ext)s", out_dir.display());

        let mut cmd = Command::new("yt-dlp");
        cmd.args([
            "--no-playlist",
            "--sponsorblock-mark",
            "all",
            "-o",
            &out_template,
        ]);

        if audio_only {
            cmd.args(["-x", "--audio-format", "opus"]);
        } else {
            cmd.args([
                "-f",
                "bestvideo+bestaudio/best",
                "--merge-output-format",
                "mkv",
            ]);
        }
        cmd.arg(&url);

        let status = cmd.status().await.context("failed to spawn yt-dlp")?;
        if !status.success() {
            return Err(anyhow!("yt-dlp exited with error"));
        }

        Ok(out_dir.display().to_string())
    }

    pub async fn resolve_youtube(&self, video_id: &str, max_height: u32) -> Result<StreamManifest> {
        match self.resolve_via_rustypipe(video_id, max_height).await {
            Ok(manifest) => Ok(manifest),
            Err(_) => {
                let url = format!("https://www.youtube.com/watch?v={video_id}");
                self.resolve_via_ytdlp(&url, max_height).await
            }
        }
    }

    async fn resolve_via_rustypipe(&self, video_id: &str, max_height: u32) -> Result<StreamManifest> {
        let player = self
            .rp
            .query()
            .player_from_clients(video_id, &[ClientType::Android, ClientType::Tv])
            .await?;

        let filter = StreamFilter::new().video_max_res(max_height);
        let (video, audio) = player.select_video_audio_stream(&filter);

        let video_url = video.as_ref().map(|v| v.url.clone());
        let audio_url = audio.as_ref().map(|a| a.url.clone());
        let resolution = video.as_ref().map(|v| format!("{}p", v.height));

        if video_url.is_none() && audio_url.is_none() {
            return Err(anyhow!("no adaptive streams returned by RustyPipe"));
        }

        Ok(StreamManifest {
            video_id: player.details.id.clone(),
            title: player
                .details
                .name
                .unwrap_or_else(|| player.details.id.clone()),
            video_url,
            audio_url,
            muxed_url: None,
            resolution,
            is_live: player.details.is_live,
        })
    }

    pub async fn resolve_via_ytdlp(&self, target_url: &str, max_height: u32) -> Result<StreamManifest> {
        let format_selector =
            format!("bestvideo[height<={max_height}]+bestaudio/best[height<={max_height}]/best");

        let output = Command::new("yt-dlp")
            .args(["-J", "--no-playlist", "-f", &format_selector, target_url])
            .output()
            .await
            .context("failed to execute yt-dlp binary")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("yt-dlp failed: {stderr}"));
        }

        let dump: YtDlpDump =
            serde_json::from_slice(&output.stdout).context("invalid JSON from yt-dlp")?;

        let mut video_url = None;
        let mut audio_url = None;
        let mut resolution = None;

        if let Some(formats) = dump.requested_formats {
            for fmt in formats {
                let has_video = fmt.vcodec.as_deref().unwrap_or("none") != "none";
                let has_audio = fmt.acodec.as_deref().unwrap_or("none") != "none";
                if has_video {
                    video_url = Some(fmt.url.clone());
                    resolution = fmt.height.map(|h| format!("{h}p"));
                }
                if has_audio && !has_video {
                    audio_url = Some(fmt.url);
                }
            }
        }

        Ok(StreamManifest {
            video_id: dump.id,
            title: dump.title,
            video_url,
            audio_url,
            muxed_url: dump.url,
            resolution,
            is_live: dump.is_live.unwrap_or(false),
        })
    }

    pub async fn fetch_comments(&self, video_id: &str) -> Vec<CommentItem> {
        let rp_items: Vec<CommentItem> = self
            .rp
            .query()
            .video_comments(video_id, None)
            .await
            .map(|p| {
                p.items
                    .into_iter()
                    .take(25)
                    .map(|c| CommentItem {
                        author: c.author.map(|a| a.name).unwrap_or_else(|| "User".to_string()),
                        text: c
                            .text
                            .0
                            .into_iter()
                            .map(|seg| seg.get_text().to_owned())
                            .collect::<Vec<_>>()
                            .join(""),
                        likes: c.like_count.unwrap_or(0),
                        published: c.publish_date_txt,
                    })
                    .collect()
            })
            .unwrap_or_default();

        if !rp_items.is_empty() {
            return rp_items;
        }

        let watch_url = format!("https://www.youtube.com/watch?v={}", video_id);
        if let Ok(out) = tokio::process::Command::new("yt-dlp")
            .env("PATH", format!("{}:/usr/local/bin:/usr/bin:/bin", std::env::var("PATH").unwrap_or_default()))
            .args([
                "--no-playlist",
                "--no-warnings",
                "--skip-download",
                "--write-comments",
                "--extractor-args",
                "youtube:max_comments=25,all,0,0;player_skip=webpage,configs,js",
                "-J",
                &watch_url,
            ])
            .output()
            .await
        {
            if let Ok(info) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                if let Some(arr) = info.get("comments").and_then(|c| c.as_array()) {
                    return arr
                        .iter()
                        .take(25)
                        .map(|c| CommentItem {
                            author: c
                                .get("author")
                                .and_then(|v| v.as_str())
                                .unwrap_or("User")
                                .to_string(),
                            text: c
                                .get("text")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            likes: c.get("like_count").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                            published: c
                                .get("_time_text")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                        })
                        .collect();
                }
            }
        }

        Vec::new()
    }
}

impl Extractor {
    pub async fn search_suggestions(&self, query: &str) -> Result<Vec<String>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!(
            "https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&q={}",
            urlencoding_simple(q)
        );
        let resp = reqwest::get(&url).await?.text().await?;
        let parsed: serde_json::Value = serde_json::from_str(&resp)?;
        let mut out = Vec::new();
        if let Some(arr) = parsed.get(1).and_then(|v| v.as_array()) {
            for item in arr.iter().take(8) {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                }
            }
        }
        Ok(out)
    }

    pub async fn fetch_transcript_cues(&self, vtt_url: &str) -> Result<Vec<otx_core::TranscriptCue>> {
        let raw = reqwest::get(vtt_url).await?.text().await?;
        let mut cues = Vec::new();
        let mut current_start: Option<u64> = None;
        let mut current_label = String::new();
        let mut buf = Vec::new();

        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.contains("-->") {
                if let Some(st) = current_start.take() {
                    let text = buf.join(" ").trim().to_string();
                    if !text.is_empty() {
                        cues.push(otx_core::TranscriptCue {
                            start_secs: st,
                            label: current_label.clone(),
                            text,
                        });
                    }
                    buf.clear();
                }
                let start_part = trimmed.split("-->").next().unwrap_or("").trim();
                let clean_ts = start_part.split('.').next().unwrap_or(start_part);
                let parts: Vec<&str> = clean_ts.split(':').collect();
                let secs = match parts.len() {
                    2 => parts[0].parse::<u64>().unwrap_or(0) * 60 + parts[1].parse::<u64>().unwrap_or(0),
                    3 => {
                        parts[0].parse::<u64>().unwrap_or(0) * 3600
                            + parts[1].parse::<u64>().unwrap_or(0) * 60
                            + parts[2].parse::<u64>().unwrap_or(0)
                    }
                    _ => 0,
                };
                current_start = Some(secs);
                current_label = if clean_ts.starts_with("00:") && clean_ts.len() == 8 {
                    clean_ts[3..].to_string()
                } else {
                    clean_ts.to_string()
                };
            } else if trimmed.is_empty() {
                if let Some(st) = current_start.take() {
                    let text = buf.join(" ").trim().to_string();
                    if !text.is_empty() {
                        cues.push(otx_core::TranscriptCue {
                            start_secs: st,
                            label: current_label.clone(),
                            text,
                        });
                    }
                    buf.clear();
                }
            } else if current_start.is_some()
                && !trimmed.starts_with("WEBVTT")
                && !trimmed.starts_with("Kind:")
                && !trimmed.starts_with("Language:")
            {
                let stripped = strip_vtt_tags(trimmed);
                if !stripped.is_empty() {
                    buf.push(stripped);
                }
            }
        }
        if let Some(st) = current_start {
            let text = buf.join(" ").trim().to_string();
            if !text.is_empty() {
                cues.push(otx_core::TranscriptCue {
                    start_secs: st,
                    label: current_label,
                    text,
                });
            }
        }
        Ok(cues)
    }
}

fn strip_vtt_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
