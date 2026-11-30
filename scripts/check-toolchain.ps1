<#
.SYNOPSIS
  Checks that the CMake the Rust build will use can build whisper.cpp (crate `speech`, ADR-0010),
  and prints the exact fix when it cannot.

.DESCRIPTION
  whisper-rs-sys builds whisper.cpp with CMake through the `cmake` crate on every build of the
  workspace (src-tauri depends on `speech`). This script repeats the `cmake` crate's own choices
  (cmake 0.1.58) instead of guessing:

    CMake executable  1. $env:CMAKE (or CMAKE_x86_64-pc-windows-msvc / CMAKE_x86_64_pc_windows_msvc /
                         HOST_CMAKE)
                      2. else the first cmake.exe on PATH
                      3. else the CMake bundled with the Visual Studio IDE that has devenv.exe
                         (Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe)
    Generator         $env:CMAKE_GENERATOR, else "Visual Studio <N> <year>" of the newest installed
                      Visual Studio ($env:VisualStudioVersion inside a developer prompt)

  The build fails when that CMake does not know that generator, e.g. CMake 3.31 (VS 2022 Build
  Tools) with Visual Studio 18 / 2026 installed: the "Visual Studio 18 2026" generator needs
  CMake 4.2 or newer. The check runs `cmake --help` and looks for the generator by name, so no
  version table has to be kept up to date.

  Nothing is installed and no environment variable is changed; the fix is printed for the user to
  run. Read-only, no admin rights. Compatible with Windows PowerShell 5.1 and PowerShell 7.
  scripts/fetch-ffmpeg.ps1 (pnpm setup:ffmpeg) runs it with -WarnOnly; CI runs it as a step.

.PARAMETER WarnOnly
  Print problems as warnings and exit 0 (used by pnpm setup:ffmpeg).

.EXAMPLE
  pnpm check:toolchain
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-toolchain.ps1
#>
[CmdletBinding()]
param(
  [switch] $WarnOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$problems = New-Object System.Collections.Generic.List[string]
$generators = @{ '14' = 'Visual Studio 14 2015'; '15' = 'Visual Studio 15 2017'; '16' = 'Visual Studio 16 2019'; '17' = 'Visual Studio 17 2022'; '18' = 'Visual Studio 18 2026' }
$bundledCMake = 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'

# --- Visual Studio instances (vswhere ships with the VS Installer at a fixed path) ---------------
$instances = @()
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (Test-Path -LiteralPath $vswhere -PathType Leaf) {
  $json = & $vswhere -all -prerelease -products '*' -format json -utf8
  if ($LASTEXITCODE -eq 0 -and $json) {
    # Windows PowerShell 5.1 sends a parsed JSON array down the pipeline as one object: unroll it.
    $parsed = ($json -join "`n") | ConvertFrom-Json
    $instances = @(@($parsed) | ForEach-Object {
        [pscustomobject]@{
          Name    = $_.displayName
          Path    = $_.installationPath
          Major   = ([version] $_.installationVersion).Major
          Devenv  = Test-Path -LiteralPath (Join-Path $_.installationPath 'Common7\IDE\devenv.exe') -PathType Leaf
          CMake   = $(if (Test-Path -LiteralPath (Join-Path $_.installationPath $bundledCMake) -PathType Leaf) { Join-Path $_.installationPath $bundledCMake } else { $null })
        }
      } | Sort-Object Major -Descending)
  }
}
if ($instances.Count -eq 0) {
  $problems.Add('No Visual Studio / Build Tools installation found (MSVC is needed for every Rust build). Install the "Desktop development with C++" workload: winget install -e --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"')
}

# --- generator the cmake crate will pass with -G --------------------------------------------------
$generator = $null
$generatorSource = $null
if ($env:CMAKE_GENERATOR) {
  $generator = $env:CMAKE_GENERATOR; $generatorSource = 'CMAKE_GENERATOR'
} elseif ($env:VisualStudioVersion) {
  $generator = $generators[($env:VisualStudioVersion -split '\.')[0]]; $generatorSource = "VisualStudioVersion=$env:VisualStudioVersion"
} elseif ($instances.Count -gt 0) {
  $generator = $generators[[string] $instances[0].Major]; $generatorSource = "newest Visual Studio: $($instances[0].Name)"
}

# --- CMake executable the cmake crate will run ----------------------------------------------------
function Get-CMakeOnPath {
  foreach ($dir in ($env:Path -split ';')) {
    if (-not $dir) { continue }
    $candidate = Join-Path ([Environment]::ExpandEnvironmentVariables($dir.Trim('"'))) 'cmake.exe'
    if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
  }
  return $null
}

$cmake = $null
$cmakeSource = $null
foreach ($name in @('CMAKE_x86_64-pc-windows-msvc', 'CMAKE_x86_64_pc_windows_msvc', 'HOST_CMAKE', 'CMAKE')) {
  $value = [Environment]::GetEnvironmentVariable($name)
  if ($value) { $cmake = $value; $cmakeSource = $name; break }
}
if (-not $cmake) {
  $cmake = Get-CMakeOnPath
  if ($cmake) { $cmakeSource = 'PATH' }
}
if (-not $cmake) {
  $ide = $instances | Where-Object { $_.Devenv -and $_.CMake } | Select-Object -First 1
  if ($ide) { $cmake = $ide.CMake; $cmakeSource = "bundled with $($ide.Name)" }
}

function Test-Generator([string] $exe, [string] $gen) {
  if (-not $gen) { return $true }
  $help = & $exe --help 2>$null
  # Generator lines look like "* Visual Studio 18 2026        = Generates ...".
  return [bool] ($help | Where-Object { $_ -match "^\*?\s+$([regex]::Escape($gen))\s*(\[arch\])?\s*=" })
}

$cmakeVersion = $null
if (-not $cmake) {
  $problems.Add('CMake not found (not in CMAKE, not on PATH, no Visual Studio IDE with a bundled CMake). whisper.cpp (crate speech) is built with CMake.')
} elseif (-not (Test-Path -LiteralPath $cmake -PathType Leaf)) {
  $problems.Add("$cmakeSource points to '$cmake', which does not exist.")
} else {
  $cmakeVersion = (& $cmake --version 2>$null | Select-Object -First 1)
  if (-not (Test-Generator $cmake $generator)) {
    $problems.Add("$cmakeVersion ($cmake, from $cmakeSource) does not know the generator '$generator' ($generatorSource) that the cmake crate will use.")
  }
}

# --- report ---------------------------------------------------------------------------------------
Write-Host 'Toolchain for whisper.cpp (crate speech):'
Write-Host ("  Visual Studio  {0}" -f $(if ($instances.Count) { ($instances | ForEach-Object { "$($_.Name) ($($_.Major))" }) -join ', ' } else { 'none found' }))
Write-Host ("  Generator      {0}" -f $(if ($generator) { "$generator  [$generatorSource]" } else { 'unknown' }))
Write-Host ("  CMake          {0}" -f $(if ($cmake) { "$cmake  [$cmakeSource]" } else { 'not found' }))
if ($cmakeVersion) { Write-Host "                 $cmakeVersion" }

if ($problems.Count -eq 0) {
  Write-Host 'CMake OK.'
  exit 0
}

# A bundled CMake that does know the generator is the zero-install fix.
$working = $instances | Where-Object { $_.CMake -and (Test-Generator $_.CMake $generator) } | Select-Object -First 1
$fix = @(
  'Fix (any one of these, then open a new terminal):',
  '  - Install a current CMake (4.2 or newer knows the Visual Studio 18 2026 generator):',
  '      winget install -e --id Kitware.CMake'
)
if ($working) {
  $fix += "  - Or point the build at the CMake bundled with $($working.Name), for your user only:"
  $fix += "      [Environment]::SetEnvironmentVariable('CMAKE', '$($working.CMake)', 'User')"
}
if ($cmakeSource -eq 'PATH') {
  $fix += "  - A cmake.exe on PATH always wins over Visual Studio's own CMake: remove '$(Split-Path -Parent $cmake)' from PATH if it is an old copy."
}

foreach ($p in $problems) {
  if ($WarnOnly) { Write-Warning $p } else { Write-Host "ERROR: $p" -ForegroundColor Red }
}
$fix | ForEach-Object { Write-Host $_ }
if ($WarnOnly) { exit 0 }
exit 1
