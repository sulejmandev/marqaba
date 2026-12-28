#requires -Version 7.2
<#
.SYNOPSIS
Publish or clear one local Marqaba capsule signal. See docs/capsule-sources.md.
.EXAMPLE
./Publish-MarqabaStatus.ps1 -Id build -Name 'Local build' -State working
.EXAMPLE
./Publish-MarqabaStatus.ps1 -Id codex -Event PermissionRequest
#>
[CmdletBinding(PositionalBinding = $false)]
param(
    [Parameter(Mandatory)][string]$Id,
    [Parameter(Mandatory, ParameterSetName = 'Direct')]
    [ValidateSet('thinking','working','approval','completed','error','custom','idle','music')]
    [string]$State,
    [Parameter(Mandatory, ParameterSetName = 'Event')][string]$Event,
    [Parameter(Mandatory, ParameterSetName = 'Hook')][switch]$FromStdin,
    [Parameter(Mandatory, ParameterSetName = 'Clear')][switch]$Clear,
    [string]$Name,
    [string]$Detail = '',
    [ValidateRange(1,3600)][int]$Ttl,
    [ValidateNotNullOrEmpty()][string]$DataDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# Restrict filenames on every platform, including Windows device names.
if ($Id -cnotmatch '\A[a-z0-9][a-z0-9_-]{0,63}\z' -or
    $Id -cmatch '\A(con|prn|aux|nul|com[0-9]|lpt[0-9])\z') {
    throw 'Use a short lowercase ASCII source ID (see docs/capsule-sources.md).'
}

function Read-MarqabaEvent {
    # Bound input and inspect only top-level event identifiers. Never echo parser errors.
    if (![Console]::IsInputRedirected) { return }
    $inputStream = [Console]::OpenStandardInput()
    $bytes = [byte[]]::new(1MB + 1)
    $count = 0
    while ($count -lt $bytes.Length) {
        $read = $inputStream.Read($bytes, $count, $bytes.Length - $count)
        if (!$read) { break }
        $count += $read
    }
    if (!$count -or $count -gt 1MB) { return }
    $document = $null
    try {
        $document = [System.Text.Json.JsonDocument]::Parse([ReadOnlyMemory[byte]]::new($bytes, 0, $count))
        $root = $document.RootElement
        if ($root.ValueKind -ne 'Object') { return }
        $field = [System.Text.Json.JsonElement]::new()
        if (!$root.TryGetProperty('hook_event_name', [ref]$field) -or $field.ValueKind -ne 'String') { return }
        $eventName = $field.GetString()
        if ($eventName -ceq 'Notification' -and
            $root.TryGetProperty('notification_type', [ref]$field) -and
            $field.ValueKind -eq 'String' -and $field.GetString() -ceq 'ToolPermission') {
            return 'PermissionRequest'
        }
        return $eventName
    } catch {
        return
    } finally {
        if ($document) { $document.Dispose() }
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Hook') {
    if (!$FromStdin) { return }
    $Event = Read-MarqabaEvent
    # Empty hook response, with no decision or other control fields.
    '{}'
}
if ($PSCmdlet.ParameterSetName -in 'Hook','Event') {
    $State = switch -CaseSensitive ($Event) {
        'UserPromptSubmit'   { 'thinking' }
        'BeforeAgent'        { 'thinking' }
        'PreToolUse'         { 'working' }
        'BeforeTool'         { 'working' }
        'PermissionRequest'  { 'approval' }
        'PostToolUse'        { 'thinking' }
        'AfterTool'          { 'thinking' }
        'PostToolUseFailure' { 'error' }
        'StopFailure'        { 'error' }
        'Stop'               { 'completed' }
        'AfterAgent'         { 'completed' }
        'SessionEnd'         { 'idle' }
        default              { return }
    }
}

if (!$DataDirectory) {
    $DataDirectory = if ($IsWindows) {
        Join-Path $env:LOCALAPPDATA 'Marqaba/Marqaba/data'
    } elseif ($IsMacOS) {
        Join-Path $HOME 'Library/Application Support/dev.Marqaba.Marqaba'
    } elseif ($env:XDG_DATA_HOME -and [IO.Path]::IsPathFullyQualified($env:XDG_DATA_HOME)) {
        Join-Path $env:XDG_DATA_HOME 'marqaba'
    } else {
        Join-Path $HOME '.local/share/marqaba'
    }
}
$dataPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($DataDirectory)
$directory = Join-Path $dataPath 'signals'
$path = Join-Path $directory "$Id.json"
if ($PSCmdlet.ParameterSetName -eq 'Clear') {
    if ($Clear -and [IO.Directory]::Exists($directory)) { [IO.File]::Delete($path) }
    return
}

if (!$PSBoundParameters.ContainsKey('Name')) {
    $Name = switch ($Id) {
        'codex'  { 'Codex CLI' }
        'claude' { 'Claude Code' }
        'gemini' { 'Gemini CLI' }
        default  { $Id }
    }
}
$unsafe = '[\p{Cc}\u2028-\u202e\u2066-\u2069]'
if ([string]::IsNullOrWhiteSpace($Name) -or $Name -match $unsafe -or $Detail -match $unsafe -or
    [Text.Encoding]::UTF32.GetByteCount($Name) -gt 4 * 48 -or
    [Text.Encoding]::UTF32.GetByteCount($Detail) -gt 4 * 160) {
    throw 'Use a nonblank name up to 48 characters and detail up to 160, without control or directional characters.'
}
if (!$PSBoundParameters.ContainsKey('Ttl')) {
    $Ttl = if ($State -eq 'completed') { 15 } else { 120 }
}
$record = [ordered]@{
    id = $Id
    name = $Name.Trim()
    state = $State.ToLowerInvariant()
    detail = $Detail.Trim()
    ttl = $Ttl
}
$json = ConvertTo-Json -InputObject @($record) -Compress
$null = [IO.Directory]::CreateDirectory($directory)
# Same-directory rename keeps partial snapshots out of the reader's *.json scan.
$temp = Join-Path $directory ([IO.Path]::GetRandomFileName() + '.tmp')
try {
    [IO.File]::WriteAllText($temp, $json, [Text.UTF8Encoding]::new($false))
    # Windows readers or concurrent renames can briefly deny replacement.
    for ($attempt = 0; ; $attempt++) {
        try {
            [IO.File]::Move($temp, $path, $true)
            break
        } catch {
            if (!$IsWindows -or $attempt -ge 4) { throw }
            Start-Sleep -Milliseconds (10 * ($attempt + 1))
        }
    }
} finally {
    [IO.File]::Delete($temp)
}
