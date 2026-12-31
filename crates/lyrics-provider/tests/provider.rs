use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zhouzhou_lyrics_provider::{
    AmllSource, DurationStatus, LyricsProvider, LyricsStatus, NetEaseEndpoints, ProviderConfig,
    ResolvedLyricsProvider, SongQuery,
};

struct MockResponse {
    status: u16,
    content_type: &'static str,
    body: String,
    retry_after: Option<&'static str>,
}

impl MockResponse {
    fn json(body: &str) -> Self {
        Self {
            status: 200,
            content_type: "application/json",
            body: body.to_string(),
            retry_after: None,
        }
    }

    fn xml(body: &str) -> Self {
        Self {
            status: 200,
            content_type: "application/ttml+xml",
            body: body.to_string(),
            retry_after: None,
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            content_type: "text/plain",
            body: String::new(),
            retry_after: None,
        }
    }

    fn with_retry_after(mut self, value: &'static str) -> Self {
        self.retry_after = Some(value);
        self
    }
}

async fn spawn_mock(
    handler: impl Fn(&str) -> MockResponse + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(handler);
    let count_for_server = Arc::clone(&count);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let handler = Arc::clone(&handler);
            let count = Arc::clone(&count_for_server);
            tokio::spawn(async move {
                let mut buffer = [0u8; 8192];
                let Ok(read) = stream.read(&mut buffer).await else {
                    return;
                };
                if read == 0 {
                    return;
                }
                let request = String::from_utf8_lossy(&buffer[..read]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                count.fetch_add(1, Ordering::SeqCst);
                let response = handler(path);
                let retry_after = response
                    .retry_after
                    .map(|value| format!("Retry-After: {value}\r\n"))
                    .unwrap_or_default();
                let header = format!(
                    "HTTP/1.1 {} OK\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
                    response.status,
                    response.content_type,
                    response.body.len(),
                    retry_after
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(response.body.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (format!("http://{address}"), count)
}

fn test_config(base: &str) -> ProviderConfig {
    ProviderConfig {
        request_timeout: Duration::from_millis(500),
        lookup_budget: Duration::from_secs(2),
        retry_max_attempts: 3,
        retry_base_delay: Duration::from_millis(5),
        retry_max_delay: Duration::from_millis(20),
        retry_jitter: Duration::ZERO,
        cache_ttl: Duration::from_secs(3600),
        miss_cache_ttl: Duration::from_secs(60),
        cache_capacity: 16,
        netease_min_interval: Duration::ZERO,
        amll_min_interval: Duration::ZERO,
        max_response_bytes: 256 * 1024,
        netease: NetEaseEndpoints {
            search: format!("{base}/search"),
            detail: format!("{base}/detail"),
            lyric: format!("{base}/lyric"),
        },
        amll_search: None,
        amll_raw_template: format!("{base}/raw/{{file}}"),
        amll_sources: vec![AmllSource::new("mock", format!("{base}/amll/{{id}}.ttml"))],
        ..ProviderConfig::default()
    }
}

const TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:amll="http://www.example.com/ns/amll">
<head><metadata>
<amll:meta key="musicName" value="晴天"/><amll:meta key="artists" value="周杰伦"/>
<amll:meta key="ncmMusicId" value="186016"/>
</metadata></head>
<body dur="04:25.541"><div>
<p begin="00:29.231" end="00:32.723"><span begin="00:29.231" end="00:29.692">故</span><span begin="00:29.692" end="00:30.057">事</span></p>
<p begin="00:32.723" end="00:36.238"><span begin="00:32.723" end="00:36.238">从出生那年就飘着</span></p>
</div></body></tt>"#;

#[tokio::test]
async fn resolves_metadata_duration_and_amll_ttml_with_cache() {
    let (base, count) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::json(
                r#"{"result":{"songs":[
                    {"id":1,"name":"晴天","duration":270738,"artists":[{"name":"RyaVocal"}],"album":{"name":"翻唱"}},
                    {"id":186016,"name":"晴天","duration":270738,"artists":[{"name":"周杰伦"}],"album":{"name":"叶惠美"}}
                ]}}"#,
            )
        } else if path.starts_with("/amll/186016.ttml") {
            MockResponse::xml(TTML)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    let lookup = provider.lookup(&query).await;
    assert_eq!(lookup.metadata.as_ref().unwrap().track_id, "186016");
    assert_eq!(lookup.metadata.as_ref().unwrap().duration_ms, Some(270_738));
    assert_eq!(lookup.duration.duration_ms, Some(270_738));
    assert_eq!(lookup.duration.source, "netease");
    assert_eq!(lookup.duration.status, DurationStatus::Known);
    assert!(!lookup.duration.fallback);
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let lyrics = lookup.lyrics.as_ref().unwrap();
    assert_eq!(lyrics.provider, "amll-ttml-db");
    assert_eq!(lyrics.format, "ttml");
    assert!(lyrics.word_synced);
    assert_eq!(lyrics.lines.len(), 2);
    assert!(!lookup.cached);

    let requests_before = count.load(Ordering::SeqCst);
    let cached = provider.lookup(&query).await;
    assert!(cached.cached);
    assert_eq!(cached.lyrics.as_ref().unwrap().lines.len(), 2);
    assert_eq!(count.load(Ordering::SeqCst), requests_before);
}

#[tokio::test]
async fn falls_back_to_netease_lrc_when_amll_is_missing() {
    let (base, _) = spawn_mock(|path| {
        if path.starts_with("/amll/") {
            MockResponse::status(404)
        } else if path.starts_with("/lyric") {
            MockResponse::json(
                r#"{"lrc":{"lyric":"[00:01.00]故事的小黄花\n[00:05.00]从出生那年就飘着"},"tlyric":{"lyric":"[00:01.00]The little yellow flower"}}"#,
            )
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let mut query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    query.ncm_id = Some("186016".to_string());
    query.duration_ms = Some(269_000);
    query.duration_source = Some("library".to_string());
    let lookup = provider.lookup(&query).await;
    assert_eq!(lookup.duration.duration_ms, Some(269_000));
    assert_eq!(lookup.duration.source, "library");
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let lyrics = lookup.lyrics.as_ref().unwrap();
    assert_eq!(lyrics.provider, "netease");
    assert_eq!(lyrics.format, "lrc");
    assert!(!lyrics.word_synced);
    assert_eq!(lyrics.lines.len(), 2);
    assert_eq!(
        lyrics.lines[0].translation.as_deref(),
        Some("The little yellow flower")
    );
}

#[tokio::test]
async fn amll_hub_search_works_without_netease_and_keeps_unknown_duration_explicit() {
    let (base, count) = spawn_mock(|path| {
        if path.starts_with("/search") || path.starts_with("/detail") || path.starts_with("/lyric")
        {
            MockResponse::status(404)
        } else if path.starts_with("/hub-search") {
            MockResponse::json(
                r#"{"code":200,"data":{"hits":[{
                    "id":"song_1","musicNames":["晴天"],"artists":["周杰伦"],"albums":["叶惠美"],
                    "platformIds":{"ncm":["186016"]},"rawLyricFile":"sample.ttml"
                }]}}"#,
            )
        } else if path.starts_with("/raw/sample.ttml") {
            MockResponse::xml(TTML)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut config = test_config(&base);
    config.amll_search = Some(format!("{base}/hub-search"));
    config.amll_sources.clear();
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    let lookup = provider.lookup(&query).await;
    assert_eq!(lookup.metadata.as_ref().unwrap().provider, "amll-ttml-db");
    assert_eq!(lookup.duration.status, DurationStatus::Unknown);
    assert_eq!(lookup.duration.duration_ms, None);
    assert!(!lookup.duration.fallback);
    assert!(lookup
        .duration
        .note
        .as_deref()
        .is_some_and(|note| note.contains("4:00")));
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let requests_before = count.load(Ordering::SeqCst);

    let mut with_duration = query.clone();
    with_duration.duration_ms = Some(270_738);
    with_duration.duration_source = Some("library".to_string());
    let cached = provider.lookup(&with_duration).await;
    assert!(cached.cached);
    assert_eq!(cached.duration.duration_ms, Some(270_738));
    assert_eq!(cached.duration.source, "library");
    assert_eq!(count.load(Ordering::SeqCst), requests_before);
}

#[tokio::test]
async fn timeouts_are_bounded_and_reported() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _stream = stream;
                tokio::time::sleep(Duration::from_millis(900)).await;
            });
        }
    });
    let base = format!("http://{address}");
    let mut config = test_config(&base);
    config.request_timeout = Duration::from_millis(60);
    config.lookup_budget = Duration::from_millis(180);
    config.amll_sources = vec![AmllSource::new("slow", format!("{base}/amll/{{id}}.ttml"))];
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let mut query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    query.ncm_id = Some("186016".to_string());
    let started = Instant::now();
    let lookup = provider.lookup(&query).await;
    assert!(started.elapsed() < Duration::from_millis(600));
    assert!(lookup.lyrics.is_none());
    assert_eq!(lookup.lyrics_status, LyricsStatus::Timeout);
    assert!(lookup
        .attempts
        .iter()
        .any(|attempt| attempt.status == "timeout"));
}

#[tokio::test]
async fn rejects_wrong_artist_candidates_instead_of_fabricating_a_match() {
    let (base, _) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::json(
                r#"{"result":{"songs":[{"id":9,"name":"晴天","duration":180000,"artists":[{"name":"RyaVocal"}]}]}}"#,
            )
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    let lookup = provider.lookup(&query).await;
    assert!(lookup.metadata.is_none());
    assert!(lookup.lyrics.is_none());
    assert_eq!(lookup.lyrics_status, LyricsStatus::NotFound);
    assert_eq!(lookup.duration.status, DurationStatus::Unknown);
}

#[tokio::test]
async fn retries_transient_5xx_with_exponential_backoff_and_attempt_log() {
    let search_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&search_calls);
    let (base, _) = spawn_mock(move |path| {
        if path.starts_with("/search") {
            let call = counter.fetch_add(1, Ordering::SeqCst);
            if call < 2 {
                MockResponse::status(503)
            } else {
                MockResponse::json(
                    r#"{"result":{"songs":[{"id":186016,"name":"晴天","duration":270738,"artists":[{"name":"周杰伦"}],"album":{"name":"叶惠美"}}]}}"#,
                )
            }
        } else if path.starts_with("/amll/186016.ttml") {
            MockResponse::xml(TTML)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let lookup = provider
        .lookup(&SongQuery::new("晴天", Some("周杰伦".to_string())))
        .await;
    assert_eq!(search_calls.load(Ordering::SeqCst), 3);
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let retries: Vec<_> = lookup
        .attempts
        .iter()
        .filter(|attempt| {
            attempt.provider == "netease-search"
                && attempt
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("重试"))
        })
        .collect();
    assert_eq!(retries.len(), 2);
    assert!(retries[0].detail.as_deref().unwrap().contains("5ms"));
    assert!(retries[1].detail.as_deref().unwrap().contains("10ms"));
    assert!(lookup
        .attempts
        .iter()
        .any(|attempt| attempt.provider == "netease-search" && attempt.status == "ok"));
}

#[tokio::test]
async fn retry_after_is_honored_and_capped_by_retry_budget() {
    let search_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&search_calls);
    let (base, _) = spawn_mock(move |path| {
        if path.starts_with("/search") {
            let call = counter.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                MockResponse::status(429).with_retry_after("1")
            } else {
                MockResponse::json(
                    r#"{"result":{"songs":[{"id":186016,"name":"晴天","duration":270738,"artists":[{"name":"周杰伦"}],"album":{"name":"叶惠美"}}]}}"#,
                )
            }
        } else if path.starts_with("/amll/186016.ttml") {
            MockResponse::xml(TTML)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let lookup = provider
        .lookup(&SongQuery::new("晴天", Some("周杰伦".to_string())))
        .await;
    assert_eq!(search_calls.load(Ordering::SeqCst), 2);
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let retry = lookup
        .attempts
        .iter()
        .find(|attempt| {
            attempt.provider == "netease-search"
                && attempt
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("重试"))
        })
        .expect("429 retry should be logged");
    assert!(retry.detail.as_deref().unwrap().contains("20ms"));
}

#[tokio::test]
async fn does_not_retry_not_found_responses() {
    let (base, count) = spawn_mock(|_| MockResponse::status(404)).await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let mut query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    query.ncm_id = Some("186016".to_string());
    let lookup = provider.lookup(&query).await;
    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "detail, one AMLL source, and lyric fallback are each attempted once"
    );
    assert_eq!(lookup.lyrics_status, LyricsStatus::NotFound);
    assert!(lookup.attempts.iter().all(|attempt| !attempt
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("重试"))));
}

#[tokio::test]
async fn retries_are_bounded_and_keep_final_failure_attempts() {
    let detail_calls = Arc::new(AtomicUsize::new(0));
    let lyric_calls = Arc::new(AtomicUsize::new(0));
    let detail_counter = Arc::clone(&detail_calls);
    let lyric_counter = Arc::clone(&lyric_calls);
    let (base, _) = spawn_mock(move |path| {
        if path.starts_with("/detail") {
            detail_counter.fetch_add(1, Ordering::SeqCst);
            MockResponse::status(503)
        } else if path.starts_with("/lyric") {
            lyric_counter.fetch_add(1, Ordering::SeqCst);
            MockResponse::status(503)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut config = test_config(&base);
    config.amll_sources.clear();
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let mut query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    query.ncm_id = Some("186016".to_string());
    let lookup = provider.lookup(&query).await;
    assert_eq!(detail_calls.load(Ordering::SeqCst), 3);
    assert_eq!(lyric_calls.load(Ordering::SeqCst), 3);
    assert_eq!(lookup.lyrics_status, LyricsStatus::Unavailable);
    assert_eq!(lookup.attempts.len(), 6);
    assert!(lookup.attempts.iter().all(|attempt| attempt.status != "ok"));
    assert_eq!(
        lookup
            .attempts
            .iter()
            .filter(|attempt| attempt.status == "unavailable")
            .count(),
        6
    );
}

#[tokio::test]
async fn successful_retry_does_not_carry_backoff_to_next_lookup() {
    let search_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&search_calls);
    let (base, _) = spawn_mock(move |path| {
        if path.starts_with("/search") {
            let call = counter.fetch_add(1, Ordering::SeqCst);
            if call < 2 {
                MockResponse::status(503)
            } else {
                MockResponse::json(
                    r#"{"result":{"songs":[{"id":186016,"name":"晴天","duration":270738,"artists":[{"name":"周杰伦"}],"album":{"name":"叶惠美"}}]}}"#,
                )
            }
        } else if path.starts_with("/amll/186016.ttml") {
            MockResponse::xml(TTML)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let provider = ResolvedLyricsProvider::new(test_config(&base)).unwrap();
    let first = provider
        .lookup(&SongQuery::new("晴天", Some("周杰伦".to_string())))
        .await;
    assert_eq!(first.lyrics_status, LyricsStatus::Found);
    assert_eq!(search_calls.load(Ordering::SeqCst), 3);

    let second = provider.lookup(&SongQuery::new("晴天", None)).await;
    assert_eq!(second.lyrics_status, LyricsStatus::Found);
    assert!(!second.cached);
    assert_eq!(search_calls.load(Ordering::SeqCst), 4);
    assert!(second.attempts.iter().all(|attempt| !attempt
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("重试"))));
}

#[tokio::test]
async fn transient_failures_use_a_short_cache_while_not_found_stays_cached() {
    let (transient_base, transient_count) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::status(503)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut config = test_config(&transient_base);
    config.retry_max_attempts = 2;
    config.failure_cache_ttl = Duration::from_millis(60);
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let query = SongQuery::new("虚构短缓存曲", Some("虚构歌手".to_string()));

    let first = provider.lookup(&query).await;
    assert_eq!(first.lyrics_status, LyricsStatus::Unavailable);
    assert!(!first.cached);
    let requests_after_first = transient_count.load(Ordering::SeqCst);
    assert!(requests_after_first >= 2);

    let cached = provider.lookup(&query).await;
    assert!(cached.cached);
    assert_eq!(cached.lyrics_status, LyricsStatus::Unavailable);
    assert_eq!(transient_count.load(Ordering::SeqCst), requests_after_first);

    tokio::time::sleep(Duration::from_millis(90)).await;
    let retried = provider.lookup(&query).await;
    assert!(!retried.cached);
    assert_eq!(retried.lyrics_status, LyricsStatus::Unavailable);
    assert!(transient_count.load(Ordering::SeqCst) > requests_after_first);

    let (missing_base, missing_count) = spawn_mock(|_| MockResponse::status(404)).await;
    let mut missing_config = test_config(&missing_base);
    missing_config.failure_cache_ttl = Duration::from_millis(30);
    missing_config.miss_cache_ttl = Duration::from_secs(10);
    let missing_provider = ResolvedLyricsProvider::new(missing_config).unwrap();
    let mut missing_query = SongQuery::new("虚构未收录曲", Some("虚构歌手".to_string()));
    missing_query.ncm_id = Some("900001".to_string());

    let missing = missing_provider.lookup(&missing_query).await;
    assert_eq!(missing.lyrics_status, LyricsStatus::NotFound);
    let missing_requests = missing_count.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let cached_missing = missing_provider.lookup(&missing_query).await;
    assert!(cached_missing.cached);
    assert_eq!(cached_missing.lyrics_status, LyricsStatus::NotFound);
    assert_eq!(missing_count.load(Ordering::SeqCst), missing_requests);
}

#[tokio::test]
async fn mixed_invalid_and_transient_sources_use_the_short_failure_cache() {
    let (mixed_base, mixed_count) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::json(
                r#"{"result":{"songs":[{"id":424242,"name":"虚构混合曲","duration":200000,"artists":[{"name":"虚构歌手"}],"album":{"name":"虚构专辑"}}]}}"#,
            )
        } else if path.starts_with("/amll/424242.ttml") {
            MockResponse::xml("not valid ttml")
        } else if path.starts_with("/lyric") {
            MockResponse::status(503)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut config = test_config(&mixed_base);
    config.retry_max_attempts = 1;
    config.failure_cache_ttl = Duration::from_millis(60);
    config.miss_cache_ttl = Duration::from_secs(10);
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let query = SongQuery::new("虚构混合曲", Some("虚构歌手".to_string()));

    let first = provider.lookup(&query).await;
    assert_eq!(
        first.lyrics_status,
        LyricsStatus::Unavailable,
        "a transient source failure must win over another source's invalid payload"
    );
    assert!(first
        .attempts
        .iter()
        .any(|attempt| attempt.status == "invalid"));
    assert!(first
        .attempts
        .iter()
        .any(|attempt| attempt.status == "unavailable"));
    assert!(!first.cached);
    let requests_after_first = mixed_count.load(Ordering::SeqCst);

    let cached = provider.lookup(&query).await;
    assert!(cached.cached);
    assert_eq!(cached.lyrics_status, LyricsStatus::Unavailable);
    assert_eq!(mixed_count.load(Ordering::SeqCst), requests_after_first);

    tokio::time::sleep(Duration::from_millis(90)).await;
    let retried = provider.lookup(&query).await;
    assert!(
        !retried.cached,
        "the mixed failure must expire after the short failure TTL, not the negative TTL"
    );
    assert_eq!(retried.lyrics_status, LyricsStatus::Unavailable);
    assert!(mixed_count.load(Ordering::SeqCst) > requests_after_first);

    let (invalid_base, invalid_count) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::json(
                r#"{"result":{"songs":[{"id":424243,"name":"虚构无效曲","duration":200000,"artists":[{"name":"虚构歌手"}],"album":{"name":"虚构专辑"}}]}}"#,
            )
        } else if path.starts_with("/amll/424243.ttml") {
            MockResponse::xml("not valid ttml")
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut invalid_config = test_config(&invalid_base);
    invalid_config.retry_max_attempts = 1;
    invalid_config.failure_cache_ttl = Duration::from_millis(40);
    invalid_config.miss_cache_ttl = Duration::from_secs(10);
    let invalid_provider = ResolvedLyricsProvider::new(invalid_config).unwrap();
    let invalid_query = SongQuery::new("虚构无效曲", Some("虚构歌手".to_string()));

    let invalid = invalid_provider.lookup(&invalid_query).await;
    assert_eq!(invalid.lyrics_status, LyricsStatus::Invalid);
    let invalid_requests = invalid_count.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(70)).await;
    let still_cached = invalid_provider.lookup(&invalid_query).await;
    assert!(
        still_cached.cached,
        "invalid payloads with no recoverable failure remain in the negative cache"
    );
    assert_eq!(still_cached.lyrics_status, LyricsStatus::Invalid);
    assert_eq!(invalid_count.load(Ordering::SeqCst), invalid_requests);
}

#[tokio::test]
async fn unauthorized_responses_are_not_retried_and_are_reported_distinctly() {
    let (base, count) = spawn_mock(|_| MockResponse::status(401)).await;
    let mut config = test_config(&base);
    config.retry_max_attempts = 3;
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let mut query = SongQuery::new("虚构授权曲", Some("虚构歌手".to_string()));
    query.ncm_id = Some("900002".to_string());

    let lookup = provider.lookup(&query).await;
    assert_eq!(lookup.lyrics_status, LyricsStatus::Unauthorized);
    assert_eq!(
        count.load(Ordering::SeqCst),
        3,
        "detail, one AMLL source, and lyric fallback are each attempted once"
    );
    assert!(lookup
        .attempts
        .iter()
        .all(|attempt| attempt.status == "unauthorized"));
    assert!(lookup.attempts.iter().all(|attempt| !attempt
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("重试"))));
}

#[tokio::test]
async fn metadata_stage_transient_failure_is_not_misreported_as_not_found() {
    let (base, _) = spawn_mock(|path| {
        if path.starts_with("/search") {
            MockResponse::status(503)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    let mut config = test_config(&base);
    config.retry_max_attempts = 1;
    let provider = ResolvedLyricsProvider::new(config).unwrap();
    let lookup = provider
        .lookup(&SongQuery::new(
            "虚构临时失败曲",
            Some("虚构歌手".to_string()),
        ))
        .await;
    assert_eq!(lookup.lyrics_status, LyricsStatus::Unavailable);
    assert!(lookup
        .attempts
        .iter()
        .any(|attempt| attempt.stage == "metadata" && attempt.status == "unavailable"));
}

#[tokio::test]
async fn rate_limiter_wait_is_bounded_by_lookup_budget() {
    let (base, _) = spawn_mock(|_| MockResponse::status(404)).await;
    let mut config = test_config(&base);
    config.netease_min_interval = Duration::from_secs(2);
    config.lookup_budget = Duration::from_millis(120);
    config.request_timeout = Duration::from_millis(100);
    config.retry_max_attempts = 1;
    let provider = ResolvedLyricsProvider::new(config).unwrap();

    let first = provider.lookup(&SongQuery::new("虚构限流曲甲", None)).await;
    assert_eq!(first.lyrics_status, LyricsStatus::NotFound);

    let started = Instant::now();
    let second = provider.lookup(&SongQuery::new("虚构限流曲乙", None)).await;
    assert_eq!(second.lyrics_status, LyricsStatus::Timeout);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "waiting for the rate limiter must be bounded by the lookup budget"
    );
}
