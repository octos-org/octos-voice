# octos-voice

Speech to text and text to speech for [Octos](https://github.com/octos-org/octos), as a standalone
[MCP](https://modelcontextprotocol.io) server. Install it only if you want voice.

## Install

```sh
cargo install --git https://github.com/octos-org/octos-voice
octos mcp add voice -- octos-voice
```

Copy `SKILL.md` into your skills folder if you want the agent to get usage notes.

## Backends

| Environment | Effect |
|---|---|
| `ASR_API_URL` | Speech to text through any service with `POST /v1/audio/transcriptions` (JSON body: base64 `file`, `language`). Without it, OminiX Qwen3 ASR is used. |
| `OMINIX_API_URL` | OminiX for TTS, ASR and model management. Otherwise `~/.ominix/api_url`, then ports 9090, 8080, 8081 are tried. |
| `OCTOS_WORK_DIR` | Where synthesized audio is written (default: current directory). |

Without OminiX, `voice_synthesize` uses the macOS `say` command.

## Tools

`voice_transcribe`, `voice_synthesize`, `list_models`, `download_model`, `load_model`, `unload_model`.

## License

Apache-2.0
