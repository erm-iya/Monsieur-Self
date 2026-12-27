use anyhow::{Context, Result};
use grammers_session::storages::SqliteSession;
use monsieur_self::commands::BotContext;
use monsieur_self::config::AppConfig;
use monsieur_self::helper_bot::run_helper_bot;
use monsieur_self::state::StateStore;
use monsieur_self::userbot::run_userbot;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,monsieur_self=debug"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let mut config_path: Option<PathBuf> = None;
    let mut check_only = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                if let Some(p) = args.next() {
                    config_path = Some(PathBuf::from(p));
                }
            }
            "--check" => check_only = true,
            _ => {}
        }
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = shutdown_tx.send(true);
        }
    });

    loop {
        let cfg = Arc::new(AppConfig::load(config_path.as_deref())?);
        cfg.validate()?;

        let state = StateStore::load_or_create(&cfg.paths.state_file).await?;

        if check_only {
            info!(
                prefix = %cfg.bot.command_prefix,
                timezone = %cfg.profile.timezone,
                helper_bot = cfg.has_helper_bot(),
                gemini = cfg.has_gemini(),
                "configuration and state validated successfully"
            );
            return Ok(());
        }

        if let Some(parent) = cfg
            .telegram
            .session_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            tokio::fs::create_dir_all(parent).await.with_context(|| {
                format!("failed to create session directory {}", parent.display())
            })?;
        }
        let session = Arc::new(
            SqliteSession::open(&cfg.telegram.session_path)
                .await
                .with_context(|| {
                    format!(
                        "failed to open session {}",
                        cfg.telegram.session_path.display()
                    )
                })?,
        );

        let (restart_tx, _restart_rx) = watch::channel(false);
        let ctx = Arc::new(BotContext::new(
            Arc::clone(&cfg),
            state,
            session,
            restart_tx,
        )?);

        info!(
            prefix = %cfg.bot.command_prefix,
            timezone = %cfg.profile.timezone,
            helper_bot = cfg.has_helper_bot(),
            gemini = cfg.has_gemini(),
            "Monsieur-Self v{} initialized",
            env!("CARGO_PKG_VERSION")
        );

        let helper_task = cfg
            .has_helper_bot()
            .then(|| tokio::spawn(run_helper_bot(Arc::clone(&ctx), shutdown_rx.clone())));

        let result = run_userbot(ctx, shutdown_rx.clone()).await;
        if let Some(task) = helper_task {
            let _ = task.await;
        }

        match result {
            Ok(true) => {
                info!("restarting runtime loop");
                continue;
            }
            Ok(false) => {
                info!("shutting down cleanly");
                break;
            }
            Err(err) => {
                error!(error = %err, "userbot exited with error");
                return Err(err);
            }
        }
    }

    Ok(())
}
