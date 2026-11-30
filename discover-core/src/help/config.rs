use super::{Page, render};
use crate::cli::Language;

/// `config`'s page, the same for every language, since it runs before any language is chosen.
pub fn config() -> Page {
  Page {
    summary: "write a discover.conf for the current directory",
    synopsis: &["config"],
    description: &[
      "Write a commented ./discover.conf for the current directory without overwriting an existing one. Must be the first argument.",
      "The file is YAML or JSON with one top-level block per absolute project directory. `lang` names the navigator to run (omit it to auto-detect). `entries` lists the repo-relative files where the program starts, replacing the language's default entry points completely; DISCOVER_ENTRY=\"<file> ...\" overrides `entries` for a single run.",
    ],
    options: &[],
  }
}

/// Renders `config`'s help page with a template pre-populated from the current directory and detected language, falling back to placeholders when either is unknown.
pub fn render_config(langs: &[Language], detected_lang: Option<&str>) -> String {
  let key = crate::project::current_dir()
    .ok()
    .map(|dir| serde_json::to_string(&dir.to_string_lossy()).expect("a string serializes"))
    .unwrap_or_else(|| "\"<ABSOLUTE PATH TO PROJECT>\"".to_string());
  let lang = detected_lang.map(str::to_string).unwrap_or_else(|| {
    let names: Vec<&str> = langs.iter().map(|l| l.name).collect();
    format!("<{}>", names.join("|"))
  });
  let entry = detected_lang
    .and_then(|name| langs.iter().find(|l| l.matches(name)))
    .map(|l| l.entry_defaults)
    .filter(|d| !d.contains(' '))
    .unwrap_or("<path/to/entry>");
  format!(
    "{}\n\n       {key}:\n         lang: {lang}\n         entries:\n           - {entry}",
    render("config", &config())
  )
}
