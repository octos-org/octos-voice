---
name: voice
description: Standalone Voice (TTS/STT) MCP server supporting OpenAI-compatible audio APIs and local speech endpoints (ASR_API_URL / OMINIX_API_URL / macOS say).
---

# Voice Skill (`octos-voice`)

Attach this MCP server to any Octos instance when an agent needs speech-to-text transcription or text-to-speech synthesis.

## Tools

- `voice_transcribe` — Transcribe an audio file (WAV/MP3/OGG/FLAC/M4A/WEBM) to text using an OpenAI-compatible `POST /v1/audio/transcriptions` endpoint, `ASR_API_URL`, or local OminiX endpoint.
- `voice_synthesize` — Synthesize text to an audio file (MP3/WAV/OPUS/AAC/FLAC) using an OpenAI-compatible `POST /v1/audio/speech` endpoint, local OminiX TTS, or macOS `say` fallback.
- `voice_status` — Inspect which TTS/STT backend endpoints are active (no secrets exposed) and list preset voices.

## Configuration

Set either OpenAI-compatible variables (`OPENAI_API_KEY`, optional `OPENAI_BASE_URL`, `TTS_API_URL`, `STT_API_URL`) or local server variables (`ASR_API_URL`, `OMINIX_API_URL`). Output files default to `OCTOS_WORK_DIR` or the current working directory.
