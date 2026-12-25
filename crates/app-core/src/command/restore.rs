//! Going back to an earlier version of the whole project (F3.59, design `versions-archive.md`).

use super::{Command, CommandError, CommandScope, HistoryLabel};
use crate::model::Project;

/// Replaces the whole project with another state of it (`restoreVersion`), as one undo step.
///
/// The version comes from an earlier time, so files the user has relinked since would be looked
/// for in their old place. Media and LUTs that both states have (same id, same content) therefore
/// keep the path they have now.
///
/// Fails with [`CommandError::InvalidValue`] when the version belongs to another project.
#[derive(Debug)]
pub struct RestoreVersion {
    /// The version before `apply`, the replaced state after it.
    other: Box<Project>,
}

impl RestoreVersion {
    /// `version` must be valid ([`Project::validate`]), as every loaded project is.
    pub fn new(version: Project) -> Self {
        Self {
            other: Box::new(version),
        }
    }
}

/// Gives the files of `version` the paths they have in `now`.
fn keep_paths(version: &mut Project, now: &Project) {
    for asset in &mut version.media {
        if let Some(current) = now.media_asset(asset.id)
            && current.fingerprint.hash == asset.fingerprint.hash
        {
            asset.path = current.path.clone();
        }
    }
    for lut in &mut version.luts {
        if let Some(current) = now.lut(lut.id) {
            lut.path = current.path.clone();
        }
    }
}

impl Command for RestoreVersion {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RestoreVersion
    }

    fn scope(&self) -> CommandScope {
        CommandScope::Project
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.other.id != project.id {
            return Err(CommandError::InvalidValue);
        }
        keep_paths(&mut self.other, project);
        std::mem::swap(&mut *self.other, project);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        std::mem::swap(&mut *self.other, project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{AddMedia, RenameProject};
    use crate::document::Document;
    use crate::media::{MediaPath, samples};

    fn renamed(project: &Project, name: &str) -> Project {
        let mut project = project.clone();
        project.name = name.to_owned();
        project
    }

    #[test]
    fn restoring_is_one_undo_step() {
        let mut doc = Document::new(Project::new("Now"));
        let before = doc.root_snapshot();
        let version = renamed(&before, "Then");

        doc.execute(Box::new(RestoreVersion::new(version.clone())))
            .unwrap();
        assert_eq!(*doc.root(), version);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RestoreVersion));
        assert!(doc.undo());
        assert_eq!(*doc.root(), *before);
        assert!(doc.redo());
        assert_eq!(*doc.root(), version);

        // Edits made after the restore undo first.
        doc.execute(Box::new(RenameProject::new("Later"))).unwrap();
        assert!(doc.undo());
        assert_eq!(*doc.root(), version);
    }

    #[test]
    fn a_version_of_another_project_is_refused() {
        let mut doc = Document::new(Project::new("Now"));
        assert_eq!(
            doc.execute(Box::new(RestoreVersion::new(Project::new("Other")))),
            Err(CommandError::InvalidValue)
        );
        assert!(!doc.can_undo());
    }

    #[test]
    fn relinked_media_keeps_its_place_and_other_content_does_not() {
        let mut doc = Document::new(Project::new("Now"));
        doc.execute(Box::new(AddMedia::new(vec![
            samples::video(1),
            samples::video(2),
        ])))
        .unwrap();
        let version = Project::clone(doc.root());
        let mut now = version.clone();
        now.media[0].path = MediaPath::absolute("D:\\moved\\a.mp4");
        now.media[1].path = MediaPath::absolute("D:\\other\\b.mp4");
        now.media[1].fingerprint.hash = "ab".repeat(16);

        let mut doc = Document::new(now.clone());
        doc.execute(Box::new(RestoreVersion::new(version.clone())))
            .unwrap();
        assert_eq!(doc.root().media[0].path, now.media[0].path);
        assert_eq!(doc.root().media[1], version.media[1]);
        assert!(doc.undo());
        assert_eq!(*doc.root(), now);
    }
}
