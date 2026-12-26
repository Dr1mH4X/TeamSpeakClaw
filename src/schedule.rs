//! 确定性定时提醒存储与后台调度运行器（不触发 LLM 回合）。

pub mod runner;
pub mod store;

pub use runner::{run, ScheduleRunnerHandles};
pub use store::{AddScheduleRequest, ScheduleRepeat, ScheduleStore, ScheduleTarget};
#[cfg(test)]
pub use store::{ScheduleStatus, ScheduleTask, ScheduleView};

#[cfg(test)]
mod tests {
    use super::{
        run, AddScheduleRequest, ScheduleRepeat, ScheduleRunnerHandles, ScheduleStatus,
        ScheduleStore, ScheduleTarget, ScheduleTask, ScheduleView,
    };
    use crate::adapter::headless::TsAdapter;
    use crate::config::AppConfig;
    use crate::tools::VoiceAudioHandles;
    use chrono::{TimeDelta, Utc};
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn root_reexports_expose_complete_schedule_surface() {
        let dir = std::env::temp_dir().join(format!("tsc-schedule-root-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(ScheduleStore::open(dir.clone()).await.unwrap());
        let now = Utc::now();
        let due_at = now + TimeDelta::seconds(300);

        let view: ScheduleView = store
            .add_task(AddScheduleRequest {
                text: "check surface".to_string(),
                due_at_utc: due_at,
                repeat: ScheduleRepeat::Once,
                target: ScheduleTarget::TsChannel,
                speak_tts: false,
                creator_key: "ts:u1".to_string(),
                creator_name: "Alice".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(view.status, ScheduleStatus::Active);

        let due: Vec<ScheduleTask> = store
            .collect_due_tasks(due_at + TimeDelta::seconds(1))
            .await
            .unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, view.id);

        let client = Arc::new(tsclient_rs::Client::new(
            tsclient_rs::generate_identity(8),
            "127.0.0.1:9987".to_string(),
            "bot".to_string(),
            tsclient_rs::ClientOptions::default(),
        ));
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        run(
            ScheduleRunnerHandles {
                store,
                config: Arc::new(AppConfig::default()),
                ts_adapter: TsAdapter::for_test(client),
                connectors: None,
                voice_audio: VoiceAudioHandles::default(),
            },
            shutdown,
        )
        .await;

        let _ = std::fs::remove_dir_all(&dir);
    }
}
