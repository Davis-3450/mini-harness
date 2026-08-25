# Providers

## Canonical model

The core speaks a single internal format (`types.rs`): `system/user/assistant/tool` messages,
tool-calls `{id, name, arguments}` with JSON arguments, and stream events
`Text | Reasoning | ToolCall | Usage | Done`. Each adapter translates to/from the wire format.

## Matrix

| Preset `--provider` | Adapter | Base URL | Auth header | API key env |
|---|---|---|---|---|
| `openai` | openai_chat | `https://api.openai.com/v1` | `Authorization: Bearer` | `OPENAI_API_KEY` |
| `zen` | openai_chat | `https://opencode.ai/zen/v1` | Bearer | `OPENCODE_API_KEY` |
| `go` | openai_chat | `https://opencode.ai/zen/go/v1` | Bearer | `OPENCODE_API_KEY` |
| `ollama` | openai_chat | `http://localhost:11434/v1` | — | — |
| `anthropic` | anthropic | `https://api.anthropic.com/v1` | `x-api-key` + `anthropic-version: 2023-06-01` | `ANTHROPIC_API_KEY` |
| `gemini` | gemini | `https://generativelanguage.googleapis.com/v1beta` | `x-goog-api-key` | `GEMINI_API_KEY` (or `GOOGLE_API_KEY`) |
| `custom` | configurable | mandatory `--base-url` | configurable | `--api-key` |

## Tool-call mapping per provider

| | Request tools | Model call | Result back |
|---|---|---|---|
| OpenAI chat | `tools:[{type:"function",function:{name,description,parameters}}]` | `delta.tool_calls[i].function.arguments` in **partial deltas** (accumulate) | role `tool` message, `tool_call_id` |
| OpenAI responses | `tools:[{type:"function",name,description,parameters}]` | item `function_call{call_id,name}` + `response.function_call_arguments.delta` events | input item `{type:"function_call_output","call_id","output"}` |
| Anthropic | `tools:[{name,description,input_schema}]` | block `tool_use{id,name}` + `content_block_delta.input_json_delta` | user message with a `tool_result{tool_use_id,content}` block |
| Gemini | `tools:[{functionDeclarations:[...]}]` | part `functionCall{name,args}` (**args already complete**) | part `functionResponse{name,response}` |

## Error envelopes

- **OpenAI chat / Zen / Go / Ollama**: `{"error":{"message","type"}}`
- **OpenCode Zen/Go**: may also be `{"type":"error","error":{"type","message"}}` (≠ OpenAI). The parser accepts both.
- **Anthropic**: `{"type":"error","error":{"type","message"}}`
- **Gemini**: `{"error":{"code","message","status"}}`

## Provider-specific notes

- **Zen/Go**: free models (`big-pickle`, `nemotron-*`, ...) use `/chat/completions`.
  GPT-5.x is only available via `/responses` → use `-p zen --wire openai_responses`.
  Models rotate without notice; unknown-model errors should suggest switching `--model`.
- **Ollama**: OpenAI-compatible; tool calling depends on the chosen model.
- **Gemini**: stream via `streamGenerateContent?alt=sse`; system prompt goes as
  `systemInstruction`, not as a message.
- **Anthropic**: system goes top-level; `max_tokens` is mandatory.

## Equivalent curl examples

```bash
# zen chat
curl https://opencode.ai/zen/v1/chat/completions \
  -H "Authorization: Bearer $OPENCODE_API_KEY" -H "Content-Type: application/json" \
  -d '{"model":"big-pickle","messages":[{"role":"user","content":"hi"}],"stream":true}'

# anthropic
curl https://api.anthropic.com/v1/messages \
  -H "x-api-key: $ANTHROPIC_API_KEY" -H "anthropic-version: 2023-06-01" \
  -H "Content-Type: application/json" \
  -d '{"model":"claude-sonnet-4-5","max_tokens":1024,"messages":[{"role":"user","content":"hi"}],"stream":true}'

# gemini
curl "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:streamGenerateContent?alt=sse&key=$GEMINI_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}'
```
