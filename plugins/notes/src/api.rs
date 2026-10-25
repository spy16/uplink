use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use uplink_api::core::note::Note;
use uplink_api::core::workspace::{NOTES, Workspace};
use uplink_api::{Host, Plugin};

pub const ID: &str = "notes";

pub struct Notes;

#[derive(Debug, Clone)]
pub struct NoteView {
    /// The filename stem; stable for the note's life.
    pub id: String,
    pub title: String,
    pub path: PathBuf,
    /// Where it sits under `notes/`.
    pub folder: String,
    /// The whole file, for search.
    pub text: String,
}

/// What links to a note.
#[derive(Debug, Clone)]
pub enum Backlink {
    Note { id: String, title: String },
    Unit { slug: String, title: String },
}

impl Plugin for Notes {
    fn id(&self) -> &'static str {
        ID
    }

    fn watches(&self) -> &[&'static str] {
        &[NOTES]
    }

    /// Notes move as agents file them; the links to them follow.
    fn tick(&self, ws: &Workspace) -> bool {
        ws.repair_links().is_ok_and(|n| n > 0)
    }
}

pub fn list(host: &Host, ws: &str) -> Result<Vec<NoteView>> {
    let w = host.core(ws)?;
    let base = w.root().join(NOTES);
    let mut notes: Vec<NoteView> = w.notes().into_iter().map(|n| view(n, &base)).collect();
    notes.sort_by(|a, b| (&a.folder, &a.title).cmp(&(&b.folder, &b.title)));
    Ok(notes)
}

/// A note's text; `id#heading` is that section alone.
pub fn read(host: &Host, ws: &str, id: &str) -> Result<String> {
    let w = host.core(ws)?;
    let (id, anchor) = id.split_once('#').unwrap_or((id, ""));
    let note = w.note(id)?;
    if anchor.is_empty() {
        return std::fs::read_to_string(&note.path)
            .with_context(|| note.path.display().to_string());
    }
    Ok(note.section(anchor)?)
}

pub fn backlinks(host: &Host, ws: &str, id: &str) -> Result<Vec<Backlink>> {
    let (notes, units) = host.core(ws)?.backlinks(id);
    let notes = notes.into_iter().map(|n| Backlink::Note {
        id: n.id,
        title: n.title,
    });
    let units = units.into_iter().map(|u| Backlink::Unit {
        title: u.title().to_string(),
        slug: u.slug,
    });
    Ok(units.chain(notes).collect())
}

pub fn create(host: &Host, ws: &str, title: &str, body: &str) -> Result<NoteView> {
    let w = host.core(ws)?;
    Ok(view(w.new_note(title, body)?, &w.root().join(NOTES)))
}

/// Appends `body` to a note.
pub fn append(host: &Host, ws: &str, id: &str, body: &str) -> Result<NoteView> {
    let w = host.core(ws)?;
    Ok(view(w.append_note(id, body)?, &w.root().join(NOTES)))
}

/// Writes `text` over a note the editor loaded as `loaded`; refuses when the
/// file has changed since, so an agent's append is never silently lost.
pub fn save(host: &Host, ws: &str, id: &str, loaded: &str, text: &str) -> Result<NoteView> {
    let w = host.core(ws)?;
    if read(host, ws, id)? != loaded {
        bail!("{id} changed on disk; reload it to see the change");
    }
    Ok(view(w.save_note(id, text)?, &w.root().join(NOTES)))
}

pub fn delete(host: &Host, ws: &str, id: &str) -> Result<()> {
    Ok(host.core(ws)?.delete_note(id)?)
}

fn view(n: Note, base: &std::path::Path) -> NoteView {
    let folder = n
        .path
        .parent()
        .and_then(|p| p.strip_prefix(base).ok())
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    NoteView {
        text: std::fs::read_to_string(&n.path).unwrap_or_default(),
        id: n.id,
        title: n.title,
        path: n.path,
        folder,
    }
}
