//! An open project: the current state, its undo/redo history and the open gesture, if any.
//!
//! The revision counter sent to the UI is not kept here: it must stay monotonic across documents
//! for the whole app session, so the shell owns it (ADR-0003 §6).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::command::{Command, CommandError, CommandScope, HistoryLabel, InTimeline};
use crate::model::{ClipId, Project};

/// Maximum number of undo steps kept in memory. A batch or a gesture counts as one.
pub const DEFAULT_HISTORY_LIMIT: usize = 500;

/// Which step of a continuous edit (drag, trim, slider) a command is (ADR-0006 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum EditPhase {
    /// Show this value live; opens a gesture if none is open. Records nothing.
    Update,
    /// Final value: records one history entry. Without an open gesture this is a plain edit
    /// (keyboard nudge, typed value).
    Commit,
}

/// Where the document stands in its history, for "unsaved changes" tracking (ADR-0002 amendment
/// §2). Two equal positions of one document mean the same committed state.
///
/// Every recorded history entry gets a new id; the position is the id of the newest applied entry.
/// Undoing back to a position and redoing forward to it returns the same value, a new edit never
/// does. Gesture updates and cancels record nothing and keep the position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HistoryPosition(u64);

/// The editable document. Owned by one thread; readers get cheap [`Arc`] snapshots.
///
/// Every edit applies its command to a clone of the current state and swaps the clone in only on
/// success, so a failed command leaves the project untouched. Undo and redo mutate in place
/// (copy-on-write via [`Arc::make_mut`]: they clone only while a snapshot is held elsewhere).
///
/// A compound clip can be open (design `compound-group-speed-curves.md` §4.2). Then
/// [`Document::project`], [`Document::snapshot`] and [`Document::committed`] give the project with
/// the tracks of that compound, and commands edit those; [`Document::root`] and its companions
/// always give the whole project. Which compound is open is no edit and is not saved.
#[derive(Debug)]
pub struct Document {
    /// The whole project.
    root: Arc<Project>,
    /// Clip ids from the main timeline to the open compound; empty = the main timeline.
    path: Vec<ClipId>,
    /// `root` opened at `path`; `None` while `path` is empty.
    view: Option<Arc<Project>>,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    history_limit: usize,
    gesture: Option<Gesture>,
    /// Id of the next recorded entry. Ids start at 1; 0 is the initial state.
    next_id: u64,
    /// Position when the undo stack is empty: 0 initially, or the id of the newest entry the
    /// history cap dropped, so undoing everything after a drop never looks like the initial state.
    floor: u64,
}

/// One history entry.
#[derive(Debug)]
struct Entry {
    id: u64,
    command: Box<dyn Command>,
    /// The open path it was made at, which undo and redo open again; `None` for a command on the
    /// whole project, which leaves the path alone.
    path: Option<Vec<ClipId>>,
}

/// An open continuous edit ("replace from base", ADR-0006 §2).
#[derive(Debug)]
struct Gesture {
    /// The whole project before the gesture. Every update and the commit apply to a clone of it.
    base: Arc<Project>,
    /// Kind of the gesture's commands; updates and the commit of another kind are rejected.
    label: HistoryLabel,
}

impl Document {
    pub fn new(project: Project) -> Self {
        Self {
            root: Arc::new(project),
            path: Vec::new(),
            view: None,
            undo: Vec::new(),
            redo: Vec::new(),
            history_limit: DEFAULT_HISTORY_LIMIT,
            gesture: None,
            next_id: 1,
            floor: 0,
        }
    }

    /// The id of the newest applied history entry. Compare with a position taken at save time to
    /// know whether the committed state changed since.
    pub fn position(&self) -> HistoryPosition {
        HistoryPosition(self.undo.last().map_or(self.floor, |e| e.id))
    }

    /// Whether a gesture is open. Its live state is never saved, so an open gesture counts as an
    /// unsaved change.
    pub fn has_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// The current state of the open timeline, including an open gesture's live value. Cheap to
    /// clone and safe to send to other threads.
    pub fn snapshot(&self) -> Arc<Project> {
        Arc::clone(self.view.as_ref().unwrap_or(&self.root))
    }

    /// The project with the tracks of the open timeline.
    pub fn project(&self) -> &Project {
        self.view.as_ref().unwrap_or(&self.root)
    }

    /// [`Document::snapshot`] without an open gesture's live value: the gesture's base. Commits
    /// nothing.
    pub fn committed(&self) -> Arc<Project> {
        match &self.gesture {
            None => self.snapshot(),
            Some(gesture) => gesture
                .base
                .opened_at(&self.path)
                .map_or_else(|| Arc::clone(&gesture.base), Arc::new),
        }
    }

    /// The whole project, whichever compound is open, including an open gesture's live value.
    pub fn root(&self) -> &Project {
        &self.root
    }

    /// [`Document::root`] as a snapshot.
    pub fn root_snapshot(&self) -> Arc<Project> {
        Arc::clone(&self.root)
    }

    /// The state to save: the whole project, with an open gesture's base, so a half-finished
    /// gesture is never written (ADR-0006 §3).
    pub fn root_committed(&self) -> Arc<Project> {
        Arc::clone(self.gesture.as_ref().map_or(&self.root, |g| &g.base))
    }

    /// Clip ids from the main timeline to the open compound; empty = the main timeline.
    pub fn open_path(&self) -> &[ClipId] {
        &self.path
    }

    /// Opens the compound at `path` (absolute; empty = back to the main timeline). No edit.
    /// Returns `false` when it was open already. Fails with [`CommandError::GestureInProgress`]
    /// while a gesture is open and with [`CommandError::ClipNotFound`] when `path` does not lead to a
    /// compound.
    pub fn set_open_path(&mut self, path: Vec<ClipId>) -> Result<bool, CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureInProgress);
        }
        if let Some(&last) = path.last()
            && self.root.nested_timeline(&path).is_none()
        {
            return Err(CommandError::ClipNotFound(last));
        }
        if path == self.path {
            return Ok(false);
        }
        self.path = path;
        self.refresh_view();
        Ok(true)
    }

    /// Runs `edit` with the compound at `path` open, then opens the user's again (or its nearest
    /// parent that is left): for jobs that finish after the user went elsewhere. Fails as
    /// [`Document::set_open_path`], or with the error of `edit`. A gesture `edit` leaves open is
    /// cancelled.
    pub fn at_path<T>(
        &mut self,
        path: &[ClipId],
        edit: impl FnOnce(&mut Self) -> Result<T, CommandError>,
    ) -> Result<T, CommandError> {
        let user = self.path.clone();
        self.set_open_path(path.to_vec())?;
        let result = edit(self);
        self.gesture_cancel();
        self.path = user;
        self.refresh_view();
        result
    }

    /// Brings the view up to date with the root and the path. The part of the path that does not
    /// exist (any more) is dropped.
    fn refresh_view(&mut self) {
        while !self.path.is_empty() && self.root.nested_timeline(&self.path).is_none() {
            self.path.pop();
        }
        self.view = self.root.opened_at(&self.path).map(Arc::new);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Key of the entry the next `undo` reverts.
    pub fn undo_label(&self) -> Option<HistoryLabel> {
        self.undo.last().map(|e| e.command.label())
    }

    /// Key of the entry the next `redo` re-applies.
    pub fn redo_label(&self) -> Option<HistoryLabel> {
        self.redo.last().map(|e| e.command.label())
    }

    /// Keys of every history entry, oldest first: the applied entries, then the undone ones that
    /// `redo` can re-apply. [`Document::history_cursor`] of them are applied.
    pub fn history_labels(&self) -> impl Iterator<Item = HistoryLabel> + '_ {
        let applied = self.undo.iter();
        let undone = self.redo.iter().rev();
        applied.chain(undone).map(|e| e.command.label())
    }

    /// Number of applied history entries: 0 is the oldest state still in the history, and
    /// [`Document::history_len`] means nothing to redo.
    pub fn history_cursor(&self) -> usize {
        self.undo.len()
    }

    /// Number of history entries, applied and undone.
    pub fn history_len(&self) -> usize {
        self.undo.len() + self.redo.len()
    }

    /// Moves through the history until `target` entries are applied: the same as that many
    /// `undo` or `redo` steps, as one call. An open gesture is cancelled first, since its live
    /// value is not a history entry; the jump then starts from the gesture's base.
    ///
    /// Returns `false` if nothing changed (already there, no gesture open). Fails with
    /// [`CommandError::HistoryOutOfRange`] if `target > history_len()`; then nothing changes,
    /// not even the gesture.
    pub fn jump_to(&mut self, target: usize) -> Result<bool, CommandError> {
        let len = self.history_len();
        if target > len {
            return Err(CommandError::HistoryOutOfRange { index: target, len });
        }
        let mut changed = self.gesture_cancel();
        while self.undo.len() > target && self.step_back() {
            changed = true;
        }
        // It returns `false` (and drops the redo stack) only for a buggy command; stop there.
        while self.undo.len() < target && self.step_forward() {
            changed = true;
        }
        self.refresh_view();
        Ok(changed)
    }

    /// Key of the open gesture, if any.
    pub fn gesture_label(&self) -> Option<HistoryLabel> {
        self.gesture.as_ref().map(|g| g.label)
    }

    /// Applies `command` and records it. On error, the project is unchanged.
    ///
    /// Fails with [`CommandError::GestureInProgress`] while a gesture is open.
    pub fn execute(&mut self, command: Box<dyn Command>) -> Result<(), CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureInProgress);
        }
        let (mut command, path) = self.at_open_path(command);
        self.root = Arc::new(applied(&self.root, command.as_mut())?);
        self.record(command, path);
        self.refresh_view();
        Ok(())
    }

    /// `command` made to run on the whole project, and the path of its history entry.
    fn at_open_path(&self, command: Box<dyn Command>) -> (Box<dyn Command>, Option<Vec<ClipId>>) {
        match command.scope() {
            CommandScope::Project => (command, None),
            CommandScope::Timeline if self.path.is_empty() => (command, Some(Vec::new())),
            CommandScope::Timeline => (
                Box::new(InTimeline::new(self.path.clone(), command)),
                Some(self.path.clone()),
            ),
        }
    }

    /// Runs `command` as the given step of a gesture: [`Document::gesture_update`] or
    /// [`Document::gesture_commit`].
    pub fn edit(
        &mut self,
        phase: EditPhase,
        command: Box<dyn Command>,
    ) -> Result<(), CommandError> {
        match phase {
            EditPhase::Update => self.gesture_update(command),
            EditPhase::Commit => self.gesture_commit(command),
        }
    }

    /// Shows `command` live without recording it. Opens a gesture (base = current state) if none is
    /// open, otherwise replaces the previous update: `command` is applied to a clone of the base,
    /// so it must carry absolute values (new start, new value), never deltas.
    ///
    /// On error nothing changes: the previous update stays visible and the gesture stays open (or
    /// is not opened). Fails with [`CommandError::GestureMismatch`] if `command` is a different
    /// kind than the open gesture.
    pub fn gesture_update(&mut self, command: Box<dyn Command>) -> Result<(), CommandError> {
        let base = self.gesture_base(command.as_ref())?;
        let (mut command, _) = self.at_open_path(command);
        let draft = applied(&base, command.as_mut())?;
        if self.gesture.is_none() {
            self.gesture = Some(Gesture {
                base,
                label: command.label(),
            });
        }
        self.root = Arc::new(draft);
        self.refresh_view();
        Ok(())
    }

    /// Applies `command` to the open gesture's base and records it as one history entry, closing
    /// the gesture. Without an open gesture this is [`Document::execute`].
    ///
    /// On error nothing changes and the gesture stays open; the caller commits another value or
    /// calls [`Document::gesture_cancel`].
    pub fn gesture_commit(&mut self, command: Box<dyn Command>) -> Result<(), CommandError> {
        if self.gesture.is_none() {
            return self.execute(command);
        }
        let base = self.gesture_base(command.as_ref())?;
        let (mut command, path) = self.at_open_path(command);
        self.root = Arc::new(applied(&base, command.as_mut())?);
        self.gesture = None;
        self.record(command, path);
        self.refresh_view();
        Ok(())
    }

    /// Restores the open gesture's base and records nothing. Returns `false` if no gesture was
    /// open.
    pub fn gesture_cancel(&mut self) -> bool {
        let Some(gesture) = self.gesture.take() else {
            return false;
        };
        self.root = gesture.base;
        self.refresh_view();
        true
    }

    /// Returns `false` if there was nothing to undo. While a gesture is open, cancels it and does
    /// nothing else (ADR-0006 §3). Opens the timeline the undone edit was made in.
    pub fn undo(&mut self) -> bool {
        if self.gesture_cancel() {
            return true;
        }
        let changed = self.step_back();
        self.refresh_view();
        changed
    }

    /// Returns `false` if there was nothing to redo. While a gesture is open, cancels it and does
    /// nothing else (ADR-0006 §3). Opens the timeline the redone edit was made in.
    pub fn redo(&mut self) -> bool {
        if self.gesture_cancel() {
            return true;
        }
        let changed = self.step_forward();
        self.refresh_view();
        changed
    }

    /// Reverts the newest applied entry and opens its path. The caller refreshes the view.
    fn step_back(&mut self) -> bool {
        let Some(mut entry) = self.undo.pop() else {
            return false;
        };
        entry.command.revert(Arc::make_mut(&mut self.root));
        if let Some(path) = &entry.path {
            self.path.clone_from(path);
        }
        self.redo.push(entry);
        true
    }

    /// Re-applies the newest undone entry and opens its path. The caller refreshes the view.
    fn step_forward(&mut self) -> bool {
        let Some(mut entry) = self.redo.pop() else {
            return false;
        };
        let project = Arc::make_mut(&mut self.root);
        // Redo replays a command on the exact state it was originally applied to, so it cannot
        // fail unless a command is buggy. Drop the redo stack rather than corrupt the project.
        if entry.command.apply(project).is_err() {
            self.redo.clear();
            return false;
        }
        if let Some(path) = &entry.path {
            self.path.clone_from(path);
        }
        self.undo.push(entry);
        true
    }

    /// The state a gesture step applies to: the open gesture's base, or the current state when
    /// `command` opens a new gesture.
    fn gesture_base(&self, command: &dyn Command) -> Result<Arc<Project>, CommandError> {
        match &self.gesture {
            None => Ok(self.root_snapshot()),
            Some(gesture) if gesture.label == command.label() => Ok(Arc::clone(&gesture.base)),
            Some(gesture) => Err(CommandError::GestureMismatch {
                open: gesture.label,
                got: command.label(),
            }),
        }
    }

    /// Pushes an applied command as one history entry with a new id.
    fn record(&mut self, command: Box<dyn Command>, path: Option<Vec<ClipId>>) {
        self.redo.clear();
        let id = self.next_id;
        self.next_id += 1;
        self.undo.push(Entry { id, command, path });
        if self.undo.len() > self.history_limit {
            self.floor = self.undo.remove(0).id;
        }
    }
}

/// `command` applied to a clone of `project`.
fn applied(project: &Project, command: &mut dyn Command) -> Result<Project, CommandError> {
    let mut draft = project.clone();
    command.apply(&mut draft)?;
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{
        AddTrack, Batch, RemoveTrack, RenameProject, RenameTrack, SetProjectSettings,
    };
    use crate::model::{ProjectSettings, TrackId, TrackKind};
    use crate::serialization;

    fn rename(name: &str) -> Box<dyn Command> {
        Box::new(RenameProject::new(name))
    }

    #[test]
    fn execute_undo_redo_round_trip() {
        let mut doc = Document::new(Project::new("Test"));
        let original = doc.snapshot();

        doc.execute(Box::new(AddTrack::new(TrackKind::Text, None)))
            .unwrap();
        doc.execute(rename("Renamed")).unwrap();
        let edited = doc.snapshot();

        assert!(doc.undo());
        assert!(doc.undo());
        assert!(!doc.undo());
        assert_eq!(*doc.snapshot(), *original);

        assert!(doc.redo());
        assert!(doc.redo());
        assert!(!doc.redo());
        assert_eq!(*doc.snapshot(), *edited);
    }

    #[test]
    fn history_labels_follow_the_stacks() {
        let mut doc = Document::new(Project::new("Test"));
        assert_eq!((doc.undo_label(), doc.redo_label()), (None, None));

        doc.execute(Box::new(AddTrack::new(TrackKind::Text, None)))
            .unwrap();
        doc.execute(rename("Renamed")).unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RenameProject));
        assert_eq!(doc.redo_label(), None);

        doc.undo();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::AddTrack));
        assert_eq!(doc.redo_label(), Some(HistoryLabel::RenameProject));
    }

    #[test]
    fn failed_command_changes_nothing() {
        let mut doc = Document::new(Project::new("Test"));
        let before = doc.snapshot();
        assert!(
            doc.execute(Box::new(RemoveTrack::new(TrackId::new())))
                .is_err()
        );
        assert_eq!(*doc.snapshot(), *before);
        assert!(!doc.can_undo());
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("A")).unwrap();
        doc.undo();
        assert!(doc.can_redo());
        doc.execute(rename("B")).unwrap();
        assert!(!doc.can_redo());
    }

    #[test]
    fn snapshots_are_not_affected_by_later_edits() {
        let mut doc = Document::new(Project::new("Test"));
        let snapshot = doc.snapshot();
        doc.execute(rename("Changed")).unwrap();
        doc.undo();
        doc.redo();
        assert_eq!(snapshot.name, "Test");
    }

    #[test]
    fn history_is_capped() {
        let mut doc = Document::new(Project::new("Test"));
        doc.history_limit = 3;
        for i in 0..5 {
            doc.execute(rename(&format!("N{i}"))).unwrap();
        }
        let mut undone = 0;
        while doc.undo() {
            undone += 1;
        }
        assert_eq!(undone, 3);
        assert_eq!(doc.project().name, "N1");
    }

    #[test]
    fn failed_batch_changes_nothing_and_records_nothing() {
        let mut doc = Document::new(Project::new("Test"));
        let before = doc.snapshot();
        let first = before.tracks[0].id;
        let batch = Batch::new(
            HistoryLabel::RemoveTrack,
            vec![
                Box::new(RemoveTrack::new(first)),
                Box::new(RemoveTrack::new(TrackId::new())),
            ],
        );
        assert!(doc.execute(Box::new(batch)).is_err());
        assert_eq!(*doc.snapshot(), *before);
        assert!(!doc.can_undo());
    }

    #[test]
    fn batch_is_one_history_entry() {
        let mut doc = Document::new(Project::new("Test"));
        let before = doc.snapshot();
        let ids: Vec<TrackId> = before
            .tracks
            .iter()
            .map(|t| t.id)
            .filter(|&id| id != before.main_track)
            .collect();
        let batch = Batch::new(
            HistoryLabel::RemoveTrack,
            ids.iter()
                .map(|&id| Box::new(RemoveTrack::new(id)) as Box<dyn Command>)
                .collect(),
        );
        doc.execute(Box::new(batch)).unwrap();
        assert_eq!(doc.project().tracks.len(), 1, "only the main track is left");
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RemoveTrack));

        assert!(doc.undo());
        assert_eq!(*doc.snapshot(), *before);
        assert!(!doc.can_undo());
        assert!(doc.redo());
        assert_eq!(doc.project().tracks.len(), 1);
    }

    #[test]
    fn gesture_updates_and_commit_make_one_undo_entry() {
        let mut doc = Document::new(Project::new("Test"));
        let base = doc.snapshot();

        for name in ["A", "AB", "ABC"] {
            doc.gesture_update(rename(name)).unwrap();
            assert_eq!(doc.project().name, name, "updates are shown live");
            assert!(!doc.can_undo(), "updates record nothing");
        }
        assert_eq!(doc.gesture_label(), Some(HistoryLabel::RenameProject));

        doc.gesture_commit(rename("Final")).unwrap();
        assert_eq!(doc.project().name, "Final");
        assert_eq!(doc.gesture_label(), None);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RenameProject));

        assert!(doc.undo());
        assert_eq!(*doc.snapshot(), *base, "one undo reverts the whole gesture");
        assert!(!doc.can_undo());
        assert!(doc.redo());
        assert_eq!(doc.project().name, "Final");
    }

    #[test]
    fn commit_without_a_gesture_is_a_plain_execute() {
        let mut doc = Document::new(Project::new("Test"));
        doc.edit(EditPhase::Commit, rename("Typed")).unwrap();
        assert_eq!(doc.project().name, "Typed");
        assert_eq!(doc.gesture_label(), None);
        assert!(doc.undo());
        assert_eq!(doc.project().name, "Test");
    }

    #[test]
    fn edit_phase_dispatches_to_the_gesture_api() {
        let mut doc = Document::new(Project::new("Test"));
        doc.edit(EditPhase::Update, rename("Live")).unwrap();
        assert_eq!(doc.gesture_label(), Some(HistoryLabel::RenameProject));
        doc.edit(EditPhase::Commit, rename("Done")).unwrap();
        assert_eq!(doc.gesture_label(), None);
        assert_eq!(doc.project().name, "Done");
    }

    #[test]
    fn cancel_restores_the_base_exactly() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("Before")).unwrap();
        doc.undo();
        let base = doc.snapshot();

        doc.gesture_update(rename("A")).unwrap();
        doc.gesture_update(rename("B")).unwrap();
        assert!(doc.gesture_cancel());
        assert_eq!(*doc.snapshot(), *base);
        assert!(
            Arc::ptr_eq(&doc.snapshot(), &base),
            "the base itself is restored"
        );
        assert_eq!(doc.gesture_label(), None);
        assert!(!doc.can_undo());
        assert!(doc.can_redo(), "a cancelled gesture keeps the redo stack");
        assert!(!doc.gesture_cancel(), "nothing left to cancel");
    }

    #[test]
    fn execute_is_rejected_while_a_gesture_is_open() {
        let mut doc = Document::new(Project::new("Test"));
        doc.gesture_update(rename("Live")).unwrap();
        let live = doc.snapshot();
        assert_eq!(
            doc.execute(Box::new(AddTrack::new(TrackKind::Text, None))),
            Err(CommandError::GestureInProgress)
        );
        assert_eq!(*doc.snapshot(), *live);
        assert!(!doc.can_undo());
    }

    #[test]
    fn undo_and_redo_during_a_gesture_only_cancel_it() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("One")).unwrap();
        doc.execute(rename("Two")).unwrap();
        doc.undo();
        let base = doc.snapshot();

        doc.gesture_update(rename("Live")).unwrap();
        assert!(doc.undo());
        assert_eq!(*doc.snapshot(), *base, "undo cancelled the gesture only");
        assert_eq!(doc.undo_label(), Some(HistoryLabel::RenameProject));
        assert!(doc.can_redo());

        doc.gesture_update(rename("Live")).unwrap();
        assert!(doc.redo());
        assert_eq!(*doc.snapshot(), *base, "redo cancelled the gesture only");
        assert!(doc.can_redo());

        // The history is intact: the next undo and redo work as before the gesture.
        assert!(doc.redo());
        assert_eq!(doc.project().name, "Two");
        assert!(doc.undo());
        assert!(doc.undo());
        assert_eq!(doc.project().name, "Test");
    }

    #[test]
    fn a_different_command_kind_is_rejected_during_a_gesture() {
        let mut doc = Document::new(Project::new("Test"));
        let track = doc.project().tracks[0].id;
        doc.gesture_update(rename("Live")).unwrap();
        let live = doc.snapshot();
        let expected = Err(CommandError::GestureMismatch {
            open: HistoryLabel::RenameProject,
            got: HistoryLabel::RenameTrack,
        });

        assert_eq!(
            doc.gesture_update(Box::new(RenameTrack::new(track, "X"))),
            expected
        );
        assert_eq!(
            doc.gesture_commit(Box::new(RenameTrack::new(track, "X"))),
            expected
        );
        assert_eq!(*doc.snapshot(), *live);
        assert_eq!(doc.gesture_label(), Some(HistoryLabel::RenameProject));
    }

    #[test]
    fn failed_gesture_steps_change_nothing() {
        let mut doc = Document::new(Project::new("Test"));
        let base = doc.snapshot();

        // A failing first update does not open a gesture.
        assert_eq!(
            doc.gesture_update(rename(" ")),
            Err(CommandError::EmptyName)
        );
        assert_eq!(doc.gesture_label(), None);
        assert_eq!(*doc.snapshot(), *base);

        // A failing later update keeps the previous live value; a failing commit keeps the gesture.
        doc.gesture_update(rename("Live")).unwrap();
        assert_eq!(doc.gesture_update(rename("")), Err(CommandError::EmptyName));
        assert_eq!(doc.project().name, "Live");
        assert_eq!(doc.gesture_commit(rename("")), Err(CommandError::EmptyName));
        assert_eq!(doc.project().name, "Live");
        assert_eq!(doc.gesture_label(), Some(HistoryLabel::RenameProject));
        assert!(!doc.can_undo());

        assert!(doc.gesture_cancel());
        assert_eq!(*doc.snapshot(), *base);
    }

    #[test]
    fn saving_during_a_gesture_writes_the_base() {
        let mut doc = Document::new(Project::new("Saved"));
        let base = doc.snapshot();
        doc.gesture_update(rename("Half-finished")).unwrap();

        let saved = serialization::from_json(&serialization::to_json(&doc.committed())).unwrap();
        assert_eq!(saved, *base);
        assert_eq!(
            doc.project().name,
            "Half-finished",
            "saving commits nothing"
        );
        assert_eq!(doc.gesture_label(), Some(HistoryLabel::RenameProject));
        assert!(!doc.can_undo());

        doc.gesture_commit(rename("Committed")).unwrap();
        assert_eq!(doc.committed().name, "Committed");
    }

    #[test]
    fn history_limit_counts_a_gesture_as_one_entry() {
        let mut doc = Document::new(Project::new("Test"));
        doc.history_limit = 3;
        for i in 0..5 {
            for step in 0..10 {
                doc.gesture_update(rename(&format!("G{i}.{step}"))).unwrap();
            }
            doc.gesture_commit(rename(&format!("G{i}"))).unwrap();
        }
        let mut undone = 0;
        while doc.undo() {
            undone += 1;
        }
        assert_eq!(undone, 3);
        assert_eq!(doc.project().name, "G1");
    }

    #[test]
    fn undo_back_to_a_position_returns_it() {
        let mut doc = Document::new(Project::new("Test"));
        let initial = doc.position();
        doc.execute(rename("A")).unwrap();
        let saved = doc.position();
        assert_ne!(saved, initial);

        doc.execute(rename("B")).unwrap();
        assert_ne!(doc.position(), saved);
        doc.undo();
        assert_eq!(
            doc.position(),
            saved,
            "undo back to the saved point is clean"
        );
        doc.undo();
        assert_eq!(doc.position(), initial);
        doc.redo();
        assert_eq!(doc.position(), saved, "redo returns the same position");
    }

    #[test]
    fn a_new_edit_after_undo_gets_a_new_position() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("A")).unwrap();
        let first = doc.position();
        doc.undo();
        doc.execute(rename("A")).unwrap();
        assert_ne!(doc.position(), first, "same state, different history entry");
    }

    #[test]
    fn failed_edits_keep_the_position() {
        let mut doc = Document::new(Project::new("Test"));
        let before = doc.position();
        assert!(doc.execute(rename(" ")).is_err());
        assert!(!doc.undo());
        assert!(!doc.redo());
        assert_eq!(doc.position(), before);
    }

    #[test]
    fn capped_history_never_returns_to_the_initial_position() {
        let mut doc = Document::new(Project::new("Test"));
        doc.history_limit = 3;
        let initial = doc.position();
        let mut seen = vec![initial];
        for i in 0..5 {
            doc.execute(rename(&format!("N{i}"))).unwrap();
            seen.push(doc.position());
        }
        while doc.undo() {}
        assert_ne!(doc.position(), initial);
        assert_eq!(
            doc.position(),
            seen[2],
            "the state after the newest dropped entry"
        );
        while doc.redo() {}
        assert_eq!(doc.position(), seen[5]);
    }

    #[test]
    fn gestures_change_the_position_only_on_commit() {
        let mut doc = Document::new(Project::new("Test"));
        let before = doc.position();
        assert!(!doc.has_gesture());

        doc.gesture_update(rename("A")).unwrap();
        doc.gesture_update(rename("AB")).unwrap();
        assert!(doc.has_gesture());
        assert_eq!(doc.position(), before, "updates record nothing");
        assert!(doc.gesture_cancel());
        assert!(!doc.has_gesture());
        assert_eq!(doc.position(), before, "cancel records nothing");

        doc.gesture_update(rename("A")).unwrap();
        doc.gesture_commit(rename("Final")).unwrap();
        assert!(!doc.has_gesture());
        assert_ne!(doc.position(), before);
        doc.undo();
        assert_eq!(doc.position(), before);
    }

    #[test]
    fn history_lists_applied_then_undone_entries() {
        let mut doc = Document::new(Project::new("Test"));
        assert_eq!(doc.history_labels().count(), 0);
        assert_eq!((doc.history_cursor(), doc.history_len()), (0, 0));

        doc.execute(Box::new(AddTrack::new(TrackKind::Text, None)))
            .unwrap();
        doc.execute(rename("A")).unwrap();
        doc.execute(Box::new(SetProjectSettings::new(ProjectSettings {
            width: 1280,
            ..doc.project().settings
        })))
        .unwrap();
        doc.undo();
        doc.undo();

        let labels: Vec<_> = doc.history_labels().collect();
        assert_eq!(
            labels,
            [
                HistoryLabel::AddTrack,
                HistoryLabel::RenameProject,
                HistoryLabel::SetProjectSettings
            ]
        );
        assert_eq!((doc.history_cursor(), doc.history_len()), (1, 3));

        doc.gesture_update(rename("Live")).unwrap();
        assert_eq!(doc.history_len(), 3, "a gesture is not an entry");
        doc.gesture_commit(rename("Done")).unwrap();
        let labels: Vec<_> = doc.history_labels().collect();
        assert_eq!(
            labels,
            [HistoryLabel::AddTrack, HistoryLabel::RenameProject]
        );
        assert_eq!(
            doc.history_cursor(),
            2,
            "a new edit drops the undone entries"
        );
    }

    #[test]
    fn jump_to_moves_back_and_forward() {
        let mut doc = Document::new(Project::new("Test"));
        let mut states = vec![doc.snapshot()];
        let mut positions = vec![doc.position()];
        for name in ["A", "B", "C"] {
            doc.execute(rename(name)).unwrap();
            states.push(doc.snapshot());
            positions.push(doc.position());
        }

        for (target, changed) in [(1, true), (3, true), (0, true), (2, true), (2, false)] {
            assert_eq!(doc.jump_to(target), Ok(changed), "target {target}");
            assert_eq!(*doc.snapshot(), *states[target]);
            assert_eq!(doc.position(), positions[target]);
            assert_eq!(doc.history_cursor(), target);
            assert_eq!(doc.history_len(), 3, "jumps keep every entry");
        }
    }

    #[test]
    fn jump_out_of_range_changes_nothing() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("A")).unwrap();
        doc.gesture_update(rename("Live")).unwrap();
        assert_eq!(
            doc.jump_to(2),
            Err(CommandError::HistoryOutOfRange { index: 2, len: 1 })
        );
        assert_eq!(doc.project().name, "Live");
        assert!(doc.has_gesture(), "the gesture stays open");
    }

    #[test]
    fn jump_cancels_an_open_gesture_first() {
        let mut doc = Document::new(Project::new("Test"));
        doc.execute(rename("A")).unwrap();
        doc.execute(rename("B")).unwrap();

        doc.gesture_update(rename("Live")).unwrap();
        assert!(doc.jump_to(2).unwrap(), "cancelling is a change");
        assert!(!doc.has_gesture());
        assert_eq!(doc.project().name, "B");

        doc.gesture_update(rename("Live")).unwrap();
        assert!(doc.jump_to(0).unwrap());
        assert!(!doc.has_gesture());
        assert_eq!(doc.project().name, "Test");
        assert_eq!(doc.history_len(), 2, "the gesture recorded nothing");
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        #[derive(Debug, Clone)]
        enum Op {
            Rename(String),
            AddTrack,
            RemoveTrack(usize),
            Update {
                track: bool,
                name: String,
            },
            Commit {
                track: bool,
                name: String,
            },
            Cancel,
            Undo,
            Redo,
            /// Target as a fraction of the history length (0..=8 → 0..=len), sometimes beyond it.
            Jump(usize),
        }

        fn name() -> impl Strategy<Value = String> {
            // Includes blank names, which commands reject.
            "[ab ]{0,2}"
        }

        fn op() -> impl Strategy<Value = Op> {
            prop_oneof![
                name().prop_map(Op::Rename),
                Just(Op::AddTrack),
                (0usize..4).prop_map(Op::RemoveTrack),
                (any::<bool>(), name()).prop_map(|(track, name)| Op::Update { track, name }),
                (any::<bool>(), name()).prop_map(|(track, name)| Op::Commit { track, name }),
                Just(Op::Cancel),
                Just(Op::Undo),
                Just(Op::Redo),
                (0usize..10).prop_map(Op::Jump),
            ]
        }

        /// A gesture-capable command with an absolute value: rename the project or the first track.
        fn gesture_command(project: &Project, track: bool, name: String) -> Box<dyn Command> {
            match project.tracks.first() {
                Some(t) if track => Box::new(RenameTrack::new(t.id, name)),
                _ => Box::new(RenameProject::new(name)),
            }
        }

        /// Records the document's state and position as a new history entry after the cursor.
        fn record(
            doc: &Document,
            states: &mut Vec<Arc<Project>>,
            positions: &mut Vec<HistoryPosition>,
            cursor: &mut usize,
        ) {
            states.truncate(*cursor + 1);
            positions.truncate(*cursor + 1);
            assert!(
                !positions.contains(&doc.position()),
                "a new entry reused a position"
            );
            states.push(doc.snapshot());
            positions.push(doc.position());
            *cursor = states.len() - 1;
        }

        proptest! {
            /// Checks the document against a reference model: a list of committed states with a
            /// cursor, plus the open gesture's base and kind.
            #[test]
            fn history_matches_a_reference_model(ops in prop::collection::vec(op(), 0..60)) {
                let mut doc = Document::new(Project::new("Start"));
                let mut states = vec![doc.snapshot()];
                // History position of each committed state; distinct for distinct entries.
                let mut positions = vec![doc.position()];
                let mut cursor = 0;
                let mut gesture: Option<HistoryLabel> = None;

                for op in ops {
                    match op {
                        Op::Rename(name) => {
                            let result = doc.execute(Box::new(RenameProject::new(name)));
                            if gesture.is_some() {
                                prop_assert_eq!(result, Err(CommandError::GestureInProgress));
                            } else if result.is_ok() {
                                record(&doc, &mut states, &mut positions, &mut cursor);
                            }
                        }
                        Op::AddTrack => {
                            let result =
                                doc.execute(Box::new(AddTrack::new(TrackKind::Video, None)));
                            prop_assert_eq!(result.is_ok(), gesture.is_none());
                            if result.is_ok() {
                                record(&doc, &mut states, &mut positions, &mut cursor);
                            }
                        }
                        Op::RemoveTrack(index) => {
                            let id = doc.project().tracks.get(index).map_or_else(TrackId::new, |t| t.id);
                            if doc.execute(Box::new(RemoveTrack::new(id))).is_ok() {
                                prop_assert!(gesture.is_none());
                                record(&doc, &mut states, &mut positions, &mut cursor);
                            }
                        }
                        Op::Update { track, name } => {
                            let command = gesture_command(&doc.committed(), track, name);
                            let label = command.label();
                            if doc.gesture_update(command).is_ok() {
                                prop_assert!(gesture.is_none_or(|open| open == label));
                                gesture = Some(label);
                            }
                        }
                        Op::Commit { track, name } => {
                            let command = gesture_command(&doc.committed(), track, name);
                            let label = command.label();
                            if doc.gesture_commit(command).is_ok() {
                                prop_assert!(gesture.is_none_or(|open| open == label));
                                gesture = None;
                                record(&doc, &mut states, &mut positions, &mut cursor);
                            }
                        }
                        Op::Cancel => {
                            prop_assert_eq!(doc.gesture_cancel(), gesture.take().is_some());
                        }
                        Op::Undo => {
                            let undone = doc.undo();
                            if gesture.take().is_some() {
                                prop_assert!(undone);
                            } else {
                                prop_assert_eq!(undone, cursor > 0);
                                if undone {
                                    cursor -= 1;
                                }
                            }
                        }
                        Op::Redo => {
                            let redone = doc.redo();
                            if gesture.take().is_some() {
                                prop_assert!(redone);
                            } else {
                                prop_assert_eq!(redone, cursor + 1 < states.len());
                                if redone {
                                    cursor += 1;
                                }
                            }
                        }
                        Op::Jump(step) => {
                            let len = states.len() - 1;
                            let target = step * len / 8;
                            let result = doc.jump_to(target);
                            if target > len {
                                prop_assert_eq!(
                                    result,
                                    Err(CommandError::HistoryOutOfRange { index: target, len })
                                );
                            } else {
                                let had_gesture = gesture.take().is_some();
                                prop_assert_eq!(result, Ok(had_gesture || target != cursor));
                                cursor = target;
                            }
                        }
                    }

                    prop_assert_eq!(doc.history_len(), states.len() - 1);
                    prop_assert_eq!(doc.history_cursor(), cursor);
                    prop_assert_eq!(doc.gesture_label(), gesture);
                    prop_assert_eq!(doc.has_gesture(), gesture.is_some());
                    prop_assert_eq!(doc.position(), positions[cursor]);
                    prop_assert_eq!(&*doc.committed(), &*states[cursor]);
                    if gesture.is_none() {
                        prop_assert_eq!(&*doc.snapshot(), &*states[cursor]);
                    }
                    prop_assert_eq!(doc.can_undo(), cursor > 0);
                    prop_assert_eq!(doc.can_redo(), cursor + 1 < states.len());
                }

                // Undoing everything returns to the start.
                while doc.undo() {}
                prop_assert_eq!(&*doc.snapshot(), &*states[0]);
            }

            /// A jump ends where the same number of single undo or redo steps ends: same project,
            /// same position, same history.
            #[test]
            fn jump_equals_repeated_undo_redo(
                names in prop::collection::vec("[a-c]{1,2}", 0..12),
                undone in 0usize..12,
                target in 0usize..12,
                gesture in any::<bool>(),
            ) {
                let mut doc = Document::new(Project::new("Start"));
                for name in &names {
                    doc.execute(rename(name)).unwrap();
                }
                for _ in 0..undone {
                    doc.undo();
                }
                if gesture {
                    doc.gesture_update(rename("Live")).unwrap();
                }
                let start = doc.history_cursor();
                let target = target.min(doc.history_len());

                doc.jump_to(target).unwrap();
                let jumped = (doc.snapshot(), doc.position(), doc.history_labels().collect::<Vec<_>>());
                prop_assert!(!doc.has_gesture());

                // Back to the start, then step: undo/redo first cancel the gesture (one extra step).
                doc.jump_to(start).unwrap();
                if gesture {
                    doc.gesture_update(rename("Live")).unwrap();
                    prop_assert!(doc.undo());
                }
                for _ in target..start {
                    prop_assert!(doc.undo());
                }
                for _ in start..target {
                    prop_assert!(doc.redo());
                }
                prop_assert_eq!(&*doc.snapshot(), &*jumped.0);
                prop_assert_eq!(doc.position(), jumped.1);
                prop_assert_eq!(doc.history_labels().collect::<Vec<_>>(), jumped.2);
                prop_assert_eq!(doc.history_cursor(), target);
            }
        }
    }

    /// Clips of `after` that are no copies of a clip in `before`.
    fn copies(before: &Project, after: &Project) -> usize {
        let same = |c: &crate::Clip| {
            before
                .clip(c.id)
                .is_some_and(|(_, b)| b.shares_fields_with(c))
        };
        after.clips().filter(|c| !same(c)).count()
    }

    #[test]
    fn the_history_shares_the_clips_an_edit_does_not_change() {
        use crate::command::{DeleteClips, Edge, SplitClips, TrimClip};

        let project = crate::testing::long_project::long_project(500);
        // A clip in the middle of the magnetic track, so the edits move hundreds of others.
        let main = project.main().unwrap();
        let clip = main.clips[main.clips.len() / 2..]
            .iter()
            .find(|c| c.link.is_none() && c.transition.is_none())
            .unwrap();
        let middle = clip.start + crate::Time(clip.duration.flicks() / 2);
        let edits: [(Box<dyn Command>, usize); 3] = [
            (Box::new(TrimClip::new(clip.id, Edge::End, middle, true)), 1),
            (Box::new(SplitClips::new(vec![clip.id], middle)), 2),
            (Box::new(DeleteClips::new(vec![clip.id], true)), 0),
        ];
        let mut doc = Document::new(project.clone());
        for (command, changed) in edits {
            let before = doc.snapshot();
            let label = command.label();
            doc.execute(command).unwrap();
            let after = doc.snapshot();
            // A shortened transition of a neighbour also counts.
            let rewritten = copies(&before, &after);
            assert!(
                (changed..=changed + 2).contains(&rewritten),
                "{label:?} copied {rewritten} clips"
            );

            // Undo puts back the tracks its entry kept: the same clips, not equal ones.
            doc.undo();
            assert_eq!(copies(&before, doc.project()), 0);
            assert_eq!(*doc.project(), *before);
            doc.redo();
            assert_eq!(*doc.project(), *after);
            doc.undo();
        }
    }
}
