use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageFormat, Luma};
use qrcode::QrCode;
use reqwest::Client;
use serde::Deserialize;
use std::io::Cursor;
use std::time::Duration;
use sysinfo::System;

#[derive(Debug, Clone)]
pub struct SystemStats {
    pub process_mem_mb: f64,
    pub total_mem_gb: f64,
    pub used_mem_percent: f32,
    pub cpu_percent: f32,
    pub uptime_secs: u64,
}

pub fn collect_system_stats(started_at: std::time::Instant) -> SystemStats {
    let mut sys = System::new_all();
    sys.refresh_cpu_usage();
    sys.refresh_memory();

    let pid = sysinfo::get_current_pid().ok();
    let process_mem_mb = pid
        .and_then(|p| sys.process(p))
        .map(|proc_| proc_.memory() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);

    let total_mem = sys.total_memory() as f64;
    let used_mem = sys.used_memory() as f64;
    let used_mem_percent = if total_mem > 0.0 {
        ((used_mem / total_mem) * 100.0) as f32
    } else {
        0.0
    };

    SystemStats {
        process_mem_mb,
        total_mem_gb: total_mem / (1024.0 * 1024.0 * 1024.0),
        used_mem_percent,
        cpu_percent: sys.global_cpu_usage(),
        uptime_secs: started_at.elapsed().as_secs(),
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem = secs % 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m {rem}s")
    } else if mins > 0 {
        format!("{mins}m {rem}s")
    } else {
        format!("{rem}s")
    }
}

/// Generate a high-resolution QR code PNG completely locally without external APIs.
pub fn generate_qr_png(content: &str) -> Result<Vec<u8>> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        bail!("QR content cannot be empty");
    }
    let code = QrCode::new(trimmed.as_bytes()).context("failed to encode QR payload")?;
    let luma = code
        .render::<Luma<u8>>()
        .quiet_zone(true)
        .min_dimensions(512, 512)
        .build();

    let mut bytes = Vec::new();
    let img = DynamicImage::ImageLuma8(luma);
    img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .context("failed to encode QR PNG")?;
    Ok(bytes)
}

#[derive(Debug, Clone)]
pub struct WhoisSummary {
    pub domain: String,
    pub status: Vec<String>,
    pub registered: Option<String>,
    pub expires: Option<String>,
    pub nameservers: Vec<String>,
}

#[derive(Deserialize)]
struct RdapResponse {
    #[serde(rename = "ldhName")]
    ldh_name: Option<String>,
    #[serde(default)]
    status: Vec<String>,
    #[serde(default)]
    events: Vec<RdapEvent>,
    #[serde(default)]
    nameservers: Vec<RdapNameserver>,
}

#[derive(Deserialize)]
struct RdapEvent {
    #[serde(rename = "eventAction")]
    event_action: Option<String>,
    #[serde(rename = "eventDate")]
    event_date: Option<String>,
}

#[derive(Deserialize)]
struct RdapNameserver {
    #[serde(rename = "ldhName")]
    ldh_name: Option<String>,
}

/// Query public RDAP (modern replacement for legacy WHOIS HTTP scrapers).
pub async fn rdap_lookup(domain: &str) -> Result<WhoisSummary> {
    let clean = domain
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    if !is_valid_domain(&clean) {
        bail!("invalid domain name: {domain}");
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("monsieur-self/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to build RDAP HTTP client")?;

    let url = format!("https://rdap.org/domain/{}", urlencoding::encode(&clean));
    let resp = client
        .get(&url)
        .send()
        .await
        .context("failed to query RDAP endpoint")?;

    if !resp.status().is_success() {
        bail!("RDAP lookup failed for {clean}: HTTP {}", resp.status());
    }

    let parsed: RdapResponse = resp.json().await.context("failed to parse RDAP JSON")?;
    let mut registered = None;
    let mut expires = None;
    for ev in parsed.events {
        match ev.event_action.as_deref() {
            Some("registration") => registered = ev.event_date,
            Some("expiration") => expires = ev.event_date,
            _ => {}
        }
    }

    Ok(WhoisSummary {
        domain: parsed.ldh_name.unwrap_or(clean),
        status: parsed.status,
        registered,
        expires,
        nameservers: parsed
            .nameservers
            .into_iter()
            .filter_map(|ns| ns.ldh_name)
            .collect(),
    })
}

#[derive(Deserialize)]
struct MyMemoryResponse {
    #[serde(rename = "responseData")]
    response_data: Option<MyMemoryData>,
    #[serde(rename = "responseStatus")]
    response_status: Option<u16>,
}

#[derive(Deserialize)]
struct MyMemoryData {
    #[serde(rename = "translatedText")]
    translated_text: Option<String>,
}

/// Fallback translator used when no Gemini API key is configured.
pub async fn translate_mymemory(text: &str, target_lang: &str) -> Result<String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .context("failed to build HTTP client for translator")?;

    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair=autodetect|{}",
        urlencoding::encode(text),
        urlencoding::encode(target_lang)
    );
    let resp: MyMemoryResponse = client
        .get(&url)
        .send()
        .await
        .context("failed to reach MyMemory translator")?
        .json()
        .await
        .context("failed to decode MyMemory response")?;

    if resp.response_status.unwrap_or(200) != 200 {
        bail!("translation service returned non-OK status");
    }

    resp.response_data
        .and_then(|d| d.translated_text)
        .filter(|s| !s.trim().is_empty())
        .context("empty translation result")
}

fn is_valid_domain(domain: &str) -> bool {
    if domain.is_empty() || domain.len() > 253 || !domain.contains('.') {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_png_qr_code() {
        let png = generate_qr_png("https://github.com/erm-iya/Monsieur-Self").unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        assert!(png.len() > 500);
    }

    #[test]
    fn rejects_empty_qr_input() {
        assert!(generate_qr_png("   ").is_err());
    }

    #[test]
    fn validates_domain_names() {
        assert!(is_valid_domain("github.com"));
        assert!(is_valid_domain("sub.example.ir"));
        assert!(!is_valid_domain("notadomain"));
        assert!(!is_valid_domain("-bad.com"));
        assert!(!is_valid_domain("bad space.com"));
    }

    #[test]
    fn formats_uptime_cleanly() {
        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(125), "2m 5s");
        assert_eq!(format_uptime(3661), "1h 1m 1s");
        assert_eq!(format_uptime(90_000), "1d 1h 0m");
    }
}
