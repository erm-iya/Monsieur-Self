use crate::config::AppConfig;
use crate::gemini::GeminiClient;
use crate::parser::{Command, parse_command};
use crate::state::{BotState, StateStore};
use crate::text::{escape_html, format_elapsed, small_caps, truncate_chars};
use crate::tools::{
    collect_system_stats, format_uptime, generate_qr_png, rdap_lookup, translate_mymemory,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use grammers_client::Client;
use grammers_client::message::{InputMessage, Message};
use grammers_client::peer::{Peer, Role};
use grammers_session::Session;
use grammers_session::storages::SqliteSession;
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use grammers_tl_types as tl;
use rand::seq::SliceRandom;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::watch;
use tracing::{debug, warn};

const TG_TEXT_LIMIT: usize = 4000;

pub struct BotContext {
    pub cfg: Arc<AppConfig>,
    pub state: StateStore,
    pub session: Arc<SqliteSession>,
    pub gemini: Option<GeminiClient>,
    pub started_at: Instant,
    pub restart_tx: watch::Sender<bool>,
}

impl BotContext {
    pub fn new(
        cfg: Arc<AppConfig>,
        state: StateStore,
        session: Arc<SqliteSession>,
        restart_tx: watch::Sender<bool>,
    ) -> Result<Self> {
        let gemini = if cfg.has_gemini() {
            Some(GeminiClient::new(
                cfg.gemini.api_key.clone(),
                cfg.gemini.model.clone(),
                cfg.gemini.request_timeout_secs,
            )?)
        } else {
            None
        };

        Ok(Self {
            cfg,
            state,
            session,
            gemini,
            started_at: Instant::now(),
            restart_tx,
        })
    }
}

/// Dispatch an outgoing userbot command. Returns `true` if a command matched.
pub async fn handle_outgoing_command(
    ctx: &Arc<BotContext>,
    client: &Client,
    msg: &Message,
) -> Result<bool> {
    let raw = msg.text();
    let Some(cmd) = parse_command(raw, &ctx.cfg.bot.command_prefix) else {
        return Ok(false);
    };

    // Disable AFK automatically on normal outgoing commands except AFK/note meta actions.
    if !matches!(
        cmd,
        Command::Afk(_)
            | Command::SaveNote { .. }
            | Command::ListNotes
            | Command::DelNote(_)
            | Command::UseNote(_)
    ) {
        if ctx.state.update(|s| s.disable_afk()).await? {
            let _ = msg
                .respond(InputMessage::new().html("<b>AFK Mode Disabled</b>"))
                .await;
        }
    }

    debug!(command = ?cmd, "executing outgoing command");

    let res = execute_command(ctx, client, msg, cmd).await;
    if let Err(err) = res {
        warn!(error = %err, "command execution failed");
        let text = format!(
            "<b>Error:</b> <code>{}</code>",
            escape_html(&truncate_chars(&err.to_string(), 900))
        );
        let _ = msg.edit(InputMessage::new().html(text)).await;
    }

    Ok(true)
}

async fn execute_command(
    ctx: &Arc<BotContext>,
    client: &Client,
    msg: &Message,
    cmd: Command,
) -> Result<()> {
    let peer = msg
        .peer_ref()
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .context("missing peer reference for message")?;

    match cmd {
        Command::Robot => {
            msg.edit(InputMessage::new().html(format!(
                "<b>{}</b> · v{}",
                small_caps("Monsieur-Self is online"),
                env!("CARGO_PKG_VERSION")
            )))
            .await?;
        }
        Command::Ping => {
            let t0 = Instant::now();
            msg.edit("Pinging...").await?;
            let ms = t0.elapsed().as_millis();
            let uptime = format_uptime(ctx.started_at.elapsed().as_secs());
            msg.edit(InputMessage::new().html(format!(
                "<b>Pong!</b>\n• Edit RTT: <code>{ms} ms</code>\n• Uptime: <code>{uptime}</code>"
            )))
            .await?;
        }
        Command::Stats => {
            let st = collect_system_stats(ctx.started_at);
            let uptime = format_uptime(st.uptime_secs);
            msg.edit(InputMessage::new().html(format!(
                "<b>{}</b>\n• Process RAM: <code>{:.1} MB</code>\n• System RAM: <code>{:.1}%</code> of <code>{:.1} GB</code>\n• CPU: <code>{:.1}%</code>\n• Uptime: <code>{uptime}</code>",
                small_caps("system status"),
                st.process_mem_mb,
                st.used_mem_percent,
                st.total_mem_gb,
                st.cpu_percent,
            )))
            .await?;
        }
        Command::Help => {
            let snap = ctx.state.snapshot().await;
            let text = render_help(&ctx.cfg.bot.command_prefix, &snap, ctx.gemini.is_some());
            msg.edit(InputMessage::new().html(text)).await?;
        }
        Command::Panel => {
            invoke_helper_inline(ctx, client, msg, peer, "panel").await?;
        }
        Command::Xo => {
            invoke_helper_inline(ctx, client, msg, peer, "xo").await?;
        }
        Command::Restart => {
            msg.edit(InputMessage::new().html("<b>Restarting Monsieur-Self...</b>"))
                .await?;
            let _ = ctx.restart_tx.send(true);
        }
        Command::Ask(prompt) => {
            let Some(gemini) = &ctx.gemini else {
                msg.edit(
                    InputMessage::new()
                        .html("<b>Gemini not configured.</b> Set <code>GEMINI_API_KEY</code> or <code>[gemini].api_key</code>."),
                )
                .await?;
                return Ok(());
            };
            msg.edit(InputMessage::new().html(format!(
                "<b>Asking {}...</b>\n<code>{}</code>",
                escape_html(gemini.model()),
                escape_html(&truncate_chars(&prompt, 300))
            )))
            .await?;
            let answer = gemini.generate(&prompt).await?;
            msg.edit(truncate_chars(&answer, TG_TEXT_LIMIT)).await?;
        }
        Command::Afk(reason) => {
            let r = reason.unwrap_or_else(|| "I'm currently away.".to_string());
            ctx.state.update(|s| s.enable_afk(r.clone())).await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>AFK Mode Enabled</b>\nReason: {}",
                escape_html(&r)
            )))
            .await?;
        }
        Command::SaveNote { key, text } => {
            let value = match text {
                Some(t) => t,
                None => match msg.get_reply().await? {
                    Some(replied) if !replied.text().is_empty() => replied.text().to_string(),
                    _ => {
                        msg.edit(
                            InputMessage::new()
                                .html("Provide text or reply to a message: <code>.save &lt;key&gt; &lt;text&gt;</code>"),
                        )
                        .await?;
                        return Ok(());
                    }
                },
            };
            ctx.state
                .update(|s| s.notes.insert(key.clone(), value))
                .await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>Note Saved</b>\nKey: <code>{}</code> (use <code>#{}</code>)",
                escape_html(&key),
                escape_html(&key)
            )))
            .await?;
        }
        Command::ListNotes => {
            let snap = ctx.state.snapshot().await;
            if snap.notes.is_empty() {
                msg.edit("No saved notes yet.").await?;
            } else {
                let list = snap
                    .notes
                    .keys()
                    .map(|k| format!("• <code>#{}</code>", escape_html(k)))
                    .collect::<Vec<_>>()
                    .join("\n");
                msg.edit(InputMessage::new().html(format!("<b>Saved Notes:</b>\n{list}")))
                    .await?;
            }
        }
        Command::DelNote(key) => {
            let removed = ctx.state.update(|s| s.notes.remove(&key).is_some()).await?;
            if removed {
                msg.edit(
                    InputMessage::new()
                        .html(format!("Deleted note <code>{}</code>.", escape_html(&key))),
                )
                .await?;
            } else {
                msg.edit(InputMessage::new().html(format!(
                    "Note <code>{}</code> was not found.",
                    escape_html(&key)
                )))
                .await?;
            }
        }
        Command::UseNote(key) => {
            let note = ctx.state.snapshot().await.notes.get(&key).cloned();
            if let Some(content) = note {
                msg.edit(content).await?;
            }
        }
        Command::SetProfileToggle { toggle, enabled } => {
            ctx.state
                .update(|s| s.set_profile_toggle(toggle, enabled))
                .await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>{}</b> → <code>{}</code>",
                escape_html(toggle.as_key()),
                on_off(enabled)
            )))
            .await?;
        }
        Command::SetComment(enabled) => {
            ctx.state.update(|s| s.comment = enabled).await?;
            msg.edit(
                InputMessage::new()
                    .html(format!("<b>comment</b> → <code>{}</code>", on_off(enabled))),
            )
            .await?;
        }
        Command::SetCommentText(text) => {
            ctx.state.update(|s| s.comment_text = text.clone()).await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>comment text</b> updated to: {}",
                escape_html(&text)
            )))
            .await?;
        }
        Command::SetTextMode { mode, enabled } => {
            ctx.state.update(|s| s.set_text_mode(mode, enabled)).await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>{} mode</b> → <code>{}</code>",
                escape_html(mode.as_key()),
                on_off(enabled)
            )))
            .await?;
        }
        Command::SetActionMode { mode, enabled } => {
            ctx.state
                .update(|s| s.set_action_mode(mode, enabled))
                .await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>{} action</b> → <code>{}</code>",
                escape_html(mode.as_key()),
                on_off(enabled)
            )))
            .await?;
        }
        Command::AddCrush(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let added = ctx.state.update(|s| s.add_crush(uid)).await?;
            let label = if added { "Added to" } else { "Already in" };
            msg.edit(InputMessage::new().html(format!(
                "{label} crush list: <a href=\"tg://user?id={uid}\">{uid}</a>"
            )))
            .await?;
        }
        Command::DelCrush(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let removed = ctx.state.update(|s| s.remove_crush(uid)).await?;
            let label = if removed { "Removed from" } else { "Not in" };
            msg.edit(InputMessage::new().html(format!(
                "{label} crush list: <a href=\"tg://user?id={uid}\">{uid}</a>"
            )))
            .await?;
        }
        Command::ListCrush => {
            let list = ctx.state.snapshot().await.crush;
            msg.edit(InputMessage::new().html(render_user_list("Crush List", &list)))
                .await?;
        }
        Command::AddEnemy(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let added = ctx.state.update(|s| s.add_enemy(uid)).await?;
            let label = if added { "Added to" } else { "Already in" };
            msg.edit(InputMessage::new().html(format!(
                "{label} enemy list: <a href=\"tg://user?id={uid}\">{uid}</a>"
            )))
            .await?;
        }
        Command::DelEnemy(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let removed = ctx.state.update(|s| s.remove_enemy(uid)).await?;
            let label = if removed { "Removed from" } else { "Not in" };
            msg.edit(InputMessage::new().html(format!(
                "{label} enemy list: <a href=\"tg://user?id={uid}\">{uid}</a>"
            )))
            .await?;
        }
        Command::ListEnemy => {
            let list = ctx.state.snapshot().await.enemy;
            msg.edit(InputMessage::new().html(render_user_list("Enemy List", &list)))
                .await?;
        }
        Command::TagAll => {
            let mut lines = vec!["<b>Tagging members</b>".to_string()];
            let mut iter = client.iter_participants(peer);
            let mut count = 0usize;
            while let Some(p) = iter.next().await? {
                if count >= 100 {
                    break;
                }
                if p.user.is_bot() {
                    continue;
                }
                let name = escape_html(&p.user.full_name());
                lines.push(format!(
                    "• <a href=\"tg://user?id={}\">{name}</a>",
                    p.user.id().bare_id_unchecked()
                ));
                count += 1;
            }
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new().html(truncate_chars(&lines.join("\n"), TG_TEXT_LIMIT)),
                )
                .await?;
        }
        Command::TagAdmins => {
            let mut lines = vec!["<b>Tagging admins</b>".to_string()];
            let mut iter = client
                .iter_participants(peer)
                .filter(tl::enums::ChannelParticipantsFilter::ChannelParticipantsAdmins);
            while let Some(p) = iter.next().await? {
                if matches!(p.role, Role::Admin(_) | Role::Creator(_)) {
                    let name = escape_html(&p.user.full_name());
                    lines.push(format!(
                        "• <a href=\"tg://user?id={}\">{name}</a>",
                        p.user.id().bare_id_unchecked()
                    ));
                }
            }
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new().html(truncate_chars(&lines.join("\n"), TG_TEXT_LIMIT)),
                )
                .await?;
        }
        Command::Report => {
            let mut mentions = String::from("<b>Report submitted to admins</b>");
            let mut iter = client
                .iter_participants(peer)
                .filter(tl::enums::ChannelParticipantsFilter::ChannelParticipantsAdmins);
            while let Some(p) = iter.next().await? {
                if matches!(p.role, Role::Admin(_) | Role::Creator(_)) && !p.user.is_bot() {
                    mentions.push_str(&format!(
                        "<a href=\"tg://user?id={}\">\u{2066}</a>",
                        p.user.id().bare_id_unchecked()
                    ));
                }
            }
            let reply_id = msg.reply_to_message_id().unwrap_or_else(|| msg.id());
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new().html(mentions).reply_to(Some(reply_id)),
                )
                .await?;
        }
        Command::Clean(count) => {
            let cap = count.min(ctx.cfg.limits.max_clean_count);
            let mut ids = Vec::new();
            let mut iter = client.iter_messages(peer).limit(cap);
            while let Some(m) = iter.next().await? {
                ids.push(m.id());
            }
            let deleted = ids.len();
            if !ids.is_empty() {
                client.delete_messages(peer, &ids).await?;
            }
            client
                .send_message(
                    peer,
                    InputMessage::new().html(format!("Deleted <code>{deleted}</code> messages.")),
                )
                .await?;
        }
        Command::Pin => {
            let replied = msg
                .get_reply()
                .await?
                .context("reply to a message to pin")?;
            msg.delete().await?;
            client.pin_message(peer, replied.id()).await?;
        }
        Command::Unpin => {
            let target_id = match msg.get_reply().await? {
                Some(r) => r.id(),
                None => {
                    msg.delete().await?;
                    client.unpin_all_messages(peer).await?;
                    return Ok(());
                }
            };
            msg.delete().await?;
            client.unpin_message(peer, target_id).await?;
        }
        Command::Ban(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let user_ref = lookup_user_ref(ctx, uid).await?;
            msg.delete().await?;
            client.kick_participant(peer, user_ref).await?;
        }
        Command::VoiceCall { minutes, title } => {
            let call_title = match title {
                Some(t) => t,
                None => msg
                    .get_reply()
                    .await?
                    .map(|r| r.text().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Voice Call".to_string()),
            };
            let schedule_date =
                (Utc::now() + chrono::Duration::minutes(minutes as i64)).timestamp() as i32;
            client
                .invoke(&tl::functions::phone::CreateGroupCall {
                    rtmp_stream: false,
                    peer: peer.into(),
                    random_id: rand::random::<i32>(),
                    title: Some(call_title.clone()),
                    schedule_date: Some(schedule_date),
                })
                .await?;
            msg.edit(InputMessage::new().html(format!(
                "<b>Group Voice Call Scheduled</b>\n• Title: {}\n• In: <code>{minutes}m</code>",
                escape_html(&call_title)
            )))
            .await?;
        }
        Command::Info(target) => {
            let uid = resolve_target_user_id(client, msg, target.as_deref()).await?;
            let user_ref = lookup_user_ref(ctx, uid).await?;
            let full = client
                .invoke(&tl::functions::users::GetFullUser {
                    id: user_ref.into(),
                })
                .await?;
            let tl::enums::users::UserFull::Full(user_full) = full;
            let user = user_full
                .users
                .first()
                .context("user missing in GetFullUser response")?;
            let (first, last, username, phone) = match user {
                tl::enums::User::User(u) => (
                    u.first_name.as_deref().unwrap_or("-"),
                    u.last_name.as_deref().unwrap_or("-"),
                    u.username.as_deref().unwrap_or("-"),
                    u.phone.as_deref().unwrap_or("-"),
                ),
                tl::enums::User::Empty(_) => ("-", "-", "-", "-"),
            };
            let bio = match user_full.full_user {
                tl::enums::UserFull::Full(f) => f.about.unwrap_or_else(|| "-".to_string()),
            };
            let tz = ctx.cfg.timezone()?;
            let now_str = Utc::now().with_timezone(&tz).format("%H:%M:%S");
            let text = format!(
                "<b>User Info</b>\n• ID: <code>{uid}</code>\n• Name: {} {}\n• Username: @{}\n• Phone: <code>{}</code>\n• Bio: {}\n• Time: <code>{now_str}</code>",
                escape_html(first),
                escape_html(last),
                escape_html(username),
                escape_html(phone),
                escape_html(&truncate_chars(&bio, 300)),
            );
            msg.edit(InputMessage::new().html(text)).await?;
        }
        Command::Status => {
            let mut private_chats = 0usize;
            let mut bots = 0usize;
            let mut groups = 0usize;
            let mut channels = 0usize;
            let mut admin_groups = 0usize;
            let mut admin_channels = 0usize;
            let mut unread = 0i64;
            let mut unread_mentions = 0i64;
            let mut largest_group = 0usize;

            let mut dialogs = client.iter_dialogs();
            while let Some(dialog) = dialogs.next().await? {
                match dialog.peer() {
                    Peer::User(u) => {
                        private_chats += 1;
                        if u.is_bot() {
                            bots += 1;
                        }
                    }
                    Peer::Group(g) => {
                        groups += 1;
                        if let tl::enums::Chat::Channel(ch) = &g.raw {
                            if ch.creator || ch.admin_rights.is_some() {
                                admin_groups += 1;
                            }
                            if let Some(n) = ch.participants_count {
                                largest_group = largest_group.max(n as usize);
                            }
                        } else if let tl::enums::Chat::Chat(ch) = &g.raw {
                            if ch.creator || ch.admin_rights.is_some() {
                                admin_groups += 1;
                            }
                            largest_group = largest_group.max(ch.participants_count as usize);
                        }
                    }
                    Peer::Channel(ch) => {
                        channels += 1;
                        if ch.raw.creator || ch.admin_rights().is_some() {
                            admin_channels += 1;
                        }
                    }
                    Peer::Community(_) => {
                        groups += 1;
                    }
                }
                if let tl::enums::Dialog::Dialog(d) = &dialog.raw {
                    unread += d.unread_count as i64;
                    unread_mentions += d.unread_mentions_count as i64;
                }
            }

            let text = format!(
                "<b>{}</b>\n• Private chats: <code>{private_chats}</code> (bots: <code>{bots}</code>)\n• Groups: <code>{groups}</code> (admin: <code>{admin_groups}</code>)\n• Channels: <code>{channels}</code> (admin: <code>{admin_channels}</code>)\n• Largest group: <code>{largest_group}</code> members\n• Unread: <code>{unread}</code> (mentions: <code>{unread_mentions}</code>)",
                small_caps("account status")
            );
            msg.edit(InputMessage::new().html(text)).await?;
        }
        Command::Sessions => {
            let auths = client
                .invoke(&tl::functions::account::GetAuthorizations {})
                .await?;
            let tl::enums::account::Authorizations::Authorizations(auths) = auths;
            let mut out = String::from("<b>Active Sessions</b>\n\n");
            for a in auths.authorizations.iter().take(15) {
                let tl::enums::Authorization::Authorization(auth) = a;
                let created = DateTime::<Utc>::from_timestamp(auth.date_created as i64, 0)
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "-".to_string());
                let badge = if auth.current { " (current)" } else { "" };
                out.push_str(&format!(
                    "• <b>{}</b>{badge}\n  {} · {} · {}\n  Created: <code>{created}</code> · {}\n",
                    escape_html(&auth.device_model),
                    escape_html(&auth.app_name),
                    escape_html(&auth.platform),
                    escape_html(&auth.country),
                    escape_html(&auth.system_version),
                ));
            }
            msg.edit(InputMessage::new().html(truncate_chars(&out, TG_TEXT_LIMIT)))
                .await?;
        }
        Command::QrCode(content) => {
            let png = generate_qr_png(&content)?;
            let mut cursor = Cursor::new(png);
            let len = cursor.get_ref().len();
            let uploaded = client
                .upload_stream(&mut cursor, len, "qrcode.png".to_string())
                .await?;
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new().photo(uploaded).html(format!(
                        "<b>QR Code:</b> <code>{}</code>",
                        escape_html(&truncate_chars(&content, 200))
                    )),
                )
                .await?;
        }
        Command::Whois(domain) => {
            msg.edit(InputMessage::new().html(format!(
                "Querying RDAP for <code>{}</code>...",
                escape_html(&domain)
            )))
            .await?;
            let info = rdap_lookup(&domain).await?;
            let status = if info.status.is_empty() {
                "-".to_string()
            } else {
                info.status.join(", ")
            };
            let ns = if info.nameservers.is_empty() {
                "-".to_string()
            } else {
                info.nameservers.join(", ")
            };
            let text = format!(
                "<b>RDAP / WHOIS</b>\n• Domain: <code>{}</code>\n• Status: <code>{}</code>\n• Registered: <code>{}</code>\n• Expires: <code>{}</code>\n• Nameservers: <code>{}</code>",
                escape_html(&info.domain),
                escape_html(&status),
                escape_html(info.registered.as_deref().unwrap_or("-")),
                escape_html(info.expires.as_deref().unwrap_or("-")),
                escape_html(&truncate_chars(&ns, 300)),
            );
            msg.edit(InputMessage::new().html(text)).await?;
        }
        Command::Translate(lang) => {
            let target_lang = lang.unwrap_or_else(|| "fa".to_string());
            let replied = msg
                .get_reply()
                .await?
                .context("reply to a message to translate")?;
            let source = replied.text();
            if source.trim().is_empty() {
                msg.edit("Replied message has no text to translate.")
                    .await?;
                return Ok(());
            }
            let translated = if let Some(gemini) = &ctx.gemini {
                gemini.translate(source, &target_lang).await?
            } else {
                translate_mymemory(source, &target_lang).await?
            };
            msg.edit(InputMessage::new().html(format!(
                "<b>Translated → <code>{}</code></b>\n\n{}",
                escape_html(&target_lang),
                escape_html(&truncate_chars(&translated, 3500))
            )))
            .await?;
        }
        Command::Download => {
            let replied = msg
                .get_reply()
                .await?
                .context("reply to a media message to download")?;
            let media = replied
                .media()
                .context("replied message does not contain downloadable media")?;
            tokio::fs::create_dir_all(&ctx.cfg.paths.downloads_dir).await?;
            let file_name = format!(
                "media_{}_{}.bin",
                replied.peer_id().bare_id_unchecked(),
                replied.id()
            );
            let dest = ctx.cfg.paths.downloads_dir.join(&file_name);
            msg.edit("Downloading media...").await?;
            client.download_media(&media, &dest).await?;
            let uploaded = client.upload_file(&dest).await?;
            let target_peer = match ctx.cfg.telegram.log_channel_id {
                Some(id) => {
                    let bare = normalize_channel_id(id);
                    lookup_cached_peer_ref(ctx, PeerId::channel_unchecked(bare))
                        .await
                        .unwrap_or(peer)
                }
                None => PeerRef {
                    id: PeerId::self_user(),
                    auth: grammers_session::types::PeerAuth::default(),
                },
            };
            client
                .send_message(
                    target_peer,
                    InputMessage::new()
                        .document(uploaded)
                        .text(format!("Saved from msg #{}", replied.id())),
                )
                .await?;
            let _ = tokio::fs::remove_file(&dest).await;
            msg.delete().await?;
        }
        Command::FindText(query) => {
            msg.edit(InputMessage::new().html(format!(
                "Searching for <code>{}</code>...",
                escape_html(&query)
            )))
            .await?;
            let mut found = Vec::new();
            let mut iter = client.search_messages(peer).query(&query).limit(20);
            while let Some(m) = iter.next().await? {
                found.push(m.id());
            }
            if !found.is_empty() {
                let me = PeerRef {
                    id: PeerId::self_user(),
                    auth: grammers_session::types::PeerAuth::default(),
                };
                client.forward_messages(me, &found, peer).await?;
            }
            msg.edit(InputMessage::new().html(format!(
                "Forwarded <code>{}</code> matches for <code>{}</code> to Saved Messages.",
                found.len(),
                escape_html(&query)
            )))
            .await?;
        }
        Command::SendMessage(minutes) => {
            let replied = msg
                .get_reply()
                .await?
                .context("reply to a message to schedule it")?;
            let when = SystemTime::now() + Duration::from_secs((minutes as u64) * 60);
            client
                .send_message(
                    peer,
                    InputMessage::new()
                        .text(replied.text())
                        .schedule_date(Some(when)),
                )
                .await?;
            msg.edit(InputMessage::new().html(format!(
                "Message scheduled in <code>{minutes}</code> minutes."
            )))
            .await?;
        }
        Command::MyPhone => {
            let me = client.get_me().await?;
            let phone = me
                .phone()
                .context("phone number is not visible")?
                .to_string();
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new().media(tl::types::InputMediaContact {
                        phone_number: phone,
                        first_name: me.first_name().unwrap_or("").to_string(),
                        last_name: me.last_name().unwrap_or("").to_string(),
                        vcard: String::new(),
                    }),
                )
                .await?;
        }
        Command::Screenshot => {
            let reply_id = msg.reply_to_message_id().unwrap_or_else(|| msg.id());
            client
                .invoke(&tl::functions::messages::SendScreenshotNotification {
                    peer: peer.into(),
                    reply_to: tl::types::InputReplyToMessage {
                        reply_to_msg_id: reply_id,
                        top_msg_id: None,
                        reply_to_peer_id: None,
                        quote_text: None,
                        quote_entities: None,
                        quote_offset: None,
                        monoforum_peer_id: None,
                        todo_item_id: None,
                        poll_option: None,
                        quote_rich: None,
                    }
                    .into(),
                    random_id: rand::random::<i64>(),
                })
                .await?;
            msg.delete().await?;
        }
        Command::Whisper(text) => {
            let target_id = if let Some(replied) = msg.get_reply().await? {
                replied.sender_id().map(|id| id.bare_id_unchecked())
            } else if peer.id.kind() == PeerKind::User {
                Some(peer.id.bare_id_unchecked())
            } else {
                None
            };
            let Some(uid) = target_id else {
                msg.edit("Reply to a user in a group or run inside a private chat.")
                    .await?;
                return Ok(());
            };
            let bot = client
                .resolve_username("whisperbot")
                .await?
                .context("could not resolve @whisperbot")?;
            let bot_ref = bot
                .to_ref()
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))?
                .context("missing @whisperbot peer ref")?;
            let mut results = client
                .inline_query(bot_ref, &format!("{text} {uid}"))
                .peer(peer);
            let first = results
                .next()
                .await?
                .context("@whisperbot returned no inline results")?;
            msg.delete().await?;
            first.send(peer).await?;
        }
        Command::Dice(target) => {
            msg.delete().await?;
            let dice_media = tl::types::InputMediaDice {
                emoticon: "🎲".to_string(),
            };
            // Cap attempts so a streak of bad rolls cannot trigger a flood wait.
            for _ in 0..20 {
                let sent = client
                    .send_message(peer, InputMessage::new().media(dice_media.clone()))
                    .await?;
                let value = match &sent.raw {
                    tl::enums::Message::Message(m) => match &m.media {
                        Some(tl::enums::MessageMedia::Dice(d)) => Some(d.value),
                        _ => None,
                    },
                    _ => None,
                };
                if value == Some(target as i32) {
                    break;
                }
                let _ = sent.delete().await;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        Command::Fun(kind) => {
            let mut frames: Vec<&str> = match kind.as_str() {
                "love" => vec!["🤍", "🖤", "💜", "💙", "💚", "💛", "🧡", "❤️", "🤎", "💖"],
                "oclock" => vec![
                    "🕐", "🕑", "🕒", "🕓", "🕔", "🕕", "🕖", "🕗", "🕘", "🕙", "🕚", "🕛",
                ],
                "star" => vec!["💥", "⚡", "✨", "🌟", "⭐", "💫"],
                "snow" => vec!["❄️", "☃️", "⛄"],
                _ => {
                    msg.edit("Unknown fun mode. Try: love, oclock, star, snow.")
                        .await?;
                    return Ok(());
                }
            };
            frames.shuffle(&mut rand::rng());
            for frame in frames {
                tokio::time::sleep(Duration::from_millis(750)).await;
                let _ = msg.edit(frame).await;
            }
        }
        Command::Heart => {
            for round in 1..=3 {
                for step in 1..=10 {
                    let bar = "❤️".repeat(step);
                    let _ = msg.edit(format!("➣ {round} {bar} | {}%", step * 10)).await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        }
        Command::Spam { text, count } => {
            let capped = count.min(ctx.cfg.limits.max_spam_count);
            let reply_id = msg.reply_to_message_id();
            msg.delete().await?;
            for _ in 0..capped {
                client
                    .send_message(peer, InputMessage::new().text(&text).reply_to(reply_id))
                    .await?;
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        Command::Flood { text, count } => {
            let capped = count.min(ctx.cfg.limits.max_flood_lines);
            let reply_id = msg.reply_to_message_id();
            let body = std::iter::repeat_n(text.as_str(), capped)
                .collect::<Vec<_>>()
                .join("\n");
            msg.delete().await?;
            client
                .send_message(
                    peer,
                    InputMessage::new()
                        .text(truncate_chars(&body, TG_TEXT_LIMIT))
                        .reply_to(reply_id),
                )
                .await?;
        }
    }

    Ok(())
}

async fn invoke_helper_inline(
    ctx: &Arc<BotContext>,
    client: &Client,
    msg: &Message,
    peer: PeerRef,
    query: &str,
) -> Result<()> {
    let username = ctx.cfg.bot.username.trim();
    if username.is_empty() {
        msg.edit(
            InputMessage::new().html(
                "<b>Helper bot not configured.</b> Set <code>[bot].username</code> in <code>config.toml</code>.",
            ),
        )
        .await?;
        return Ok(());
    }
    let bot = client
        .resolve_username(username)
        .await?
        .with_context(|| format!("could not resolve helper bot @{username}"))?;
    let bot_ref = bot
        .to_ref()
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .context("missing helper bot peer reference")?;
    let mut results = client.inline_query(bot_ref, query).peer(peer);
    let first = results.next().await?.with_context(|| {
        format!("helper bot @{username} returned no inline result for '{query}'")
    })?;
    msg.delete().await?;
    first.send(peer).await?;
    Ok(())
}

async fn resolve_target_user_id(client: &Client, msg: &Message, arg: Option<&str>) -> Result<i64> {
    if let Some(replied) = msg.get_reply().await? {
        if let Some(sender) = replied.sender_id() {
            return Ok(sender.bare_id_unchecked());
        }
    }
    if let Some(raw) = arg.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(id) = raw.parse::<i64>() {
            return Ok(id);
        }
        let username = raw.trim_start_matches('@');
        if let Some(peer) = client.resolve_username(username).await? {
            return Ok(peer.id().bare_id_unchecked());
        }
        anyhow::bail!("could not resolve user {raw}");
    }
    if msg.peer_id().kind() == PeerKind::User {
        return Ok(msg.peer_id().bare_id_unchecked());
    }
    anyhow::bail!("reply to a user or provide a user ID / @username")
}

pub(crate) async fn lookup_cached_peer_ref(ctx: &Arc<BotContext>, id: PeerId) -> Option<PeerRef> {
    let info = ctx.session.peer(id).await.ok()??;
    Some(PeerRef {
        id,
        auth: info.auth()?,
    })
}

async fn lookup_user_ref(ctx: &Arc<BotContext>, user_id: i64) -> Result<PeerRef> {
    lookup_cached_peer_ref(ctx, PeerId::user_unchecked(user_id))
        .await
        .with_context(|| format!("user {user_id} is not cached in this session yet"))
}

/// Convert Bot API `-100...` channel IDs into bare MTProto channel IDs.
fn normalize_channel_id(raw: i64) -> i64 {
    if raw <= -1_000_000_000_000 {
        (-raw) - 1_000_000_000_000
    } else {
        raw.unsigned_abs() as i64
    }
}

fn on_off(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}

fn render_user_list(title: &str, ids: &[i64]) -> String {
    if ids.is_empty() {
        return format!("<b>{title}</b>\nList is empty.");
    }
    let items = ids
        .iter()
        .map(|id| format!("• <a href=\"tg://user?id={id}\">{id}</a>"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("<b>{title}</b>\n{items}")
}

fn render_help(prefix: &str, state: &BotState, gemini_ready: bool) -> String {
    let p = escape_html(prefix);
    let afk_info = if state.afk.status {
        format!(
            "on ({})",
            format_elapsed(state.afk.time, Utc::now().timestamp() as f64)
        )
    } else {
        "off".to_string()
    };
    format!(
        "<b>{} v{}</b>\n\
        • Gemini: <code>{}</code> | AFK: <code>{}</code> | Notes: <code>{}</code>\n\
        • Active mode: <code>{}</code>\n\n\
        <b>Core</b>\n\
        <code>{p}robot</code> · <code>{p}ping</code> · <code>{p}stats</code> · <code>{p}panel</code> · <code>{p}xo</code> · <code>{p}restart</code>\n\
        <b>AI & Notes</b>\n\
        <code>{p}ask &lt;prompt&gt;</code> · <code>{p}afk [reason]</code> · <code>{p}save &lt;k&gt; [text]</code> · <code>#&lt;k&gt;</code> · <code>{p}notes</code> · <code>{p}delnote &lt;k&gt;</code>\n\
        <b>Profile & Modes</b>\n\
        <code>{p}timename|{p}timebio|{p}timeprofile|{p}timecrush on|off</code>\n\
        <code>{p}comment on|off</code> · <code>{p}commenttext &lt;text&gt;</code>\n\
        <code>{p}hashtag|bold|italic|delete|code|underline|reverse|part|mention|spoiler on|off</code>\n\
        <code>{p}typing|game|voice|video|sticker on|off</code>\n\
        <b>Lists & Moderation</b>\n\
        <code>{p}addcrush|{p}delcrush|{p}listcrush</code> · <code>{p}addenemy|{p}delenemy|{p}listenemy</code>\n\
        <code>{p}tagall</code> · <code>{p}tagadmins</code> · <code>{p}report</code> · <code>{p}clean &lt;n&gt;</code> · <code>{p}pin</code> · <code>{p}unpin</code> · <code>{p}ban</code> · <code>{p}voicecall &lt;mins&gt; [title]</code>\n\
        <b>Tools & Fun</b>\n\
        <code>{p}info</code> · <code>{p}status</code> · <code>{p}sessions</code> · <code>{p}qrcode &lt;text&gt;</code> · <code>{p}whois &lt;domain&gt;</code> · <code>{p}translate [lang]</code>\n\
        <code>{p}download</code> · <code>{p}findtext &lt;word&gt;</code> · <code>{p}sendmessage &lt;mins&gt;</code> · <code>{p}myphone</code> · <code>{p}screenshot</code> · <code>{p}whisper &lt;text&gt;</code>\n\
        <code>{p}dice &lt;1-6&gt;</code> · <code>{p}fun love|oclock|star|snow</code> · <code>{p}heart</code> · <code>{p}spam &lt;text&gt; &lt;n&gt;</code> · <code>{p}flood &lt;text&gt; &lt;n&gt;</code>",
        small_caps("monsieur-self"),
        env!("CARGO_PKG_VERSION"),
        if gemini_ready { "ready" } else { "off" },
        escape_html(&afk_info),
        state.notes.len(),
        state
            .active_text_mode()
            .map(|m| m.as_key())
            .unwrap_or("none"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bot_api_channel_ids() {
        assert_eq!(normalize_channel_id(-1_001_234_567_890), 1_234_567_890);
        assert_eq!(normalize_channel_id(1_234_567_890), 1_234_567_890);
    }
}
