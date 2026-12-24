---
paths:
  - "src/{infer,config,spec}.rs"
  - "tests/live_backend.rs"
---

# The inference tier

- **`infer.rs`** puts the JSON Schema in the *prompt*, not only in
  `response_format`. Verified against OpenRouter: OpenAI's strict mode rejects a
  schema of this shape (12 violations of its subset — optional properties absent
  from `required`, `oneOf`, nesting depth), and a non-strict schema is advisory,
  so models invented fields (`locale`) or omitted required ones (`pattern`) until
  the contract was stated outright. It targets two wire formats with one schema:
  OpenAI-compatible
  `response_format` with a weakening ladder (`json_schema` → `json_object` → none;
  `strict:false` because the schema uses `$ref`), and an Anthropic tool call the prompt asks
  for (`anthropic_request`, `anthropic_answer`). The call was forced until 2026-12-23
  (`tool_choice` of type `tool`), which Opus 5.5, Sonnet 5.5 and the Fable models answer with a
  400, so no current model could be configured at all; `tool_choice` is `auto` now, the system
  prompt for this backend ends in an instruction to call `emit_parse_spec`, and a reply in text
  is taken as the answer the way the OpenAI-compatible one is (a missing tool call used to be
  fatal). `strict: true` on the tool is untried: Anthropic's strict mode has schema requirements of its
  own, and this schema has not been checked against them. `max_tokens` (16000) covers the model's thinking as well as the spec. **Not yet run
  against the API** — every test of it is on the request body and on canned responses. Run
  `TDY_LIVE_BACKEND=anthropic TDY_LIVE_MODEL=claude-opus-5-5 cargo test --test live_backend`
  (and once with `claude-opus-5`) before moving `config::DEFAULT_ANTHROPIC_MODEL` off
  `claude-opus-5`, then replace this sentence with what was observed.
  Transport failures retry the same prompt; *spec* problems go back to the model as text.
  Bump `PROMPT_VERSION` when changing the prompt — it is recorded in sidecar provenance.
  A schema change (a new transform or `ValueParsing` field) counts as a prompt change,
  since the schema is pasted into the prompt.
