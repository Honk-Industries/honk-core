//! What he says to a thread while something works on it. Only the worker writes the journal, so his
//! words wait beside it, a file for each, until the worker reads them between two steps.
//!
//! No lock is needed. Whoever leaves a note looks afterwards whether there still is a worker, and a
//! worker looks for notes once more after giving the thread back: one of the two sees the other.
//! A note is taken by renaming it, which only one can do, so it is either read or taken back.

use crate::durability::{plain_file, random_hex};
use crate::journal::{Speaker, Thread};
use crate::picture::Picture;
use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    /// The name of its file, which sorts by time.
    #[serde(skip_deserializing, default)]
    pub id: String,
    pub text: String,
    /// Not before the work is done. Otherwise before its next step.
    pub later: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Speaker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piped: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    /// How many records the thread had when this was said, if the application said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
}

const TAKEN: &str = "taken";

fn folder(dir: &Path) -> PathBuf {
    dir.join("notes")
}

fn bad(e: std::io::Error) -> String {
    format!("notes: {e}")
}

/// Leave one. Its id.
pub fn leave(dir: &Path, note: &Note) -> Result<String, String> {
    let to = folder(dir);
    DirBuilder::new().recursive(true).mode(0o700).create(&to).map_err(bad)?;
    let id = format!("{:013}-{}", UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis()), random_hex()?);
    let part = to.join(format!("{id}.part"));
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part).map_err(bad)?;
    f.write_all(serde_json::to_string(note).map_err(|e| e.to_string())?.as_bytes()).map_err(bad)?;
    fs::rename(&part, to.join(&id)).map_err(bad)?;
    Ok(id)
}

fn names(dir: &Path) -> Vec<String> {
    let all = fs::read_dir(folder(dir)).into_iter().flatten().flatten();
    let mut all: Vec<String> = all.filter_map(|e| e.file_name().into_string().ok()).collect();
    all.sort();
    all
}

/// Those that nobody has read, the oldest first. A worker that crashed may have taken one and not
/// put it on record: with the thread, and only while nothing works on it, that one counts too.
pub fn waiting(dir: &Path, idle: Option<&Thread>) -> Vec<Note> {
    let read = |name: String| {
        let id = match (name.strip_suffix(".taken"), idle) {
            (Some(id), Some(t)) if !t.has_note(id) => id.to_string(),
            _ if name.contains('.') => return None,
            _ => name.clone(),
        };
        let raw = plain_file(&folder(dir).join(name), OpenOptions::new().read(true)).ok()?;
        let note: Note = serde_json::from_reader(raw).ok()?;
        Some(Note { id, ..note })
    };
    names(dir).into_iter().filter_map(read).collect()
}

/// `false`: it was read already.
pub fn take_back(dir: &Path, id: &str) -> Result<bool, String> {
    match fs::remove_file(folder(dir).join(id)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(bad(e)),
    }
}

/// For the worker: the next one, with `done` also one that waits for the end of the work. Once it
/// is on record it is to be `forget`-ed.
pub fn take(dir: &Path, done: bool, t: &Thread) -> Result<Option<Note>, String> {
    recover(dir, t)?;
    let at = folder(dir);
    let mut all = waiting(dir, None);
    // What was meant for this work comes before what was meant for after it.
    all.sort_by_key(|n| n.later);
    for note in all.into_iter().filter(|n| done || !n.later) {
        match fs::rename(at.join(&note.id), at.join(&note.id).with_extension(TAKEN)) {
            Ok(()) => return Ok(Some(note)),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(bad(e)),
        }
    }
    Ok(None)
}

/// After a crash, for whoever has the thread to himself: a note that was taken and is not on record
/// waits again.
pub fn recover(dir: &Path, t: &Thread) -> Result<(), String> {
    let at = folder(dir);
    for name in names(dir) {
        if let Some(id) = name.strip_suffix(".taken") {
            if t.has_note(id) { fs::remove_file(at.join(&name)) } else { fs::rename(at.join(&name), at.join(id)) }
                .map_err(bad)?;
        }
    }
    Ok(())
}

pub fn forget(dir: &Path, id: &str) {
    // If this fails, the next one who takes a note sees that it is on record.
    let _ = fs::remove_file(folder(dir).join(id).with_extension(TAKEN));
}
