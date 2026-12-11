---
name: voice
description: Speech to text and preset-voice text to speech (OminiX Qwen3, any Octos-compatible ASR service, macOS say fallback), plus OminiX model management. Triggers: transcribe audio, voice message, read aloud, text to speech, 语音识别, 语音合成, 朗读.
---

# Voice

Tools from the `octos-voice` MCP server:

| Tool | Use |
|---|---|
| `voice_transcribe` | Audio file → text. An empty result means there was no speech. |
| `voice_synthesize` | Text → WAV with a preset voice; optional `prompt` (emotion/style) and `speed` (0.5–2.0). |
| `list_models`, `download_model`, `load_model`, `unload_model` | Manage OminiX models. |

Preset voices: vivian, serena, ryan, aiden, eric, dylan, uncle_fu, ono_anna, sohee.
Custom or cloned voices are not supported here.

After `voice_synthesize`, send the returned file path to the user.

```json
{"text": "我太开心了！", "speaker": "vivian", "prompt": "用兴奋激动的语气说话"}
```
