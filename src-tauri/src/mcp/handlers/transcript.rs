//! The words of the video with their times (design `mcp-server.md` §6.2, §6.4).

use super::*;

pub(super) fn get_transcript(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = app.state::<AppState>().project_state().project;
    Ok(ToolOutcome::json(
        &json!({ "segments": segments(&project, args)? }),
    ))
}

/// The caption and text clips between `startSec` and `endSec`. `line` counts all clips of the track,
/// so a line has the same number in every part a client reads.
fn segments(project: &ProjectView, args: &Value) -> Result<Vec<Value>, String> {
    let start = opt_time(args, "startSec")?;
    let end = opt_time(args, "endSec")?;
    if let (Some(start), Some(end)) = (start, end)
        && end <= start
    {
        return Err("endSec must be after startSec".into());
    }
    let mut segments = Vec::new();
    for track in &project.tracks {
        if !matches!(track.kind, TrackKind::Text | TrackKind::Caption) {
            continue;
        }
        for (index, clip) in track.clips.iter().enumerate() {
            let ClipSourceView::Text { content, words, .. } = &clip.source else {
                continue;
            };
            if start.is_some_and(|start| clip.start + clip.duration <= start)
                || end.is_some_and(|end| clip.start >= end)
            {
                continue;
            }
            let words = words
                .iter()
                .map(|word| {
                    json!({
                        "startSec": seconds(clip.start + word.start),
                        "endSec": seconds(clip.start + word.end),
                        "text": content.get(word.bytes()).unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>();
            segments.push(json!({
                "line": index + 1,
                "clipId": clip.id,
                "trackId": track.id,
                "trackKind": track.kind,
                "startSec": seconds(clip.start),
                "endSec": seconds(clip.start + clip.duration),
                "text": content,
                "words": words,
            }));
        }
    }
    Ok(segments)
}

#[cfg(test)]
mod tests;
