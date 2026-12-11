# octos-voice

Standalone **Voice (TTS/STT) MCP Server** (stdio + HTTP) for [Octos](https://github.com/octos-org/octos). Works with any **OpenAI-compatible** audio API as well as **local speech endpoints** (`ASR_API_URL`, `OMINIX_API_URL`, or macOS `say`).

## Install & Attach to Octos

```bash
cargo install --git https://github.com/octos-org/octos-voice
octos mcp add voice -- octos-voice
```

## Standalone HTTP MCP Mode

```bash
octos-voice --http 127.0.0.1:8095
```

Exposes JSON-RPC 2.0 MCP at `POST /mcp` and a health probe at `GET /health`.

## Backend Configuration

### OpenAI-Compatible Endpoints (Cloud or Self-Hosted e.g. Kokoro / Speaches / Whisper)

| Env Var | Default | Description |
|---|---|---|
| `TTS_API_URL` | `${OPENAI_BASE_URL}/v1/audio/speech` | OpenAI-compatible TTS endpoint |
| `STT_API_URL` | `${OPENAI_BASE_URL}/v1/audio/transcriptions` | OpenAI-compatible multipart STT endpoint |
| `OPENAI_BASE_URL` | `https://api.openai.com` | Base URL when `OPENAI_API_KEY` is set |
| `OPENAI_API_KEY` | — | Bearer token (optional for unauthenticated local OpenAI-compatible servers) |
| `VOICE_TTS_MODEL` | `gpt-4o-mini-tts` | Default TTS model |
| `VOICE_STT_MODEL` | `whisper-1` | Default STT model |
| `VOICE_DEFAULT_SPEAKER` | `alloy` (OpenAI) / `vivian` (OminiX) | Default voice/speaker |

### Local OminiX / Custom JSON ASR Endpoints

| Env Var | Description |
|---|---|
| `ASR_API_URL` | Local JSON base64 ASR server (`POST /v1/audio/transcriptions`) |
| `OMINIX_API_URL` | Local OminiX server (or `~/.ominix/api_url`) |
| `OCTOS_WORK_DIR` | Directory where synthesized audio files are saved (default: current directory) |

## MCP Tools

| Tool | Description |
|---|---|
| `voice_transcribe` | Transcribe an audio file to text |
| `voice_synthesize` | Synthesize text into an audio file and return its path |
| `voice_status` | Show configured TTS/STT backends and preset voices |
