//! Moon phase message generation — template-based with optional Ollama fallback.

use rand::prelude::IndexedRandom;
use rand::RngExt;
use rand::seq::SliceRandom;
use unicode_segmentation::UnicodeSegmentation;

use super::constants::{
    BRITISH_REFERENCES, LYCANTHROPIC_PHRASES, MESSAGE_CONFIG, MONTH_FLAIRS, MONTH_NAMES,
    PRIDE_REFERENCES, MoonPhase, PHASE_CONFIG,
};

/// A generated post with its embedded hashtag and a tag identifying the message source.
#[derive(Debug)]
pub struct MoonMessage {
    pub message: String,
    pub hashtag: String,
    pub source: String,
}

/// Build the core post text: phase name, emoji, illumination percentage, and a lycanthropic quip.
fn get_base_message(phase: MoonPhase, illumination: f64) -> String {
    let illum = format!("{:.1}", illumination * 100.0);
    let config = &PHASE_CONFIG[&phase];
    let mut rng = rand::rng();

    let base = match phase {
        MoonPhase::NewMoon => format!("It's a New Moon, barely a whisper! Illumination: {illum}%."),
        MoonPhase::WaxingCrescent => format!("Look up! Waxing Crescent, brighter at {illum}%."),
        MoonPhase::FirstQuarter => format!("Halfway to full! First Quarter moon {illum}% lit."),
        MoonPhase::WaxingGibbous => format!("Waxing Gibbous almost full, glowing at {illum}%!"),
        MoonPhase::FullMoon => format!("By Jove, a magnificent Full Moon! {illum}% light."),
        MoonPhase::WaningGibbous => format!("Waning Gibbous gracefully fading, {illum}% illuminated."),
        MoonPhase::LastQuarter => format!("Last Quarter moon, {illum}% visible!"),
        MoonPhase::WaningCrescent => format!("Waning Crescent, tiny sliver, {illum}% lit."),
    };

    let lycanthropic = LYCANTHROPIC_PHRASES
        .choose(&mut rng)
        .expect("LYCANTHROPIC_PHRASES is non-empty");

    format!("{} {} {}", config.emoji, base, lycanthropic)
}

/// Roll for month flairs, British asides, and (in June) Pride references.
/// Each category triggers independently at its configured probability.
fn get_additional_messages(month_index: usize) -> Vec<String> {
    let mut rng = rand::rng();
    let month_name = MONTH_NAMES[month_index];
    let mut extras: Vec<String> = Vec::new();

    if rng.random::<f64>() < MESSAGE_CONFIG.month_flair_chance {
        if let Some(flairs) = MONTH_FLAIRS.get(month_name) {
            if let Some(flair) = flairs.choose(&mut rng) {
                extras.push((*flair).to_string());
            }
        }
    }

    if rng.random::<f64>() < MESSAGE_CONFIG.british_reference_chance {
        if let Some(brit) = BRITISH_REFERENCES.choose(&mut rng) {
            extras.push((*brit).to_string());
        }
    }

    if month_name == "June" && rng.random::<f64>() < MESSAGE_CONFIG.pride_reference_chance_june {
        if let Some(pride) = PRIDE_REFERENCES.choose(&mut rng) {
            extras.push((*pride).to_string());
        }
    }

    // Fisher-Yates shuffle
    extras.shuffle(&mut rng);
    extras
}

/// Truncate to at most `max` graphemes, which is what Bluesky counts.
fn truncate_message(message: &str, max: usize) -> String {
    if message.graphemes(true).count() <= max {
        return message.to_string();
    }
    let suffix = MESSAGE_CONFIG.truncate_suffix;
    let keep = max.saturating_sub(suffix.graphemes(true).count());
    let end = message.grapheme_indices(true).nth(keep).map_or(message.len(), |(i, _)| i);
    format!("{}{suffix}", &message[..end])
}

/// Fit a post within `max` graphemes. A cut that would drop the hashtag
/// shortens the text before it instead.
fn fit_post(text: &str, hashtag: &str, max: usize) -> String {
    let cut = truncate_message(text, max);
    if cut == text || cut.contains(hashtag) {
        return cut;
    }
    let body = text.strip_suffix(hashtag).unwrap_or(text).trim_end();
    let room = max.saturating_sub(hashtag.graphemes(true).count() + 1);
    format!("{} {hashtag}", truncate_message(body, room))
}

/// Assemble a post from the template system: base message + optional extras + hashtag,
/// then fit it within Bluesky's length limit.
fn generate_template_message(phase: MoonPhase, illumination: f64, month_index: usize) -> MoonMessage {
    let config = &PHASE_CONFIG[&phase];
    let base = get_base_message(phase, illumination);
    let extras = get_additional_messages(month_index);

    let mut parts: Vec<String> = vec![base];
    parts.extend(extras);
    parts.push(config.hashtag.to_string());

    let full = parts.join(" ");
    let truncated = fit_post(&full, config.hashtag, MESSAGE_CONFIG.max_length);

    MoonMessage {
        message: truncated,
        hashtag: config.hashtag.to_string(),
        source: "template".to_string(),
    }
}

#[derive(serde::Deserialize)]
struct OllamaResponse {
    response: String,
}

/// System prompt injected into Ollama for AI-generated posts.
/// Instructs the model on tone (lycanthropic, British, pagan), constraints, and output format.
fn build_ollama_prompt(phase: &str, illumination: f64, month_name: &str, hashtag: &str) -> String {
    let illum_pct = format!("{:.1}", illumination * 100.0);
    format!(
        r#"You are a moon phase bot with a lycanthropic, pagan, British personality. Write a short Bluesky post about the current moon phase.

Current moon phase: {phase}
Illumination: {illum_pct}%
Month: {month_name}

Style guidelines:
- Lycanthropic/werewolf energy — howls, lunar pull, inner beast, the wild
- British English — colour, centre, bloody hell, cuppa, innit, cracking
- Pagan undertones — lunar energy, the Wheel, moon's watchful eye
- Short and punchy — under 280 characters
- Include the hashtag {hashtag}
- One emoji maximum (the moon phase emoji)
- No hashtags other than {hashtag}
- Do NOT use quotation marks around the post
- Write ONLY the post text, nothing else

Write the post now:"#
    )
}

/// Check if the Ollama server is reachable.
async fn is_ollama_running(client: &reqwest::Client, url: &str) -> bool {
    client
        .get(format!("{url}/api/tags"))
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
        .is_ok()
}

/// Start `ollama serve` in the background if it isn't already running.
/// Returns true if Ollama is available (was already running or started successfully).
async fn ensure_ollama_running(client: &reqwest::Client, url: &str) -> bool {
    if is_ollama_running(client, url).await {
        println!("[Ollama] Server already running");
        return true;
    }

    println!("[Ollama] Server not running — starting...");

    // Spawn `ollama serve` as a detached background process
    match std::process::Command::new("ollama")
        .arg("serve")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null())
        .spawn()
    {
        Ok(child) => {
            // Prevent zombie process
            let _ = child.id();
            // Drop the Child handle — the process keeps running detached
        }
        Err(e) => {
            eprintln!("[Ollama] Failed to start server: {e}");
            return false;
        }
    }

    // Poll until the server is reachable (max 15s)
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(15) {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if is_ollama_running(client, url).await {
            println!("[Ollama] Server started successfully");
            return true;
        }
    }

    eprintln!("[Ollama] Server did not start within timeout");
    false
}

/// Stop the Ollama server by sending a POST to /api/shutdown (Ollama 0.5+).
/// Falls back to `pkill` if the API isn't available.
async fn stop_ollama(client: &reqwest::Client, url: &str) {
    println!("[Ollama] Stopping server...");

    // Try the Ollama shutdown endpoint first
    let shutdown_ok = client
        .post(format!("{url}/api/shutdown"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .is_ok();

    if !shutdown_ok {
        // Fallback: kill the ollama server process
        let _ = std::process::Command::new("pkill")
            .arg("-f")
            .arg("ollama serve")
            .output();
    }

    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    if is_ollama_running(client, url).await {
        eprintln!("[Ollama] Warning: server may still be running");
    } else {
        println!("[Ollama] Server stopped");
    }
}

/// Track whether we started Ollama ourselves (so we know to stop it after).
static WE_STARTED_OLLAMA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

async fn generate_with_ollama(
    client: &reqwest::Client,
    model: &str,
    url: &str,
    timeout_ms: u64,
    phase: &str,
    illumination: f64,
    month_name: &str,
    hashtag: &str,
) -> Option<String> {
    let was_running = is_ollama_running(client, url).await;
    if !was_running {
        if !ensure_ollama_running(client, url).await {
            eprintln!("[Ollama] Server unavailable, falling back to templates");
            return None;
        }
        WE_STARTED_OLLAMA.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    let prompt = build_ollama_prompt(phase, illumination, month_name, hashtag);
    let endpoint = format!("{url}/api/generate");

    println!("[Ollama] Generating post with model: {model}");

    let body = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "stream": false,
        "options": {
            "temperature": 0.9,
            "num_predict": 150
        }
    });

    let result = async {
        let resp = client
            .post(&endpoint)
            .json(&body)
            .timeout(std::time::Duration::from_millis(timeout_ms))
            .header("Content-Type", "application/json")
            .send()
            .await
            .ok()?;

        let result: OllamaResponse = resp.json().await.ok()?;

        let mut text = result.response.trim().to_string();
        if text.is_empty() {
            eprintln!("[Ollama] Empty response from model");
            return None;
        }

        if text.starts_with('"') && text.ends_with('"') && text.len() > 1 {
            text = text[1..text.len() - 1].to_string();
        }

        text = fit_post(&text, hashtag, MESSAGE_CONFIG.max_length);

        println!("[Ollama] Generated: {text}");
        Some(text)
    }
    .await;

    if WE_STARTED_OLLAMA.swap(false, std::sync::atomic::Ordering::Relaxed) {
        stop_ollama(client, url).await;
    }

    result
}

/// Generate a moon phase message. Tries Ollama first (if configured), falls back to templates.
pub async fn generate_message(
    phase: MoonPhase,
    illumination: f64,
    month_index: usize,
    ollama_model: Option<&str>,
    ollama_url: Option<&str>,
    ollama_timeout: Option<u64>,
    http_client: &reqwest::Client,
) -> MoonMessage {
    if month_index > 11 {
        panic!("Invalid month index: {month_index}. Must be between 0 and 11.");
    }

    let config = &PHASE_CONFIG[&phase];
    let month_name = MONTH_NAMES[month_index];

    if let Some(model) = ollama_model {
        let url = ollama_url.unwrap_or("http://localhost:11434");
        let timeout = ollama_timeout.unwrap_or(30_000);

        if let Some(text) = generate_with_ollama(
            http_client,
            model,
            url,
            timeout,
            phase.name(),
            illumination,
            month_name,
            config.hashtag,
        )
        .await
        {
            return MoonMessage {
                message: text,
                hashtag: config.hashtag.to_string(),
                source: "ollama".to_string(),
            };
        }
        println!("[Ollama] Generation failed, falling back to templates");
    }

    generate_template_message(phase, illumination, month_index)
}

/// Debug mode: generate sample messages for every phase × month combination.
pub fn generate_debug_messages() -> Vec<(MoonPhase, usize, MoonMessage)> {
    let mut results = Vec::new();
    let mut rng = rand::rng();

    for (month_idx, &month_name) in MONTH_NAMES.iter().enumerate() {
        println!("\n--- {} ---", month_name.to_uppercase());
        for phase in MoonPhase::ALL {
            let illumination = rng.random::<f64>();
            let msg = generate_template_message(phase, illumination, month_idx);
            println!("Phase: {}", phase.name());
            println!("Message: {}", msg.message);
            println!("Length: {} characters", msg.message.len());
            println!("---");
            results.push((phase, month_idx, msg));
        }
    }

    results
}

#[cfg(test)]
mod tests {
    use super::{fit_post, truncate_message};

    #[test]
    fn a_post_within_the_grapheme_limit_is_not_cut() {
        let post = "é".repeat(300);
        assert_eq!(truncate_message(&post, 300), post);
    }

    #[test]
    fn a_long_post_is_cut_between_graphemes() {
        for unit in ["é", "e\u{301}", "🌕", "🏳️‍🌈"] {
            let post = unit.repeat(20);
            assert_eq!(truncate_message(&post, 10), format!("{}...", unit.repeat(7)), "{unit}");
        }
    }

    #[test]
    fn a_long_post_keeps_its_hashtag() {
        let post = format!("{} #FullMoon", "🌕".repeat(40));
        assert_eq!(fit_post(&post, "#FullMoon", 20), format!("{}... #FullMoon", "🌕".repeat(7)));
    }

    #[test]
    fn a_long_post_without_the_hashtag_at_the_end_gains_it() {
        let post = "a".repeat(40);
        assert_eq!(fit_post(&post, "#FullMoon", 20), format!("{}... #FullMoon", "a".repeat(7)));
    }

    #[test]
    fn a_hashtag_that_survives_the_cut_is_not_repeated() {
        let post = format!("#FullMoon {}", "a".repeat(40));
        assert_eq!(fit_post(&post, "#FullMoon", 20), format!("#FullMoon {}...", "a".repeat(7)));
    }

    #[test]
    fn a_post_that_fits_is_unchanged() {
        assert_eq!(fit_post("Howl #FullMoon", "#FullMoon", 20), "Howl #FullMoon");
    }
}
