# Speech fixtures

`pl-speech.opus` (not committed yet) is the Polish clip of the ignored model tests in
`../transcribe.rs` (design `docs/design/captions.md` §9). The author records it and commits it
under **CC0-1.0**; no TTS output (licence terms vary). A Common Voice Polish clip (CC0) is an
acceptable substitute.

- Text, read at a normal pace with a short pause between the sentences:

  > Zażółć gęślą jaźń. Dzisiaj pokażę wam, jak szybko zmontować film.

- About 10 s, mono, encoded with the pinned FFmpeg:

  ```text
  ffmpeg -i recording.wav -c:a libopus -b:a 24k -ac 1 pl-speech.opus
  ```

- Licence: CC0-1.0 (state the author and the date here when the file is added).
