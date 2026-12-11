//! `octos-voice`: a Model Context Protocol server (stdio, JSON-RPC 2.0, one
//! message per line) exposing speech-to-text, text-to-speech and OminiX model
//! management as tools.

mod voice;

use serde_json::{Value, json};
use std::io::{BufRead, Write};

const PROTOCOL_VERSION: &str = "2024-11-05";

fn tools() -> Value {
    let string = |description: &str| json!({"type": "string", "description": description});
    json!([
        {
            "name": "voice_transcribe",
            "description": "Speech to text. Transcribes a WAV/OGG/MP3/FLAC/M4A file. An empty result means no speech was found.",
            "inputSchema": {"type": "object", "required": ["audio_path"], "properties": {
                "audio_path": string("Path of the audio file"),
                "language": string("Spoken language, e.g. Chinese or English (default Chinese)")
            }}
        },
        {
            "name": "voice_synthesize",
            "description": format!("Text to speech with a preset voice ({}). Returns the path of the audio file written.", voice::PRESET_VOICES),
            "inputSchema": {"type": "object", "required": ["text"], "properties": {
                "text": string("Text to speak"),
                "speaker": string("Preset voice (default vivian)"),
                "language": string("Language of the text (default chinese)"),
                "prompt": string("Style or emotion instruction, e.g. 用兴奋的语气"),
                "speed": {"type": "number", "description": "0.5 to 2.0, 1.0 is normal"},
                "output_path": string("File name for the audio; written under OCTOS_WORK_DIR or the current directory")
            }}
        },
        {
            "name": "list_models",
            "description": "List the models OminiX has loaded and the ones it can download.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "download_model",
            "description": "Start downloading an OminiX catalog model.",
            "inputSchema": {"type": "object", "required": ["model_id"], "properties": {"model_id": string("Catalog model id")}}
        },
        {
            "name": "load_model",
            "description": "Load a downloaded model into OminiX.",
            "inputSchema": {"type": "object", "required": ["model"], "properties": {
                "model": string("Model id"),
                "model_type": string("llm, asr or tts (default llm)")
            }}
        },
        {
            "name": "unload_model",
            "description": "Unload the OminiX model of a type to free memory.",
            "inputSchema": {"type": "object", "required": ["model_type"], "properties": {"model_type": string("llm, asr or tts")}}
        }
    ])
}

fn call_tool(name: &str, args: &Value) -> Result<String, String> {
    match name {
        "voice_transcribe" => voice::transcribe(args),
        "voice_synthesize" => voice::synthesize(args),
        "list_models" => voice::list_models(),
        "download_model" => voice::download_model(args),
        "load_model" => voice::load_model(args),
        "unload_model" => voice::unload_model(args),
        _ => Err(format!("unknown tool: {name}")),
    }
}

fn handle(request: &Value) -> Option<Value> {
    let id = request.get("id")?.clone();
    let method = request["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "octos-voice", "version": env!("CARGO_PKG_VERSION")}
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let params = &request["params"];
            let name = params["name"].as_str().unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (text, is_error) = match call_tool(name, &args) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": is_error})
        }
        _ => {
            return Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("method not found: {method}")}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(request) => handle(&request),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32700, "message": format!("parse error: {e}")}})),
        };
        if let Some(reply) = reply {
            let _ = writeln!(stdout, "{reply}");
            let _ = stdout.flush();
        }
    }
}
