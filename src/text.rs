use crate::state::TextMode;
use rand::Rng;

const SMALL_CAPS_SRC: &str = "abcdefghijklmnopqrstuvwxyz";
const SMALL_CAPS_DST: &[char] = &[
    'ᴀ', 'ʙ', 'ᴄ', 'ᴅ', 'ᴇ', 'ғ', 'ɢ', 'ʜ', 'ɪ', 'ᴊ', 'ᴋ', 'ʟ', 'ᴍ', 'ɴ', 'ᴏ', 'ᴘ', 'ǫ', 'ʀ', 's',
    'ᴛ', 'ᴜ', 'ᴠ', 'ᴡ', 'x', 'ʏ', 'ᴢ',
];

const DIGIT_SETS: &[&[char]] = &[
    &['⓪', '➀', '➁', '➂', '➃', '➄', '➅', '➆', '➇', '➈'],
    &['𝟎', '𝟏', '𝟐', '𝟑', '𝟒', '𝟓', '𝟔', '𝟕', '𝟖', '𝟗'],
    &['𝟶', '𝟷', '𝟸', '𝟹', '𝟺', '𝟻', '𝟼', '𝟽', '𝟾', '𝟿'],
];

pub fn small_caps(input: &str) -> String {
    input
        .chars()
        .map(|ch| {
            let lower = ch.to_ascii_lowercase();
            match SMALL_CAPS_SRC.find(lower) {
                Some(idx) => SMALL_CAPS_DST[idx],
                None => ch,
            }
        })
        .collect()
}

pub fn stylize_clock(hour: u32, minute: u32) -> String {
    let base = format!("【 {:02}:{:02} 】", hour, minute);
    let mut rng = rand::rng();
    let set = DIGIT_SETS[rng.random_range(0..DIGIT_SETS.len())];
    base.chars()
        .map(|ch| {
            if let Some(d) = ch.to_digit(10) {
                set[d as usize]
            } else {
                ch
            }
        })
        .collect()
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Format an outgoing message for the active text mode.
/// Returns `(formatted_text, use_html)`.
pub fn format_text_mode(
    mode: TextMode,
    raw: &str,
    reply_sender_id: Option<i64>,
) -> Option<(String, bool)> {
    match mode {
        TextMode::Hashtag => Some((format!("#{}", raw.trim().replace(' ', "_")), false)),
        TextMode::Bold => Some((format!("<b>{}</b>", escape_html(raw)), true)),
        TextMode::Italic => Some((format!("<i>{}</i>", escape_html(raw)), true)),
        TextMode::Delete => Some((format!("<del>{}</del>", escape_html(raw)), true)),
        TextMode::Code => Some((format!("<code>{}</code>", escape_html(raw)), true)),
        TextMode::Underline => Some((format!("<u>{}</u>", escape_html(raw)), true)),
        TextMode::Reverse => Some((raw.chars().rev().collect(), false)),
        TextMode::Spoiler => Some((
            format!("<tg-spoiler>{}</tg-spoiler>", escape_html(raw)),
            true,
        )),
        TextMode::Mention => {
            let uid = reply_sender_id?;
            Some((
                format!(
                    "<a href=\"tg://openmessage?user_id={uid}\">{}</a>",
                    escape_html(raw)
                ),
                true,
            ))
        }
        // `part` is animated across multiple edits by the caller.
        TextMode::Part => None,
    }
}

/// Generate progressive reveal frames while skipping whitespace-only steps.
pub fn part_frames(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 1 {
        return Vec::new();
    }
    let mut frames = Vec::new();
    for (idx, ch) in chars.iter().enumerate() {
        if !ch.is_whitespace() {
            frames.push(chars[..=idx].iter().collect());
        }
    }
    frames
}

pub fn format_elapsed(since_unix: f64, now_unix: f64) -> String {
    let secs = (now_unix - since_unix).max(0.0) as u64;
    if secs < 60 {
        format!("{secs} seconds ago")
    } else if secs < 3600 {
        format!("{} minutes ago", secs / 60)
    } else if secs < 86_400 {
        format!("{} hours ago", secs / 3600)
    } else {
        format!("{} days ago", secs / 86_400)
    }
}

/// UTF-8-safe truncation that appends `...` when the character limit is exceeded.
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    if max_chars <= 3 {
        return input.chars().take(max_chars).collect();
    }
    let mut out: String = input.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_caps_converts_ascii_and_preserves_symbols() {
        assert_eq!(small_caps("Hello!"), "ʜᴇʟʟᴏ!");
    }

    #[test]
    fn html_escaping_blocks_tag_injection() {
        let formatted = format_text_mode(TextMode::Bold, "<script> & \"x\"", None).unwrap();
        assert_eq!(formatted.0, "<b>&lt;script&gt; &amp; &quot;x&quot;</b>");
        assert!(formatted.1);
    }

    #[test]
    fn mention_requires_reply_sender() {
        assert!(format_text_mode(TextMode::Mention, "hi", None).is_none());
        let (html, is_html) = format_text_mode(TextMode::Mention, "hi", Some(42)).unwrap();
        assert!(is_html);
        assert_eq!(html, "<a href=\"tg://openmessage?user_id=42\">hi</a>");
    }

    #[test]
    fn part_frames_skip_spaces() {
        assert_eq!(part_frames("a b"), vec!["a", "a b"]);
    }

    #[test]
    fn truncate_handles_multibyte_utf8() {
        assert_eq!(truncate_chars("سلام دنیا", 7), "سلام...");
    }

    #[test]
    fn format_elapsed_buckets() {
        assert_eq!(format_elapsed(100.0, 125.0), "25 seconds ago");
        assert_eq!(format_elapsed(0.0, 180.0), "3 minutes ago");
        assert_eq!(format_elapsed(0.0, 7200.0), "2 hours ago");
        assert_eq!(format_elapsed(0.0, 172_800.0), "2 days ago");
    }
}
