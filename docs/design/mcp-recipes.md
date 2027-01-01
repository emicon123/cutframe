# Prompts for an AI client

Prompts to copy into an AI client (Claude Desktop, Claude Code, Codex, Antigravity) connected to Cutframe
(Preferences → AI connector, design [`mcp-server.md`](mcp-server.md)). They use the client's own model and
subscription; Cutframe has no model for this and sends nothing anywhere. Every edit is live in the editor and
`Ctrl+Z` takes it back.

Open the project first and finish the cut: chapters are times in the finished video and do not follow later edits.
The texts come out in the language of the video; add "write in English" (or any other) to change that.

## 1. Everything for the upload

```text
Use the Cutframe tools. Prepare the YouTube texts for the open project.

1. Call get_project_summary and get_transcript. If there are no captions, call generate_captions and read the
   transcript again. If nobody speaks, look at a few frames with capture_frame_at instead.
2. Write in the language of the video:
   - a title of at most 70 characters that says what the viewer gets, without clickbait;
   - a description: two sentences that make sense on their own in search results, then a short summary. Only
     facts from the video. No chapters or hashtags in it, Cutframe adds them below;
   - 3 to 5 hashtags, the most specific first;
   - chapters where the topic really changes: the first at 0, at least 3, each at least 10 seconds, titles of at
     most 5 words. Take the times from the transcript. If the video is too short for that, set no chapters.
3. Save all of it with one set_project_metadata call. If the answer lists issues, fix them and save again.
4. Show me the title and 3 alternatives in the chat. If I pick another one, save only the title.
```

The result is in *Export → Video details for YouTube*, ready to change and copy.

## 2. Only one of them

```text
Use the Cutframe tools. Read get_transcript and get_project_metadata of the open project. Suggest 4 titles of at
most 70 characters in the language of the video, each with a different angle, and say in a few words why. Wait
for my choice, then save it with set_project_metadata (only the title).
```

```text
Use the Cutframe tools. I have changed the cut. Read get_transcript again and write new chapters with
set_project_metadata (only chapters): the first at 0, at least 3, each at least 10 seconds.
```

```text
Use the Cutframe tools. Read get_project_metadata and make the description half as long. Keep links and names.
Save only the description.
```

## 3. Rewrite the captions

Fixes what speech recognition got wrong. It changes the text of each caption, not its time.

```text
Use the Cutframe tools. Read get_transcript of the open project. Correct the captions: spelling, punctuation, names
and words that were clearly misheard. Do not change the meaning, do not merge or split captions, keep each one
about as long as it is. First list the changes as "old → new" and wait for my OK. Then change only those captions,
each with update_text and its clipId.
```

Word timing (karaoke highlight) is fitted to the new words.

## 4. From a script to a first cut (F4.14)

Plans first and builds only after a yes. Start with an empty project: the prompt never replaces an open one.

```text
Use the Cutframe tools. Turn the script below into a first cut for a YouTube video.

Media folder: <full path>
Format: 16:9, 30 fps (9:16 for Shorts)

1. Call get_project_summary. If the project has clips or unsaved changes, stop and tell me.
2. Import the folder with import_media and look at what is there: list_media, then capture_media_frames of each file
   (the sheet of the whole file, and a dense one where the movement matters).
3. Give me a plan as a table: time, what we see (file and part of it), text on the screen, what is said. Mark the
   scenes that no file fits; do not make anything up. Wait for my OK.
4. Build it with set_project_format, add_clip, trim_clip, add_text and set_transition. Use a colour card
   (add_color_clip) with a short text for a missing scene.
5. Check three frames with capture_frame_at and tell me what is still missing.

Script:
<text>
```

## 5. Shorts from a long video (F4.12)

The client reads what is said and picks the moments itself. The *Auto* tab of the app does the same without an AI
client, from pauses, loudness and pictures; it does not understand the words.

```text
Use the Cutframe tools. Find the 3 best moments of the open project for YouTube Shorts and export them.

1. Call get_project_summary. If a compound clip is open (openCompounds is not empty), ask me to close it. Read
   get_transcript; if it is empty, call generate_captions first. Read a long video in parts with startSec and endSec.
2. Pick 3 moments of 20 to 60 seconds. Each has to make sense on its own: it starts with the sentence that makes
   people stay, ends on a finished thought, and never starts or ends inside a word (use the word times). Look at the
   start of each with capture_frame_at.
3. Mark them with one add_markers call: "Short 1: <title>" at the start and "Short 1 end" at the end, one colour per
   Short. Show me a table with the times, titles and why you chose them. Wait for my OK.
4. Note the cursor from get_history. Call set_project_format with preset 9:16, then make the picture fill the frame
   with set_clip_property: a clip of 16:9 needs scale 3.16. Move it with positionX if the person is not in the middle.
   Check a frame of every Short with capture_frame_at: the face is in the picture and the captions fit.
5. Export one after the other with export_video: rangeStartSec and rangeEndSec of the Short, and an outputPath of its
   own in <full folder path>. While an answer says running, ask get_job_status before you start the next one.
6. Go back to the old format with undo, as many steps as the cursor moved since step 4. Leave the markers.
```

To move a chosen start or end, drag its marker and say "the markers have moved, read list_markers and export again".
"Remove the markers you added" clears only those (`clear_markers` with their ids).

## 6. A short edit from selected media and music (F4.13)

The client looks at the files first and then builds. With `prepare_auto_edit` the app makes the first version, cut on
the beat, and the client only swaps what does not fit.

```text
Use the Cutframe tools. Make a 30 second edit from my media and music.

Media: <full paths>
Music: <full path>

1. Call get_project_summary. If the project has clips or unsaved changes, stop and tell me.
2. Import the files with import_media. Look at each one with capture_media_frames: first the sheet of the whole file,
   then 12 pictures over 2 seconds (startSec, endSec) of the parts that look good, to see how they move. In a file with
   many scenes call detect_scenes to get the exact cuts. Put nothing on the timeline yet.
3. Give me a plan as a table: time, file and part of it (source seconds), why. Start with the strongest picture, change
   the shot every 2 to 4 seconds, no blurred or shaky parts, no scene cut inside a shot. Wait for my OK.
4. Build it with add_clip, trim_clip, split_clip, delete_clip (ripple) and move_clip. Mute the clips with
   set_clip_volume 0, add the music with add_clip, trim it to the end of the pictures and give it a fade-out of 1 second.
5. Check every cut with capture_frame_at (startSec and endSec around it) and tell me what you would still change.
```

```text
Use the Cutframe tools. Make a 30 second edit of my imported videos and photos on the beat of the imported song.

1. Call list_media, then prepare_auto_edit with all videos and photos and the song. While it answers running, ask
   get_job_status.
2. Call plan_auto_edit with lengthSec 30. Look at the chosen parts with capture_media_frames (sourceStartSec to
   sourceEndSec of each segment). Put what is dull or repeats itself into excluded and plan again, twice at most.
3. Show me the plan as a table: time, file, what we see. Wait for my OK.
4. Call create_auto_edit with the same settings. Check the result with one sheet of capture_frame_at.
```

## 7. Find B-roll by what it shows (F4.22)

Needs the search model: *Content* beside the search box of the media panel, then *Download*, once.

```text
Use the Cutframe tools. Find B-roll for the open project in the imported media and cut it in.

What I need: <for example: a bicycle on a street; hands typing; the sea at sunset>

1. Call index_content. While it answers running, ask get_job_status.
2. Call search_content for each thing, and once more in other words if the first matches do not fit. Look at the best three
   with capture_media_frames (12 pictures from startSec to endSec) and keep only what really shows it.
3. Read get_transcript and give me a table: time on the timeline, what is said, file and part of it. Wait for my OK.
4. Put each one over the main video with add_clip (placement overlay, atSec), trim it with trim_clip and mute it with
   set_clip_volume 0. Check every one with capture_frame_at.
```

## 8. Clean up phone footage (F4.04)

```text
Use the Cutframe tools. Make the pictures of the open project look better.

1. Call get_project_summary and take one sheet of the whole timeline with capture_frame_at (startSec, endSec, count 12).
2. Call auto_adjust with all video and photo clips, then take the same sheet again and compare.
3. If a clip looks worse or does not match its neighbours, tell me which and why. One undo takes all of it back; then call
   auto_adjust again without that clip.
```

## 9. Pick a cover and export with it (F4.21)

```text
Use the Cutframe tools. Export the open project to <full path>.mp4 with a good cover.

1. Call suggest_covers and look at each of its times with capture_frame_at.
2. Show me the times and say what is good and bad about each as a small picture: face, sharpness, room for a title. Wait for
   my choice.
3. Call export_video with that time as coverAtSec. While it answers running, ask get_job_status.
```

## 10. Take a small object out of a clip (F4.03)

```text
Use the Cutframe tools. Remove <the object, for example: the red cup on the table> from the clip at <time>.

1. Call get_project_summary and find the clip. Look at its source with capture_media_frames (one atSec between its
   sourceInSec and its end) and find a moment where the object is sharp and fully visible.
2. Call track_object with the timeline time of that moment and a box that fits the object closely, in fractions of the source
   picture. If result.failure is there, try another moment or box, twice at most.
3. Call remove_object with the regionId. While it answers running, ask get_job_status.
4. Check the place with a sheet of capture_frame_at over the clip. If an edge or a shadow stays, call remove_object again with
   margin 0.25. If it looks made up, call restore_object and tell me.
```

"Show the object again" is `restore_object`; "remove it again" needs no new run.

## 11. A talking head with a new background (F4.01, F4.09)

Needs the cutout model: *Cutout → Remove background* in the inspector asks for the download, once.

```text
Use the Cutframe tools. Put the person in the clip at <time> on a new background: <a colour, or an imported file>.

1. Call get_project_summary and find the clip. The background has to lie on a track below it: if the clip is on the main
   track, move it up with move_clip (the same startSec, newTrackIndex 0). Then add the background to the main track with
   add_color_clip or add_clip, and make it start and end with the clip (move_clip, trim_clip).
2. Call remove_background with the clip. It takes 4 to 5 times the clip's length: while it answers running, ask
   get_job_status about once a minute.
3. Call apply_effect with person-outline (list_effects has its parameters), white and thin.
4. Check that cutout.state is ready in get_project_summary, then look at a sheet of capture_frame_at over the clip and tell me
   where hair or hands look wrong.
```

## 12. Titles, lower thirds and captions in one look (F2.16, F2.19, F3.03)

```text
Use the Cutframe tools. Give the open project titles and captions in one look: <for example: bold, white with a black outline,
yellow for what matters>.

1. Call get_project_summary for the texts and captions that are there (textStyle is their look), list_text_styles for the
   styles and templates, and list_fonts only if you want a font they do not use.
2. Add the title with add_text_template, or with add_text, a preset and only the arguments that differ from it. A lower third is
   one add_text with a background and a positionX and positionY; never build the box from a shape. Write all texts yourself, in
   the language of the video.
3. Make one or two words of the title stand out with update_text and parts.
4. Restyle all captions in one call: update_text with the trackId of their track, a caption: preset and, if you want the spoken
   word marked, highlight. withoutWordTimes in the answer counts the captions it cannot show on.
5. Look at every title and at three captions with capture_frame_at: nothing is cut off, nothing covers a face, and it can be read
   at the size of a phone.
```

Each call is one undo step. A look you saved in the editor (*Save style…*) is in `ownStyles` and works as a `preset`.

## 13. Cut to the beat of a song (F3.20, F3.21)

```text
Use the Cutframe tools. Cut the clips of the open project to the beat of the song <name>.

1. Call get_project_summary. The song has to be on an audio track of its own; if it is only in list_media, add it with add_clip
   (placement drop, atSec 0).
2. Call detect_beats with the song's clip. If beatCount is 0, stop and tell me: the song has no steady beat.
3. Tell me the bpm, and suggest how many beats a shot should last (2 for fast, 4 for normal, 8 for calm). Wait for my OK.
4. Call cut_to_beats with mode shorten. If tooShort is not 0, tell me which clips reach no beat.
5. Trim the song to the end of the pictures with trim_clip and give it a fade-out of 1 second with set_clip_volume. Check the
   cuts with a sheet of capture_frame_at.
```

"One beat later" is `undo`, then `cut_to_beats` with `firstBeat` 2.

## 14. Voice over music at -14 LUFS (F3.13-F3.16, F3.24)

```text
Use the Cutframe tools. Mix the sound of the open project for YouTube: the voice clear, the music under it.

1. Call get_project_summary and tell me which clips are voice, which are music and which are effects. Ask me if a name does not say
   it. Each kind has to be on a track of its own; move clips with move_clip if it is not so.
2. Voice: call reduce_noise (strength 0.5) and enhance_voice (strength 0.4) with the voice clips, then normalize_loudness with their
   clipIds and targetLufs -16, so that all of them are equally loud.
3. Music: call set_track_audio with its track: volume 0.5, equalizer underVoice, ducking duck. Effects: ducking ignore.
4. Call normalize_loudness without clipIds, as the last step. Then call measure_loudness and read get_project_summary again.
5. Tell me the loudness, the peak and every setting you changed. I listen and say what is too loud; you change only that and
   repeat step 4.
```

An AI client does not hear the result: listen to it before you publish.
