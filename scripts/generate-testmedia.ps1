#Requires -Version 5.1
<#
.SYNOPSIS
  Generates a realistic-size, licence-clean test media folder for Cutframe.

.DESCRIPTION
  The files in crates/engine/tests/fixtures/media/ are tiny and prove that formats parse.
  This script makes the *other* kind of material: several-hundred-MB, phone-like clips with
  real durations, resolutions, frame rates and HDR tags, so import, thumbnails, waveforms,
  scrubbing, autosave and export can be exercised on something a person would actually edit.

  Everything comes from FFmpeg's built-in test sources and encoders, so the output is
  licence-clean. It is deliberately NOT real camera footage: real phone files still find
  metadata and container quirks that synthetic material cannot. See the README.md written into
  the output folder.

  Requires the pinned LGPL FFmpeg build from scripts/ffmpeg.json (`.ffmpeg/bin`) and Python 3
  (only for fixture_tools.py, which adds EXIF/HEVC/HEIF boxes FFmpeg cannot write).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\generate-testmedia.ps1
  powershell -ExecutionPolicy Bypass -File scripts\generate-testmedia.ps1 -OutDir D:\cutframe-testmedia -Force
#>
param(
    # Defaults to $env:CUTFRAME_TEST_MEDIA, then D:\cutframe-testmedia. Never inside the repo.
    [string]$OutDir = "",
    # Repository root; defaults to the parent of this script's folder.
    [string]$RepoRoot = "",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
if (-not $RepoRoot) { $RepoRoot = Split-Path $PSScriptRoot -Parent }
if (-not (Test-Path (Join-Path $RepoRoot "scripts\ffmpeg.json"))) {
    throw "not a Cutframe checkout: $RepoRoot (pass -RepoRoot)"
}
if (-not $OutDir) {
    $OutDir = if ($env:CUTFRAME_TEST_MEDIA) { $env:CUTFRAME_TEST_MEDIA } else { "D:\cutframe-testmedia" }
}
# The media is intentionally out of the repository (size, GitHub's 100 MB file limit); refuse a
# folder inside it so nobody stages hundreds of megabytes by accident.
$repoFull = [System.IO.Path]::GetFullPath($RepoRoot).TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
$outFull = [System.IO.Path]::GetFullPath($OutDir).TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
if ($outFull.StartsWith($repoFull, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "test media must live outside the repository: $OutDir"
}
$ffmpeg = Join-Path $RepoRoot ".ffmpeg\bin\ffmpeg.exe"
$ffprobe = Join-Path $RepoRoot ".ffmpeg\bin\ffprobe.exe"
$tools = Join-Path $RepoRoot "crates\engine\tests\fixtures\media\fixture_tools.py"

foreach ($p in @($ffmpeg, $ffprobe, $tools)) {
    if (-not (Test-Path $p)) { throw "missing $p - run 'pnpm setup:ffmpeg' first" }
}
$py = Get-Command python -ErrorAction SilentlyContinue
if (-not $py) { throw "python 3 is not on PATH" }
$python = $py.Source

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$tmp = Join-Path $OutDir ".tmp"
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

# Run FFmpeg quietly; fail loudly. The `@args` splat keeps paths with spaces/Polish letters intact.
function ff([string[]]$argsList) {
    & $ffmpeg -hide_banner -loglevel error -y @argsList
    if ($LASTEXITCODE -ne 0) { throw "ffmpeg failed ($LASTEXITCODE): $($argsList -join ' ')" }
}
function probe([string]$file, [string[]]$sections) {
    & $ffprobe -v error @($sections | ForEach-Object { @("-show_entries", $_) }) -of "default=noprint_wrappers=1" $file
}
function want([string]$file) {
    $target = Join-Path $OutDir $file
    if ($Force -and (Test-Path $target)) { Remove-Item $target -Force }
    return -not (Test-Path $target)
}

# Video sources: a detailed moving test pattern (useful for "is this the right frame" checks).
function src([int]$w, [int]$h, [int]$rate, [int]$seconds) {
    return "testsrc2=size=${w}x${h}:rate=${rate}:duration=${seconds}"
}
function audio([int]$rate, [int]$seconds, [int]$freq = 440) {
    return "sine=frequency=${freq}:sample_rate=${rate}:duration=${seconds}"
}

$made = New-Object System.Collections.Generic.List[string]

# ---------------------------------------------------------------------------------------------
# 1. iPhone-like: 4K30 10-bit HEVC, BT.2020/HLG, Dolby Vision 8.4 (like an iPhone HLG recording).
if (want "phone-iphone-4k-hevc-hlg-dv84-30s.mov") {
    Write-Host "  phone-iphone-4k-hevc-hlg-dv84-30s.mov (4K30 HLG/DV, 30 s)"
    $base = Join-Path $tmp "hlg.mov"
    ff @(
        "-f", "lavfi", "-i", (src 3840 2160 30 30),
        "-f", "lavfi", "-i", (audio 48000 30 440),
        "-vf", "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc:range=tv",
        "-c:v", "hevc_nvenc", "-preset", "p5", "-tune", "hq", "-profile:v", "main10",
        "-pix_fmt", "p010le", "-b:v", "20M", "-maxrate", "24M", "-bufsize", "40M", "-tag:v", "hvc1",
        "-c:a", "aac", "-b:a", "192k", "-ac", "2",
        $base
    )
    # moov must follow mdat for fixture_tools.insert_into_sample_entry; no +faststart here.
    & $python $tools dolby-vision $base (Join-Path $OutDir "phone-iphone-4k-hevc-hlg-dv84-30s.mov") hvc1 8 4 4
    if ($LASTEXITCODE -ne 0) { throw "fixture_tools dolby-vision failed" }
    $made.Add("phone-iphone-4k-hevc-hlg-dv84-30s.mov")
}

# 2. Android-like: 4K60 8-bit HEVC SDR - decode and playback load.
if (want "phone-android-4k60-hevc-30s.mp4") {
    Write-Host "  phone-android-4k60-hevc-30s.mp4 (4K60, 30 s)"
    ff @(
        "-f", "lavfi", "-i", (src 3840 2160 60 30),
        "-f", "lavfi", "-i", (audio 48000 30 330),
        "-c:v", "hevc_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p", "-profile:v", "main",
        "-b:v", "28M", "-maxrate", "32M", "-bufsize", "56M", "-tag:v", "hvc1",
        "-c:a", "aac", "-b:a", "192k", "-ac", "2",
        (Join-Path $OutDir "phone-android-4k60-hevc-30s.mp4")
    )
    $made.Add("phone-android-4k60-hevc-30s.mp4")
}

# 3. Android-like HDR10: 4K30 10-bit HEVC, BT.2020/PQ, with mdcv/clli boxes (1000 nits).
if (want "phone-android-4k-hevc-hdr10-pq-20s.mp4") {
    Write-Host "  phone-android-4k-hevc-hdr10-pq-20s.mp4 (4K30 HDR10, 20 s)"
    $base = Join-Path $tmp "pq.mp4"
    ff @(
        "-f", "lavfi", "-i", (src 3840 2160 30 20),
        "-f", "lavfi", "-i", (audio 48000 20 550),
        "-vf", "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv",
        "-c:v", "hevc_nvenc", "-preset", "p5", "-tune", "hq", "-profile:v", "main10",
        "-pix_fmt", "p010le", "-b:v", "18M", "-tag:v", "hvc1",
        "-c:a", "aac", "-b:a", "192k", "-ac", "2",
        $base
    )
    & $python $tools hdr10-boxes $base (Join-Path $OutDir "phone-android-4k-hevc-hdr10-pq-20s.mp4") hvc1 1000 400 120
    if ($LASTEXITCODE -ne 0) { throw "fixture_tools hdr10-boxes failed" }
    $made.Add("phone-android-4k-hevc-hdr10-pq-20s.mp4")
}

# 4. Portrait 9:16 stored as landscape with a display matrix, like most phones do.
if (want "phone-portrait-rotation-30s.mp4") {
    Write-Host "  phone-portrait-rotation-30s.mp4 (1080x1920 display via rotation, 30 s)"
    $land = Join-Path $tmp "landscape.mp4"
    ff @(
        "-f", "lavfi", "-i", (src 1920 1080 30 30),
        "-f", "lavfi", "-i", (audio 48000 30 660),
        "-c:v", "hevc_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p", "-profile:v", "main",
        "-b:v", "12M", "-tag:v", "hvc1", "-c:a", "aac", "-b:a", "128k", "-ac", "2",
        $land
    )
    ff @(
        "-display_rotation:v:0", "-90", "-i", $land,
        "-c", "copy", (Join-Path $OutDir "phone-portrait-rotation-30s.mp4")
    )
    $made.Add("phone-portrait-rotation-30s.mp4")
}

# 5. Slow motion: 1080p120 (playback at 30 fps is 4x slow motion).
if (want "phone-slowmo-1080p120-10s.mp4") {
    Write-Host "  phone-slowmo-1080p120-10s.mp4 (1080p120, 10 s)"
    ff @(
        "-f", "lavfi", "-i", (src 1920 1080 120 10),
        "-f", "lavfi", "-i", (audio 48000 10 770),
        "-c:v", "hevc_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p", "-profile:v", "main",
        "-b:v", "20M", "-g", "240", "-tag:v", "hvc1", "-c:a", "aac", "-b:a", "128k", "-ac", "2",
        (Join-Path $OutDir "phone-slowmo-1080p120-10s.mp4")
    )
    $made.Add("phone-slowmo-1080p120-10s.mp4")
}

# 6. The ordinary SDR case: 1080p30 H.264 + AAC (older phone or screen recording).
if (want "phone-1080p-h264-sdr-30s.mp4") {
    Write-Host "  phone-1080p-h264-sdr-30s.mp4 (1080p30 H.264, 30 s)"
    ff @(
        "-f", "lavfi", "-i", (src 1920 1080 30 30),
        "-f", "lavfi", "-i", (audio 48000 30 880),
        "-c:v", "h264_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p",
        "-b:v", "8M", "-c:a", "aac", "-b:a", "128k", "-ac", "2",
        "-movflags", "+faststart",
        (Join-Path $OutDir "phone-1080p-h264-sdr-30s.mp4")
    )
    $made.Add("phone-1080p-h264-sdr-30s.mp4")
}

# 7. Long clip for scrubbing, thumbnails, waveforms and autosave timing.
if (want "long-1080p-h264-5min.mp4") {
    Write-Host "  long-1080p-h264-5min.mp4 (1080p30 H.264, 5 min)"
    ff @(
        "-f", "lavfi", "-i", (src 1920 1080 30 300),
        "-f", "lavfi", "-i", (audio 48000 300 220),
        "-c:v", "h264_nvenc", "-preset", "p5", "-pix_fmt", "yuv420p",
        "-b:v", "4M", "-c:a", "aac", "-b:a", "128k", "-ac", "2",
        (Join-Path $OutDir "long-1080p-h264-5min.mp4")
    )
    $made.Add("long-1080p-h264-5min.mp4")
}

# 8. Photos: HEIC tile grid (iPhone-style), EXIF rotation, PNG with transparency.
$heic = "photo-iphone-4032x3024.heic"
if (want $heic) {
    Write-Host "  $heic (8x6 grid of 504x504 HEVC tiles)"
    $tileDir = Join-Path $tmp "heic-tiles"
    New-Item -ItemType Directory -Force -Path $tileDir | Out-Null
    $tiles = @()
    for ($y = 0; $y -lt 6; $y++) {
        for ($x = 0; $x -lt 8; $x++) {
            $tile = Join-Path $tileDir ("tile-{0}-{1}.hevc" -f $x, $y)
            $hue = [int](($y * 8 + $x) * 360 / 48)
            ff @(
                "-f", "lavfi", "-i", "testsrc2=size=504x504:rate=1",
                "-vf", "hue=h=$hue",
                "-frames:v", "1", "-c:v", "libkvazaar", "-kvazaar-params", "preset=ultrafast",
                "-pix_fmt", "yuv420p", "-f", "hevc", $tile
            )
            $tiles += $tile
        }
    }
    & $python $tools heif-grid (Join-Path $OutDir $heic) 504 504 8 6 0 @tiles
    if ($LASTEXITCODE -ne 0) { throw "fixture_tools heif-grid failed" }
    $made.Add($heic)
}

if (want "photo-exif-rotation-6.jpg") {
    Write-Host "  photo-exif-rotation-6.jpg (4032x3024, EXIF orientation 6)"
    $plain = Join-Path $tmp "plain.jpg"
    ff @(
        "-f", "lavfi", "-i", "testsrc2=size=4032x3024:rate=1",
        "-frames:v", "1", "-c:v", "mjpeg", "-q:v", "3", "-pix_fmt", "yuvj420p", $plain
    )
    & $python $tools exif-orientation $plain (Join-Path $OutDir "photo-exif-rotation-6.jpg") 6
    if ($LASTEXITCODE -ne 0) { throw "fixture_tools exif-orientation failed" }
    $made.Add("photo-exif-rotation-6.jpg")
}

if (want "photo-alpha-1920x1080.png") {
    Write-Host "  photo-alpha-1920x1080.png (RGBA, horizontal alpha ramp)"
    ff @(
        "-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=1",
        "-frames:v", "1",
        "-vf", "format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*X/(W-1)'",
        "-pix_fmt", "rgba", (Join-Path $OutDir "photo-alpha-1920x1080.png")
    )
    $made.Add("photo-alpha-1920x1080.png")
}

# 8b. Animated stickers (F2.73, design `stickers-shapes.md`): one looping clip in each format the
# import accepts besides PNG. Alpha pulses so a dropped background shows through.
if (want "sticker-animated-gif-3s.gif") {
    Write-Host "  sticker-animated-gif-3s.gif (480x480, 12 fps, 3 s, looping)"
    $disc = "color=c=0x000000:s=480x480:r=12:d=3,format=rgba,geq=r='255*abs(sin(2*PI*(X/480+T)))':g='255*abs(sin(2*PI*(Y/480+T)))':b='255*abs(sin(2*PI*T))':a='if(lt(hypot(X-240\,Y-240)\,120+60*abs(sin(2*PI*T)))\,255\,0)'"
    ff @(
        "-f", "lavfi", "-i", $disc, "-c:v", "gif", "-loop", "0",
        (Join-Path $OutDir "sticker-animated-gif-3s.gif")
    )
    $made.Add("sticker-animated-gif-3s.gif")
}

if (want "sticker-animated-apng-3s.png") {
    Write-Host "  sticker-animated-apng-3s.png (480x480 APNG, 12 fps, 3 s, looping)"
    $disc = "color=c=0x000000:s=480x480:r=12:d=3,format=rgba,geq=r='255*abs(sin(2*PI*(X/480+T)))':g='255*abs(sin(2*PI*(Y/480+T)))':b='255*abs(sin(2*PI*T))':a='if(lt(hypot(X-240\,Y-240)\,120+60*abs(sin(2*PI*T)))\,255\,0)'"
    ff @(
        "-f", "lavfi", "-i", $disc, "-c:v", "apng", "-plays", "0", "-f", "apng",
        (Join-Path $OutDir "sticker-animated-apng-3s.png")
    )
    $made.Add("sticker-animated-apng-3s.png")
}

if (want "sticker-animated-webp-3s.webp") {
    Write-Host "  sticker-animated-webp-3s.webp (480x480 animated WebP, 12 fps, 3 s, looping)"
    $disc = "color=c=0x000000:s=480x480:r=12:d=3,format=rgba,geq=r='255*abs(sin(2*PI*(X/480+T)))':g='255*abs(sin(2*PI*(Y/480+T)))':b='255*abs(sin(2*PI*T))':a='if(lt(hypot(X-240\,Y-240)\,120+60*abs(sin(2*PI*T)))\,255\,0)'"
    ff @(
        "-f", "lavfi", "-i", $disc, "-c:v", "libwebp_anim", "-loop", "0", "-pix_fmt", "yuva420p",
        "-quality", "80", (Join-Path $OutDir "sticker-animated-webp-3s.webp")
    )
    $made.Add("sticker-animated-webp-3s.webp")
}

# 9. Audio: a two-minute MP3 "song", a WAV voice-over, an M4A voice memo.
if (want "audio-song-44k-stereo-2min.mp3") {
    Write-Host "  audio-song-44k-stereo-2min.mp3 (44.1 kHz stereo, 2 min)"
    $song = "aevalsrc=0.15*sin(2*PI*220*t)*(0.6+0.4*sin(2*PI*0.25*t))|0.15*sin(2*PI*330*t)*(0.6+0.4*sin(2*PI*0.5*t)):s=44100:d=120"
    ff @(
        "-f", "lavfi", "-i", $song, "-ac", "2",
        "-c:a", "libmp3lame", "-b:a", "192k",
        (Join-Path $OutDir "audio-song-44k-stereo-2min.mp3")
    )
    $made.Add("audio-song-44k-stereo-2min.mp3")
}

if (want "audio-voiceover-48k-mono-60s.wav") {
    Write-Host "  audio-voiceover-48k-mono-60s.wav (48 kHz mono PCM, 60 s)"
    $voice = "aevalsrc=0.2*sin(2*PI*180*t)*(0.5+0.5*sin(2*PI*3*t)):s=48000:d=60"
    ff @(
        "-f", "lavfi", "-i", $voice,
        "-c:a", "pcm_s16le", (Join-Path $OutDir "audio-voiceover-48k-mono-60s.wav")
    )
    $made.Add("audio-voiceover-48k-mono-60s.wav")
}

if (want "audio-voicememo-44k-stereo-60s.m4a") {
    Write-Host "  audio-voicememo-44k-stereo-60s.m4a (44.1 kHz stereo AAC, 60 s)"
    $voice = "aevalsrc=0.2*sin(2*PI*200*t)*(0.5+0.5*sin(2*PI*2*t))|0.2*sin(2*PI*240*t)*(0.5+0.5*sin(2*PI*2*t)):s=44100:d=60"
    ff @(
        "-f", "lavfi", "-i", $voice, "-ac", "2",
        "-c:a", "aac", "-b:a", "128k", (Join-Path $OutDir "audio-voicememo-44k-stereo-60s.m4a")
    )
    $made.Add("audio-voicememo-44k-stereo-60s.m4a")
}

# 10. Non-ASCII Windows path: a copy under a folder and file name with Polish letters and spaces.
$polishDir = Join-Path $OutDir "testy wideo\źdźbło ąę"
$polishFile = Join-Path $polishDir "źdźbło ąę.mp4"
if ((want "testy wideo\źdźbło ąę\źdźbło ąę.mp4") -and (Test-Path (Join-Path $OutDir "phone-1080p-h264-sdr-30s.mp4"))) {
    Write-Host "  testy wideo\źdźbło ąę\źdźbło ąę.mp4 (copy for non-ASCII paths)"
    New-Item -ItemType Directory -Force -Path $polishDir | Out-Null
    Copy-Item (Join-Path $OutDir "phone-1080p-h264-sdr-30s.mp4") $polishFile -Force
    $made.Add("testy wideo\źdźbło ąę\źdźbło ąę.mp4")
}

# 11. Truncated copy (first ~5 MB of the long clip): readable error, no crash.
if (want "truncated-long-1080p-h264.mp4") {
    Write-Host "  truncated-long-1080p-h264.mp4 (first 5 MB of the long clip)"
    $srcFile = Join-Path $OutDir "long-1080p-h264-5min.mp4"
    $in = [System.IO.File]::OpenRead($srcFile)
    try {
        $keep = [Math]::Min([int64]5MB, [int64][Math]::Floor($in.Length * 0.05))
        $buffer = New-Object byte[] ([int]$keep)
        $read = 0
        while ($read -lt $keep) {
            $n = $in.Read($buffer, $read, [int]($keep - $read))
            if ($n -le 0) { break }
            $read += $n
        }
        [System.IO.File]::WriteAllBytes((Join-Path $OutDir "truncated-long-1080p-h264.mp4"), $buffer)
    } finally {
        $in.Dispose()
    }
    $made.Add("truncated-long-1080p-h264.mp4")
}

Remove-Item $tmp -Recurse -Force
Write-Host ""
Write-Host "Generated in $OutDir :"
Get-ChildItem $OutDir -Recurse -File -Include *.mp4,*.mov,*.mp3,*.wav,*.m4a,*.heic,*.jpg,*.png,*.gif,*.webp |
    Sort-Object FullName |
    ForEach-Object {
        $rel = $_.FullName.Substring($OutDir.Length).TrimStart('\')
        "{0,8:N1} MB  {1}" -f ($_.Length / 1MB), $rel
    }
Write-Host ""
Write-Host "Set the folder for the e2e suite:  setx CUTFRAME_TEST_MEDIA `"$OutDir`""
