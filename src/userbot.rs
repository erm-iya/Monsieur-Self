use crate::automation::{
    AutomationRuntime, handle_incoming_message, handle_message_edited, handle_outgoing_text_mode,
    run_profile_scheduler,
};
use crate::commands::{BotContext, handle_outgoing_command};
use anyhow::Result;
use grammers_client::update::Update;
use grammers_client::{Client, SignInError};
use grammers_mtsender::{SenderPool, UpdatesConfiguration};
use std::io::{self, BufRead as _, Write as _};
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::{error, info, warn};

/// Connect the MTProto userbot, perform interactive sign-in if needed, and run the update loop.
/// Returns `Ok(true)` when a restart was requested, or `Ok(false)` on clean shutdown.
pub async fn run_userbot(
    ctx: Arc<BotContext>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<bool> {
    let SenderPool {
        runner,
        updates,
        handle,
    } = SenderPool::new(Arc::clone(&ctx.session), ctx.cfg.telegram.api_id);
    let client = Client::new(handle.clone());
    let pool_task = tokio::spawn(runner.run());

    if !client.is_authorized().await? {
        interactive_sign_in(&client, &ctx.cfg.telegram.api_hash).await?;
    }

    let me = client.get_me().await?;
    info!(
        user_id = me.id().bare_id_unchecked(),
        name = %me.full_name(),
        "userbot authorized and listening for updates"
    );

    let runtime = Arc::new(AutomationRuntime::default());
    let scheduler_task = tokio::spawn(run_profile_scheduler(
        Arc::clone(&ctx),
        client.clone(),
        Arc::clone(&runtime),
        shutdown_rx.clone(),
    ));

    let mut updates = client
        .stream_updates(updates, UpdatesConfiguration { catch_up: true })
        .await
        .map_err(|e| anyhow::anyhow!("failed to start update stream: {e}"))?;
    let mut tasks = JoinSet::new();
    let mut restart_rx = ctx.restart_tx.subscribe();
    let mut should_restart = false;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    info!("userbot received shutdown signal");
                    break;
                }
            }
            _ = restart_rx.changed() => {
                if *restart_rx.borrow() {
                    info!("userbot received restart signal");
                    should_restart = true;
                    break;
                }
            }
            maybe_update = updates.next() => {
                let update = match maybe_update {
                    Ok(u) => u,
                    Err(err) => {
                        warn!(error = %err, "update stream error");
                        continue;
                    }
                };
                match update {
                    Update::NewMessage(msg) => {
                        let ctx_cloned = Arc::clone(&ctx);
                        let client_cloned = client.clone();
                        let rt_cloned = Arc::clone(&runtime);
                        tasks.spawn(async move {
                            let res = if msg.outgoing() {
                                match handle_outgoing_command(&ctx_cloned, &client_cloned, &msg).await {
                                    Ok(true) => Ok(()),
                                    Ok(false) => handle_outgoing_text_mode(&ctx_cloned, &msg).await,
                                    Err(err) => Err(err),
                                }
                            } else {
                                handle_incoming_message(&ctx_cloned, &client_cloned, &rt_cloned, &msg).await
                            };
                            if let Err(err) = res {
                                error!(error = %err, "message handler error");
                            }
                        });
                    }
                    Update::MessageEdited(msg) => {
                        let ctx_cloned = Arc::clone(&ctx);
                        tasks.spawn(async move {
                            if let Err(err) = handle_message_edited(&ctx_cloned, &msg).await {
                                error!(error = %err, "edit watcher error");
                            }
                        });
                    }
                    _ => {}
                }
            }
            Some(res) = tasks.join_next(), if !tasks.is_empty() => {
                if let Err(err) = res {
                    error!(error = %err, "handler task panicked");
                }
            }
        }
    }

    scheduler_task.abort();
    if let Err(err) = updates.sync_update_state().await {
        warn!(error = %err, "failed to sync update state on shutdown");
    }
    handle.quit();
    let _ = pool_task.await;
    while tasks.join_next().await.is_some() {}

    Ok(should_restart)
}

async fn interactive_sign_in(client: &Client, api_hash: &str) -> Result<()> {
    let phone = tokio::task::spawn_blocking(|| {
        prompt("Enter your phone number (international format, e.g. +98912...): ")
    })
    .await??;
    let token = client.request_login_code(phone.trim(), api_hash).await?;
    let code = tokio::task::spawn_blocking(|| prompt("Enter the Telegram login code: ")).await??;

    match client.sign_in(&token, code.trim()).await {
        Ok(_) => Ok(()),
        Err(SignInError::PasswordRequired(pw_token)) => {
            let hint = pw_token.hint().unwrap_or("none").to_string();
            let password = tokio::task::spawn_blocking(move || {
                prompt(&format!("Enter your 2FA password (hint: {hint}): "))
            })
            .await??;
            client
                .check_password(pw_token, password.trim())
                .await
                .map(|_| ())
                .map_err(|e| anyhow::anyhow!("2FA verification failed: {e}"))
        }
        Err(e) => Err(anyhow::anyhow!("sign in failed: {e}")),
    }
}

fn prompt(message: &str) -> Result<String> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(message.as_bytes())?;
    stdout.flush()?;

    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}
