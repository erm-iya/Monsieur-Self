use anyhow::Result;
use monsieur_self::config::AppConfig;
use monsieur_self::state::StateStore;
use std::path::PathBuf;
use tracing::info;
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

    let cfg = AppConfig::load(config_path.as_deref())?;
    cfg.validate()?;

    let store = StateStore::load_or_create(&cfg.paths.state_file).await?;
    let snap = store.snapshot().await;

    info!(
        state_file = %store.path().display(),
        prefix = %cfg.bot.command_prefix,
        timezone = %cfg.profile.timezone,
        helper_bot = cfg.has_helper_bot(),
        gemini = cfg.has_gemini(),
        notes = snap.notes.len(),
        "Monsieur-Self v{} initialized",
        env!("CARGO_PKG_VERSION")
    );

    if check_only {
        info!("configuration and state validated successfully");
        return Ok(());
    }

    info!("waiting for shutdown signal (Ctrl+C)");
    tokio::signal::ctrl_c().await?;
    info!("shutting down cleanly");
    Ok(())
}
