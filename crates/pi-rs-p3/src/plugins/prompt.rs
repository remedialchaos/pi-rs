//! The `prompt` plugin: `prompt.instructions` and `prompt.skills` (`SKILL.md` discovery).

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillText {
    pub text: String,
    pub files: Vec<String>,
}

/// Scans `folder` for subdirectories containing `SKILL.md`.
pub fn discover_skills(folder: &Path) -> Vec<Skill> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && path.join("SKILL.md").is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            out.push(Skill {
                name: name.to_string(),
                description: String::new(),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Reads `SKILL.md` and sibling file names for skill `name` inside `folder`.
pub fn read_skill(folder: &Path, name: &str) -> Option<SkillText> {
    if name.contains('/') || name.contains('\\') || name == ".." || name == "." {
        return None;
    }
    let skill_dir = folder.join(name);
    let text = std::fs::read_to_string(skill_dir.join("SKILL.md")).ok()?;
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&skill_dir) {
        for entry in entries.flatten() {
            if let Some(fname) = entry.file_name().to_str()
                && fname != "SKILL.md"
            {
                files.push(fname.to_string());
            }
        }
    }
    files.sort();
    Some(SkillText { text, files })
}
