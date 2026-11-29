//! Setting the canvas background (F1.76). Task 0350 added this command: the design
//! (`timeline-editing.md` §4) listed none for it.

use super::{Command, CommandError, HistoryLabel};
use crate::media::MediaKind;
use crate::model::{CanvasBackground, Project};

/// Replaces the canvas background (`setCanvasBackground`). An ADR-0006 gesture for the blur
/// slider and the colour picker (absolute values, replace from base); a pick is one commit.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (a blur amount outside `0..=1`
/// or not finite; an image background whose media is not an image) and
/// [`CommandError::MediaNotFound`] (an image background with media that is not in the project).
/// The background the project already has changes nothing ([`SetCanvasBackground::changes`]).
#[derive(Debug)]
pub struct SetCanvasBackground {
    background: CanvasBackground,
    previous: Option<CanvasBackground>,
}

impl SetCanvasBackground {
    pub fn new(background: CanvasBackground) -> Self {
        Self {
            background,
            previous: None,
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        self.check(project)?;
        Ok(project.background != self.background)
    }

    /// Invariant 7 of `Project::validate` (timeline-editing.md §3.4).
    fn check(&self, project: &Project) -> Result<(), CommandError> {
        match self.background {
            CanvasBackground::Color { .. } => Ok(()),
            CanvasBackground::Blur { amount } if (0.0..=1.0).contains(&amount) => Ok(()),
            CanvasBackground::Blur { .. } => Err(CommandError::InvalidValue),
            CanvasBackground::Image { media } => match project.media_asset(media) {
                None => Err(CommandError::MediaNotFound(media)),
                Some(asset) if asset.kind == MediaKind::Image => Ok(()),
                Some(_) => Err(CommandError::InvalidValue),
            },
        }
    }
}

impl Command for SetCanvasBackground {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetCanvasBackground
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.check(project)?;
        self.previous = Some(std::mem::replace(
            &mut project.background,
            self.background.clone(),
        ));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take() {
            project.background = previous;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::test_support::*;
    use crate::model::Rgba8;
    use crate::{Document, EditPhase, MediaId};

    #[test]
    fn colour_blur_and_image_backgrounds_are_set_and_undone() {
        let p = empty();
        let photo = p.media[2].id;
        for background in [
            CanvasBackground::Color {
                color: Rgba8::rgb(1, 2, 3),
            },
            CanvasBackground::Blur { amount: 0.0 },
            CanvasBackground::Blur { amount: 1.0 },
            CanvasBackground::Image { media: photo },
        ] {
            let after = assert_reversible(&mut SetCanvasBackground::new(background.clone()), &p);
            assert_eq!(after.background, background);
        }
    }

    #[test]
    fn invalid_backgrounds_change_nothing() {
        let p = empty();
        let video = p.media[0].id;
        let missing = MediaId::new();
        let cases = [
            (
                CanvasBackground::Blur { amount: 1.5 },
                CommandError::InvalidValue,
            ),
            (
                CanvasBackground::Blur { amount: -0.1 },
                CommandError::InvalidValue,
            ),
            (
                CanvasBackground::Blur { amount: f32::NAN },
                CommandError::InvalidValue,
            ),
            (
                CanvasBackground::Image { media: video },
                CommandError::InvalidValue,
            ),
            (
                CanvasBackground::Image { media: missing },
                CommandError::MediaNotFound(missing),
            ),
        ];
        for (background, error) in cases {
            assert_eq!(
                try_apply(&p, SetCanvasBackground::new(background.clone())),
                Err(error),
                "{background:?}"
            );
            assert!(SetCanvasBackground::new(background).changes(&p).is_err());
        }
        assert!(
            !SetCanvasBackground::new(CanvasBackground::default())
                .changes(&p)
                .unwrap()
        );
    }

    #[test]
    fn a_blur_slider_drag_is_one_history_entry() {
        let p = empty();
        let mut doc = Document::new(p.clone());
        let blur = |amount| Box::new(SetCanvasBackground::new(CanvasBackground::Blur { amount }));
        for amount in [0.1, 0.4, 0.7] {
            doc.edit(EditPhase::Update, blur(amount)).unwrap();
            assert_eq!(doc.project().background, CanvasBackground::Blur { amount });
        }
        assert!(doc.edit(EditPhase::Update, blur(2.0)).is_err());
        assert_eq!(
            doc.project().background,
            CanvasBackground::Blur { amount: 0.7 }
        );
        doc.edit(EditPhase::Commit, blur(0.5)).unwrap();
        assert_eq!(doc.history_len(), 1);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::SetCanvasBackground));
        assert!(doc.undo());
        assert_eq!(doc.project(), &p);
        doc.edit(EditPhase::Update, blur(0.3)).unwrap();
        assert!(doc.gesture_cancel());
        assert_eq!(doc.project(), &p);
    }
}
