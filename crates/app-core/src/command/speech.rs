//! Adding synthesised speech (design `speech-tools.md` §6.2).

use super::{AddMedia, Command, CommandError, HistoryLabel};
use crate::media::{MediaAsset, MediaId, MediaKind};
use crate::model::{Clip, ClipFields, ClipId, ClipSource, Project, Track, TrackId, TrackKind};
use crate::props::AudioProps;
use crate::time::Time;
use crate::timeline::{IdPool, is_free, place_clip, section_index};

/// One spoken line to add with [`AddSpeech`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechClip {
    /// An audio item of the project, or one of the new assets.
    pub media: MediaId,
    pub start: Time,
    pub name: String,
}

/// Adds `assets` to the media and the whole of each clip's media at its start, as one history
/// entry (`textToSpeech`). The clips go to new audio tracks named `Speech N` at the top of the
/// audio section, a further one whenever two lines would overlap; tracks that were there before
/// are never touched. The ids are fixed, so redo restores the same ones.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (no clips, `start < 0`, a blank
/// name, media that is not audio or has no duration), [`CommandError::MediaNotFound`],
/// [`CommandError::DuplicateMedia`] and [`CommandError::InvalidMedia`].
#[derive(Debug)]
pub struct AddSpeech {
    media: AddMedia,
    clips: Vec<(ClipId, SpeechClip)>,
    tracks: IdPool<TrackId>,
    added: Vec<TrackId>,
}

impl AddSpeech {
    pub fn new(assets: Vec<MediaAsset>, clips: Vec<SpeechClip>) -> Self {
        let mut clips: Vec<_> = clips.into_iter().map(|c| (ClipId::new(), c)).collect();
        clips.sort_by_key(|(_, c)| c.start);
        Self {
            media: AddMedia::new(assets),
            clips,
            tracks: IdPool::default(),
            added: Vec::new(),
        }
    }

    /// The new clips, in time order.
    pub fn clip_ids(&self) -> Vec<ClipId> {
        self.clips.iter().map(|(id, _)| *id).collect()
    }
}

fn speech_clip(project: &Project, id: ClipId, line: &SpeechClip) -> Result<Clip, CommandError> {
    let asset = project
        .media_asset(line.media)
        .ok_or(CommandError::MediaNotFound(line.media))?;
    let duration = asset.info.duration.ok_or(CommandError::InvalidValue)?;
    let name = line.name.trim();
    if asset.kind != MediaKind::Audio || line.start < Time::ZERO || name.is_empty() {
        return Err(CommandError::InvalidValue);
    }
    Ok(Clip::from(ClipFields {
        id,
        name: name.to_owned(),
        start: line.start,
        duration,
        source: ClipSource::media_at(asset.id, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps::default()),
        color: None,
        markers: Vec::new(),
        animations: crate::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    }))
}

impl Command for AddSpeech {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::TextToSpeech
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.clips.is_empty() {
            return Err(CommandError::InvalidValue);
        }
        self.tracks.rewind();
        let mut next = project.clone();
        self.media.apply(&mut next)?;
        let named = next
            .tracks
            .iter()
            .filter(|t| t.name.starts_with("Speech"))
            .count();
        let mut tracks: Vec<Track> = Vec::new();
        for (id, line) in &self.clips {
            let clip = speech_clip(&next, *id, line)?;
            let free = tracks
                .iter()
                .position(|t| is_free(t, clip.start, clip.end(), &[]));
            let lane = free.unwrap_or_else(|| {
                let name = format!("Speech {}", named + tracks.len() + 1);
                let mut track = Track::new(TrackKind::Audio, name);
                track.id = self.tracks.take();
                tracks.push(track);
                tracks.len() - 1
            });
            place_clip(&mut tracks[lane], clip)?;
        }
        let added = tracks.iter().map(|t| t.id).collect();
        let top = section_index(&next, TrackKind::Audio, Some(0));
        next.tracks.splice(top..top, tracks);
        next.validate().map_err(CommandError::InvalidResult)?;
        self.added = added;
        *project = next;
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        project.tracks.retain(|t| !self.added.contains(&t.id));
        self.media.revert(project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::media::samples;

    fn line(asset: &MediaAsset, seconds: i64, name: &str) -> SpeechClip {
        SpeechClip {
            media: asset.id,
            start: Time::from_seconds(seconds),
            name: name.into(),
        }
    }

    /// The names of the clips per audio track, from the top.
    fn lanes(project: &Project) -> Vec<(&str, Vec<&str>)> {
        let audio = project.tracks.iter().filter(|t| t.kind == TrackKind::Audio);
        audio
            .map(|t| {
                let clips = t.clips.iter().map(|c| c.name.as_str()).collect();
                (t.name.as_str(), clips)
            })
            .collect()
    }

    #[test]
    fn lines_go_to_new_tracks_and_a_further_one_where_they_overlap() {
        let mut project = Project::new("Speech");
        project.media = vec![samples::audio(1)];
        let (old, new) = (samples::audio(1), samples::audio(2)); // 3 s each
        let old = MediaAsset {
            id: project.media[0].id,
            ..old
        };
        let lines = vec![
            line(&new, 5, "third"),
            line(&new, 0, "first"),
            line(&old, 2, "second"),
        ];
        let command = AddSpeech::new(vec![new.clone()], lines);
        let ids = command.clip_ids();
        let mut doc = Document::new(project.clone());
        doc.execute(Box::new(command)).unwrap();
        let done = doc.project().clone();
        assert_eq!(done.validate(), Ok(()));
        assert_eq!(done.media, [project.media[0].clone(), new]);
        assert_eq!(
            lanes(&done),
            [
                ("Speech 1", vec!["first", "third"]),
                ("Speech 2", vec!["second"]),
                ("Audio 1", vec![]),
            ]
        );
        let first = done.clip(ids[0]).unwrap().1;
        assert_eq!((first.name.as_str(), first.start), ("first", Time::ZERO));
        assert_eq!(first.duration, Time::from_seconds(3));
        assert_eq!(doc.undo_label(), Some(HistoryLabel::TextToSpeech));

        assert!(doc.undo());
        assert_eq!(doc.project(), &project);
        assert!(doc.redo());
        assert_eq!(doc.project(), &done, "redo gives the same ids");

        // Another run never uses the tracks of the first.
        let again = AddSpeech::new(Vec::new(), vec![line(&project.media[0], 20, "later")]);
        doc.execute(Box::new(again)).unwrap();
        assert_eq!(lanes(doc.project())[0], ("Speech 3", vec!["later"]));
    }

    #[test]
    fn bad_lines_change_nothing() {
        let mut project = Project::new("Speech");
        project.media = vec![samples::audio(1), samples::image(2)];
        let audio = project.media[0].clone();
        let unknown = samples::audio(3);
        let fails = |assets: Vec<MediaAsset>, lines: Vec<SpeechClip>, error: CommandError| {
            let mut edited = project.clone();
            let result = AddSpeech::new(assets, lines).apply(&mut edited);
            assert_eq!(result, Err(error));
            assert_eq!(edited, project);
        };
        fails(vec![], vec![], CommandError::InvalidValue);
        fails(
            vec![],
            vec![line(&audio, -1, "x")],
            CommandError::InvalidValue,
        );
        fails(
            vec![],
            vec![line(&audio, 0, " ")],
            CommandError::InvalidValue,
        );
        fails(
            vec![],
            vec![line(&project.media[1], 0, "x")],
            CommandError::InvalidValue,
        );
        fails(
            vec![],
            vec![line(&audio, 0, "x"), line(&unknown, 0, "y")],
            CommandError::MediaNotFound(unknown.id),
        );
        fails(
            vec![audio.clone()],
            vec![line(&audio, 0, "x")],
            CommandError::DuplicateMedia(audio.id),
        );
    }
}
