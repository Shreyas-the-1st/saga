use anyhow::{Context, Result};
use otx_core::SponsorSegment;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};

pub struct IntegrationsClient {
    http: Client,
}

#[derive(Deserialize)]
struct SbSegmentRaw {
    #[serde(rename = "UUID")]
    uuid: String,
    category: String,
    segment: [f64; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeArrowBranding {
    pub title: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Deserialize)]
struct DeArrowResponse {
    titles: Vec<DeArrowTitle>,
    thumbnails: Vec<DeArrowThumbnail>,
}

#[derive(Deserialize)]
struct DeArrowTitle {
    title: String,
    votes: i32,
    locked: bool,
}

#[derive(Deserialize)]
struct DeArrowThumbnail {
    timestamp: Option<f64>,
    votes: i32,
    locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoteCounts {
    pub likes: u64,
    pub dislikes: u64,
    pub rating: f64,
}

impl Default for IntegrationsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl IntegrationsClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .user_agent("OpenTubeX-RS/0.1")
            .build()
            .expect("failed to build reqwest HTTP client");
        Self { http }
    }

    /// Fetches SponsorBlock skip segments (sponsor, selfpromo, interaction, intro, outro).
    pub async fn sponsorblock_segments(&self, video_id: &str) -> Result<Vec<SponsorSegment>> {
        let url = format!(
            "https://sponsor.ajay.app/api/skipSegments?videoID={video_id}&categories=[\"sponsor\",\"selfpromo\",\"interaction\",\"intro\",\"outro\"]"
        );

        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("SponsorBlock request failed")?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }

        let raw: Vec<SbSegmentRaw> = resp
            .error_for_status()?
            .json()
            .await
            .context("invalid SponsorBlock JSON")?;

        Ok(raw
            .into_iter()
            .map(|s| SponsorSegment {
                uuid: s.uuid,
                category: s.category,
                start_secs: s.segment[0],
                end_secs: s.segment[1],
            })
            .collect())
    }

    /// Fetches community crowd-sourced non-clickbait title and thumbnail timestamp from DeArrow.
    pub async fn dearrow_branding(&self, video_id: &str) -> Result<Option<DeArrowBranding>> {
        let url = format!("https://sponsor.ajay.app/api/branding?videoID={video_id}");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("DeArrow request failed")?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }

        let data: DeArrowResponse = resp
            .error_for_status()?
            .json()
            .await
            .context("invalid DeArrow JSON")?;

        let best_title = data
            .titles
            .into_iter()
            .find(|t| t.locked || t.votes >= 0)
            .map(|t| t.title);

        let best_thumb = data
            .thumbnails
            .into_iter()
            .find(|t| t.locked || t.votes >= 0)
            .and_then(|t| t.timestamp)
            .map(|ts| {
                format!(
                    "https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID={video_id}&time={ts}"
                )
            });

        if best_title.is_none() && best_thumb.is_none() {
            Ok(None)
        } else {
            Ok(Some(DeArrowBranding {
                title: best_title,
                thumbnail_url: best_thumb,
            }))
        }
    }

    /// Fetches Return YouTube Dislike counts.
    pub async fn return_youtube_dislike(&self, video_id: &str) -> Result<Option<VoteCounts>> {
        let url = format!("https://returnyoutubedislikeapi.com/votes?videoId={video_id}");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .context("RYD request failed")?;

        if !resp.status().is_success() {
            return Ok(None);
        }

        let votes: VoteCounts = resp.json().await.context("invalid RYD JSON")?;
        Ok(Some(votes))
    }
}
