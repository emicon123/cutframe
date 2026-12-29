//! What the tool tests share: a document with two adjacent clips and the bundled packages.

use super::*;

pub(super) fn catalog() -> EffectCatalog {
    crate::effects::load(Some(&crate::effects::repository_dir()))
}

/// Two 5 s colour cards, one after the other on the main track.
pub(super) fn document() -> (Document, ClipId, ClipId) {
    let mut doc = Document::new(Project::new("MCP"));
    let color = NewClipSource::Color {
        color: app_core::Rgba8::rgb(200, 30, 30),
    };
    let add = AddClips::new(vec![color.clone(), color], Placement::Append);
    let ids = add.clip_ids().to_vec();
    doc.execute(Box::new(add)).unwrap();
    (doc, ids[0], ids[1])
}

/// Runs an edit as a tool does and checks that it is one undo step that undoes and redoes cleanly.
pub(super) fn edit(
    doc: &mut Document,
    build: impl FnOnce(&Project) -> Result<Box<dyn Command>, String>,
) -> Result<bool, String> {
    let (before, steps) = (doc.snapshot(), doc.history_len());
    let changed = edit_document(doc, |project| build(project).map(Some))?;
    assert_eq!(doc.history_len(), steps + usize::from(changed));
    if changed {
        let after = doc.snapshot();
        assert!(doc.undo());
        assert_eq!(*doc.snapshot(), *before, "undo restores the project");
        assert!(doc.redo());
        assert_eq!(*doc.snapshot(), *after, "redo repeats the edit");
    }
    Ok(changed)
}

/// The JSON a tool answered with.
pub(super) fn answer(outcome: &ToolOutcome) -> Value {
    let ToolContent::Text { text } = &outcome.content[0] else {
        panic!("not a text answer");
    };
    serde_json::from_str(text).unwrap()
}

/// The error of `result`, which must name `key`.
pub(super) fn assert_names<T>(result: Result<T, String>, key: &str) {
    let error = result.err().expect("an error");
    assert!(error.contains(key), "'{error}' does not name {key}");
}
