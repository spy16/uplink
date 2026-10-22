//! What a workspace teaches its agents: a `CLAUDE.md` at the root and uplink's
//! skills under `.claude/skills/`, both found by Claude Code walking up from
//! wherever an agent starts.

use std::path::{Path, PathBuf};

use crate::{Error, Result, store};

// ===== constants =====

const INSTRUCTIONS: &str = "CLAUDE.md";
const INSTRUCTIONS_BODY: &str = include_str!("../assets/workspace/CLAUDE.md");
const SKILLS_DIR: &str = ".claude/skills";
/// The prefix that marks a skill folder as uplink's to rewrite or remove.
const OWNED: &str = "uplink-";
const SKILL_FILE: &str = "SKILL.md";
const SKILLS: &[(&str, &str)] = &[
    (
        "uplink-pr",
        include_str!("../assets/workspace/skills/uplink-pr/SKILL.md"),
    ),
    (
        "uplink-pr-feedback",
        include_str!("../assets/workspace/skills/uplink-pr-feedback/SKILL.md"),
    ),
    (
        "uplink-note",
        include_str!("../assets/workspace/skills/uplink-note/SKILL.md"),
    ),
];

// ===== public API =====

/// Writes the workspace's `CLAUDE.md` unless something is already there —
/// after that it is the person's, so nothing rewrites it.
pub fn instruct(root: &Path) -> Result<Option<PathBuf>> {
    if root.join(INSTRUCTIONS).symlink_metadata().is_ok() {
        return Ok(None);
    }
    store::write(&root.join(INSTRUCTIONS), INSTRUCTIONS_BODY)?;
    Ok(Some(PathBuf::from(INSTRUCTIONS)))
}

/// Makes every `uplink-*` skill equal to what this build ships, plus `extra`
/// from the plugins switched on, removing any other. Returns what it wrote or
/// removed, relative to `root`.
pub fn ensure(root: &Path, extra: &[(&str, &str)]) -> Result<Vec<PathBuf>> {
    let skills: Vec<(&str, &str)> = SKILLS.iter().chain(extra).copied().collect();
    let dir = root.join(SKILLS_DIR);
    let mut changed = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let shipped = skills.iter().any(|(s, _)| *s == name);
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if !name.starts_with(OWNED) || (shipped && is_dir) {
                continue;
            }
            let path = e.path();
            if is_dir {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            }
            .map_err(|source| Error::Write {
                path: path.clone(),
                source,
            })?;
            if !shipped {
                changed.push(Path::new(SKILLS_DIR).join(name));
            }
        }
    }

    for (skill, body) in skills {
        let rel = Path::new(SKILLS_DIR).join(skill).join(SKILL_FILE);
        if store::read(&root.join(&rel)).ok().as_deref() != Some(body) {
            store::write(&root.join(&rel), body)?;
            changed.push(rel);
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uplink-skills-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn skills_are_uplinks_and_instructions_are_the_persons() {
        let root = scratch("own");
        assert!(instruct(&root).unwrap().is_some());
        assert_eq!(ensure(&root, &[]).unwrap().len(), SKILLS.len());
        assert!(
            ensure(&root, &[]).unwrap().is_empty(),
            "a second pass writes nothing"
        );

        std::fs::write(root.join(INSTRUCTIONS), "mine").unwrap();
        assert!(instruct(&root).unwrap().is_none());
        assert_eq!(
            std::fs::read_to_string(root.join(INSTRUCTIONS)).unwrap(),
            "mine"
        );

        let skills = root.join(SKILLS_DIR);
        let pr = skills.join("uplink-pr").join(SKILL_FILE);
        std::fs::write(&pr, "edited").unwrap();
        std::fs::create_dir_all(skills.join("uplink-gone")).unwrap();
        std::fs::write(skills.join("uplink-stray"), "a file").unwrap();
        std::fs::create_dir_all(skills.join("deploy")).unwrap();

        assert_eq!(ensure(&root, &[]).unwrap().len(), 3);
        assert_ne!(std::fs::read_to_string(&pr).unwrap(), "edited");
        assert!(
            !skills.join("uplink-gone").exists(),
            "a skill uplink no longer ships goes"
        );
        assert!(!skills.join("uplink-stray").exists());
        assert!(
            skills.join("deploy").exists(),
            "a skill that is not uplink's stays"
        );

        let plugin = [("uplink-plugin", "a plugin's")];
        assert_eq!(ensure(&root, &plugin).unwrap().len(), 1);
        assert!(ensure(&root, &plugin).unwrap().is_empty());
        ensure(&root, &[]).unwrap();
        assert!(
            !skills.join("uplink-plugin").exists(),
            "a plugin switched off takes its skill"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_file_in_a_skills_place_is_replaced() {
        let root = scratch("file");
        let skills = root.join(SKILLS_DIR);
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(skills.join("uplink-pr"), "not a folder").unwrap();
        ensure(&root, &[]).unwrap();
        assert!(skills.join("uplink-pr").join(SKILL_FILE).is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn every_skill_names_itself() {
        for (skill, body) in SKILLS {
            assert!(
                body.starts_with(&format!("---\nname: {skill}\ndescription: ")),
                "{skill}: frontmatter must open the file and match the folder"
            );
        }
    }
}
