use crate::commands::BotContext;
use crate::state::{ActionMode, BotState, ProfileToggle, TextMode};
use crate::text::{escape_html, small_caps};
use crate::tools::{collect_system_stats, format_uptime};
use crate::xo::{BOARD_SIZE, GameStatus, XoBoard};
use anyhow::Result;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tracing::{debug, info, warn};

const BOT_API_BASE: &str = "https://api.telegram.org/bot";

#[derive(Deserialize)]
struct ApiResponse<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct UpdateItem {
    update_id: i64,
    message: Option<BotMessage>,
    inline_query: Option<BotInlineQuery>,
    callback_query: Option<BotCallbackQuery>,
}

#[derive(Deserialize)]
struct BotUser {
    id: i64,
    first_name: Option<String>,
}

#[derive(Deserialize)]
struct BotChat {
    id: i64,
    #[serde(rename = "type")]
    chat_type: String,
}

#[derive(Deserialize)]
struct BotMessage {
    text: Option<String>,
    from: Option<BotUser>,
    chat: BotChat,
}

#[derive(Deserialize)]
struct BotInlineQuery {
    id: String,
    from: BotUser,
    query: String,
}

#[derive(Deserialize)]
struct BotCallbackQuery {
    id: String,
    from: BotUser,
    data: Option<String>,
    inline_message_id: Option<String>,
}

/// Async Bot API long-polling helper bot for inline management panels and 4x4 XO.
pub async fn run_helper_bot(ctx: Arc<BotContext>, mut shutdown_rx: watch::Receiver<bool>) {
    let token = ctx.cfg.bot.token.trim().to_string();
    if token.is_empty() {
        return;
    }

    let http = match Client::builder().timeout(Duration::from_secs(35)).build() {
        Ok(c) => c,
        Err(err) => {
            warn!(error = %err, "failed to create HTTP client for helper bot");
            return;
        }
    };

    let mut restart_rx = ctx.restart_tx.subscribe();
    let mut offset: i64 = 0;
    info!("inline helper bot polling started");

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    info!("helper bot received shutdown signal");
                    break;
                }
            }
            _ = restart_rx.changed() => {
                if *restart_rx.borrow() {
                    info!("helper bot received restart signal");
                    break;
                }
            }
            res = fetch_updates(&http, &token, offset) => {
                match res {
                    Ok(updates) => {
                        for upd in updates {
                            offset = offset.max(upd.update_id + 1);
                            if let Err(err) = dispatch_update(&ctx, &http, &token, upd).await {
                                warn!(error = %err, "helper bot update error");
                            }
                        }
                    }
                    Err(err) => {
                        warn!(error = %err, "helper bot polling error; backing off");
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            }
        }
    }
}

async fn fetch_updates(http: &Client, token: &str, offset: i64) -> Result<Vec<UpdateItem>> {
    let url = format!("{BOT_API_BASE}{token}/getUpdates");
    let body = json!({
        "offset": offset,
        "timeout": 25,
        "allowed_updates": ["message", "inline_query", "callback_query"]
    });
    let resp: ApiResponse<Vec<UpdateItem>> =
        http.post(&url).json(&body).send().await?.json().await?;
    if !resp.ok {
        anyhow::bail!(
            "getUpdates failed: {}",
            resp.description.unwrap_or_else(|| "unknown".to_string())
        );
    }
    Ok(resp.result.unwrap_or_default())
}

async fn call_api(http: &Client, token: &str, method: &str, payload: Value) -> Result<()> {
    let url = format!("{BOT_API_BASE}{token}/{method}");
    let resp: ApiResponse<Value> = http.post(&url).json(&payload).send().await?.json().await?;
    if !resp.ok {
        debug!(
            method,
            desc = ?resp.description,
            "helper bot API call returned ok=false"
        );
    }
    Ok(())
}

async fn dispatch_update(
    ctx: &Arc<BotContext>,
    http: &Client,
    token: &str,
    upd: UpdateItem,
) -> Result<()> {
    if let Some(msg) = upd.message
        && let (Some(text), Some(from)) = (msg.text, msg.from)
        && msg.chat.chat_type == "private"
        && text.starts_with("/start")
        && ctx.cfg.is_admin(from.id)
    {
        let name = from.first_name.unwrap_or_else(|| "Admin".to_string());
        call_api(
                    http,
                    token,
                    "sendMessage",
                    json!({
                        "chat_id": msg.chat.id,
                        "text": format!(
                            "<b>Welcome, {}</b>\nUse <code>{}panel</code> or <code>{}xo</code> in any chat.",
                            escape_html(&name),
                            escape_html(&ctx.cfg.bot.command_prefix),
                            escape_html(&ctx.cfg.bot.command_prefix),
                        ),
                        "parse_mode": "HTML"
                    }),
                )
                .await?;
    }

    if let Some(iq) = upd.inline_query {
        if !ctx.cfg.is_admin(iq.from.id) {
            return Ok(());
        }
        let q = iq.query.trim().to_ascii_lowercase();
        let results = if q.starts_with("panel") {
            vec![json!({
                "type": "article",
                "id": "monsieur-panel",
                "title": "Monsieur-Self Control Panel",
                "description": "Toggle modes, actions, profile clocks, lists, and stats.",
                "input_message_content": {
                    "message_text": format!("<b>{}</b>", small_caps("monsieur-self panel")),
                    "parse_mode": "HTML"
                },
                "reply_markup": { "inline_keyboard": main_menu_keyboard() }
            })]
        } else if q.starts_with("xo") {
            let board = XoBoard::new();
            vec![json!({
                "type": "article",
                "id": "monsieur-xo",
                "title": "Tic-Tac-Toe (4x4)",
                "description": "Start a 4-in-a-row match with win/draw detection.",
                "input_message_content": {
                    "message_text": format!("<b>{}</b>\nTurn: ❌", small_caps("tic-tac-toe 4x4")),
                    "parse_mode": "HTML"
                },
                "reply_markup": { "inline_keyboard": xo_keyboard(&board) }
            })]
        } else {
            Vec::new()
        };

        call_api(
            http,
            token,
            "answerInlineQuery",
            json!({
                "inline_query_id": iq.id,
                "cache_time": 0,
                "is_personal": true,
                "results": results
            }),
        )
        .await?;
    }

    if let Some(cb) = upd.callback_query {
        let Some(data) = cb.data.as_deref() else {
            return Ok(());
        };
        let Some(inline_id) = cb.inline_message_id.as_deref() else {
            return Ok(());
        };

        if data.starts_with("xo:") || data == "xo_reset" {
            handle_xo_callback(http, token, &cb.id, cb.from.id, data, inline_id).await?;
            return Ok(());
        }

        if !ctx.cfg.is_admin(cb.from.id) {
            call_api(
                http,
                token,
                "answerCallbackQuery",
                json!({
                    "callback_query_id": cb.id,
                    "text": "Admin access only.",
                    "show_alert": true
                }),
            )
            .await?;
            return Ok(());
        }

        handle_panel_callback(ctx, http, token, &cb.id, data, inline_id).await?;
    }

    Ok(())
}

async fn handle_panel_callback(
    ctx: &Arc<BotContext>,
    http: &Client,
    token: &str,
    cb_id: &str,
    data: &str,
    inline_id: &str,
) -> Result<()> {
    match data {
        "noop" => {
            answer_cb(http, token, cb_id, "Label only", false).await?;
        }
        "menu:main" => {
            answer_cb(http, token, cb_id, "Main menu", false).await?;
            edit_inline(
                http,
                token,
                inline_id,
                &format!("<b>{}</b>", small_caps("monsieur-self panel")),
                Some(main_menu_keyboard()),
            )
            .await?;
        }
        "menu:clocks" => {
            answer_cb(http, token, cb_id, "Clocks", false).await?;
            let snap = ctx.state.snapshot().await;
            edit_inline(
                http,
                token,
                inline_id,
                &format!("<b>{}</b>", small_caps("profile automation")),
                Some(clocks_keyboard(&snap)),
            )
            .await?;
        }
        "menu:modes" => {
            answer_cb(http, token, cb_id, "Text modes", false).await?;
            let snap = ctx.state.snapshot().await;
            edit_inline(
                http,
                token,
                inline_id,
                &format!("<b>{}</b>", small_caps("text modes")),
                Some(modes_keyboard(&snap)),
            )
            .await?;
        }
        "menu:actions" => {
            answer_cb(http, token, cb_id, "Chat actions", false).await?;
            let snap = ctx.state.snapshot().await;
            edit_inline(
                http,
                token,
                inline_id,
                &format!("<b>{}</b>", small_caps("chat actions")),
                Some(actions_keyboard(&snap)),
            )
            .await?;
        }
        "info" => {
            answer_cb(http, token, cb_id, "Info", false).await?;
            let text = format!(
                "<b>{}</b>\n• Name: {}\n• Username: {}\n• Timezone: <code>{}</code>\n• Version: <code>{}</code>",
                small_caps("bot info"),
                escape_html(&ctx.cfg.profile.display_name),
                if ctx.cfg.profile.display_username.is_empty() {
                    "-".to_string()
                } else {
                    format!("@{}", escape_html(&ctx.cfg.profile.display_username))
                },
                escape_html(&ctx.cfg.profile.timezone),
                env!("CARGO_PKG_VERSION"),
            );
            edit_inline(http, token, inline_id, &text, Some(back_keyboard())).await?;
        }
        "help" => {
            answer_cb(http, token, cb_id, "Help", false).await?;
            let p = escape_html(&ctx.cfg.bot.command_prefix);
            let text = format!(
                "Use <code>{p}help</code> in any chat for the full command reference.\nToggle features live using the menu buttons."
            );
            edit_inline(http, token, inline_id, &text, Some(back_keyboard())).await?;
        }
        "stats" => {
            let st = collect_system_stats(ctx.started_at);
            let msg = format!(
                "RAM: {:.1} MB ({:.1}% sys)\nCPU: {:.1}%\nUptime: {}",
                st.process_mem_mb,
                st.used_mem_percent,
                st.cpu_percent,
                format_uptime(st.uptime_secs),
            );
            answer_cb(http, token, cb_id, &msg, true).await?;
        }
        "list:crush" | "list:enemy" => {
            answer_cb(http, token, cb_id, "Loading list", false).await?;
            let snap = ctx.state.snapshot().await;
            let (title, ids) = if data == "list:crush" {
                ("Crush List", &snap.crush)
            } else {
                ("Enemy List", &snap.enemy)
            };
            let body = if ids.is_empty() {
                format!("<b>{title}</b>\nList is empty.")
            } else {
                let rows = ids
                    .iter()
                    .map(|id| format!("• <a href=\"tg://user?id={id}\">{id}</a>"))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("<b>{title}</b>\n{rows}")
            };
            edit_inline(http, token, inline_id, &body, Some(back_keyboard())).await?;
        }
        "exit" => {
            answer_cb(http, token, cb_id, "Closed", false).await?;
            edit_inline(http, token, inline_id, "Panel closed.", None).await?;
        }
        "restart" => {
            answer_cb(http, token, cb_id, "Restarting...", false).await?;
            edit_inline(http, token, inline_id, "<b>Restart signal sent.</b>", None).await?;
            let _ = ctx.restart_tx.send(true);
        }
        other => {
            if let Some(key) = other.strip_prefix("toggle:mode:") {
                if let Some(mode) = TextMode::parse(key) {
                    ctx.state
                        .update(|s| {
                            let next = !s.get_text_mode(mode);
                            s.set_text_mode(mode, next);
                        })
                        .await?;
                    let snap = ctx.state.snapshot().await;
                    answer_cb(http, token, cb_id, "Updated", false).await?;
                    edit_inline(
                        http,
                        token,
                        inline_id,
                        &format!("<b>{}</b>", small_caps("text modes")),
                        Some(modes_keyboard(&snap)),
                    )
                    .await?;
                }
            } else if let Some(key) = other.strip_prefix("toggle:action:") {
                if let Some(action) = ActionMode::parse(key) {
                    ctx.state
                        .update(|s| {
                            let next = !s.get_action_mode(action);
                            s.set_action_mode(action, next);
                        })
                        .await?;
                    let snap = ctx.state.snapshot().await;
                    answer_cb(http, token, cb_id, "Updated", false).await?;
                    edit_inline(
                        http,
                        token,
                        inline_id,
                        &format!("<b>{}</b>", small_caps("chat actions")),
                        Some(actions_keyboard(&snap)),
                    )
                    .await?;
                }
            } else if let Some(key) = other.strip_prefix("toggle:clock:") {
                if key == "comment" {
                    ctx.state.update(|s| s.comment = !s.comment).await?;
                } else if let Some(toggle) = ProfileToggle::parse(key) {
                    ctx.state
                        .update(|s| {
                            let next = !s.get_profile_toggle(toggle);
                            s.set_profile_toggle(toggle, next);
                        })
                        .await?;
                }
                let snap = ctx.state.snapshot().await;
                answer_cb(http, token, cb_id, "Updated", false).await?;
                edit_inline(
                    http,
                    token,
                    inline_id,
                    &format!("<b>{}</b>", small_caps("profile automation")),
                    Some(clocks_keyboard(&snap)),
                )
                .await?;
            }
        }
    }
    Ok(())
}

async fn handle_xo_callback(
    http: &Client,
    token: &str,
    cb_id: &str,
    user_id: i64,
    data: &str,
    inline_id: &str,
) -> Result<()> {
    if data == "xo_reset" {
        let board = XoBoard::new();
        answer_cb(http, token, cb_id, "New game", false).await?;
        edit_inline(
            http,
            token,
            inline_id,
            &format!("<b>{}</b>\nTurn: ❌", small_caps("tic-tac-toe 4x4")),
            Some(xo_keyboard(&board)),
        )
        .await?;
        return Ok(());
    }

    let Some((r, c, mut board)) = XoBoard::decode_move(data) else {
        answer_cb(http, token, cb_id, "Invalid game state.", true).await?;
        return Ok(());
    };

    if let Err(err) = board.play(r, c, user_id) {
        answer_cb(http, token, cb_id, err, true).await?;
        return Ok(());
    }

    answer_cb(http, token, cb_id, "Move played", false).await?;
    let status_text = match board.status() {
        GameStatus::InProgress => format!(
            "<b>{}</b>\nTurn: {}",
            small_caps("tic-tac-toe 4x4"),
            board.next_mark().label()
        ),
        GameStatus::Win(winner) => format!(
            "<b>{}</b>\nWinner: {}",
            small_caps("tic-tac-toe 4x4"),
            winner.label()
        ),
        GameStatus::Draw => format!("<b>{}</b>\nResult: Draw!", small_caps("tic-tac-toe 4x4")),
    };

    let mut kb = xo_keyboard(&board);
    if board.status() != GameStatus::InProgress {
        kb.push(vec![
            json!({ "text": "🔄 Rematch", "callback_data": "xo_reset" }),
        ]);
    }
    edit_inline(http, token, inline_id, &status_text, Some(kb)).await?;
    Ok(())
}

async fn answer_cb(
    http: &Client,
    token: &str,
    cb_id: &str,
    text: &str,
    show_alert: bool,
) -> Result<()> {
    call_api(
        http,
        token,
        "answerCallbackQuery",
        json!({
            "callback_query_id": cb_id,
            "text": text,
            "show_alert": show_alert
        }),
    )
    .await
}

async fn edit_inline(
    http: &Client,
    token: &str,
    inline_id: &str,
    html: &str,
    keyboard: Option<Vec<Vec<Value>>>,
) -> Result<()> {
    let mut payload = json!({
        "inline_message_id": inline_id,
        "text": html,
        "parse_mode": "HTML"
    });
    if let Some(kb) = keyboard {
        payload["reply_markup"] = json!({ "inline_keyboard": kb });
    }
    call_api(http, token, "editMessageText", payload).await
}

fn main_menu_keyboard() -> Vec<Vec<Value>> {
    vec![
        vec![
            json!({ "text": "Text Modes", "callback_data": "menu:modes" }),
            json!({ "text": "Actions", "callback_data": "menu:actions" }),
        ],
        vec![
            json!({ "text": "Clocks & Auto", "callback_data": "menu:clocks" }),
            json!({ "text": "Info", "callback_data": "info" }),
        ],
        vec![
            json!({ "text": "Crush List", "callback_data": "list:crush" }),
            json!({ "text": "Enemy List", "callback_data": "list:enemy" }),
        ],
        vec![
            json!({ "text": "Help", "callback_data": "help" }),
            json!({ "text": "Live Stats", "callback_data": "stats" }),
        ],
        vec![
            json!({ "text": "Exit", "callback_data": "exit" }),
            json!({ "text": "Restart", "callback_data": "restart" }),
        ],
    ]
}

fn back_keyboard() -> Vec<Vec<Value>> {
    vec![vec![
        json!({ "text": "← Back", "callback_data": "menu:main" }),
    ]]
}

fn modes_keyboard(state: &BotState) -> Vec<Vec<Value>> {
    let mut rows: Vec<Vec<Value>> = TextMode::ALL
        .into_iter()
        .map(|mode| {
            let icon = if state.get_text_mode(mode) {
                "✅"
            } else {
                "❌"
            };
            vec![
                json!({ "text": icon, "callback_data": format!("toggle:mode:{}", mode.as_key()) }),
                json!({ "text": small_caps(mode.as_key()), "callback_data": "noop" }),
            ]
        })
        .collect();
    rows.push(vec![
        json!({ "text": "← Back", "callback_data": "menu:main" }),
    ]);
    rows
}

fn actions_keyboard(state: &BotState) -> Vec<Vec<Value>> {
    let mut rows: Vec<Vec<Value>> = ActionMode::ALL
        .into_iter()
        .map(|action| {
            let icon = if state.get_action_mode(action) { "✅" } else { "❌" };
            vec![
                json!({ "text": icon, "callback_data": format!("toggle:action:{}", action.as_key()) }),
                json!({ "text": small_caps(action.as_key()), "callback_data": "noop" }),
            ]
        })
        .collect();
    rows.push(vec![
        json!({ "text": "← Back", "callback_data": "menu:main" }),
    ]);
    rows
}

fn clocks_keyboard(state: &BotState) -> Vec<Vec<Value>> {
    let mut rows: Vec<Vec<Value>> = ProfileToggle::ALL
        .into_iter()
        .map(|t| {
            let icon = if state.get_profile_toggle(t) {
                "✅"
            } else {
                "❌"
            };
            vec![
                json!({ "text": icon, "callback_data": format!("toggle:clock:{}", t.as_key()) }),
                json!({ "text": small_caps(t.as_key()), "callback_data": "noop" }),
            ]
        })
        .collect();
    let comment_icon = if state.comment { "✅" } else { "❌" };
    rows.push(vec![
        json!({ "text": comment_icon, "callback_data": "toggle:clock:comment" }),
        json!({ "text": small_caps("comment"), "callback_data": "noop" }),
    ]);
    rows.push(vec![
        json!({ "text": "← Back", "callback_data": "menu:main" }),
    ]);
    rows
}

fn xo_keyboard(board: &XoBoard) -> Vec<Vec<Value>> {
    (0..BOARD_SIZE)
        .map(|r| {
            (0..BOARD_SIZE)
                .map(|c| {
                    json!({
                        "text": board.get(r, c).label(),
                        "callback_data": board.encode_move(r, c)
                    })
                })
                .collect()
        })
        .collect()
}
