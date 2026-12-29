//! The YouTube texts of the project (F4.20, design `mcp-server.md` §6.3).

use super::{Command, CommandError, HistoryLabel};
use crate::metadata::{MetadataPatch, ProjectMetadata};
use crate::model::Project;

/// Sets some or all of the title, description, hashtags and chapters (`setProjectMetadata`), as
/// one undo step. The values are tidied first ([`ProjectMetadata::patched`]).
///
/// Fails, changing nothing, with [`CommandError::InvalidMetadata`].
#[derive(Debug)]
pub struct SetProjectMetadata {
    patch: MetadataPatch,
    previous: Option<ProjectMetadata>,
}

impl SetProjectMetadata {
    pub fn new(patch: MetadataPatch) -> Self {
        Self {
            patch,
            previous: None,
        }
    }

    fn result(&self, project: &Project) -> Result<ProjectMetadata, CommandError> {
        project
            .metadata
            .patched(self.patch.clone())
            .map_err(CommandError::InvalidMetadata)
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(self.result(project)? != project.metadata)
    }
}

impl Command for SetProjectMetadata {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetProjectMetadata
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let new = self.result(project)?;
        self.previous = Some(std::mem::replace(&mut project.metadata, new));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(previous) = self.previous.take() {
            project.metadata = previous;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CombineClips;
    use crate::command::test_support::*;
    use crate::metadata::{Chapter, MetadataError};
    use crate::{Document, Time};

    fn patch(title: &str) -> MetadataPatch {
        MetadataPatch {
            title: Some(title.into()),
            chapters: Some(vec![Chapter {
                start: Time::ZERO,
                title: "Intro".into(),
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn texts_are_set_and_undone_in_one_step() {
        let p = empty();
        let after = assert_reversible(&mut SetProjectMetadata::new(patch(" Trip ")), &p);
        assert_eq!(after.metadata.title, "Trip");
        assert_eq!(after.metadata.chapters.len(), 1);
        assert_eq!(after.validate(), Ok(()));

        assert!(
            !SetProjectMetadata::new(patch("Trip "))
                .changes(&after)
                .unwrap()
        );
        assert!(
            SetProjectMetadata::new(patch("Other"))
                .changes(&after)
                .unwrap()
        );
        let long = SetProjectMetadata::new(patch(&"x".repeat(101)));
        let error = || CommandError::InvalidMetadata(MetadataError::TitleTooLong);
        assert_eq!(long.changes(&after), Err(error()));
        assert_eq!(try_apply(&after, long), Err(error()));
    }

    #[test]
    fn texts_set_inside_a_compound_belong_to_the_project() {
        let (p, ids) = three_on_main();
        let mut doc = Document::new(p);
        let combine = CombineClips::new(ids[..2].to_vec(), "Scene");
        let compound = combine.clip_id();
        doc.execute(Box::new(combine)).unwrap();
        assert!(doc.set_open_path(vec![compound]).unwrap());
        doc.execute(Box::new(SetProjectMetadata::new(patch("Trip"))))
            .unwrap();
        assert_eq!(doc.root().metadata.title, "Trip");
        assert_eq!(doc.project().metadata.title, "Trip");
        assert!(doc.undo());
        assert!(doc.root().metadata.is_empty());
    }
}
