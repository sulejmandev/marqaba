# Local capsule sources

Opening an app sends nothing. Each source needs an explicit call or a hook you connect. The bridge installs nothing, runs no payload commands and makes no permission decisions. An `approval` signal means the agent is asking you. Respond in the agent.

## Publish from any app

Use PowerShell 7.2+ (`pwsh`). From the project root, try an isolated round trip with a fresh data directory.

```powershell
$bridge = (Resolve-Path ./scripts/Publish-MarqabaStatus.ps1).Path
$demo = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
& $bridge -DataDirectory $demo -Id build -Name 'Local build' -State working -Detail 'Tests' -Ttl 60
Get-Content (Join-Path $demo 'signals/build.json')
'{"hook_event_name":"Stop"}' | pwsh -NoProfile -NonInteractive -File $bridge -DataDirectory $demo -Id build -FromStdin
& $bridge -DataDirectory $demo -Id build -Clear
```

Omit `-DataDirectory` to publish to Marqaba. Use `-State` with `thinking`, `working`, `approval`, `completed`, `error`, `custom`, `idle` or `music`. Choose a unique ID per source or concurrent session. Use 1–64 lowercase ASCII letters, digits, hyphens or underscores, starting with a letter or digit. Avoid Windows device names. Keep `-Name` (48 characters) and `-Detail` (160) public and static.

## Connect an agent

For each desired event supported by your installed CLI, use its command hook with the absolute script path. Replace `codex` with `claude` or `gemini` for the other agents.

```text
pwsh -NoProfile -NonInteractive -File "/absolute/path/Publish-MarqabaStatus.ps1" -Id codex -FromStdin
```

| Capsule | [Codex CLI](https://developers.openai.com/codex/hooks/) and [Claude Code](https://code.claude.com/docs/en/hooks) | [Gemini CLI](https://geminicli.com/docs/hooks/reference/) |
|---|---|---|
| thinking | `UserPromptSubmit`, `PostToolUse` | `BeforeAgent`, `AfterTool` |
| working | `PreToolUse` | `BeforeTool` |
| approval | `PermissionRequest` | `Notification` with `notification_type` equal to `ToolPermission` |
| completed | `Stop` | `AfterAgent` |
| error | `PostToolUseFailure`, `StopFailure` (Claude only) | — |
| idle | `SessionEnd` | `SessionEnd` |

`working` marks a tool attempt. `completed` marks the end of a turn and says nothing about test results. For a fixed event, replace `-FromStdin` with a literal argument such as `-Event PreToolUse` to skip stdin entirely.

Stdin mode accepts one UTF-8 JSON object up to 1 MiB. It selects only top-level `hook_event_name` and the notification subtype, and returns `{}`. Unknown or malformed events leave the last signal untouched. It never opens transcripts or extracts prompts, commands, messages or credentials. Never interpolate hook content into arguments.

## Local files

Each update atomically replaces `signals/<id>.json` under the data directory. Keep to 32 source files, each with a one-element array.

```json
[{"id":"build","name":"Local build","state":"working","detail":"Tests","ttl":60}]
```

Refresh long operations before expiry. `-Ttl` is 1–3600 seconds from file modification, defaulting to 120 (15 for `completed`). Expiry hides the record. `-Clear` deletes that source's file.

- Windows uses `%LOCALAPPDATA%\Marqaba\Marqaba\data`.
- Linux uses `$XDG_DATA_HOME/marqaba` or `~/.local/share/marqaba`.
- macOS uses `~/Library/Application Support/dev.Marqaba.Marqaba`.
