mod adapter;
mod cli;
mod config;
mod llm;
mod log;
mod mcp;
mod memory;
mod permission;
mod prompt;
mod router;
mod schedule;
mod tools;
mod ui;

use anyhow::Result;
use clap::Parser;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::cli::Args;
use crate::config::AppConfig;
use crate::llm::LlmEngine;
use crate::permission::PermissionGate;
use crate::tools::ToolRegistry;

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let ui = ui::Ui::new(args.ui);
    ui.print_line(&cli::banner(ui.rich()));
    let result = run(args, ui.clone()).await;
    ui.shutdown(result.is_ok());
    result
}

async fn run(args: Args, ui: ui::Ui) -> Result<()> {
    let (cfg, acl_config) = AppConfig::load_all()?;
    let _guard = crate::log::init_tracing(&args.log_level, &cfg.logging, &ui);

    info!("Starting TeamSpeakClaw v{}", env!("CARGO_PKG_VERSION"));
    cfg.log_voice_input_conflicts();
    acl_config.log_startup_summary();

    let config = Arc::new(cfg);
    let gate = Arc::new(PermissionGate::new(acl_config));
    let voice_audio = crate::tools::VoiceAudioHandles::default();
    let data_dir = crate::config::data_dir();
    let memory_store = if config.memory.enabled {
        let store = Arc::new(crate::memory::MemoryStore::open(data_dir.clone()).await?);
        ui.step_ok("memory", "enabled");
        Some(store)
    } else {
        None
    };
    let schedule_store = if config.schedule.enabled {
        let store = Arc::new(crate::schedule::ScheduleStore::open(data_dir).await?);
        ui.step_ok("schedule", "enabled");
        Some(store)
    } else {
        None
    };
    let shutdown = CancellationToken::new();
    let mcp_manager =
        Arc::new(crate::mcp::McpManager::start(&config.mcp_servers, shutdown.child_token()).await?);
    if mcp_manager.has_enabled_servers() {
        let statuses = mcp_manager.server_statuses();
        let total = statuses.len();
        let connected = statuses
            .iter()
            .filter(|s| s.state == crate::mcp::McpServerState::Connected)
            .count();
        let total_tools: usize = statuses.iter().map(|s| s.tool_count).sum();
        ui.step_ok(
            "mcp",
            format!("{connected}/{total} connected ({total_tools} tools)"),
        );
    }
    let registry = Arc::new(ToolRegistry::with_defaults(
        config.clone(),
        voice_audio.clone(),
        Some(mcp_manager.clone()),
        memory_store.clone(),
        schedule_store.clone(),
    ));
    ui.step_ok("tools", format!("{} enabled", registry.list_tools().len()));
    let llm = match LlmEngine::new(config.clone()) {
        Ok(llm) => Arc::new(llm),
        Err(error) => {
            shutdown.cancel();
            mcp_manager.shutdown().await;
            return Err(error);
        }
    };

    let run = crate::adapter::run(crate::adapter::AdapterHandles {
        config,
        gate,
        registry,
        llm,
        shutdown: shutdown.clone(),
        voice_audio,
        memory: memory_store,
        schedule: schedule_store,
        ui: ui.clone(),
    });
    tokio::pin!(run);

    let outcome = tokio::select! {
        result = &mut run => result,
        signal_result = wait_for_shutdown_signal() => {
            shutdown.cancel();
            match signal_result {
                Ok(()) => {
                    info!("Shutdown signal received");
                    run.await
                }
                Err(error) => {
                    let _ = run.await;
                    Err(error)
                }
            }
        }
    };

    shutdown.cancel();
    mcp_manager.shutdown().await;
    outcome
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() -> Result<()> {
    use tokio::signal::unix::SignalKind;

    let mut sigterm = tokio::signal::unix::signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result.map_err(Into::into),
        signal = sigterm.recv() => signal
            .map(|_| ())
            .ok_or_else(|| anyhow::anyhow!("SIGTERM signal stream closed")),
    }
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() -> Result<()> {
    tokio::signal::ctrl_c().await.map_err(Into::into)
}
