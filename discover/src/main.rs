//! discover — deterministic codebase navigation. Routes to a language's navigator with `--lang=<lang>`, or to the language detected for the project.

// Imports the language description, the argument parser and the LANG global it sets.
use discover_core::cli::{LANG, Language, parse_args};
// Imports the writer for `discover completions`.
use discover_core::commands::completions::write_completions;
// Imports the writer for `discover config`.
use discover_core::commands::config::write_config;
// Imports the type main returns as the process's exit status.
use std::process::ExitCode;

/// Lists every language this binary can run. Manifest detection takes the first match, so Ruby comes before TypeScript: a Rails app's root often holds a package.json beside its Gemfile.
const LANGS: &[Language] = &[discover_dart::LANGUAGE, discover_java::LANGUAGE, discover_kotlin::LANGUAGE, discover_ruby::LANGUAGE, discover_typescript::LANGUAGE];

fn main() -> ExitCode {
  let wants_help = std::env::args().any(|arg| arg == "-h" || arg == "--help");
  // Handles `discover config` and `discover completions`, which need no language or project graph; with -h or --help, parse_args prints their page instead.
  if !wants_help {
    match std::env::args().nth(1).as_deref() {
      Some("config") => return write_config(LANGS),
      Some("completions") => return write_completions(LANGS),
      _ => {}
    }
  }
  // Sets the command-line globals, including LANG.
  parse_args(LANGS);
  // Finds the language named by LANG (canonical name or alias).
  match LANGS.iter().find(|lang| LANG.get().is_some_and(|name| lang.matches(name))) {
    // Runs that language's navigator.
    Some(lang) => (lang.main)(),
    // Handles a language that is unknown or couldn't be detected.
    None => {
      // Collects the valid language names and aliases.
      let names: Vec<&str> = LANGS.iter().flat_map(|lang| std::iter::once(lang.name).chain(lang.aliases.iter().copied())).collect();
      // Prints the valid languages.
      eprintln!("error: could not determine the language; use --lang=<{}>", names.join("|"));
      // Exits with a failure status.
      ExitCode::FAILURE
    }
  }
}
