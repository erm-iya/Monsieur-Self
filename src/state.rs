use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextMode {
    Hashtag,
    Bold,
    Italic,
    Delete,
    Code,
    Underline,
    Reverse,
    Part,
    Mention,
    Spoiler,
}

impl TextMode {
    pub const ALL: [Self; 10] = [
        Self::Hashtag,
        Self::Bold,
        Self::Italic,
        Self::Delete,
        Self::Code,
        Self::Underline,
        Self::Reverse,
        Self::Part,
        Self::Mention,
        Self::Spoiler,
    ];

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Hashtag => "hashtag",
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Delete => "delete",
            Self::Code => "code",
            Self::Underline => "underline",
            Self::Reverse => "reverse",
            Self::Part => "part",
            Self::Mention => "mention",
            Self::Spoiler => "spoiler",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hashtag" => Some(Self::Hashtag),
            "bold" => Some(Self::Bold),
            "italic" => Some(Self::Italic),
            "delete" | "strike" | "strikethrough" => Some(Self::Delete),
            "code" => Some(Self::Code),
            "underline" => Some(Self::Underline),
            "reverse" => Some(Self::Reverse),
            "part" => Some(Self::Part),
            "mention" => Some(Self::Mention),
            "spoiler" => Some(Self::Spoiler),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionMode {
    Typing,
    Game,
    Voice,
    Video,
    Sticker,
}

impl ActionMode {
    pub const ALL: [Self; 5] = [
        Self::Typing,
        Self::Game,
        Self::Voice,
        Self::Video,
        Self::Sticker,
    ];

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Typing => "typing",
            Self::Game => "game",
            Self::Voice => "voice",
            Self::Video => "video",
            Self::Sticker => "sticker",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "typing" => Some(Self::Typing),
            "game" => Some(Self::Game),
            "voice" => Some(Self::Voice),
            "video" => Some(Self::Video),
            "sticker" => Some(Self::Sticker),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileToggle {
    TimeName,
    TimeBio,
    TimeProfile,
    TimeCrush,
}

impl ProfileToggle {
    pub const ALL: [Self; 4] = [
        Self::TimeName,
        Self::TimeBio,
        Self::TimeProfile,
        Self::TimeCrush,
    ];

    pub fn as_key(self) -> &'static str {
        match self {
            Self::TimeName => "timename",
            Self::TimeBio => "timebio",
            Self::TimeProfile => "timeprofile",
            Self::TimeCrush => "timecrush",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "timename" | "name" => Some(Self::TimeName),
            "timebio" | "bio" => Some(Self::TimeBio),
            "timeprofile" | "profile" | "pfp" => Some(Self::TimeProfile),
            "timecrush" | "crush" => Some(Self::TimeCrush),
            _ => None,
        }
    }
}

/// Accepts both booleans and legacy `"on"` / `"off"` strings when loading older `data.json` files.
mod bool_or_on_off {
    use super::*;

    pub fn serialize<S: Serializer>(val: &bool, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_bool(*val)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawBool {
            Bool(bool),
            Str(String),
        }

        match RawBool::deserialize(de)? {
            RawBool::Bool(b) => Ok(b),
            RawBool::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" | "yes" => Ok(true),
                "off" | "false" | "0" | "no" | "" => Ok(false),
                other => Err(serde::de::Error::custom(format!(
                    "expected bool or on/off, got {other:?}"
                ))),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AfkState {
    #[serde(with = "bool_or_on_off")]
    pub status: bool,
    pub reason: String,
    pub time: f64,
}

impl Default for AfkState {
    fn default() -> Self {
        Self {
            status: false,
            reason: "I'm currently away.".to_string(),
            time: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BotState {
    #[serde(with = "bool_or_on_off")]
    pub timename: bool,
    #[serde(with = "bool_or_on_off")]
    pub timebio: bool,
    #[serde(with = "bool_or_on_off")]
    pub timeprofile: bool,
    #[serde(with = "bool_or_on_off")]
    pub timecrush: bool,

    #[serde(with = "bool_or_on_off")]
    pub bot: bool,

    #[serde(with = "bool_or_on_off")]
    pub hashtag: bool,
    #[serde(with = "bool_or_on_off")]
    pub bold: bool,
    #[serde(with = "bool_or_on_off")]
    pub italic: bool,
    #[serde(with = "bool_or_on_off")]
    pub delete: bool,
    #[serde(with = "bool_or_on_off")]
    pub code: bool,
    #[serde(with = "bool_or_on_off")]
    pub underline: bool,
    #[serde(with = "bool_or_on_off")]
    pub reverse: bool,
    #[serde(with = "bool_or_on_off")]
    pub part: bool,
    #[serde(with = "bool_or_on_off")]
    pub mention: bool,
    #[serde(with = "bool_or_on_off")]
    pub spoiler: bool,

    #[serde(with = "bool_or_on_off")]
    pub comment: bool,
    #[serde(rename = "text")]
    pub comment_text: String,

    #[serde(with = "bool_or_on_off")]
    pub typing: bool,
    #[serde(with = "bool_or_on_off")]
    pub game: bool,
    #[serde(with = "bool_or_on_off")]
    pub voice: bool,
    #[serde(with = "bool_or_on_off")]
    pub video: bool,
    #[serde(with = "bool_or_on_off")]
    pub sticker: bool,

    pub crush: Vec<i64>,
    pub enemy: Vec<i64>,
    pub afk: AfkState,
    pub notes: BTreeMap<String, String>,
}

impl Default for BotState {
    fn default() -> Self {
        Self {
            timename: false,
            timebio: false,
            timeprofile: false,
            timecrush: false,
            bot: true,
            hashtag: false,
            bold: false,
            italic: false,
            delete: false,
            code: false,
            underline: false,
            reverse: false,
            part: false,
            mention: false,
            spoiler: false,
            comment: false,
            comment_text: "first !".to_string(),
            typing: false,
            game: false,
            voice: false,
            video: false,
            sticker: false,
            crush: Vec::new(),
            enemy: Vec::new(),
            afk: AfkState::default(),
            notes: BTreeMap::new(),
        }
    }
}

impl BotState {
    pub fn get_text_mode(&self, mode: TextMode) -> bool {
        match mode {
            TextMode::Hashtag => self.hashtag,
            TextMode::Bold => self.bold,
            TextMode::Italic => self.italic,
            TextMode::Delete => self.delete,
            TextMode::Code => self.code,
            TextMode::Underline => self.underline,
            TextMode::Reverse => self.reverse,
            TextMode::Part => self.part,
            TextMode::Mention => self.mention,
            TextMode::Spoiler => self.spoiler,
        }
    }

    pub fn set_text_mode(&mut self, mode: TextMode, enabled: bool) {
        match mode {
            TextMode::Hashtag => self.hashtag = enabled,
            TextMode::Bold => self.bold = enabled,
            TextMode::Italic => self.italic = enabled,
            TextMode::Delete => self.delete = enabled,
            TextMode::Code => self.code = enabled,
            TextMode::Underline => self.underline = enabled,
            TextMode::Reverse => self.reverse = enabled,
            TextMode::Part => self.part = enabled,
            TextMode::Mention => self.mention = enabled,
            TextMode::Spoiler => self.spoiler = enabled,
        }
    }

    pub fn get_action_mode(&self, mode: ActionMode) -> bool {
        match mode {
            ActionMode::Typing => self.typing,
            ActionMode::Game => self.game,
            ActionMode::Voice => self.voice,
            ActionMode::Video => self.video,
            ActionMode::Sticker => self.sticker,
        }
    }

    pub fn set_action_mode(&mut self, mode: ActionMode, enabled: bool) {
        match mode {
            ActionMode::Typing => self.typing = enabled,
            ActionMode::Game => self.game = enabled,
            ActionMode::Voice => self.voice = enabled,
            ActionMode::Video => self.video = enabled,
            ActionMode::Sticker => self.sticker = enabled,
        }
    }

    pub fn get_profile_toggle(&self, toggle: ProfileToggle) -> bool {
        match toggle {
            ProfileToggle::TimeName => self.timename,
            ProfileToggle::TimeBio => self.timebio,
            ProfileToggle::TimeProfile => self.timeprofile,
            ProfileToggle::TimeCrush => self.timecrush,
        }
    }

    pub fn set_profile_toggle(&mut self, toggle: ProfileToggle, enabled: bool) {
        match toggle {
            ProfileToggle::TimeName => self.timename = enabled,
            ProfileToggle::TimeBio => self.timebio = enabled,
            ProfileToggle::TimeProfile => self.timeprofile = enabled,
            ProfileToggle::TimeCrush => self.timecrush = enabled,
        }
    }

    pub fn active_text_mode(&self) -> Option<TextMode> {
        // Keep the same priority order as the legacy bot for predictable behavior.
        [
            TextMode::Reverse,
            TextMode::Part,
            TextMode::Mention,
            TextMode::Spoiler,
            TextMode::Hashtag,
            TextMode::Bold,
            TextMode::Italic,
            TextMode::Delete,
            TextMode::Code,
            TextMode::Underline,
        ]
        .into_iter()
        .find(|mode| self.get_text_mode(*mode))
    }

    pub fn active_actions(&self) -> Vec<ActionMode> {
        ActionMode::ALL
            .into_iter()
            .filter(|m| self.get_action_mode(*m))
            .collect()
    }

    pub fn any_clock_enabled(&self) -> bool {
        self.timename || self.timebio || self.timeprofile || self.timecrush
    }

    pub fn add_crush(&mut self, user_id: i64) -> bool {
        if self.crush.contains(&user_id) {
            return false;
        }
        self.crush.push(user_id);
        true
    }

    pub fn remove_crush(&mut self, user_id: i64) -> bool {
        let before = self.crush.len();
        self.crush.retain(|id| *id != user_id);
        self.crush.len() != before
    }

    pub fn add_enemy(&mut self, user_id: i64) -> bool {
        if self.enemy.contains(&user_id) {
            return false;
        }
        self.enemy.push(user_id);
        true
    }

    pub fn remove_enemy(&mut self, user_id: i64) -> bool {
        let before = self.enemy.len();
        self.enemy.retain(|id| *id != user_id);
        self.enemy.len() != before
    }

    pub fn enable_afk(&mut self, reason: String) {
        self.afk = AfkState {
            status: true,
            reason: if reason.trim().is_empty() {
                "I'm currently away.".to_string()
            } else {
                reason.trim().to_string()
            },
            time: Utc::now().timestamp() as f64,
        };
    }

    pub fn disable_afk(&mut self) -> bool {
        if !self.afk.status {
            return false;
        }
        self.afk.status = false;
        true
    }
}

/// Async-safe JSON state store using temp-file write + atomic rename to prevent corruption.
#[derive(Clone)]
pub struct StateStore {
    path: PathBuf,
    inner: Arc<RwLock<BotState>>,
}

impl StateStore {
    pub async fn load_or_create(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let state = if path.exists() {
            let raw = tokio::fs::read_to_string(&path)
                .await
                .with_context(|| format!("failed to read state file {}", path.display()))?;
            serde_json::from_str::<BotState>(&raw)
                .with_context(|| format!("failed to parse state JSON {}", path.display()))?
        } else {
            let default = BotState::default();
            persist_atomic(&path, &default).await?;
            default
        };

        Ok(Self {
            path,
            inner: Arc::new(RwLock::new(state)),
        })
    }

    pub async fn snapshot(&self) -> BotState {
        self.inner.read().await.clone()
    }

    pub async fn update<R, F>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut BotState) -> R,
    {
        let mut guard = self.inner.write().await;
        let result = f(&mut guard);
        persist_atomic(&self.path, &guard).await?;
        Ok(result)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

async fn persist_atomic(path: &Path, state: &BotState) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create state dir {}", parent.display()))?;
    }

    let payload = serde_json::to_vec_pretty(state).context("failed to serialize bot state")?;
    let mut tmp = path.to_path_buf();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data.json".to_string());
    tmp.set_file_name(format!("{file_name}.tmp"));

    tokio::fs::write(&tmp, payload)
        .await
        .with_context(|| format!("failed to write temp state file {}", tmp.display()))?;

    // Windows rename fails if the destination already exists, so fall back to removing it first.
    if tokio::fs::rename(&tmp, path).await.is_err() {
        let _ = tokio::fs::remove_file(path).await;
        tokio::fs::rename(&tmp, path)
            .await
            .with_context(|| format!("failed to commit state file {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_on_off_schema() {
        let legacy = include_str!("../legacy/data.json");
        let parsed: BotState = serde_json::from_str(legacy).unwrap();
        assert!(!parsed.timename);
        assert!(parsed.bot);
        assert!(parsed.comment);
        assert_eq!(parsed.comment_text, "first !");
        assert!(!parsed.afk.status);
    }

    #[tokio::test]
    async fn atomic_store_round_trips_updates() {
        let dir = std::env::temp_dir().join(format!(
            "monsieur-self-state-test-{}",
            rand::random::<u64>()
        ));
        let path = dir.join("data.json");

        let store = StateStore::load_or_create(&path).await.unwrap();
        assert!(store.update(|s| s.add_crush(12345)).await.unwrap());
        assert!(!store.update(|s| s.add_crush(12345)).await.unwrap());
        store
            .update(|s| s.notes.insert("hi".to_string(), "hello".to_string()))
            .await
            .unwrap();

        let reloaded = StateStore::load_or_create(&path).await.unwrap();
        let snap = reloaded.snapshot().await;
        assert_eq!(snap.crush, vec![12345]);
        assert_eq!(snap.notes.get("hi").map(String::as_str), Some("hello"));

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn active_text_mode_respects_priority() {
        let mut s = BotState::default();
        assert_eq!(s.active_text_mode(), None);
        s.bold = true;
        assert_eq!(s.active_text_mode(), Some(TextMode::Bold));
        s.spoiler = true;
        assert_eq!(s.active_text_mode(), Some(TextMode::Spoiler));
        s.reverse = true;
        assert_eq!(s.active_text_mode(), Some(TextMode::Reverse));
    }
}
