<#
.SYNOPSIS
  Installs the NSIS installer silently, runs the installed app's smoke test, checks what the
  installer put on disk and in the registry, then uninstalls silently and checks the cleanup.

.DESCRIPTION
  The package checks for Windows, used by .github/workflows/release.yml on the installer it ships and
  by the `windows-installer` job of .github/workflows/ci.yml (input `package`). Checks, in order:

    1. silent install (/S) into %LOCALAPPDATA%\Cutframe (installMode currentUser, no admin)
    2. `<app>.exe --smoke-test` (src-tauri/src/smoke_test.rs): exit code 0 with the reason of any
       other code, and a "smoke test passed" line with mode=Native, backend=Dx12, presented>=30
    3. the installed FFmpeg DLLs are the pinned LGPL build (scripts/check-ffmpeg-license.ps1)
    4. licenses\ffmpeg\LICENSE.txt (the LGPL text) and NOTICE.txt are installed
    5. bundled fonts and effect packages are installed (ADR-0009 §4, ADR-0008)
    6. the installer manifest requests asInvoker, and the .cutframe association is per-user (HKCU,
       nothing in HKLM; docs/design/platform-integration.md §5)
    7. silent uninstall: ProgID removed, .cutframe no longer associated, app exe deleted

  A failed check does not stop the others (except a failed install, which leaves nothing to check):
  every failure is reported as a `::error title=...::` annotation (plain text outside GitHub
  Actions), and the script exits 1 if any check failed. It changes the machine (installs and
  uninstalls the app for the current user, writes HKCU), so it is meant for throwaway CI runners;
  the runner has no GPU, so the smoke test renders on WARP through the normal adapter selection
  (WGPU_FORCE_FALLBACK_ADAPTER is deliberately not set). Compatible with Windows PowerShell 5.1 and
  PowerShell 7.

.PARAMETER Installer
  Path to the NSIS installer (`*-setup.exe`). Wildcards are allowed; they must match exactly one file.

.PARAMETER InstallDir
  Where the currentUser installer puts the app. Default: %LOCALAPPDATA%\Cutframe.

.EXAMPLE
  ./scripts/check-windows-installer.ps1 -Installer 'target/release/bundle/nsis/*-setup.exe'
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)] [string] $Installer,
  [string] $InstallDir = (Join-Path $env:LOCALAPPDATA 'Cutframe')
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$script:failures = New-Object System.Collections.Generic.List[string]

function Write-Failure([string] $title, [string] $message) {
  $script:failures.Add("${title}: $message")
  if ($env:GITHUB_ACTIONS -eq 'true') { Write-Host "::error title=$title::$message" }
  else { Write-Host "ERROR [$title] $message" -ForegroundColor Red }
}

# Runs one check. The block throws (or calls `Fail`) on failure; the failure is annotated as
# "<title> failed" and the remaining checks still run. Returns $true if the check passed.
function Invoke-Check([string] $title, [scriptblock] $block) {
  Write-Host ''
  Write-Host "===== $title ====="
  try {
    $null = & $block
    return $true
  } catch {
    Write-Failure "$title failed" $_.Exception.Message
    return $false
  }
}

function Fail([string] $message) { throw $message }

function Get-InstalledExe {
  if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) { return $null }
  Get-ChildItem -LiteralPath $InstallDir -Filter *.exe |
    Where-Object { $_.Name -notlike 'uninstall*' } | Select-Object -First 1
}

# Like a user's machine: the installed exe must load the FFmpeg DLLs that the installer put next to
# it, not the provisioned .ffmpeg\bin that the build steps put on PATH (fetch-ffmpeg.ps1).
$env:Path = ($env:Path -split ';' | Where-Object { $_ -and $_ -notlike '*\.ffmpeg\bin' -and $_ -notlike '*\.ffmpeg\bin\' }) -join ';'

$matched = @(Get-ChildItem -Path $Installer -File -ErrorAction SilentlyContinue)
if ($matched.Count -ne 1) {
  Write-Failure 'Installer not found' "expected exactly one installer for '$Installer', found $($matched.Count)"
  exit 1
}
$setup = $matched[0]
Write-Host "Installer: $($setup.FullName) ($([math]::Round($setup.Length / 1MB, 1)) MB)"
Write-Host "Install directory: $InstallDir"

# ---- 1. Silent install -------------------------------------------------------------------------
$installed = Invoke-Check 'Silent install' {
  $p = Start-Process -FilePath $setup.FullName -ArgumentList '/S' -Wait -PassThru
  if ($p.ExitCode -ne 0) { Fail "installer exited with $($p.ExitCode)" }
  if (-not (Get-InstalledExe)) { Fail "app not found in $InstallDir after the silent install" }
  Write-Host "Installed: $((Get-InstalledExe).FullName)"
}
if (-not $installed) {
  Write-Host 'The install failed; nothing else can be checked.' -ForegroundColor Red
  exit 1
}
$exe = Get-InstalledExe

# ---- 2. Smoke test -----------------------------------------------------------------------------
# `--smoke-test` renders one offscreen frame, then presents 30 frames into the native preview child
# window (ADR-0005 §7). The app's own watchdog exits with code 5 after 90 s; the calling workflow
# step has a timeout-minutes backstop.
$null = Invoke-Check 'Smoke test' {
  # Exit codes of src-tauri/src/smoke_test.rs (keep in sync with `Outcome`).
  $reasons = @{
    1 = 'no offscreen frame rendered'
    2 = 'no GPU adapter, the preview is unavailable'
    3 = 'no adapter can present to the native preview window'
    4 = 'fewer than 30 frames presented to the preview window within 20 s'
    5 = 'watchdog: the smoke test did not finish within 90 s (hang)'
    6 = 'linked FFmpeg failed the LGPL licence check'
  }

  # The release exe is a GUI-subsystem app: Start-Process -Wait loses its log, piping keeps stdout
  # (tracing) and $LASTEXITCODE. stderr is merged so panics end up in the log; it must not fail the
  # check by itself (WebView2 may print "Failed to unregister class ..."), and a non-zero exit code
  # must not throw before the log is printed.
  $env:NO_COLOR = '1' # plain tracing output, no ANSI escapes
  $ErrorActionPreference = 'Continue'
  $PSNativeCommandUseErrorActionPreference = $false
  $log = & $exe.FullName --smoke-test 2>&1 | ForEach-Object { "$_" } | Out-String
  $code = $LASTEXITCODE
  $ErrorActionPreference = 'Stop'
  $log = $log -replace "$([char]27)\[[0-9;]*m", ''

  Write-Host "----- smoke test log ($($exe.FullName)) -----"
  Write-Host $log.TrimEnd()
  Write-Host "----- exit code $code -----"

  if ($code -ne 0) {
    $reason = $reasons[$code]
    if (-not $reason) { $reason = 'unexpected exit code (crash or panic?)' }
    Fail ('exit code {0} (0x{0:X8}): {1}' -f $code, $reason)
  }
  # Exit 0 alone is not enough: a silent fallback to the offscreen `frames` mode must not pass.
  $line = $log -split "`r?`n" | Where-Object { $_ -match 'smoke test passed' } | Select-Object -Last 1
  if (-not $line) { Fail 'exit code 0 but no "smoke test passed" line in the log' }
  if ($line -notmatch '\bmode=Native\b') { Fail "preview is not in Native mode: $line" }
  if ($line -notmatch '\bbackend=Dx12\b') { Fail "preview is not on D3D12 (ADR-0001): $line" }
  if ($line -notmatch '\bpresented=(\d+)\b' -or [int]$Matches[1] -lt 30) {
    Fail "fewer than 30 frames presented: $line"
  }
  Write-Host "Smoke test passed: $line"
}

# ---- 3. FFmpeg DLL licence ---------------------------------------------------------------------
# Licence gate on what users actually get: the DLLs the installer put next to the .exe.
$null = Invoke-Check 'Installed FFmpeg DLL licence' {
  & (Join-Path $PSScriptRoot 'check-ffmpeg-license.ps1') -Path $InstallDir
  if ($LASTEXITCODE -ne 0) { Fail "the installed FFmpeg DLLs in $InstallDir are not the pinned LGPL build (see the errors above)" }
}

# ---- 4. FFmpeg licence and notice --------------------------------------------------------------
$null = Invoke-Check 'Installed FFmpeg licence files' {
  $missing = @()
  foreach ($f in 'licenses\ffmpeg\LICENSE.txt', 'licenses\ffmpeg\NOTICE.txt') {
    $p = Join-Path $InstallDir $f
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { $missing += $p }
  }
  if ($missing) { Fail "missing $($missing -join ', ')" }
  if (-not (Select-String -LiteralPath (Join-Path $InstallDir 'licenses\ffmpeg\LICENSE.txt') -Pattern 'GNU LESSER GENERAL PUBLIC LICENSE' -Quiet)) {
    Fail 'licenses\ffmpeg\LICENSE.txt is not the LGPL text'
  }
  Write-Host 'FFmpeg LICENSE.txt (LGPL) and NOTICE.txt are installed'
}

# ---- 5. Fonts and effect packages --------------------------------------------------------------
# Bundled fonts (ADR-0009 §4): the shell reads resource_dir()/fonts, and Noto Sans is the default
# family of new titles, so a missing file means titles render with no font.
$null = Invoke-Check 'Installed fonts and effects' {
  $missing = @()
  foreach ($f in 'fonts\NotoSans\NotoSans-Regular.ttf', 'fonts\NotoSans\OFL.txt',
      'effects\warm-film\effect.json', 'effects\warm-film\shader.wgsl',
      'effects\gaussian-blur\effect.json', 'effects\gaussian-blur\shader.wgsl') {
    $p = Join-Path $InstallDir $f
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { $missing += $p }
  }
  if ($missing) { Fail "missing $($missing -join ', ')" }
  Write-Host 'Fonts and effect packages are installed'
}

# ---- 6. Per-user file association, no elevation ------------------------------------------------
# Tauri's NSIS template writes the association with `SHELL_CONTEXT` (= SHCTX), which
# `SetShellVarContext current` (installMode currentUser) maps to HKCU. The runner is an admin
# account, so a silent install cannot prove "no UAC"; instead the installer's manifest must request
# `asInvoker` (RequestExecutionLevel user), and nothing may land in HKLM.
$null = Invoke-Check 'File association' {
  $text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($setup.FullName))
  if ($text -notmatch 'requestedExecutionLevel\s+level="(\w+)"') { Fail 'no requestedExecutionLevel in the installer manifest' }
  if ($Matches[1] -ne 'asInvoker') { Fail "installer requests elevation: level=$($Matches[1])" }

  $ext = 'HKCU:\Software\Classes\.cutframe'
  $progId = 'HKCU:\Software\Classes\Cutframe.Project'
  if (-not (Test-Path $ext)) { Fail "$ext is missing" }
  $extDefault = (Get-Item $ext).GetValue('')
  if ($extDefault -ne 'Cutframe.Project') { Fail "$ext default is '$extDefault', expected 'Cutframe.Project'" }
  if (-not (Test-Path "$progId\shell\open\command")) { Fail "$progId\shell\open\command is missing" }
  $command = (Get-Item "$progId\shell\open\command").GetValue('')
  $expected = '"{0}" "%1"' -f $exe.FullName
  if ($command -ne $expected) { Fail "open command is '$command', expected '$expected'" }
  foreach ($key in 'HKLM:\Software\Classes\.cutframe', 'HKLM:\Software\Classes\Cutframe.Project') {
    if (Test-Path $key) { Fail "$key exists: the association must be per-user" }
  }
  Write-Host "Association OK: .cutframe -> Cutframe.Project -> $command (installer level=asInvoker)"
}

# ---- 7. Silent uninstall -----------------------------------------------------------------------
# APP_UNASSOCIATE deletes the ProgID key and restores `.cutframe`'s previous default value (empty on
# a fresh runner); it leaves the `.cutframe` key with a `Cutframe.Project_backup` value behind.
# `_?=` runs the uninstaller in place, so -Wait really waits for it (it does not delete itself).
$null = Invoke-Check 'Uninstall' {
  $uninstaller = Join-Path $InstallDir 'uninstall.exe'
  if (-not (Test-Path -LiteralPath $uninstaller)) { Fail "$uninstaller is missing" }
  $p = Start-Process -FilePath $uninstaller -ArgumentList '/S', "_?=$InstallDir" -Wait -PassThru
  if ($p.ExitCode -ne 0) { Fail "uninstaller exited with $($p.ExitCode)" }
  $progId = 'HKCU:\Software\Classes\Cutframe.Project'
  if (Test-Path $progId) { Fail "$progId still exists after uninstall" }
  $ext = 'HKCU:\Software\Classes\.cutframe'
  if (Test-Path $ext) {
    $extDefault = (Get-Item $ext).GetValue('')
    if ($extDefault -eq 'Cutframe.Project') { Fail "$ext still points at Cutframe.Project" }
  }
  $left = @()
  if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    $left = @(Get-ChildItem -LiteralPath $InstallDir -Filter *.exe | Where-Object { $_.Name -notlike 'uninstall*' })
  }
  if ($left) { Fail "app exe still present after uninstall: $(($left | ForEach-Object FullName) -join ', ')" }
  Write-Host 'Uninstall OK: ProgID removed, .cutframe no longer associated, app exe deleted'
}

Write-Host ''
if ($script:failures.Count -gt 0) {
  Write-Host "Windows installer checks FAILED ($($script:failures.Count)):" -ForegroundColor Red
  foreach ($f in $script:failures) { Write-Host "  - $f" -ForegroundColor Red }
  exit 1
}
Write-Host 'Windows installer checks passed: install, smoke test, FFmpeg licence, resources, per-user association, uninstall.'
exit 0
