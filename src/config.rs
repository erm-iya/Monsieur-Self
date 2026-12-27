use anyhow::{Context, Result, bail};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub telegram: TelegramConfig,
    pub bot: BotConfig,
    pub gemini: GeminiConfig,
    pub profile: ProfileConfig,
    pub limits: LimitsConfig,
    pub paths: PathsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramConfig {
    pub api_id: i32,
    pub api_hash: String,
    pub session_path: PathBuf,
    pub log_channel_id: Option<i64>,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            api_id: 0,
            api_hash: String::new(),
            session_path: PathBuf::from("runtime/monsieur.session"),
            log_channel_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BotConfig {
    pub token: String,
    pub username: String,
    pub admin_users: Vec<i64>,
    pub command_prefix: String,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self {
            token: String::new(),
            username: String::new(),
            admin_users: Vec::new(),
            command_prefix: ".".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeminiConfig {
    pub api_key: String,
    pub model: String,
    pub request_timeout_secs: u64,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: "gemini-flash-latest".to_string(),
            request_timeout_secs: 45,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileConfig {
    pub timezone: String,
    pub bio_template: String,
    pub clock_background: Option<PathBuf>,
    pub crush_time_message: String,
    pub display_name: String,
    pub display_username: String,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            timezone: "Asia/Tehran".to_string(),
            bio_template: "Monsieur-Self · {time}".to_string(),
            clock_background: None,
            crush_time_message: "Thinking of you at {time}".to_string(),
            display_name: "Monsieur-Self User".to_string(),
            display_username: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsConfig {
    pub max_spam_count: usize,
    pub max_flood_lines: usize,
    pub max_clean_count: usize,
    pub action_interval_secs: u64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_spam_count: 25,
            max_flood_lines: 50,
            max_clean_count: 100,
            action_interval_secs: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PathsConfig {
    pub state_file: PathBuf,
    pub downloads_dir: PathBuf,
}

impl Default for PathsConfig {
    fn default() -> Self {
        Self {
            state_file: PathBuf::from("runtime/data.json"),
            downloads_dir: PathBuf::from("runtime/downloads"),
        }
    }
}

impl AppConfig {
    /// Load configuration from an optional TOML file, then apply environment overrides.
    pub fn load(config_path: Option<&Path>) -> Result<Self> {
        let mut cfg = match config_path {
            Some(path) if path.exists() => {
                let raw = std::fs::read_to_string(path)
                    .with_context(|| format!("failed to read config file {}", path.display()))?;
                toml::from_str::<Self>(&raw)
                    .with_context(|| format!("failed to parse TOML in {}", path.display()))?
            }
            Some(path) => {
                bail!("config file not found: {}", path.display());
            }
            None => {
                let default_path = Path::new("config.toml");
                if default_path.exists() {
                    let raw = std::fs::read_to_string(default_path)
                        .context("failed to read config.toml")?;
                    toml::from_str::<Self>(&raw).context("failed to parse config.toml")?
                } else {
                    Self::default()
                }
            }
        };

        cfg.apply_env_overrides(|key| std::env::var(key).ok())?;
        Ok(cfg)
    }

    pub fn apply_env_overrides<F>(&mut self, lookup: F) -> Result<()>
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(val) = non_empty(lookup("API_ID")) {
            self.telegram.api_id = val
                .parse::<i32>()
                .with_context(|| format!("invalid API_ID integer: {val}"))?;
        }
        if let Some(val) = non_empty(lookup("API_HASH")) {
            self.telegram.api_hash = val;
        }
        if let Some(val) = non_empty(lookup("SESSION_PATH")) {
            self.telegram.session_path = PathBuf::from(val);
        }
        if let Some(val) = non_empty(lookup("LOG_CHANNEL_ID")) {
            self.telegram.log_channel_id = Some(
                val.parse::<i64>()
                    .with_context(|| format!("invalid LOG_CHANNEL_ID integer: {val}"))?,
            );
        }
        if let Some(val) = non_empty(lookup("BOT_TOKEN")) {
            self.bot.token = val;
        }
        if let Some(val) = non_empty(lookup("HELPER_BOT_USERNAME")) {
            self.bot.username = val.trim_start_matches('@').to_string();
        }
        if let Some(val) = non_empty(lookup("ADMIN_USERS")) {
            let mut ids = Vec::new();
            for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let id = part
                    .parse::<i64>()
                    .with_context(|| format!("invalid ADMIN_USERS entry: {part}"))?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            self.bot.admin_users = ids;
        }
        if let Some(val) = non_empty(lookup("COMMAND_PREFIX")) {
            self.bot.command_prefix = val;
        }
        if let Some(val) = non_empty(lookup("GEMINI_API_KEY")) {
            self.gemini.api_key = val;
        }
        if let Some(val) = non_empty(lookup("GEMINI_MODEL")) {
            self.gemini.model = val;
        }
        if let Some(val) = non_empty(lookup("TIMEZONE")) {
            self.profile.timezone = val;
        }
        if let Some(val) = non_empty(lookup("STATE_FILE")) {
            self.paths.state_file = PathBuf::from(val);
        }
        if let Some(val) = non_empty(lookup("DOWNLOADS_DIR")) {
            self.paths.downloads_dir = PathBuf::from(val);
        }

        // Normalize optional leading '@' even when loaded from TOML.
        self.bot.username = self.bot.username.trim().trim_start_matches('@').to_string();
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.telegram.api_id <= 0 {
            bail!("telegram.api_id must be a positive integer (set in config.toml or API_ID)");
        }
        if self.telegram.api_hash.trim().is_empty() {
            bail!("telegram.api_hash must not be empty (set in config.toml or API_HASH)");
        }
        if self.bot.command_prefix.trim().is_empty() {
            bail!("bot.command_prefix must not be empty");
        }
        if self.limits.max_spam_count == 0 || self.limits.max_flood_lines == 0 {
            bail!("limits.max_spam_count and limits.max_flood_lines must be >= 1");
        }
        if self.limits.max_clean_count == 0 {
            bail!("limits.max_clean_count must be >= 1");
        }
        self.timezone()?;
        Ok(())
    }

    pub fn timezone(&self) -> Result<Tz> {
        self.profile
            .timezone
            .parse::<Tz>()
            .with_context(|| format!("unknown IANA timezone: {}", self.profile.timezone))
    }

    pub fn has_helper_bot(&self) -> bool {
        !self.bot.token.trim().is_empty()
    }

    pub fn has_gemini(&self) -> bool {
        !self.gemini.api_key.trim().is_empty()
    }

    pub fn is_admin(&self, user_id: i64) -> bool {
        self.bot.admin_users.contains(&user_id)
    }
}

fn non_empty(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn defaults_parse_valid_timezone() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.timezone().unwrap(), chrono_tz::Asia::Tehran);
        assert_eq!(cfg.bot.command_prefix, ".");
        assert_eq!(cfg.gemini.model, "gemini-flash-latest");
    }

    #[test]
    fn env_overrides_take_precedence() {
        let mut cfg = AppConfig::default();
        let env: HashMap<&str, &str> = HashMap::from([
            ("API_ID", "424242"),
            ("API_HASH", "deadbeef"),
            ("HELPER_BOT_USERNAME", "@my_helper_bot"),
            ("ADMIN_USERS", "100, 200, 100"),
            ("GEMINI_MODEL", "gemini-3.8-flash"),
            ("LOG_CHANNEL_ID", "-100999"),
        ]);

        cfg.apply_env_overrides(|k| env.get(k).map(|v| (*v).to_string()))
            .unwrap();
        cfg.validate().unwrap();

        assert_eq!(cfg.telegram.api_id, 424242);
        assert_eq!(cfg.telegram.api_hash, "deadbeef");
        assert_eq!(cfg.bot.username, "my_helper_bot");
        assert_eq!(cfg.bot.admin_users, vec![100, 200]);
        assert_eq!(cfg.gemini.model, "gemini-3.8-flash");
        assert_eq!(cfg.telegram.log_channel_id, Some(-100999));
    }

    #[test]
    fn validation_rejects_missing_credentials() {
        let cfg = AppConfig::default();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn parse_example_toml_template() {
        let raw = include_str!("../config.example.toml");
        let parsed: AppConfig = toml::from_str(raw).unwrap();
        assert_eq!(parsed.bot.command_prefix, ".");
        assert_eq!(parsed.profile.timezone, "Asia/Tehran");
        assert_eq!(parsed.limits.max_spam_count, 25);
    }
}
