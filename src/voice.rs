use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use eyre::{Result, WrapErr, bail};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use serde_json::{Value, json};

pub const OPENAI_VOICES: &[&str] = &[
    "alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer",
];
pub const OMINIX_VOICES: &[&str] = &[
    "vivian", "serena", "ryan", "aiden", "eric", "dylan", "uncle_fu", "ono_anna", "sohee",
];

const MAX_AUDIO_BYTES: u64 = 100 * 1024 * 1024;
const MIN_AUDIO_BYTES: usize = 64;
const MAX_TTS_CHARS: usize = 16_384;

#[derive(Debug, Clone)]
pub struct VoiceConfig {
    pub tts_url: Option<String>,
    pub stt_url: Option<String>,
    pub api_key: Option<String>,
    pub asr_json_url: Option<String>,
    pub ominix_url: Option<String>,
    pub tts_model: String,
    pub stt_model: String,
    pub default_voice: Option<String>,
    pub work_dir: PathBuf,
}

impl VoiceConfig {
    pub fn from_env() -> Self {
        let api_key = env_non_empty("VOICE_API_KEY").or_else(|| env_non_empty("OPENAI_API_KEY"));
        let openai_base = env_non_empty("OPENAI_BASE_URL").or_else(|| {
            api_key
                .as_ref()
                .map(|_| "https://api.openai.com".to_string())
        });

        let tts_url = env_non_empty("TTS_API_URL")
            .or_else(|| openai_base.as_ref().map(|b| join_v1(b, "/v1/audio/speech")));
        let stt_url = env_non_empty("STT_API_URL").or_else(|| {
            openai_base
                .as_ref()
                .map(|b| join_v1(b, "/v1/audio/transcriptions"))
        });
        let asr_json_url = env_non_empty("ASR_API_URL");
        let ominix_url = discover_ominix_url();
        let tts_model =
            env_non_empty("VOICE_TTS_MODEL").unwrap_or_else(|| "gpt-4o-mini-tts".to_string());
        let stt_model = env_non_empty("VOICE_STT_MODEL").unwrap_or_else(|| "whisper-1".to_string());
        let default_voice = env_non_empty("VOICE_DEFAULT_SPEAKER");
        let work_dir = env_non_empty("OCTOS_WORK_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        Self {
            tts_url,
            stt_url,
            api_key,
            asr_json_url,
            ominix_url,
            tts_model,
            stt_model,
            default_voice,
            work_dir,
        }
    }

    pub fn status_summary(&self) -> Value {
        let stt_backend = if let Some(ref url) = self.stt_url {
            format!("openai-compatible ({url})")
        } else if let Some(ref url) = self.asr_json_url {
            format!("local-asr ({url})")
        } else if let Some(ref url) = self.ominix_url {
            format!("ominix ({url})")
        } else {
            "unconfigured".to_string()
        };

        let tts_backend = if let Some(ref url) = self.tts_url {
            format!("openai-compatible ({url})")
        } else if let Some(ref url) = self.ominix_url {
            format!("ominix ({url})")
        } else if cfg!(target_os = "macos") {
            "macos-say".to_string()
        } else {
            "unconfigured".to_string()
        };

        json!({
            "stt_backend": stt_backend,
            "tts_backend": tts_backend,
            "api_key_configured": self.api_key.is_some(),
            "tts_model": self.tts_model,
            "stt_model": self.stt_model,
            "work_dir": self.work_dir.display().to_string(),
            "openai_voices": OPENAI_VOICES,
            "ominix_voices": OMINIX_VOICES,
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct TranscribeArgs {
    pub audio_path: String,
    pub language: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SynthesizeArgs {
    pub text: String,
    pub voice: Option<String>,
    pub model: Option<String>,
    pub format: Option<String>,
    pub speed: Option<f64>,
    pub output_path: Option<String>,
}

pub async fn transcribe(cfg: &VoiceConfig, args: TranscribeArgs) -> Result<String> {
    let path = Path::new(args.audio_path.trim());
    let meta = tokio::fs::metadata(path)
        .await
        .wrap_err_with(|| format!("cannot read audio file {}", path.display()))?;
    if meta.len() == 0 || meta.len() > MAX_AUDIO_BYTES {
        bail!(
            "audio file size {} bytes out of bounds (1..={MAX_AUDIO_BYTES})",
            meta.len()
        );
    }
    let bytes = tokio::fs::read(path).await?;
    let client = http_client()?;

    if let Some(ref stt_url) = cfg.stt_url {
        validate_endpoint_url(stt_url)?;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("audio.wav")
            .to_string();
        let model = args
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.stt_model)
            .to_string();

        let mut form = Form::new()
            .text("model", model)
            .part("file", Part::bytes(bytes).file_name(filename));
        if let Some(ref lang) = args.language
            && !lang.trim().is_empty()
        {
            form = form.text("language", lang.trim().to_string());
        }

        let mut req = client.post(stt_url).multipart(form);
        if let Some(ref key) = cfg.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("STT endpoint {stt_url} failed ({status}): {}", short(&body));
        }
        return Ok(extract_transcript(&body));
    }

    if let Some(base) = cfg.asr_json_url.as_ref().or(cfg.ominix_url.as_ref()) {
        validate_endpoint_url(base)?;
        let endpoint = join_v1(base, "/v1/audio/transcriptions");
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let mut payload = json!({ "file": b64 });
        if let Some(ref lang) = args.language
            && !lang.trim().is_empty()
        {
            payload["language"] = json!(lang.trim());
        }
        let resp = client.post(&endpoint).json(&payload).send().await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("local ASR {endpoint} failed ({status}): {}", short(&body));
        }
        return Ok(extract_transcript(&body));
    }

    bail!(
        "no STT backend configured; set STT_API_URL / OPENAI_API_KEY, ASR_API_URL, or OMINIX_API_URL"
    )
}

pub async fn synthesize(cfg: &VoiceConfig, args: SynthesizeArgs) -> Result<String> {
    let text = args.text.trim();
    if text.is_empty() {
        bail!("text must not be empty");
    }
    if text.chars().count() > MAX_TTS_CHARS {
        bail!("text exceeds maximum length of {MAX_TTS_CHARS} characters");
    }
    let speed = args.speed.unwrap_or(1.0).clamp(0.25, 4.0);
    let format = normalize_format(args.format.as_deref());
    let output = resolve_output_path(&cfg.work_dir, args.output_path.as_deref(), format)?;
    let client = http_client()?;

    if let Some(ref tts_url) = cfg.tts_url {
        validate_endpoint_url(tts_url)?;
        let model = args
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.tts_model);
        let voice = args
            .voice
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(cfg.default_voice.as_deref())
            .unwrap_or("alloy");

        let payload = json!({
            "model": model,
            "input": text,
            "voice": voice,
            "response_format": format,
            "speed": speed,
        });
        let mut req = client.post(tts_url).json(&payload);
        if let Some(ref key) = cfg.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err = resp.text().await.unwrap_or_default();
            bail!("TTS endpoint {tts_url} failed ({status}): {}", short(&err));
        }
        let audio = resp.bytes().await?;
        if audio.len() < MIN_AUDIO_BYTES {
            bail!("TTS response too small ({} bytes)", audio.len());
        }
        write_audio(&output, &audio).await?;
        return Ok(output.display().to_string());
    }

    if let Some(ref ominix_base) = cfg.ominix_url {
        validate_endpoint_url(ominix_base)?;
        let endpoint = join_v1(ominix_base, "/v1/audio/speech");
        let voice = args
            .voice
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(cfg.default_voice.as_deref())
            .unwrap_or("vivian");
        let payload = json!({
            "input": text,
            "voice": voice,
            "speed": speed,
            "response_format": format,
        });
        let resp = client.post(&endpoint).json(&payload).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let err = resp.text().await.unwrap_or_default();
            bail!("OminiX TTS {endpoint} failed ({status}): {}", short(&err));
        }
        let audio = resp.bytes().await?;
        if audio.len() < MIN_AUDIO_BYTES {
            bail!("OminiX TTS response too small ({} bytes)", audio.len());
        }
        write_audio(&output, &audio).await?;
        return Ok(output.display().to_string());
    }

    if cfg!(target_os = "macos") {
        let wav_out = output.with_extension("aiff");
        if let Some(parent) = wav_out.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let status = tokio::process::Command::new("say")
            .arg("-o")
            .arg(&wav_out)
            .arg(text)
            .status()
            .await
            .wrap_err("failed to execute macOS `say`")?;
        if !status.success() {
            bail!("macOS `say` exited with {status}");
        }
        return Ok(wav_out.display().to_string());
    }

    bail!("no TTS backend configured; set TTS_API_URL / OPENAI_API_KEY or OMINIX_API_URL")
}

fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .build()?)
}

async fn write_audio(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(path, bytes).await?;
    Ok(())
}

fn resolve_output_path(work_dir: &Path, requested: Option<&str>, ext: &str) -> Result<PathBuf> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        return Ok(if p.is_absolute() { p } else { work_dir.join(p) });
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    Ok(work_dir.join(format!("voice-{ts}.{ext}")))
}

fn normalize_format(raw: Option<&str>) -> &'static str {
    match raw
        .map(str::trim)
        .unwrap_or("mp3")
        .to_ascii_lowercase()
        .as_str()
    {
        "wav" => "wav",
        "opus" => "opus",
        "aac" => "aac",
        "flac" => "flac",
        _ => "mp3",
    }
}

fn extract_transcript(raw: &str) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(raw)
        && let Some(text) = val.get("text").and_then(Value::as_str)
    {
        return text.trim().to_string();
    }
    raw.trim().to_string()
}

fn join_v1(base: &str, suffix: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1") {
        format!("{trimmed}{}", suffix.strip_prefix("/v1").unwrap_or(suffix))
    } else {
        format!("{trimmed}{suffix}")
    }
}

fn discover_ominix_url() -> Option<String> {
    env_non_empty("OMINIX_API_URL").or_else(|| {
        let home = std::env::var_os("OCTOS_OMINIX_HOME")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)?;
        for dir in [".ominix", ".OminiX"] {
            let file = home.join(dir).join("api_url");
            if let Ok(raw) = std::fs::read_to_string(file) {
                let url = raw.trim().trim_end_matches('/');
                if !url.is_empty() {
                    return Some(url.to_string());
                }
            }
        }
        None
    })
}

fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}

fn validate_endpoint_url(raw: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(raw.trim())
        .wrap_err_with(|| format!("invalid voice endpoint URL: {raw}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        bail!("voice endpoint must be an http(s) URL with a host: {raw}");
    }
    Ok(())
}

fn short(s: &str) -> String {
    s.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> VoiceConfig {
        VoiceConfig {
            tts_url: None,
            stt_url: None,
            api_key: None,
            asr_json_url: None,
            ominix_url: None,
            tts_model: "gpt-4o-mini-tts".into(),
            stt_model: "whisper-1".into(),
            default_voice: None,
            work_dir: std::env::temp_dir(),
        }
    }

    #[test]
    fn joins_v1_cleanly_without_duplicating() {
        assert_eq!(
            join_v1("https://api.openai.com", "/v1/audio/speech"),
            "https://api.openai.com/v1/audio/speech"
        );
        assert_eq!(
            join_v1("http://127.0.0.1:8000/v1/", "/v1/audio/speech"),
            "http://127.0.0.1:8000/v1/audio/speech"
        );
    }

    #[test]
    fn extracts_json_or_plain_transcript() {
        assert_eq!(
            extract_transcript(r#"{"text":"hello world"}"#),
            "hello world"
        );
        assert_eq!(extract_transcript("plain text\n"), "plain text");
    }

    #[tokio::test]
    async fn synthesize_fails_closed_on_empty_oversized_or_invalid_endpoint() {
        let mut cfg = test_config();

        // Empty / whitespace text rejected
        let err = synthesize(
            &cfg,
            SynthesizeArgs {
                text: "   \n\t ".into(),
                voice: None,
                model: None,
                format: None,
                speed: None,
                output_path: None,
            },
        )
        .await
        .expect_err("blank text must fail");
        assert!(err.to_string().contains("empty"), "{err}");

        // Oversized text rejected
        let err = synthesize(
            &cfg,
            SynthesizeArgs {
                text: "a".repeat(MAX_TTS_CHARS + 1),
                voice: None,
                model: None,
                format: None,
                speed: None,
                output_path: None,
            },
        )
        .await
        .expect_err("oversized text must fail");
        assert!(err.to_string().contains("maximum length"), "{err}");

        // Invalid / non-http endpoint scheme rejected fail-closed
        cfg.tts_url = Some("file:///etc/passwd".into());
        let err = synthesize(
            &cfg,
            SynthesizeArgs {
                text: "hello".into(),
                voice: None,
                model: None,
                format: None,
                speed: None,
                output_path: None,
            },
        )
        .await
        .expect_err("non-http TTS endpoint must fail");
        assert!(err.to_string().contains("http(s)"), "{err}");
    }

    #[tokio::test]
    async fn transcribe_fails_closed_on_missing_empty_or_bad_endpoint() {
        let mut cfg = test_config();

        // Nonexistent audio file rejected
        let err = transcribe(
            &cfg,
            TranscribeArgs {
                audio_path: "/nonexistent/octos-voice-missing-audio.wav".into(),
                language: None,
                model: None,
            },
        )
        .await
        .expect_err("missing audio path must fail");
        assert!(err.to_string().contains("cannot read audio file"), "{err}");

        // Empty (0-byte) audio file rejected
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let empty_file = std::env::temp_dir().join(format!("octos-voice-empty-{nanos}.wav"));
        std::fs::write(&empty_file, b"").unwrap();
        let err = transcribe(
            &cfg,
            TranscribeArgs {
                audio_path: empty_file.display().to_string(),
                language: None,
                model: None,
            },
        )
        .await
        .expect_err("0-byte audio must fail");
        assert!(err.to_string().contains("out of bounds"), "{err}");

        // Non-empty file with invalid STT endpoint rejected fail-closed
        std::fs::write(&empty_file, b"RIFFfakewavpayload").unwrap();
        cfg.stt_url = Some("not-a-valid-url".into());
        let err = transcribe(
            &cfg,
            TranscribeArgs {
                audio_path: empty_file.display().to_string(),
                language: None,
                model: None,
            },
        )
        .await
        .expect_err("invalid STT endpoint must fail");
        assert!(err.to_string().contains("invalid voice endpoint"), "{err}");
        let _ = std::fs::remove_file(&empty_file);
    }
}
