use serde_json::json;
use zhouzhou_domain::PendingEvent;

use crate::CoreRuntime;

#[derive(Debug, Clone, Copy, Default)]
pub struct QueueBindingResolution<'a> {
    pub session_id: &'a str,
    pub item_id: &'a str,
    pub song_id: &'a str,
    pub expected_revision: Option<u64>,
}

impl CoreRuntime {
    /// Persist an explicit user selection as the stable library song binding of
    /// one queue item. The event is written to the session log so the binding
    /// survives reloads and restarts; stale identity/revision requests are
    /// rejected before anything is appended.
    pub fn bind_queue_item_song(
        &mut self,
        resolution: QueueBindingResolution<'_>,
        now: i64,
    ) -> Result<bool, String> {
        let session_id = resolution.session_id.trim();
        let item_id = resolution.item_id.trim();
        let song_id = resolution.song_id.trim();
        if session_id != self.session_id {
            return Err("stale-session".to_string());
        }
        if item_id.is_empty() || song_id.is_empty() {
            return Err("invalid-binding".to_string());
        }
        if let Some(expected) = resolution.expected_revision {
            if expected != self.revision {
                return Err("stale-revision".to_string());
            }
        }
        if !self.library.songs.iter().any(|song| song.id == song_id) {
            return Err("candidate-not-found".to_string());
        }
        let state = self.state_arc();
        let Some(current) = state.current.as_ref() else {
            return Err("no-current-song".to_string());
        };
        if current.item_id != item_id {
            return Err("stale-item".to_string());
        }
        if let Some(existing) = current
            .song_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            return if existing == song_id {
                Ok(false)
            } else {
                Err("explicit-song-id".to_string())
            };
        }
        let Some(item) = state.queue.iter().find(|item| item.item_id == item_id) else {
            return Err("stale-item".to_string());
        };
        if let Some(existing) = item
            .song_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            return if existing == song_id {
                Ok(false)
            } else {
                Err("explicit-song-id".to_string())
            };
        }
        drop(state);
        let pending = vec![PendingEvent {
            kind: "queue_bind_song".to_string(),
            p: json!({"itemId": item_id, "songId": song_id}),
        }];
        let stored = self.append_pending(&pending, now, None)?;
        if stored.is_empty() {
            return Ok(false);
        }
        self.mark_dirty(false);
        self.push(now);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zhouzhou_domain::{fold, Song, SongLibrary};

    use super::*;

    fn song(id: &str, title: &str, artist: &str) -> Song {
        Song {
            id: id.to_string(),
            title: title.to_string(),
            tags: Vec::new(),
            extra: json!({"artist": artist}).as_object().unwrap().clone(),
        }
    }

    fn runtime_with_same_title() -> CoreRuntime {
        CoreRuntime::fresh(
            json!({}),
            SongLibrary {
                songs: vec![
                    song("s1", "同名虚构曲", "甲歌手"),
                    song("s2", "同名虚构曲", "乙歌手"),
                ],
                extra: Default::default(),
            },
            1_000,
        )
    }

    #[test]
    fn binding_persists_on_the_intended_queue_item_and_replays() {
        let mut runtime = runtime_with_same_title();
        runtime
            .perform_action("addSong", json!({"value": "同名虚构曲"}), 1_100)
            .unwrap();
        let state = runtime.state();
        let item_id = state.current.as_ref().unwrap().item_id.clone();
        assert_eq!(state.current.as_ref().unwrap().song_id, None);
        let session_id = runtime.session_id().to_string();
        let revision = runtime.revision();

        let changed = runtime
            .bind_queue_item_song(
                QueueBindingResolution {
                    session_id: &session_id,
                    item_id: &item_id,
                    song_id: "s2",
                    expected_revision: Some(revision),
                },
                1_200,
            )
            .unwrap();
        assert!(changed);
        let state = runtime.state();
        assert_eq!(
            state.current.as_ref().unwrap().song_id.as_deref(),
            Some("s2")
        );
        assert_eq!(state.queue[0].song_id.as_deref(), Some("s2"));
        assert_eq!(runtime.revision(), revision + 1);

        let replayed = fold(runtime.events(), json!({}), None);
        assert_eq!(replayed.queue[0].song_id.as_deref(), Some("s2"));
        assert_eq!(
            replayed.current.as_ref().unwrap().song_id.as_deref(),
            Some("s2")
        );

        let unchanged = runtime
            .bind_queue_item_song(
                QueueBindingResolution {
                    session_id: &session_id,
                    item_id: &item_id,
                    song_id: "s2",
                    expected_revision: Some(runtime.revision()),
                },
                1_300,
            )
            .unwrap();
        assert!(!unchanged);
    }

    #[test]
    fn binding_rejects_stale_identity_revision_and_explicit_override() {
        let mut runtime = runtime_with_same_title();
        runtime
            .perform_action("addSong", json!({"value": "同名虚构曲"}), 1_100)
            .unwrap();
        let state = runtime.state();
        let item_id = state.current.as_ref().unwrap().item_id.clone();
        let session_id = runtime.session_id().to_string();
        let revision = runtime.revision();
        let events_before = runtime.events().len();

        let stale_session = runtime.bind_queue_item_song(
            QueueBindingResolution {
                session_id: "other-session",
                item_id: &item_id,
                song_id: "s2",
                expected_revision: Some(revision),
            },
            1_200,
        );
        assert_eq!(stale_session, Err("stale-session".to_string()));
        let stale_revision = runtime.bind_queue_item_song(
            QueueBindingResolution {
                session_id: &session_id,
                item_id: &item_id,
                song_id: "s2",
                expected_revision: Some(revision.saturating_sub(1)),
            },
            1_200,
        );
        assert_eq!(stale_revision, Err("stale-revision".to_string()));
        let stale_item = runtime.bind_queue_item_song(
            QueueBindingResolution {
                session_id: &session_id,
                item_id: "q_missing",
                song_id: "s2",
                expected_revision: Some(revision),
            },
            1_200,
        );
        assert_eq!(stale_item, Err("stale-item".to_string()));
        let missing_song = runtime.bind_queue_item_song(
            QueueBindingResolution {
                session_id: &session_id,
                item_id: &item_id,
                song_id: "s_missing",
                expected_revision: Some(revision),
            },
            1_200,
        );
        assert_eq!(missing_song, Err("candidate-not-found".to_string()));
        assert_eq!(runtime.events().len(), events_before);
        assert_eq!(runtime.revision(), revision);

        runtime
            .bind_queue_item_song(
                QueueBindingResolution {
                    session_id: &session_id,
                    item_id: &item_id,
                    song_id: "s2",
                    expected_revision: Some(revision),
                },
                1_200,
            )
            .unwrap();
        let override_attempt = runtime.bind_queue_item_song(
            QueueBindingResolution {
                session_id: &session_id,
                item_id: &item_id,
                song_id: "s1",
                expected_revision: Some(runtime.revision()),
            },
            1_300,
        );
        assert_eq!(override_attempt, Err("explicit-song-id".to_string()));
        assert_eq!(runtime.state().queue[0].song_id.as_deref(), Some("s2"));
    }
}
