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
