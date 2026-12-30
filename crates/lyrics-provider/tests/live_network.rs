use zhouzhou_lyrics_provider::{
    DurationStatus, LyricsProvider, LyricsStatus, ResolvedLyricsProvider, SongQuery,
};

#[tokio::test]
#[ignore = "requires network access to NetEase and AMLL TTML DB"]
async fn resolves_a_real_song_from_public_lyrics_sources() {
    let provider = ResolvedLyricsProvider::from_default_config().unwrap();
    let query = SongQuery::new("晴天", Some("周杰伦".to_string()));
    let lookup = provider.lookup(&query).await;
    println!(
        "metadata={:?}\nduration={:?}\nstatus={:?}\nlyrics={:?}\nattempts={:?}",
        lookup.metadata,
        lookup.duration,
        lookup.lyrics_status,
        lookup.lyrics.as_ref().map(|lyrics| (
            lyrics.provider.clone(),
            lyrics.format.clone(),
            lyrics.lines.len()
        )),
        lookup.attempts
    );
    let metadata = lookup.metadata.as_ref().expect("metadata should resolve");
    assert_eq!(metadata.track_id, "186016");
    let duration = lookup
        .duration
        .duration_ms
        .expect("real duration should resolve");
    assert!(
        (250_000..=290_000).contains(&duration),
        "unexpected duration: {duration}"
    );
    assert_eq!(lookup.duration.status, DurationStatus::Known);
    assert_eq!(lookup.lyrics_status, LyricsStatus::Found);
    let lyrics = lookup.lyrics.as_ref().expect("lyrics should resolve");
    assert!(lyrics.lines.len() > 10);
    assert_eq!(lyrics.provider, "amll-ttml-db");
    assert!(lyrics.word_synced);
}
