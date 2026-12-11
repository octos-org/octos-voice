mod mcp;
mod voice;

use std::sync::Arc;

use clap::Parser;
use eyre::Result;

#[derive(Parser)]
#[command(
    name = "octos-voice",
    version,
    about = "Standalone Voice (TTS/STT) MCP server for Octos (OpenAI-compatible + local endpoints)"
)]
struct Cli {
    /// Serve HTTP JSON-RPC MCP on this address (e.g. 127.0.0.1:8095) instead of stdio
    #[arg(long, env = "OCTOS_VOICE_HTTP")]
    http: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "octos_voice=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let server = Arc::new(mcp::McpServer::new(voice::VoiceConfig::from_env()));

    match cli.http {
        Some(bind) => mcp::serve_http(server, &bind).await,
        None => mcp::serve_stdio(server).await,
    }
}
