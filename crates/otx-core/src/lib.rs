use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaSource {
    YouTube,
    PeerTube,
    Twitch,
    SoundCloud,
    Rss,
    YtDlpGeneric,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub source: MediaSource,
    pub avatar_url: Option<String>,
    pub subscriber_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoItem {
    pub id: String,
    pub title: String,
    pub channel_id: String,
    pub channel_name: String,
    pub source: MediaSource,
    pub duration_secs: Option<u64>,
    pub view_count: Option<u64>,
    pub published_at: Option<DateTime<Utc>>,
    pub thumbnail_url: Option<String>,
    pub is_short: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedItem {
    pub file_name: String,
    pub file_path: String,
    pub title: String,
    pub video_id: Option<String>,
    pub is_audio: bool,
    pub size_mb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptCue {
    pub start_secs: u64,
    pub label: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleOption {
    pub lang: String,
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResults {
    pub videos: Vec<VideoItem>,
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamOption {
    pub url: String,
    pub quality: String,
    pub mime: String,
    pub is_audio_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterItem {
    pub title: String,
    pub start_secs: u64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentItem {
    pub author: String,
    pub text: String,
    pub likes: u32,
    pub published: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoDetails {
    pub id: String,
    pub title: String,
    pub description: String,
    pub channel_id: String,
    pub channel_name: String,
    pub channel_avatar: Option<String>,
    pub view_count: u64,
    pub like_count: Option<u64>,
    pub upload_date: Option<String>,
    pub video_streams: Vec<StreamOption>,
    pub audio_streams: Vec<StreamOption>,
    pub muxed_streams: Vec<StreamOption>,
    pub subtitles: Vec<SubtitleOption>,
    pub related_videos: Vec<VideoItem>,
    pub chapters: Vec<ChapterItem>,
    pub comments: Vec<CommentItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamManifest {
    pub video_id: String,
    pub title: String,
    pub video_url: Option<String>,
    pub audio_url: Option<String>,
    pub muxed_url: Option<String>,
    pub resolution: Option<String>,
    pub is_live: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SponsorSegment {
    pub uuid: String,
    pub category: String,
    pub start_secs: f64,
    pub end_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub video: VideoItem,
    pub watched_at: DateTime<Utc>,
    pub progress_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub hide_shorts: bool,
    pub auto_skip_sponsors: bool,
    pub default_max_height: u32,
    pub home_topics: String,
    pub sync_server_url: String,
    pub sync_vault_id: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            hide_shorts: true,
            auto_skip_sponsors: true,
            default_max_height: 1080,
            home_topics: "tech programming documentary".to_string(),
            sync_server_url: String::new(),
            sync_vault_id: String::new(),
        }
    }
}
