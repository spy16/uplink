//! Reading and writing the files themselves, plus the per-machine state that
//! never belongs in git.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{Error, Result};

// ===== public API =====

pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_path_buf(),
        source,
    })
}

/// Atomic: writes a sibling and renames, so a crash mid-write cannot leave a
/// half-written unit — and a watcher sees one event, not two.
pub fn write(path: &Path, body: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        mkdir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let fail = |source| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    std::fs::write(&tmp, body).map_err(fail)?;
    std::fs::rename(&tmp, path).map_err(fail)
}

/// Holds an exclusive lock on `path`, waiting for another process to let go,
/// until the file is dropped.
pub fn lock(path: &Path) -> Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        mkdir(dir)?;
    }
    let fail = |source| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    let file = std::fs::File::create(path).map_err(fail)?;
    file.lock().map_err(fail)?;
    Ok(file)
}

pub fn mkdir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|source| Error::Write {
        path: dir.to_path_buf(),
        source,
    })
}

/// A `slug → number` map, which is all the per-machine state uplink keeps. Hand
/// rolled rather than pulling in a serialiser for one shape; anything
/// unparsable is dropped, because this is a cache and a lost timestamp only
/// costs a unit its place in the queue until you look at it.
pub fn read_map(path: &Path) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return out;
    };
    for chunk in raw.trim().trim_matches(['{', '}']).split(',') {
        let Some((k, v)) = chunk.split_once(':') else {
            continue;
        };
        let k = k.trim().trim_matches('"');
        if let Ok(v) = v.trim().parse()
            && !k.is_empty()
        {
            out.insert(k.to_string(), v);
        }
    }
    out
}

pub fn write_map(path: &Path, map: &BTreeMap<String, i64>) -> Result<()> {
    let body: Vec<String> = map
        .iter()
        .map(|(k, v)| format!("  \"{}\": {v}", k.replace('"', "")))
        .collect();
    write(path, &format!("{{\n{}\n}}\n", body.join(",\n")))
}
