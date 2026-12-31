#!/usr/bin/env bash
# Regenerates the media fixtures in this folder (see README.md). Needs `ffmpeg` from the pinned
# LGPL build (scripts/ffmpeg.json) on PATH and Python 3. Uses only FFmpeg's built-in test sources
# and LGPL-compatible encoders, so every output is licence-clean.
#
# Usage: bash generate.sh   (from any directory; writes next to this script)
set -euo pipefail
cd "$(dirname "$0")"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# Deterministic output: no encoder/muxer version strings, no creation time.
EXACT=(-map_metadata -1 -fflags +bitexact -flags:v +bitexact -flags:a +bitexact)
SRC_V="testsrc2=size=64x64:rate=30"
tools() { python3 fixture_tools.py "$@"; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# --- Video --------------------------------------------------------------------------------------
# CFR H.264 + stereo 48 kHz AAC, 1 s.
ff -f lavfi -i "$SRC_V:duration=1" -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=1" \
  -c:v libopenh264 -b:v 100k -pix_fmt yuv420p -c:a aac -b:a 32k -ac 2 "${EXACT[@]}" \
  -movflags +faststart h264-aac.mp4

# Numbered frames: 2 s 64x32 30 fps MPEG-4 Part 2 with B-frames and a keyframe about every 10
# frames; frame n shows n in binary as 8 bars of 8 pixels (bit b at x = 8b..8b+7: white when set),
# so a rendered picture says which source frame it shows (speed, reverse and freeze tests).
ff -f lavfi -i "color=c=black:s=64x32:r=30:d=2,format=yuv420p,geq=lum='if(bitand(N\,pow(2\,floor(X/8)))\,235\,16)':cb=128:cr=128" \
  -c:v mpeg4 -g 10 -bf 2 -sc_threshold 1000000000 -q:v 2 "${EXACT[@]}" -movflags +faststart \
  numbered-gop.mp4

# Several slices per picture in a format D3D12VA does not decode (H.264 High 4:4:4), at least
# 256x256 so that the reader tries hardware first. Needs an NVIDIA GPU: libopenh264 is 4:2:0 only.
# Without NVENC the committed file stays.
if ff -f lavfi -i "testsrc2=s=320x320:r=25:d=0.4,format=yuv444p" -c:v h264_nvenc -pix_fmt yuv444p \
  -g 5 -bf 0 -rc constqp -qp 34 -slices 4 "${EXACT[@]}" -movflags +faststart "$tmp/slices.mp4"; then
  mv "$tmp/slices.mp4" h264-444-slices.mp4
else
  echo "no NVENC: keeping the committed h264-444-slices.mp4" >&2
fi

# Portrait phone clip: HEVC, display matrix "rotate 90 degrees clockwise", VFR (frames 10-19 of
# 60 at 30 fps dropped, so one frame lasts 11/30 s). Encoded, then remuxed with the rotation.
ff -f lavfi -i "$SRC_V:duration=2" -vf "select='not(between(n\,10\,19))'" -fps_mode passthrough \
  -c:v libkvazaar -kvazaar-params preset=ultrafast -pix_fmt yuv420p "${EXACT[@]}" "$tmp/vfr.mov"
ff -display_rotation:v:0 -90 -i "$tmp/vfr.mov" -c copy "${EXACT[@]}" hevc-portrait-cw90-vfr.mov

# Anamorphic MPEG-2: 144x108 stored, SAR 4:3, so 192x108 on screen.
ff -f lavfi -i "testsrc2=size=144x108:rate=25:duration=0.4" -vf setsar=4/3 -c:v mpeg2video \
  -q:v 10 "${EXACT[@]}" mpeg2-anamorphic.mpg

# Browser-style WebM (VP9 + Opus) written to a pipe, so the container has no duration.
ff -f lavfi -i "$SRC_V:duration=1" -f lavfi -i "sine=frequency=330:sample_rate=48000:duration=1" \
  -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 50k -c:a libopus -b:a 24k "${EXACT[@]}" \
  -f webm pipe:1 > vp9-opus-no-duration.webm

ff -f lavfi -i "$SRC_V:duration=0.5" -c:v libvpx -deadline realtime -cpu-used 8 -b:v 50k \
  "${EXACT[@]}" vp8.webm
ff -f lavfi -i "$SRC_V:duration=0.5" -c:v libaom-av1 -cpu-used 8 -crf 50 -pix_fmt yuv420p \
  "${EXACT[@]}" av1.mkv
ff -f lavfi -i "$SRC_V:duration=0.3" -c:v prores_ks -profile:v 0 "${EXACT[@]}" prores.mov
# Video with alpha (task 0560): testsrc2 whose left half is transparent. ProRes 4444 with a
# 16-bit alpha plane, and VP9 in WebM with an alpha layer (`alpha_mode=1`, decoded by libvpx).
ALPHA_V="$SRC_V:duration=0.3,format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='if(lt(X,32),0,255)'"
ff -f lavfi -i "$ALPHA_V" -c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le -alpha_bits 16 \
  "${EXACT[@]}" prores4444-alpha.mov
ff -f lavfi -i "$ALPHA_V" -c:v libvpx-vp9 -pix_fmt yuva420p -b:v 200k -deadline realtime \
  -cpu-used 8 "${EXACT[@]}" vp9-alpha.webm
# QuickTime Animation with alpha (like/subscribe overlays): keyframes every 4 frames. FFmpeg's
# qtrle decoder never flags keyframes, which the reader has to cope with after a seek.
ff -f lavfi -i "$ALPHA_V" -c:v qtrle -pix_fmt argb -g 4 "${EXACT[@]}" qtrle-alpha.mov
ff -f lavfi -i "$SRC_V:duration=0.3" -c:v mjpeg -q:v 10 -pix_fmt yuvj420p "${EXACT[@]}" mjpeg.avi
ff -f lavfi -i "$SRC_V:duration=0.5" -c:v mpeg4 -q:v 15 "${EXACT[@]}" -f mp4 mpeg4.m4v

# OBS-style recording: two audio tracks, the second one marked default.
ff -f lavfi -i "$SRC_V:duration=0.5" -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=0.5" \
  -f lavfi -i "sine=frequency=880:sample_rate=44100:duration=0.5" -map 0:v -map 1:a -map 2:a \
  -c:v libopenh264 -b:v 50k -c:a aac -b:a 24k -ac:a:0 2 -ac:a:1 1 \
  -disposition:a:0 0 -disposition:a:1 default "${EXACT[@]}" two-audio-tracks.mkv

# HDR metadata. The LGPL build has no 10-bit HEVC encoder (kvazaar is 8-bit), so the HLG clip is
# 8-bit HEVC tagged BT.2020/HLG with an iPhone-style Dolby Vision 8.4 record (dvvC), and the PQ
# clip is 10-bit AV1 tagged BT.2020/PQ with mastering display (1000 nits) and MaxCLL (400) boxes.
ff -f lavfi -i "$SRC_V:duration=0.3" \
  -vf "setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc:range=tv" \
  -c:v libkvazaar -kvazaar-params preset=ultrafast -tag:v hvc1 \
  "${EXACT[@]}" "$tmp/hlg.mov"
tools dolby-vision "$tmp/hlg.mov" hevc-hlg-dv84.mov hvc1 8 4 4
ff -f lavfi -i "$SRC_V:duration=0.3" \
  -vf "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv" \
  -c:v libaom-av1 -cpu-used 8 -crf 50 "${EXACT[@]}" "$tmp/pq.mp4"
tools hdr10-boxes "$tmp/pq.mp4" av1-10bit-pq.mp4 av01 1000 400 120

# --- Audio --------------------------------------------------------------------------------------
A="sine=frequency=440:duration=0.5"
ff -f lavfi -i "$A:sample_rate=44100" -ac 2 -c:a libmp3lame -b:a 32k "${EXACT[@]}" stereo-44k.mp3
ff -f lavfi -i "$A:sample_rate=48000" -c:a pcm_s16le "${EXACT[@]}" mono-48k.wav
ff -f lavfi -i "$A:sample_rate=96000" -ac 2 -c:a flac "${EXACT[@]}" stereo-96k.flac
ff -f lavfi -i "$A:sample_rate=48000" -ac 2 -c:a libopus -b:a 24k "${EXACT[@]}" opus.ogg
ff -f lavfi -i "$A:sample_rate=44100" -c:a aac -b:a 24k "${EXACT[@]}" aac.m4a

# Mixer and audio reader fixtures (playback.md §12): a full-scale 1 kHz stereo sine at 48 kHz
# (peaks are whole samples), a half-scale mono one at 44.1 kHz (resampling, dual mono), and an
# MPEG-TS (origin 1.4 s) with VFR video whose MP2 audio starts about 0.25 s after the video.
ff -f lavfi -i "aevalsrc=sin(2*PI*1000*t)|sin(2*PI*1000*t):s=48000:d=1" -c:a flac -sample_fmt s16 \
  "${EXACT[@]}" sine-1k-48k.flac
ff -f lavfi -i "aevalsrc=0.5*sin(2*PI*1000*t):s=44100:d=1" -c:a flac -sample_fmt s16 \
  "${EXACT[@]}" sine-1k-44k-mono.flac
# Audio pace fixtures (clip-speed-audio.md §9, tests/audio_pace.rs): a 2 s stereo ramp from -0.8
# to 0.8 (reverse plays it descending) and 6 s of silence with a 40 ms Hann-shaped 1 kHz burst
# centred on every multiple of 0.5 s from 0.5 s (where the time stage puts the content).
ff -f lavfi -i "aevalsrc=-0.8+0.8*t|-0.8+0.8*t:s=48000:d=2" -c:a flac -sample_fmt s16 \
  "${EXACT[@]}" ramp-48k.flac
B="if(gt(t\,0.1)*lt(abs(mod(t+0.25\,0.5)-0.25)\,0.02)\,(0.5+0.5*cos(PI*(mod(t+0.25\,0.5)-0.25)/0.02))*sin(2*PI*1000*t)\,0)"
ff -f lavfi -i "aevalsrc='$B|$B':s=48000:d=6" -c:a flac -sample_fmt s16 "${EXACT[@]}" bursts-48k.flac
ff -f lavfi -i "testsrc2=size=32x32:rate=30:duration=1" \
  -itsoffset 0.25 -f lavfi -i "aevalsrc=0.5*sin(2*PI*1000*t):s=48000:d=0.75" -map 0:v -map 1:a \
  -vf "select='not(between(n\,10\,19))'" -fps_mode passthrough -c:v mpeg4 -q:v 20 \
  -c:a mp2 -b:a 192k "${EXACT[@]}" -f mpegts vfr-audio-offset.ts

# --- Images -------------------------------------------------------------------------------------
I="testsrc2=size=64x48:rate=1"
ff -f lavfi -i "$I" -frames:v 1 -c:v mjpeg -q:v 5 -pix_fmt yuvj420p "${EXACT[@]}" "$tmp/plain.jpg"
tools exif-orientation "$tmp/plain.jpg" exif-orientation-6.jpg 6
ff -f lavfi -i "$I" -frames:v 1 "${EXACT[@]}" image.png
# Straight alpha: a horizontal ramp from transparent (left) to opaque (right).
ff -f lavfi -i "$I" -frames:v 1 -vf "format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*X/63'" \
  -pix_fmt rgba "${EXACT[@]}" image-alpha.png
ff -f lavfi -i "$I" -frames:v 1 -c:v libwebp -quality 50 "${EXACT[@]}" image.webp
ff -f lavfi -i "$I" -frames:v 1 -pix_fmt bgr24 "${EXACT[@]}" image.bmp
ff -f lavfi -i "$I" -frames:v 1 -pix_fmt rgb24 -compression_algo deflate "${EXACT[@]}" image.tiff
# A transparent animated sticker (golden `sticker_alpha`): a pulsing disc on a transparent
# background, so a rendered frame shows the layer below instead of black.
STICKER="color=c=0x000000:s=32x32:r=5:d=0.6,format=rgba,geq=r='255*abs(sin(2*PI*(X/32+T)))':g='255*abs(sin(2*PI*(Y/32+T)))':b='255*abs(sin(2*PI*T))':a='if(lt(hypot(X-16\,Y-16)\,8+4*abs(sin(2*PI*T)))\,255\,0)'"
ff -f lavfi -i "$STICKER" -c:v gif "${EXACT[@]}" animated.gif
# Animated stills that loop as stickers (design `stickers-shapes.md`): APNG and animated WebP.
# The `.png` is a real APNG (the `apng` muxer, not `image2`); the WebP is `libwebp_anim`.
ff -f lavfi -i "testsrc2=size=32x32:rate=5:duration=0.6" -c:v apng -plays 0 "${EXACT[@]}" \
  -f apng animated.png
ff -f lavfi -i "testsrc2=size=32x32:rate=5:duration=0.6" -c:v libwebp_anim -loop 0 \
  -pix_fmt yuva420p -quality 50 "${EXACT[@]}" animated.webp

# Phone-style HEIC: a 2x1 grid of 64x64 HEVC tiles (128x64 picture) rotated 90 degrees
# counter-clockwise by `irot` (irot turns counter-clockwise; 90 ccw = 270 cw).
for i in 0 1; do
  ff -f lavfi -i "testsrc2=size=64x64:rate=1" -vf "hue=h=$((i * 120))" -frames:v 1 \
    -c:v libkvazaar -kvazaar-params preset=ultrafast -pix_fmt yuv420p "${EXACT[@]}" \
    -f hevc "$tmp/tile$i.hevc"
done
tools heif-grid image-grid.heic 64 64 2 1 90 "$tmp/tile0.hevc" "$tmp/tile1.hevc"

# --- Face tracking (design face-tracking.md §9) ---------------------------------------------------
# The one exception to "test sources only": a head crop of the public-domain NASA photo committed
# for the face detector (crates/vision/tests/fixtures/README.md), panned left to right over 2 s on
# a flat background. 320x180 30 fps MPEG-4 Part 2.
ff -loop 1 -framerate 30 -i ../../../../vision/tests/fixtures/faces-pd.jpg \
  -f lavfi -i "color=c=0x203040:s=320x180:r=30:d=2" \
  -filter_complex "[0:v]crop=120:120:250:57,scale=90:90[f];[1:v][f]overlay=x='10+105*t':y=45:shortest=1,format=yuv420p[v]" \
  -map "[v]" -c:v mpeg4 -q:v 4 -g 30 -t 2 "${EXACT[@]}" face-pan-2s.mkv

# --- Motion analysis (design motion-analysis.md) --------------------------------------------------
# Three scenes of 1 s with a hard cut between them, and a tone.
ff -f lavfi -i "testsrc2=size=160x90:rate=30:duration=1" -f lavfi -i "mandelbrot=size=160x90:rate=30" \
  -f lavfi -i "smptebars=size=160x90:rate=30:duration=1" \
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=3" \
  -filter_complex "[0]setsar=1,format=yuv420p[a];[1]trim=duration=1,setpts=PTS-STARTPTS,setsar=1,format=yuv420p[b];[2]setsar=1,format=yuv420p[c];[a][b][c]concat=n=3[v]" \
  -map "[v]" -map 3:a -c:v mpeg4 -q:v 10 -g 15 -c:a aac -b:a 32k "${EXACT[@]}" \
  -movflags +faststart scene-cuts.mp4
# A still pattern filmed by an unsteady camera: 3 s, the picture jumps by up to 16 pixels sideways and
# 11 up and down (steps of 2, the chroma grid).
ff -f lavfi -i "color=c=gray:s=384x216:r=30:d=3,format=yuv420p,geq=lum='128+40*sin(X/9+3*sin(Y/31))+40*sin(Y/7+2*sin(X/23))+25*sin((X+Y)/17)':cb='128+30*sin(X/40)':cr='128+30*sin(Y/30)',crop=320:180:x='32+round(10*sin(n*0.9)+6*sin(n*2.3))':y='18+round(7*sin(n*1.3+1)+4*sin(n*2.9))'" \
  -c:v mpeg4 -q:v 5 -g 30 "${EXACT[@]}" shaky.mkv

# Motion for the frame effects, 17 frames of 320x180: a pattern that drifts 2 pixels a frame to the
# left, and in front of it a bright disc of radius 28 that moves 8 pixels a frame to the right (its
# centre is at 60 + 8n, 90 in frame n).
DISC="lt(hypot(X-60-8*N,Y-90),28)"
DISC_C="lt(hypot(2*X-60-8*N,2*Y-90),28)"
ff -f lavfi -i "color=c=gray:s=320x180:r=30:d=0.534,format=yuv420p,geq=lum='if($DISC,205+20*sin((X-8*N)/3)*sin(Y/4),95+30*sin((X+2*N)/9+3*sin(Y/31))+25*sin(Y/7+2*sin((X+2*N)/23)))':cb='if($DISC_C,90,128+20*sin(X/40))':cr='if($DISC_C,160,128+20*sin(Y/30))'" \
  -c:v mpeg4 -q:v 2 -g 8 "${EXACT[@]}" moving-disc.mkv
# The first 6 frames of it with noise in them.
ff -i moving-disc.mkv -frames:v 6 -vf "noise=all_seed=7:alls=24:allf=t,crop=160:90:0:45" \
  -c:v mpeg4 -q:v 2 -g 1 "${EXACT[@]}" moving-disc-noisy.mkv

# --- Bit depth (ADR-0014) -------------------------------------------------------------------------
# The same slow grey ramp, lossless: 10-bit codes 400 to 463 (one step every 8 pixels), and
# rounded to 8 bits (100 to 116, one step every 32 pixels).
RAMP="nullsrc=size=512x64:rate=10:duration=0.3"
# Tagged by a filter: the output options would convert the pictures.
TAGS="setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709"
ff -f lavfi -i "$RAMP" -vf "$TAGS,format=yuv420p10le,geq=lum='400+floor(X/8)':cb=512:cr=512" \
  -c:v ffv1 "${EXACT[@]}" grey-ramp-10bit.mkv
ff -f lavfi -i "$RAMP" -vf "$TAGS,format=yuv420p,geq=lum='floor((400+floor(X/8))/4+0.5)':cb=128:cr=128" \
  -c:v ffv1 "${EXACT[@]}" grey-ramp-8bit.mkv

# --- Broken files -------------------------------------------------------------------------------
tools truncate h264-aac.mp4 truncated.mp4 40
# A recording that crashed: Matroska written live (to a pipe: no duration, no cues), cut off in
# the middle of its last cluster. About 1.2 s of the 2 s survive.
ff -f lavfi -i "$SRC_V:duration=2" -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=2" \
  -c:v libopenh264 -b:v 50k -g 15 -c:a aac -b:a 24k -cluster_time_limit 500 "${EXACT[@]}" \
  -f matroska pipe:1 > "$tmp/live.mkv"
tools truncate "$tmp/live.mkv" crashed-recording.mkv 60
tools random random-bytes.mp4 4096 20261122
printf 'This is a text file, not a QuickTime movie.\n' > text.mov
: > empty.mp4

# --- Non-ASCII path -----------------------------------------------------------------------------
mkdir -p "ąęłó"
ff -f lavfi -i "testsrc2=size=32x32:rate=10:duration=0.3" -c:v mpeg4 -q:v 20 "${EXACT[@]}" \
  "ąęłó/zażółć.mp4"

du -ch -- * "ąęłó"/* | tail -1
