use std::sync::Arc;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use eyre::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::{error, info};

use crate::voice::{self, SynthesizeArgs, TranscribeArgs, VoiceConfig};

const PROTOCOL_VERSION: &str = "2025-03-26";

pub struct McpServer {
    config: VoiceConfig,
}

impl McpServer {
    pub fn new(config: VoiceConfig) -> Self {
        Self { config }
    }

    pub fn tool_definitions() -> Value {
        json!([
            {
                "name": "voice_transcribe",
                "description": "Speech to text. Transcribes a WAV/MP3/OGG/FLAC/M4A/WEBM audio file using an OpenAI-compatible or local STT endpoint.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "audio_path": { "type": "string", "description": "Path to the audio file" },
                        "language": { "type": "string", "description": "Optional ISO language hint (e.g. 'en', 'zh')" },
                        "model": { "type": "string", "description": "Optional STT model override" }
                    },
                    "required": ["audio_path"]
                }
            },
            {
                "name": "voice_synthesize",
                "description": "Text to speech. Synthesizes text to an audio file using an OpenAI-compatible or local TTS endpoint and returns the file path.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": "Text to speak" },
                        "voice": { "type": "string", "description": "Voice/speaker name (e.g. alloy, nova, vivian)" },
                        "model": { "type": "string", "description": "Optional TTS model override" },
                        "format": { "type": "string", "enum": ["mp3", "wav", "opus", "aac", "flac"], "description": "Audio format (default mp3)" },
                        "speed": { "type": "number", "description": "Speaking speed 0.25..=4.0 (default 1.0)" },
                        "output_path": { "type": "string", "description": "Optional output file path" }
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "voice_status",
                "description": "Inspect configured TTS/STT backend endpoints (redacted) and available preset voices.",
                "inputSchema": { "type": "object", "properties": {} }
            }
        ])
    }

    pub async fn handle_message(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let id = id.unwrap();

        match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "octos-voice",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })),
            "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": Self::tool_definitions() }
            })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = self.call_tool(name, args).await;
                Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
            }
            _ => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {method}") }
            })),
        }
    }

    async fn call_tool(&self, name: &str, args: Value) -> Value {
        match name {
            "voice_transcribe" => match serde_json::from_value::<TranscribeArgs>(args) {
                Ok(parsed) => text_result(voice::transcribe(&self.config, parsed).await),
                Err(e) => error_result(format!("invalid voice_transcribe arguments: {e}")),
            },
            "voice_synthesize" => match serde_json::from_value::<SynthesizeArgs>(args) {
                Ok(parsed) => text_result(voice::synthesize(&self.config, parsed).await),
                Err(e) => error_result(format!("invalid voice_synthesize arguments: {e}")),
            },
            "voice_status" => text_result(Ok(serde_json::to_string_pretty(
                &self.config.status_summary(),
            )
            .unwrap_or_else(|_| "{}".to_string()))),
            other => error_result(format!("unknown tool: {other}")),
        }
    }
}

fn text_result(res: Result<String>) -> Value {
    match res {
        Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
        Err(e) => error_result(e.to_string()),
    }
}

fn error_result(msg: String) -> Value {
    json!({ "content": [{ "type": "text", "text": msg }], "isError": true })
}

pub async fn serve_stdio(server: Arc<McpServer>) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                stdout.write_all(err.to_string().as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
                continue;
            }
        };
        if let Some(resp) = server.handle_message(msg).await {
            stdout.write_all(resp.to_string().as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

pub async fn serve_http(server: Arc<McpServer>, bind: &str) -> Result<()> {
    let app = Router::new()
        .route("/mcp", post(http_mcp))
        .route("/health", get(|| async { "ok" }))
        .with_state(server);

    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!(bind = %bind, "octos-voice HTTP MCP server listening on POST /mcp");
    if let Err(e) = axum::serve(listener, app).await {
        error!(error = %e, "HTTP MCP server exited");
    }
    Ok(())
}

async fn http_mcp(
    State(server): State<Arc<McpServer>>,
    Json(msg): Json<Value>,
) -> (StatusCode, Json<Value>) {
    match server.handle_message(msg).await {
        Some(resp) => (StatusCode::OK, Json(resp)),
        None => (StatusCode::ACCEPTED, Json(json!({}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_list_and_status() {
        let srv = McpServer::new(VoiceConfig::from_env());
        let init = srv
            .handle_message(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            )
            .await
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "octos-voice");

        let list = srv
            .handle_message(
                json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
            )
            .await
            .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["voice_transcribe", "voice_synthesize", "voice_status"]
        );

        let status = srv
            .handle_message(json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "voice_status", "arguments": {} }
            }))
            .await
            .unwrap();
        assert_eq!(status["result"]["isError"], false);
    }
}
