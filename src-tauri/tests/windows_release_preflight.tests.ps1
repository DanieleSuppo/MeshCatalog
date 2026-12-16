$ErrorActionPreference = 'Stop'
$source = Join-Path (Split-Path $PSScriptRoot) 'scripts\build-windows-release.ps1'
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('meshcatalog-us2-' + [guid]::NewGuid())
$repo = Join-Path $fixture 'repo with spaces'
$scripts = Join-Path $repo 'src-tauri\scripts'
$bundle = Join-Path $repo 'src-tauri\target\x86_64-pc-windows-msvc\release\bundle\nsis'
$setup = Join-Path $bundle 'MeshCatalog_1.0.0_x64-setup.exe'
$key = 'MESHCATALOG_DROPBOX_CLIENT_ID'
$originalId = [Environment]::GetEnvironmentVariable($key, 'Process')
$originalTarget = $env:CARGO_TARGET_DIR
$originalLocation = Get-Location
$originalPath = $env:PATH
$stubKeys = 'MESHCATALOG_TEST_EXIT', 'MESHCATALOG_TEST_WRITE'
$originalStubEnv = @{}
foreach ($name in $stubKeys) { $originalStubEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }

function Assert-Equal($actual, $expected, $message) {
    if ($actual -cne $expected) { throw $message }
}

try {
    $null = New-Item -ItemType Directory -Path $scripts, $bundle -Force
    Copy-Item -LiteralPath $source -Destination $scripts
    $driver = Join-Path $scripts 'build-windows-release.ps1'
    $dotenv = Join-Path $repo '.env'
    $env:CARGO_TARGET_DIR = Join-Path $fixture 'caller target'
    Set-Location -LiteralPath $fixture
    $env:PATH = "$fixture;$originalPath"
    $env:MESHCATALOG_TEST_EXIT = '0'
    $env:MESHCATALOG_TEST_WRITE = 'yes'
    Set-Content -LiteralPath (Join-Path $fixture 'npm.cmd') -Value @'
@echo off
set "MESHCATALOG_TEST_ARGS=%*"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -File "%~dp0npm-stub.ps1"
exit /b %errorlevel%
'@
    Set-Content -LiteralPath (Join-Path $fixture 'npm-stub.ps1') -Value @'
$ErrorActionPreference = 'Stop'
$setup = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release\bundle\nsis\MeshCatalog_1.0.0_x64-setup.exe'
@{
    Id = $env:MESHCATALOG_DROPBOX_CLIENT_ID
    Target = $env:CARGO_TARGET_DIR
    Args = $env:MESHCATALOG_TEST_ARGS
    Root = (Get-Location).Path
    Stale = Test-Path -LiteralPath $setup
    Other = $env:MESHCATALOG_SYNTHETIC_SECRET
} | ConvertTo-Json -Compress | Add-Content -LiteralPath (Join-Path $PSScriptRoot 'calls.jsonl')
if ($env:MESHCATALOG_TEST_WRITE -eq 'yes') { Set-Content -LiteralPath $setup -Value 'fresh fixture' }
[Console]::WriteLine("stub log $env:MESHCATALOG_DROPBOX_CLIENT_ID")
[Console]::Error.WriteLine("stub log $env:MESHCATALOG_DROPBOX_CLIENT_ID")
exit [int]$env:MESHCATALOG_TEST_EXIT
'@
    function Get-Calls {
        Get-Content -LiteralPath (Join-Path $fixture 'calls.jsonl') | ForEach-Object { ConvertFrom-Json $_ }
    }

    function Run-Driver([bool]$success, [int]$exitCode = 0) {
        $oldId = [Environment]::GetEnvironmentVariable($key, 'Process')
        $global:LASTEXITCODE = 0
        $failed = $false
        try { $log = (& $driver *>&1 | Out-String) } catch { $log = $_ | Out-String; $failed = $true }
        $actualCode = $global:LASTEXITCODE
        if ($log -match 'fixture-(process|local|single|bare|secret)|stub log') { throw 'Fixture input appeared in a build message.' }
        $expectedFailure = -not $success
        Assert-Equal ($failed -or $actualCode -ne 0) $expectedFailure "Unexpected driver result (exit $actualCode). $log"
        if ($exitCode) { Assert-Equal $actualCode $exitCode 'CLI exit code was not propagated.' }
        Assert-Equal ([Environment]::GetEnvironmentVariable($key, 'Process')) $oldId 'Client ID was not restored.'
        Assert-Equal $env:CARGO_TARGET_DIR (Join-Path $fixture 'caller target') 'Cargo target was not restored.'
        Assert-Equal (Get-Location).Path $fixture 'Caller directory was not restored.'
    }

    Set-Content -LiteralPath $dotenv -Value @'
# Fixture only
New-Item -ItemType File -Path executed-marker
MESHCATALOG_SYNTHETIC_SECRET="not for the build
MESHCATALOG_DROPBOX_CLIENT_ID=fixture-secret
still not for the build"
export MESHCATALOG_DROPBOX_CLIENT_ID = "fixture-local#literal" # trailing comment
'@
    Set-Content -LiteralPath (Join-Path $fixture '.env') -Value "$key=wrong-directory"
    $env:MESHCATALOG_DROPBOX_CLIENT_ID = 'fixture-process'
    Set-Content -LiteralPath $setup -Value 'stale fixture'
    Run-Driver $true
    $calls = @(Get-Calls)
    Assert-Equal $calls[0].Id 'fixture-process' 'Process value did not win.'
    Assert-Equal $calls[0].Args 'run tauri -- build --target x86_64-pc-windows-msvc --bundles nsis -- --locked' 'Unexpected CLI arguments.'
    Assert-Equal $calls[0].Target (Join-Path $repo 'src-tauri\target') 'Unexpected target directory.'
    Assert-Equal $calls[0].Root $repo 'CLI was not run from the repo root.'
    Assert-Equal $calls[0].Stale $false 'Old installer survived preflight.'

    Remove-Item -LiteralPath "Env:$key"
    Run-Driver $true
    $calls = @(Get-Calls)
    Assert-Equal $calls[1].Id 'fixture-local#literal' 'Root fallback did not parse quoted value and comment.'
    Assert-Equal $calls[1].Other $null 'Unrelated dotenv key was loaded.'
    Assert-Equal (Test-Path -LiteralPath (Join-Path $repo 'executed-marker')) $false 'Dotenv code ran in the repo.'
    Assert-Equal (Test-Path -LiteralPath (Join-Path $fixture 'executed-marker')) $false 'Dotenv code ran in the caller.'

    Set-Content -LiteralPath $dotenv -Value "$key='fixture-single' # comment"
    Run-Driver $true
    Assert-Equal (@(Get-Calls)[-1].Id) 'fixture-single' 'Single quotes did not parse.'
    Set-Content -LiteralPath $dotenv -Value "$key=fixture-bare # comment"
    Run-Driver $true
    Assert-Equal (@(Get-Calls)[-1].Id) 'fixture-bare' 'Bare value did not parse.'
    $count = @(Get-Calls).Count
    $env:MESHCATALOG_DROPBOX_CLIENT_ID = '   '
    Run-Driver $false
    Remove-Item -LiteralPath "Env:$key"
    Remove-Item -LiteralPath $dotenv
    Run-Driver $false
    foreach ($value in @("'  '", ' # blank', '"fixture-local', "'fixture-local' unexpected")) {
        Set-Content -LiteralPath $dotenv -Value "$key=$value"
        Run-Driver $false
    }
    Set-Content -LiteralPath $dotenv -Value @("$key=fixture-bare", "$key=fixture-single")
    Run-Driver $false
    Assert-Equal @(Get-Calls).Count $count 'Invalid input reached the build CLI.'

    Set-Content -LiteralPath $dotenv -Value "$key=fixture-local"
    $env:MESHCATALOG_TEST_EXIT = '42'
    $env:MESHCATALOG_TEST_WRITE = 'no'
    Run-Driver $false 42
    Assert-Equal (Test-Path -LiteralPath $setup) $false 'Stale installer remained after CLI failure.'
    $env:MESHCATALOG_TEST_EXIT = '0'
    Set-Content -LiteralPath $setup -Value 'stale fixture'
    Run-Driver $false
    Assert-Equal (Test-Path -LiteralPath $setup) $false 'Stale installer passed as new output.'
    'US2 preflight fixture checks passed.'
} finally {
    Set-Location -LiteralPath $originalLocation.Path
    [Environment]::SetEnvironmentVariable($key, $originalId, 'Process')
    $env:CARGO_TARGET_DIR = $originalTarget
    $env:PATH = $originalPath
    foreach ($name in $stubKeys) { [Environment]::SetEnvironmentVariable($name, $originalStubEnv[$name], 'Process') }
    Remove-Item -LiteralPath $fixture -Recurse -Force -ErrorAction SilentlyContinue
}
