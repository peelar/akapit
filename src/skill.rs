//! The agent skill: the instructions that teach an agent to drive Akapit. It ships inside the
//! binary, so the skill an agent reads always matches the commands this build has.

use std::path::{Path, PathBuf};

pub const TEXT: &str = include_str!("../skill/SKILL.md");
const NAME: &str = "using-akapit";
/// Where a project keeps the skills of the agents that work in it.
pub const PROJECT_DIR: &str = ".agents/skills/using-akapit";

/// Where skills for every project live.
pub fn global_dir() -> Option<PathBuf> {
    let config = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(config.join("agents/skills").join(NAME))
}

/// Writes the skill into `dir` and returns the file it wrote.
pub fn install(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join("SKILL.md");
    std::fs::write(&file, TEXT)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_names_itself_as_its_folder_and_only_commands_the_help_has() {
        assert!(TEXT.starts_with(&format!("---\nname: {NAME}\ndescription: ")));
        assert!(PROJECT_DIR.ends_with(NAME));
        // Every `akapit <word>` the skill shows is a command the help lists.
        let mut commands: Vec<&str> = TEXT.match_indices("akapit ").filter_map(|(at, part)| TEXT[at + part.len()..].split(|c: char| !c.is_ascii_lowercase()).next()).filter(|word| !word.is_empty() && *word != "help").collect();
        commands.sort_unstable();
        commands.dedup();
        assert!(commands.len() > 10, "the skill shows its commands: {commands:?}");
        for command in commands {
            assert!(crate::cli::HELP.contains(&format!("\n  {command} ")) || crate::cli::HELP.contains(&format!("\n  {command}\n")), "the skill uses `akapit {command}`, which the help does not list");
        }
    }
}
