pub mod identity;
pub mod search;
pub mod store;

pub use identity::{validate_person_id, PlatformKey};
pub use search::{MemorySearchOutput, MemorySearchQuery, SEARCH_OUTPUT_MAX_CHARS};
pub use store::{MemoryStore, PROFILE_MAX_CHARS};

#[cfg(test)]
pub use identity::{
    generate_person_id, is_valid_person_id, IdentityIndex, IdentityMergeResult, PersonRecord,
    IDENTITY_SCHEMA_VERSION,
};
#[cfg(test)]
pub use search::{MemoryHitKind, MemorySearchHit, SEARCH_TOP_K};
#[cfg(test)]
pub use store::{
    NoteOutcome, ProfileView, SaveOutcome, CHANNEL_MEMORY_MAX_CHARS, HOT_CHANNEL_MAX_CHARS,
    HOT_CONTEXT_TOTAL_MAX_CHARS, HOT_PROFILE_MAX_CHARS, NOTE_ENTRY_MAX_CHARS, NOTE_RETENTION_DAYS,
    PROFILE_LRU_CAPACITY,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn memory_facade_exports_end_to_end_workflow() {
        let dir =
            TempDir(std::env::temp_dir().join(format!("tsclaw-memory-e2e-{}", Uuid::new_v4())));
        assert_eq!(IDENTITY_SCHEMA_VERSION, 1);
        assert_eq!(CHANNEL_MEMORY_MAX_CHARS, 500);
        assert_eq!(PROFILE_MAX_CHARS, 600);
        assert_eq!(NOTE_ENTRY_MAX_CHARS, 200);
        assert_eq!(HOT_CONTEXT_TOTAL_MAX_CHARS, 800);
        assert_eq!(HOT_CHANNEL_MAX_CHARS, 450);
        assert_eq!(HOT_PROFILE_MAX_CHARS, 270);
        assert_eq!(SEARCH_TOP_K, 5);
        assert_eq!(SEARCH_OUTPUT_MAX_CHARS, 1_500);
        assert_eq!(PROFILE_LRU_CAPACITY, 64);
        assert_eq!(NOTE_RETENTION_DAYS, 90);

        let ts_key = PlatformKey::parse("ts:uid-e2e").unwrap();
        let im_key = PlatformKey::for_im("tg-main", "777").unwrap();
        let auto_id = generate_person_id(&ts_key);
        assert!(is_valid_person_id(&auto_id));
        assert_eq!(validate_person_id(&auto_id).unwrap(), auto_id);

        let idx = IdentityIndex::default();
        assert_eq!(idx.version, IDENTITY_SCHEMA_VERSION);
        let rec = PersonRecord {
            display_name: "Tester".to_string(),
            updated_at_utc: "2026-04-15T00:00:00Z".to_string(),
        };
        assert_eq!(rec.display_name, "Tester");

        let store = MemoryStore::open(dir.0.clone()).await.unwrap();
        let ch: SaveOutcome = store
            .save_channel("Channel uses Rust and plays co-op nightly")
            .await
            .unwrap();
        assert!(!ch.cleared);

        let prof: SaveOutcome = store
            .save_profile(Some(&ts_key), "Alice", None, "Prefers concise replies")
            .await
            .unwrap();
        assert_eq!(prof.person_id.as_deref(), Some(auto_id.as_str()));

        let merged: IdentityMergeResult = store
            .bind_identity(&[ts_key.clone(), im_key.clone()], None)
            .await
            .unwrap();
        assert_eq!(merged.person_id, auto_id);

        let view: ProfileView = store.get_profile(Some(&im_key), None).await.unwrap();
        assert!(view.exists);
        assert_eq!(view.bound_keys.len(), 2);

        let note: NoteOutcome = store
            .append_note("event", "Raid scheduled for Friday 21:00")
            .await
            .unwrap();
        assert!(note.entry.contains("[event]"));

        let hot = store.render_hot_context(Some(&im_key)).await;
        assert!(hot.contains("[Channel]"));
        assert!(hot.contains(&format!("[Speaker {auto_id}]")));

        let out: MemorySearchOutput = store
            .search(MemorySearchQuery {
                query: Some("Friday".to_string()),
                ..MemorySearchQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(out.hits.len(), 1);
        let hit: &MemorySearchHit = &out.hits[0];
        assert_eq!(hit.kind, MemoryHitKind::Note);
        assert!(out.rendered.contains("Raid scheduled"));
    }
}
