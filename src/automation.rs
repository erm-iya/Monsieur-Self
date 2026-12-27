use crate::clock::render_clock_png;
use crate::commands::{BotContext, lookup_cached_peer_ref};
use crate::state::ActionMode;
use crate::text::{escape_html, format_elapsed, format_text_mode, part_frames, stylize_clock};
use anyhow::Result;
use chrono::{Timelike, Utc};
use grammers_client::Client;
use grammers_client::message::{InputMessage, InputReactions, Message};
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use grammers_tl_types::{self as tl, enums::SendMessageAction};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, watch};
use tracing::{debug, warn};

/// Tracks per-chat action cooldowns and the previously uploaded clock avatar so we never spam RPCs.
#[derive(Default)]
pub struct AutomationRuntime {
    last_action: Mutex<HashMap<i64, Instant>>,
    last_clock_photo: Mutex<Option<(tl::types::InputPhoto, Instant)>>,
}

/// Minute-aligned profile scheduler updating online status, name, bio, clock avatar, and crush ping.
pub async fn run_profile_scheduler(
    ctx: Arc<BotContext>,
    client: Client,
    runtime: Arc<AutomationRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut restart_rx = ctx.restart_tx.subscribe();
    let tz = match ctx.cfg.timezone() {
        Ok(tz) => tz,
        Err(err) => {
            warn!(error = %err, "invalid timezone; profile scheduler disabled");
            return;
        }
    };

    loop {
        let now_utc = Utc::now();
        let sleep_secs = (60 - now_utc.second()).max(1) as u64;

        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = restart_rx.changed() => {
                if *restart_rx.borrow() {
                    break;
                }
            }
            _ = tokio::time::sleep(Duration::from_secs(sleep_secs)) => {
                if let Err(err) = run_clock_tick(&ctx, &client, &runtime, tz).await {
                    warn!(error = %err, "profile scheduler tick failed");
                }
            }
        }
    }
}

async fn run_clock_tick(
    ctx: &Arc<BotContext>,
    client: &Client,
    runtime: &Arc<AutomationRuntime>,
    tz: chrono_tz::Tz,
) -> Result<()> {
    let snap = ctx.state.snapshot().await;
    if !snap.any_clock_enabled() {
        return Ok(());
    }

    let _ = client
        .invoke(&tl::functions::account::UpdateStatus { offline: false })
        .await;

    let local = Utc::now().with_timezone(&tz);
    let (h, m, s) = (local.hour(), local.minute(), local.second());
    let stylized = stylize_clock(h, m);

    if snap.timename {
        let _ = client
            .invoke(&tl::functions::account::UpdateProfile {
                first_name: None,
                last_name: Some(stylized.clone()),
                about: None,
            })
            .await;
    }

    if snap.timebio {
        let bio = ctx.cfg.profile.bio_template.replace("{time}", &stylized);
        let _ = client
            .invoke(&tl::functions::account::UpdateProfile {
                first_name: None,
                last_name: None,
                about: Some(bio),
            })
            .await;
    }

    if snap.timecrush && h == m && !snap.crush.is_empty() {
        let msg = ctx
            .cfg
            .profile
            .crush_time_message
            .replace("{time}", &stylized);
        for &uid in &snap.crush {
            if let Some(peer_ref) = lookup_cached_peer_ref(ctx, PeerId::user_unchecked(uid)).await {
                let _ = client.send_message(peer_ref, msg.as_str()).await;
            }
        }
    }

    if snap.timeprofile {
        update_clock_photo(ctx, client, runtime, h, m, s).await?;
    }

    Ok(())
}

async fn update_clock_photo(
    ctx: &Arc<BotContext>,
    client: &Client,
    runtime: &Arc<AutomationRuntime>,
    hour: u32,
    minute: u32,
    second: u32,
) -> Result<()> {
    let bg = ctx.cfg.profile.clock_background.clone();
    let png =
        tokio::task::spawn_blocking(move || render_clock_png(hour, minute, second, bg.as_deref()))
            .await??;

    let mut cursor = Cursor::new(png);
    let len = cursor.get_ref().len();
    let uploaded = client
        .upload_stream(&mut cursor, len, "clock.png".to_string())
        .await?;

    // Delete only the previous auto-generated clock photo so real profile photos stay untouched.
    if let Some((prev, uploaded_at)) = runtime.last_clock_photo.lock().await.take() {
        if uploaded_at.elapsed() < Duration::from_secs(600) {
            let _ = client
                .invoke(&tl::functions::photos::DeletePhotos {
                    id: vec![tl::enums::InputPhoto::Photo(prev)],
                })
                .await;
        }
    }

    let resp = client
        .invoke(&tl::functions::photos::UploadProfilePhoto {
            fallback: true,
            bot: None,
            file: Some(uploaded.raw),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        })
        .await?;

    let tl::enums::photos::Photo::Photo(photos_photo) = resp;
    if let tl::enums::Photo::Photo(p) = photos_photo.photo {
        *runtime.last_clock_photo.lock().await = Some((
            tl::types::InputPhoto {
                id: p.id,
                access_hash: p.access_hash,
                file_reference: p.file_reference,
            },
            Instant::now(),
        ));
    }

    debug!(hour, minute, "updated analog clock profile photo");
    Ok(())
}

/// Apply active text mode transformations to regular outgoing messages (non-commands).
pub async fn handle_outgoing_text_mode(ctx: &Arc<BotContext>, msg: &Message) -> Result<()> {
    let raw = msg.text();
    if raw.trim().is_empty() {
        return Ok(());
    }

    let snap = ctx.state.snapshot().await;
    if snap.afk.status {
        ctx.state.update(|s| s.disable_afk()).await?;
        let _ = msg
            .respond(InputMessage::new().html("<b>AFK Mode Disabled</b>"))
            .await;
    }

    let Some(mode) = snap.active_text_mode() else {
        return Ok(());
    };

    if mode == crate::state::TextMode::Part {
        for frame in part_frames(raw) {
            let _ = msg.edit(frame).await;
            tokio::time::sleep(Duration::from_millis(220)).await;
        }
        return Ok(());
    }

    let reply_sender_id = if mode == crate::state::TextMode::Mention {
        msg.get_reply()
            .await
            .ok()
            .flatten()
            .and_then(|r| r.sender_id())
            .map(|id| id.bare_id_unchecked())
    } else {
        None
    };

    if let Some((formatted, use_html)) = format_text_mode(mode, raw, reply_sender_id) {
        let input = if use_html {
            InputMessage::new().html(formatted)
        } else {
            InputMessage::new().text(formatted)
        };
        let _ = msg.edit(input).await;
    }

    Ok(())
}

/// Handle incoming messages: enemy auto-delete, crush auto-react/forward, AFK replies,
/// channel comment auto-reply, and rate-limited chat action indicators.
pub async fn handle_incoming_message(
    ctx: &Arc<BotContext>,
    client: &Client,
    runtime: &Arc<AutomationRuntime>,
    msg: &Message,
) -> Result<()> {
    let snap = ctx.state.snapshot().await;
    let peer_kind = msg.peer_id().kind();
    let is_private = peer_kind == PeerKind::User;
    let is_group = matches!(peer_kind, PeerKind::Chat | PeerKind::Channel) && !msg.post();
    let sender_id = msg.sender_id().map(|id| id.bare_id_unchecked());

    if let Some(uid) = sender_id {
        if is_private && snap.enemy.contains(&uid) {
            let _ = msg.delete().await;
            return Ok(());
        }

        if is_group && snap.crush.contains(&uid) {
            let _ = msg.react(InputReactions::emoticon("❤️")).await;
            let me = PeerRef {
                id: PeerId::self_user(),
                auth: grammers_session::types::PeerAuth::default(),
            };
            let _ = msg.forward_to(me).await;
        }
    }

    if snap.comment && !snap.comment_text.trim().is_empty() {
        if let Some(tl::enums::MessageFwdHeader::Header(fwd)) = msg.forward_header() {
            if fwd.saved_from_peer.is_some() && !msg.outgoing() {
                let _ = msg.reply(snap.comment_text.as_str()).await;
            }
        }
    }

    if snap.afk.status && (is_private || msg.mentioned()) {
        let sender_is_bot = msg
            .sender()
            .map(|p| matches!(p, grammers_client::peer::Peer::User(u) if u.is_bot() || u.is_self()))
            .unwrap_or(false);
        if !sender_is_bot {
            let elapsed = format_elapsed(snap.afk.time, Utc::now().timestamp() as f64);
            let reply = format!(
                "<b>I'm currently AFK</b> ({elapsed})\nReason: {}\n<i>Automated reply</i>",
                escape_html(&snap.afk.reason)
            );
            let _ = msg.reply(InputMessage::new().html(reply)).await;
        }
    }

    send_throttled_actions(ctx, client, runtime, msg, &snap.active_actions()).await;
    Ok(())
}

/// Notify in private chats when the other party edits a message (skipping reaction-only updates).
pub async fn handle_message_edited(ctx: &Arc<BotContext>, msg: &Message) -> Result<()> {
    if msg.outgoing() || msg.peer_id().kind() != PeerKind::User {
        return Ok(());
    }
    if msg.reaction_count().unwrap_or(0) > 0 {
        return Ok(());
    }
    let tz = ctx.cfg.timezone()?;
    let stamp = Utc::now().with_timezone(&tz).format("%H:%M:%S");
    let sender_id = msg
        .sender_id()
        .map(|id| id.bare_id_unchecked())
        .unwrap_or_else(|| msg.peer_id().bare_id_unchecked());
    let text =
        format!("<a href=\"tg://openmessage?user_id={sender_id}\">Message edited at {stamp}</a>");
    let _ = msg.reply(InputMessage::new().html(text)).await;
    Ok(())
}

async fn send_throttled_actions(
    ctx: &Arc<BotContext>,
    client: &Client,
    runtime: &Arc<AutomationRuntime>,
    msg: &Message,
    actions: &[ActionMode],
) {
    if actions.is_empty() {
        return;
    }
    let chat_key = msg.peer_id().bare_id_unchecked();
    let cooldown = Duration::from_secs(ctx.cfg.limits.action_interval_secs.max(2));
    {
        let mut guard = runtime.last_action.lock().await;
        if let Some(last) = guard.get(&chat_key) {
            if last.elapsed() < cooldown {
                return;
            }
        }
        guard.insert(chat_key, Instant::now());
    }

    let Ok(Some(peer_ref)) = msg.peer_ref().await else {
        return;
    };

    for action in actions {
        let raw = match action {
            ActionMode::Typing => SendMessageAction::SendMessageTypingAction,
            ActionMode::Game => SendMessageAction::SendMessageGamePlayAction,
            ActionMode::Voice => SendMessageAction::SendMessageRecordAudioAction,
            ActionMode::Video => SendMessageAction::SendMessageRecordVideoAction,
            ActionMode::Sticker => SendMessageAction::SendMessageChooseStickerAction,
        };
        let _ = client.action(peer_ref).oneshot(raw).await;
    }
}
