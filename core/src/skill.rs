//! Writes a Claude skill that carries the user's rules.
use crate::rules::Rules;
use anyhow::Result;
use std::io::Write;
use std::path::Path;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const SKILL: &str = include_str!("SKILL.md");

/// The zip holds a folder named after the skill, as Claude expects.
pub fn export(rules: &Rules, to: &Path) -> Result<()> {
    let mut zip = ZipWriter::new(std::fs::File::create(to)?);
    let options = SimpleFileOptions::default();
    zip.start_file("post-thought/SKILL.md", options)?;
    zip.write_all(SKILL.as_bytes())?;
    zip.start_file("post-thought/postthought.json", options)?;
    zip.write_all(serde_json::to_string_pretty(rules)?.as_bytes())?;
    zip.finish()?;
    Ok(())
}
