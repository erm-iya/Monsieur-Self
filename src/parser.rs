use crate::state::{ActionMode, ProfileToggle, TextMode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Robot,
    Ping,
    Panel,
    Xo,
    Stats,
    Restart,
    Ask(String),
    Afk(Option<String>),
    SaveNote {
        key: String,
        text: Option<String>,
    },
    ListNotes,
    DelNote(String),
    UseNote(String),
    SetProfileToggle {
        toggle: ProfileToggle,
        enabled: bool,
    },
    SetComment(bool),
    SetCommentText(String),
    SetTextMode {
        mode: TextMode,
        enabled: bool,
    },
    SetActionMode {
        mode: ActionMode,
        enabled: bool,
    },
    AddCrush(Option<String>),
    DelCrush(Option<String>),
    ListCrush,
    AddEnemy(Option<String>),
    DelEnemy(Option<String>),
    ListEnemy,
    TagAll,
    TagAdmins,
    Report,
    Clean(usize),
    Pin,
    Unpin,
    Ban(Option<String>),
    VoiceCall {
        minutes: u32,
        title: Option<String>,
    },
    Info(Option<String>),
    Status,
    Sessions,
    QrCode(String),
    Whois(String),
    Translate(Option<String>),
    Download,
    FindText(String),
    SendMessage(u32),
    MyPhone,
    Screenshot,
    Whisper(String),
    Dice(u8),
    Fun(String),
    Heart,
    Spam {
        text: String,
        count: usize,
    },
    Flood {
        text: String,
        count: usize,
    },
}

/// Parse an outgoing message into a typed command.
/// Only triggers on the configured prefix (or bare `#keyword` note retrieval)
/// so normal conversation never accidentally runs destructive commands.
pub fn parse_command(raw: &str, prefix: &str) -> Option<Command> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix('#') {
        if !rest.is_empty() && rest.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(Command::UseNote(rest.to_string()));
        }
    }

    let body = trimmed.strip_prefix(prefix)?.trim();
    if body.is_empty() {
        return None;
    }

    let (head, tail) = split_head_tail(body);
    let cmd = head.to_lowercase();
    let arg = (!tail.is_empty()).then_some(tail);

    match cmd.as_str() {
        "help" | "راهنما" => Some(Command::Help),
        "robot" | "ربات" => Some(Command::Robot),
        "ping" | "پینگ" => Some(Command::Ping),
        "panel" | "پنل" => Some(Command::Panel),
        "xo" | "دوز" => Some(Command::Xo),
        "stats" | "آمار" => Some(Command::Stats),
        "restart" | "ریستارت" => Some(Command::Restart),

        "ask" | "بپرس" => arg.map(|s| Command::Ask(s.to_string())),
        "afk" | "افک" => Some(Command::Afk(arg.map(str::to_string))),

        "save" | "ذخیره" => {
            let (key, text) = split_head_tail(arg?);
            if key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            Some(Command::SaveNote {
                key: key.to_string(),
                text: (!text.is_empty()).then(|| text.to_string()),
            })
        }
        "notes" | "listnotes" => Some(Command::ListNotes),
        "delnote" => arg.map(|k| Command::DelNote(k.to_string())),

        "timename" | "timebio" | "timeprofile" | "timecrush" => {
            let toggle = ProfileToggle::parse(&cmd)?;
            let enabled = parse_on_off(arg?)?;
            Some(Command::SetProfileToggle { toggle, enabled })
        }
        "comment" => Some(Command::SetComment(parse_on_off(arg?)?)),
        "commenttext" => arg.map(|s| Command::SetCommentText(s.to_string())),

        "addcrush" => Some(Command::AddCrush(arg.map(str::to_string))),
        "delcrush" => Some(Command::DelCrush(arg.map(str::to_string))),
        "listcrush" => Some(Command::ListCrush),
        "addenemy" => Some(Command::AddEnemy(arg.map(str::to_string))),
        "delenemy" => Some(Command::DelEnemy(arg.map(str::to_string))),
        "listenemy" => Some(Command::ListEnemy),

        "tagall" | "تگ" => Some(Command::TagAll),
        "tagadmins" => Some(Command::TagAdmins),
        "report" | "گزارش" => Some(Command::Report),
        "clean" | "حذف" => arg?.parse::<usize>().ok().map(Command::Clean),
        "pin" | "پین" => Some(Command::Pin),
        "unpin" => Some(Command::Unpin),
        "ban" | "بن" => Some(Command::Ban(arg.map(str::to_string))),
        "voicecall" => {
            let (mins_raw, title) = split_head_tail(arg?);
            let minutes = mins_raw.parse::<u32>().ok()?;
            Some(Command::VoiceCall {
                minutes,
                title: (!title.is_empty()).then(|| title.to_string()),
            })
        }

        "info" | "اطلاعات" => Some(Command::Info(arg.map(str::to_string))),
        "status" | "وضعیت" => Some(Command::Status),
        "sessions" => Some(Command::Sessions),
        "qrcode" | "qr" => arg.map(|s| Command::QrCode(s.to_string())),
        "whois" | "هویز" => arg.map(|s| Command::Whois(s.to_string())),
        "translate" | "tr" | "مترجم" => Some(Command::Translate(arg.map(str::to_string))),
        "download" | "dl" | "دانلود" => Some(Command::Download),
        "findtext" => arg.map(|s| Command::FindText(s.to_string())),
        "sendmessage" => arg?.parse::<u32>().ok().map(Command::SendMessage),
        "myphone" => Some(Command::MyPhone),
        "screenshot" => Some(Command::Screenshot),
        "whisper" | "نجوا" => arg.map(|s| Command::Whisper(s.to_string())),

        "dice" | "تاس" => {
            let val = arg?.parse::<u8>().ok()?;
            (1..=6).contains(&val).then_some(Command::Dice(val))
        }
        "fun" | "فان" => arg.map(|s| Command::Fun(s.to_lowercase())),
        "heart" | "قلب" => Some(Command::Heart),
        "spam" | "اسپم" => {
            let (text, count) = split_last_usize(arg?)?;
            Some(Command::Spam { text, count })
        }
        "flood" | "فلود" => {
            let (text, count) = split_last_usize(arg?)?;
            Some(Command::Flood { text, count })
        }

        _ => {
            // Check multi-word Persian commands before falling back to mode/action toggles.
            if let Some(rest) = body.strip_prefix("افزودن کراش") {
                return Some(Command::AddCrush(opt_trimmed(rest)));
            }
            if let Some(rest) = body.strip_prefix("حذف کراش") {
                return Some(Command::DelCrush(opt_trimmed(rest)));
            }
            if body == "لیست کراش" {
                return Some(Command::ListCrush);
            }
            if let Some(rest) = body.strip_prefix("افزودن انمی") {
                return Some(Command::AddEnemy(opt_trimmed(rest)));
            }
            if let Some(rest) = body.strip_prefix("حذف انمی") {
                return Some(Command::DelEnemy(opt_trimmed(rest)));
            }
            if body == "لیست انمی" {
                return Some(Command::ListEnemy);
            }
            if body == "تگ ادمین ها" || body == "تگ ادمین" {
                return Some(Command::TagAdmins);
            }
            if body == "آن پین" {
                return Some(Command::Unpin);
            }
            if body == "نوت ها" {
                return Some(Command::ListNotes);
            }
            if let Some(rest) = body.strip_prefix("حذف نوت ") {
                return opt_trimmed(rest).map(Command::DelNote);
            }
            if let Some(rest) = body.strip_prefix("کیو آر کد ") {
                return opt_trimmed(rest).map(Command::QrCode);
            }
            if let Some(rest) = body.strip_prefix("پیدا کردن متن ") {
                return opt_trimmed(rest).map(Command::FindText);
            }
            if let Some(rest) = body.strip_prefix("ارسال پیام ") {
                return rest.trim().parse::<u32>().ok().map(Command::SendMessage);
            }
            if let Some(rest) = body.strip_prefix("ویس کال ") {
                let (mins_raw, title) = split_head_tail(rest.trim());
                let minutes = mins_raw.parse::<u32>().ok()?;
                return Some(Command::VoiceCall {
                    minutes,
                    title: opt_trimmed(title),
                });
            }
            if body == "نشست های فعال" || body == "نشست" {
                return Some(Command::Sessions);
            }
            if body == "شماره من" {
                return Some(Command::MyPhone);
            }
            if body == "اسکرین شات" {
                return Some(Command::Screenshot);
            }

            if let Some(mode) = TextMode::parse(&cmd) {
                let enabled = parse_on_off(arg?)?;
                return Some(Command::SetTextMode { mode, enabled });
            }
            if let Some(mode) = ActionMode::parse(&cmd) {
                let enabled = parse_on_off(arg?)?;
                return Some(Command::SetActionMode { mode, enabled });
            }
            None
        }
    }
}

fn split_head_tail(s: &str) -> (&str, &str) {
    match s.find(char::is_whitespace) {
        Some(idx) => (&s[..idx], s[idx..].trim()),
        None => (s, ""),
    }
}

fn split_last_usize(s: &str) -> Option<(String, usize)> {
    let idx = s.rfind(char::is_whitespace)?;
    let text = s[..idx].trim();
    let count = s[idx..].trim().parse::<usize>().ok()?;
    if text.is_empty() || count == 0 {
        return None;
    }
    Some((text.to_string(), count))
}

fn parse_on_off(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "روشن" => Some(true),
        "off" | "false" | "0" | "خاموش" => Some(false),
        _ => None,
    }
}

fn opt_trimmed(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_text_does_not_trigger_commands() {
        assert_eq!(parse_command("can you help me ban this user?", "."), None);
        assert_eq!(parse_command("info about rust", "."), None);
        assert_eq!(parse_command("voicecallplay", "."), None);
    }

    #[test]
    fn parses_prefixed_english_and_persian_commands() {
        assert_eq!(parse_command(".help", "."), Some(Command::Help));
        assert_eq!(parse_command(".راهنما", "."), Some(Command::Help));
        assert_eq!(
            parse_command(".ask hello world", "."),
            Some(Command::Ask("hello world".to_string()))
        );
        assert_eq!(
            parse_command(".کیو آر کد سلام", "."),
            Some(Command::QrCode("سلام".to_string()))
        );
        assert_eq!(
            parse_command(".bold on", "."),
            Some(Command::SetTextMode {
                mode: TextMode::Bold,
                enabled: true
            })
        );
        assert_eq!(
            parse_command(".typing off", "."),
            Some(Command::SetActionMode {
                mode: ActionMode::Typing,
                enabled: false
            })
        );
        assert_eq!(
            parse_command(".spam hello there 5", "."),
            Some(Command::Spam {
                text: "hello there".to_string(),
                count: 5
            })
        );
        assert_eq!(
            parse_command(".ویس کال 15 Meeting", "."),
            Some(Command::VoiceCall {
                minutes: 15,
                title: Some("Meeting".to_string())
            })
        );
        assert_eq!(parse_command(".dice 7", "."), None);
        assert_eq!(parse_command(".dice 6", "."), Some(Command::Dice(6)));
    }

    #[test]
    fn parses_note_shortcuts() {
        assert_eq!(
            parse_command("#todo", "."),
            Some(Command::UseNote("todo".to_string()))
        );
        assert_eq!(parse_command("#todo extra words", "."), None);
        assert_eq!(
            parse_command(".save wifi pass123", "."),
            Some(Command::SaveNote {
                key: "wifi".to_string(),
                text: Some("pass123".to_string())
            })
        );
    }

    #[test]
    fn supports_custom_prefix() {
        assert_eq!(parse_command("!ping", "!"), Some(Command::Ping));
        assert_eq!(parse_command(".ping", "!"), None);
    }
}
