//! Speech backends.
//!
//! - Speech to text: `ASR_API_URL` (any service speaking the Octos JSON
//!   contract at `POST /v1/audio/transcriptions`), else OminiX Qwen3 ASR.
//! - Text to speech: OminiX Qwen3 TTS, else the macOS `say` command.
//! - OminiX is found through `OMINIX_API_URL`, `~/.ominix/api_url`, or the
//!   first healthy default port (9090, 8080, 8081).

use base64::Engine;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const PRESET_VOICES: &str =
    "vivian, serena, ryan, aiden, eric, dylan, uncle_fu, ono_anna, sohee";
const DEFAULT_PORTS: &[&str] = &[
    "http://localhost:9090",
    "http://localhost:8080",
    "http://localhost:8081",
];
const MAX_AUDIO_BYTES: u64 = 100_000_000;
const MIN_AUDIO_BYTES: usize = 256;

fn client() -> Client {
    // No overall timeout: long text can take minutes to synthesize.
    Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .build()
        .expect("HTTP client")
}

fn base_url(value: &str) -> Option<String> {
    let url = value.trim().trim_end_matches('/');
    (!url.is_empty()).then(|| url.to_string())
}

fn env_url(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|v| base_url(&v))
}

/// The OminiX API: explicit configuration wins, else probe the default ports.
fn ominix(client: &Client) -> Option<String> {
    env_url("OMINIX_API_URL")
        .or_else(|| {
            let home = std::env::var_os("HOME")?;
            let file = Path::new(&home).join(".ominix/api_url");
            base_url(&std::fs::read_to_string(file).ok()?)
        })
        .or_else(|| {
            DEFAULT_PORTS.iter().find_map(|url| {
                let healthy = client
                    .get(format!("{url}/health"))
                    .timeout(Duration::from_millis(500))
                    .send()
                    .is_ok_and(|r| r.status().is_success());
                healthy.then(|| url.to_string())
            })
        })
}

fn require_ominix(client: &Client) -> Result<String, String> {
    let url = ominix(client).ok_or(
        "OminiX is not reachable (OMINIX_API_URL, ~/.ominix/api_url, ports 9090/8080/8081). \
         Start it with: ominix-api --port 8080",
    )?;
    // OminiX serves one request at a time, so /health can wait behind a job.
    match client
        .get(format!("{url}/health"))
        .timeout(Duration::from_secs(60))
        .send()
    {
        Ok(r) if r.status().is_success() => Ok(url),
        Ok(r) => Err(format!("OminiX at {url} answered HTTP {}", r.status())),
        Err(e) => Err(format!("cannot reach OminiX at {url}: {e}")),
    }
}

fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn required(args: &Value, key: &str) -> Result<String, String> {
    text(args, key).ok_or_else(|| format!("'{key}' is required"))
}

fn short(s: &str) -> String {
    s.chars().take(200).collect()
}

/// POST JSON and return the body, or the server's error.
fn post(client: &Client, url: &str, body: &Value, timeout: Option<u64>) -> Result<String, String> {
    let mut request = client.post(url).json(body);
    if let Some(secs) = timeout {
        request = request.timeout(Duration::from_secs(secs));
    }
    let response = request
        .send()
        .map_err(|e| format!("request to {url} failed: {e}"))?;
    let status = response.status();
    let body = response.text().unwrap_or_default();
    if status.is_success() {
        Ok(body)
    } else {
        Err(format!("HTTP {status}: {}", short(&body)))
    }
}

pub fn transcribe(args: &Value) -> Result<String, String> {
    let path = required(args, "audio_path")?;
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("cannot read {path}: {e}"))?
        .len();
    if size == 0 || size > MAX_AUDIO_BYTES {
        return Err(format!("{path} is {size} bytes; expected 1 byte to 100 MB"));
    }
    let client = client();
    let url = match env_url("ASR_API_URL") {
        Some(url) => format!("{url}/v1/audio/transcriptions"),
        None => format!("{}/v1/audio/asr/qwen3", require_ominix(&client)?),
    };
    let audio = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let body = json!({
        "file": base64::engine::general_purpose::STANDARD.encode(audio),
        "language": text(args, "language").unwrap_or_else(|| "Chinese".into()),
        "response_format": "verbose_json",
    });
    let reply: Value = serde_json::from_str(&post(&client, &url, &body, None)?)
        .map_err(|e| format!("unreadable ASR reply: {e}"))?;
    let transcript = reply["text"].as_str().unwrap_or("").trim();
    Ok(match reply["duration"].as_f64() {
        Some(seconds) if !transcript.is_empty() => {
            format!("{transcript}\n\n[Audio duration: {seconds:.1}s]")
        }
        _ => transcript.to_string(),
    })
}

/// Where synthesized audio goes: only the file name of `output_path` is kept,
/// inside `OCTOS_WORK_DIR` (or the current directory).
fn output_file(args: &Value) -> PathBuf {
    let name = text(args, "output_path")
        .and_then(|p| Some(Path::new(&p).file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            format!("tts_{}.wav", now.as_secs())
        });
    let dir = std::env::var_os("OCTOS_WORK_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir.join(name)
}

/// Raw 24 kHz 16-bit mono PCM in a WAV header.
fn wav(pcm: &[u8]) -> Vec<u8> {
    let rate: u32 = 24_000;
    let len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for field in [
        16u32.to_le_bytes(),
        [1, 0, 1, 0],
        rate.to_le_bytes(),
        (rate * 2).to_le_bytes(),
        [2, 0, 16, 0],
    ] {
        out.extend_from_slice(&field);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// A usable file: big enough and not all silence.
fn check_audio(path: &Path) -> Result<u64, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() < MIN_AUDIO_BYTES || bytes[44..].iter().all(|&b| b == 0) {
        return Err(format!("{} is empty or silent", path.display()));
    }
    Ok(bytes.len() as u64)
}

fn ominix_tts(
    client: &Client,
    base: &str,
    args: &Value,
    text_in: &str,
    out: &Path,
) -> Result<(), String> {
    let speaker = text(args, "speaker")
        .or_else(|| text(args, "voice"))
        .unwrap_or_else(|| "vivian".into());
    let mut body = json!({
        "input": text_in,
        "voice": speaker,
        "language": text(args, "language").unwrap_or_else(|| "chinese".into()),
        "response_format": "pcm",
    });
    if let Some(prompt) = text(args, "prompt") {
        body["prompt"] = json!(prompt);
    }
    if let Some(speed) = args["speed"].as_f64() {
        body["speed"] = json!(speed);
    }
    let rejected = |why: String| {
        format!("OminiX TTS rejected voice '{speaker}': {why}. Preset voices: {PRESET_VOICES}.")
    };
    let response = client
        .post(format!("{base}/v1/audio/tts/qwen3"))
        .json(&body)
        .send()
        .map_err(|e| rejected(e.to_string()))?;
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut bytes = Vec::new();
    let mut response = response;
    response
        .read_to_end(&mut bytes)
        .map_err(|e| rejected(e.to_string()))?;
    if !status.is_success() {
        return Err(rejected(format!(
            "HTTP {status}: {}",
            short(&String::from_utf8_lossy(&bytes))
        )));
    }
    let audio = if content_type.contains("wav") || bytes.starts_with(b"RIFF") {
        bytes
    } else {
        wav(&bytes)
    };
    std::fs::write(out, audio).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    check_audio(out).map(drop).map_err(|e| {
        let _ = std::fs::remove_file(out);
        rejected(e)
    })
}

/// macOS fallback: `say` to AIFF, then `afconvert` to 24 kHz WAV.
fn say(args: &Value, text_in: &str, out: &Path) -> Result<(), String> {
    let language = text(args, "language").unwrap_or_default().to_lowercase();
    let voice = if language.contains("chinese") || language.starts_with("zh") {
        Some("Tingting")
    } else if language.contains("japanese") || language.starts_with("ja") {
        Some("Kyoko")
    } else if language.contains("korean") || language.starts_with("ko") {
        Some("Yuna")
    } else {
        None
    };
    let aiff = out.with_extension("aiff");
    let mut command = Command::new("say");
    command.arg("-o").arg(&aiff);
    if let Some(voice) = voice {
        command.args(["-v", voice]);
    }
    if let Some(speed) = args["speed"].as_f64() {
        command.args([
            "-r",
            &((175.0 * speed).clamp(80.0, 400.0) as u32).to_string(),
        ]);
    }
    let ran = |c: &mut Command| {
        c.stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let ok = ran(command.arg(text_in))
        && ran(Command::new("afconvert")
            .args(["-f", "WAVE", "-d", "LEI16@24000"])
            .arg(&aiff)
            .arg(out));
    let _ = std::fs::remove_file(&aiff);
    if !ok {
        return Err("OminiX is not reachable and macOS `say` is not available".into());
    }
    check_audio(out).map(drop)
}

pub fn synthesize(args: &Value) -> Result<String, String> {
    let text_in = required(args, "text")?;
    let out = output_file(args);
    let client = client();
    let via = match ominix(&client) {
        Some(base) => {
            ominix_tts(&client, &base, args, &text_in, &out)?;
            "OminiX"
        }
        None => {
            say(args, &text_in, &out)?;
            "macOS say"
        }
    };
    let size = check_audio(&out)?;
    Ok(format!("Wrote {} ({size} bytes, {via}).", out.display()))
}

pub fn list_models() -> Result<String, String> {
    let client = client();
    let base = require_ominix(&client)?;
    let get = |path: &str| -> Value {
        client
            .get(format!("{base}{path}"))
            .send()
            .ok()
            .and_then(|r| r.json().ok())
            .unwrap_or(json!({}))
    };
    let line = |m: &Value| {
        format!(
            "- {} ({})",
            m["id"].as_str().unwrap_or("?"),
            m["type"].as_str().unwrap_or("?")
        )
    };
    let mut out = String::from("## Loaded models\n");
    for model in get("/v1/models")["data"].as_array().into_iter().flatten() {
        out += &format!("{}\n", line(model));
    }
    out += "\n## Catalog\n";
    for model in get("/v1/models/catalog")["models"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let state = if model["downloaded"].as_bool() == Some(true) {
            "downloaded"
        } else {
            "not downloaded"
        };
        out += &format!("{} [{state}]\n", line(model));
    }
    Ok(out)
}

fn model_call(path: &str, body: Value, timeout: u64) -> Result<(), String> {
    let client = client();
    let base = require_ominix(&client)?;
    post(&client, &format!("{base}{path}"), &body, Some(timeout)).map(drop)
}

pub fn download_model(args: &Value) -> Result<String, String> {
    let id = required(args, "model_id")?;
    model_call("/v1/models/download", json!({"model_id": id}), 600)?;
    Ok(format!(
        "Download started for {id}. Check progress with list_models."
    ))
}

pub fn load_model(args: &Value) -> Result<String, String> {
    let model = required(args, "model")?;
    let kind = text(args, "model_type").unwrap_or_else(|| "llm".into());
    model_call(
        "/v1/models/load",
        json!({"model": model, "model_type": kind}),
        120,
    )?;
    Ok(format!("Loaded {model} ({kind})."))
}

pub fn unload_model(args: &Value) -> Result<String, String> {
    let kind = required(args, "model_type")?;
    model_call("/v1/models/unload", json!({"model_type": kind}), 120)?;
    Ok(format!("Unloaded the {kind} model."))
}
