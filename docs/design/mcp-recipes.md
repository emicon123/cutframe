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
2. Import the folder with import_media and look at what is there: list_media, and capture_frame_at after placing
   a clip if a file name does not say what it shows.
3. Give me a plan as a table: time, what we see (file and part of it), text on the screen, what is said. Mark the
   scenes that no file fits; do not make anything up. Wait for my OK.
4. Build it with set_project_format, add_clip, trim_clip, add_text and set_transition. Use a colour card
   (add_color_clip) with a short text for a missing scene.
5. Check three frames with capture_frame_at and tell me what is still missing.

Script:
<text>
```
