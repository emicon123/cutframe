//! Frame rates in tool arguments and answers (design `mcp-server.md` §6.5).

use app_core::footage_rate::{COMMON_RATES, footage_rate, suits};

use super::*;

/// How far `fps` may be from the rate it means, so 23.98 and 29.97002997 work.
const TOLERANCE: f64 = 0.005;

/// The rate `fps` names, one of [`COMMON_RATES`].
pub(super) fn fps(args: &Value) -> Result<Option<FrameRate>, String> {
    let Some(fps) = opt_f64(args, "fps")? else {
        return Ok(None);
    };
    COMMON_RATES
        .into_iter()
        .find(|rate| (rate.as_f64() - fps).abs() <= TOLERANCE)
        .map(Some)
        .ok_or_else(|| format!("fps must be 23.976, 24, 25, 29.97, 30, 50 or 60, not {fps}"))
}

/// A rate as the tools print it: 29.97, not 29.97002997. It is also a value of `fps`.
pub(super) fn printed(fps: f64) -> f64 {
    (fps * 1000.0).round() / 1000.0
}

/// For `add_clip`: the added video does not suit the project.
pub(super) fn added_warning(project: &Project, media: MediaId) -> Option<String> {
    let rate = project.settings.frame_rate;
    let footage = footage_rate(project.media_asset(media)?)?;
    (!suits(footage, rate)).then(|| {
        let (footage, rate) = (printed(footage.as_f64()), printed(rate.as_f64()));
        format!(
            "This video is {footage} fps but the project is {rate} fps, so its motion will look \
             uneven. If it is the main footage, call set_project_format with fps {footage}: no \
             clip moves and it can be undone."
        )
    })
}

/// For `get_project_summary` and `export_video`: most of the footage does not suit the project.
pub(super) fn project_warning(project: &ProjectView) -> Option<String> {
    let footage = printed(project.frame_rate_mismatch?.as_f64());
    let rate = printed(project.settings.frame_rate.as_f64());
    Some(format!(
        "Most of the footage is {footage} fps but the project is {rate} fps, so motion looks \
         uneven. Call set_project_format with fps {footage}: no clip moves and it can be undone."
    ))
}

/// What `add_clip` answers, with the frame rate fields only when there is something to say. `project`
/// is the one after the edit.
pub(super) fn add_answer(
    project: &Project,
    media: MediaId,
    clips: &[ClipId],
    matched: Option<FrameRate>,
) -> Value {
    let mut answer = json!({
        "clipIds": clips,
        "sessionSeconds": seconds(project.duration()),
    });
    if let Some(rate) = matched {
        answer["frameRateMatched"] = json!(printed(rate.as_f64()));
    }
    if let Some(warning) = added_warning(project, media) {
        answer["frameRateWarning"] = json!(warning);
    }
    answer
}

#[cfg(test)]
mod tests;
