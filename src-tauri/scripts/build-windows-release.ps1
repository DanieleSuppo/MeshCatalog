$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
$key = 'MESHCATALOG_DROPBOX_CLIENT_ID'
$target = 'x86_64-pc-windows-msvc'
$targetDir = Join-Path $root 'src-tauri\target'
$processId = [Environment]::GetEnvironmentVariable($key, 'Process')
$previousTargetDir = $env:CARGO_TARGET_DIR

function Read-LocalDropboxId([string]$path) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { return }
    $found = $false
    $closingQuote = $null
    $reader = [IO.File]::OpenText($path)
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($closingQuote) {
                if ($line -cmatch $closingQuote) { $closingQuote = $null }
                continue
            }
            if ($line -cnotmatch '^\s*(?:export[ \t]+)?([\w.-]+)\s*=(.*)$') { continue }
            $name = $Matches[1]
            $raw = $Matches[2].Trim()
            if ($name -cne $key) {
                # Ignore key-like lines inside another variable's quoted value.
                if ($raw -cmatch '^["''`]') {
                    $end = '(?<!\\)(?:\\\\)*' + [regex]::Escape($raw.Substring(0, 1))
                    if ($raw.Substring(1) -cnotmatch $end) { $closingQuote = $end }
                }
                continue
            }
            if ($found) { throw 'Duplicate Dropbox App Key in the repo root .env.' }
            $found = $true
            $value = [regex]::Match($raw, '^(?:"([^"]*)"|''([^'']*)''|([^"''`#]*))\s*(?:#.*)?$')
            if (-not $value.Success) { throw 'Invalid Dropbox App Key assignment in the repo root .env.' }
            $id = ($value.Groups[1].Value + $value.Groups[2].Value + $value.Groups[3].Value).Trim()
        }
    } finally {
        $reader.Dispose()
    }
    if ($found) { return $id }
}

$id = $processId
if ($null -eq $processId) { $id = Read-LocalDropboxId (Join-Path $root '.env') }
if ([string]::IsNullOrWhiteSpace($id) -or $id -match '\p{Cc}') {
    throw 'Set the public MESHCATALOG_DROPBOX_CLIENT_ID in the process or repo root .env before building.'
}

$setup = Join-Path $targetDir "$target\release\bundle\nsis\MeshCatalog_1.0.0_x64-setup.exe"
Push-Location -LiteralPath $root
try {
    # Fix the target directory so the cleanup and post-build check follow the CLI output.
    $env:CARGO_TARGET_DIR = $targetDir
    if ($null -eq $processId) { [Environment]::SetEnvironmentVariable($key, $id, 'Process') }
    if (Test-Path -LiteralPath $setup) { Remove-Item -LiteralPath $setup -Force }
    $npm = Get-Command npm.cmd -CommandType Application | Select-Object -First 1
    Write-Host 'Building MeshCatalog NSIS x64 (build output suppressed to keep inputs out of logs).'
    # Windows PowerShell can turn native stderr into terminating errors even when redirected.
    $ErrorActionPreference = 'Continue'
    try {
        & $npm run tauri '--' build --target $target --bundles nsis '--' --locked *> $null
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = 'Stop'
    }
    if ($code -ne 0) {
        if (Test-Path -LiteralPath $setup -PathType Leaf) { Remove-Item -LiteralPath $setup -Force }
        Write-Warning "Tauri build failed (exit $code). Check the Windows build prerequisites and retry."
        exit $code
    }
    if (-not (Test-Path -LiteralPath $setup -PathType Leaf) -or (Get-Item -LiteralPath $setup).Length -eq 0) {
        throw 'Tauri did not produce the expected new MeshCatalog NSIS installer.'
    }
    Write-Output $setup
} finally {
    if ($null -eq $processId) { [Environment]::SetEnvironmentVariable($key, $null, 'Process') }
    $env:CARGO_TARGET_DIR = $previousTargetDir
    Pop-Location
}
