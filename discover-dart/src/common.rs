//! Lookups the Dart subcommands share.

use crate::dart::Facts;
use crate::graph::{FileSymbols, Graph, Symbols};
use crate::project::generated_extensions;
use std::collections::HashSet;
use std::sync::Arc;

/// The project's source files and their generated extensions (`*.g.dart`, `*.freezed.dart`) with their facts, in file order: where `definition` and `usages` look for declarations.
pub fn project_facts(graph: &Graph) -> Vec<(String, Arc<Facts>)> {
  graph
    .project
    .relevant_files()
    .into_iter()
    .flat_map(|base| {
      let mut files = vec![base.clone()];
      files.extend(generated_extensions(&base));
      files
    })
    .map(|path| (graph.project.rel(&path), graph.facts(&path)))
    .collect()
}

/// Whether `kind` is a top-level Dart entity (referenced across files via imports/exports).
pub fn is_top_level_kind(kind: &str) -> bool {
  matches!(
    kind,
    "class" | "enum" | "mixin" | "extension" | "typedef" | "function" | "variable"
  )
}

/// Repo-relative paths of `rel`'s possible generated extensions (`*.g.dart`, `*.freezed.dart`), computed purely from the path string without touching the filesystem.
pub fn generated_extension_keys(rel: &str) -> Vec<String> {
  let Some(stem) = rel.strip_suffix(".dart") else {
    return Vec::new();
  };
  [".g.dart", ".freezed.dart"]
    .iter()
    .map(|suffix| format!("{stem}{suffix}"))
    .collect()
}

/// Whether `symbols` records a definition named `entity` in `rel` or its
/// generated extensions (`*.g.dart`, `*.freezed.dart`), checked purely against
/// the cache without touching the filesystem.
pub fn has_definition(symbols: &Symbols, rel: &str, entity: &str) -> bool {
  if symbols
    .get(rel)
    .is_some_and(|fs| fs.definitions.iter().any(|d| d.name == entity))
  {
    return true;
  }
  generated_extension_keys(rel).iter().any(|generated| {
    symbols
      .get(generated)
      .is_some_and(|fs| fs.definitions.iter().any(|d| d.name == entity))
  })
}

/// 1-based lines in `file_symbols` where `entity` is declared or defined
/// (both the start line and the header line after any annotations).
pub fn definition_lines(file_symbols: &FileSymbols, entity: &str) -> HashSet<usize> {
  let mut lines = HashSet::new();
  for def in file_symbols.definitions.iter().filter(|d| d.name == entity) {
    lines.insert(def.start_line);
    lines.insert(def.header_line);
  }
  lines
}

/// Non-definition lines inside `file_symbols` that reference `entity`.
pub fn non_definition_references(file_symbols: Option<&FileSymbols>, entity: &str) -> Vec<usize> {
  let Some(fs) = file_symbols else {
    return Vec::new();
  };
  let Some(refs) = fs.references.get(entity) else {
    return Vec::new();
  };
  let defs = definition_lines(fs, entity);
  refs.iter().copied().filter(|line| !defs.contains(line)).collect()
}

/// The innermost non-`@override` definition in `file_symbols` whose
/// `start_line..=end_line` span contains `line`, picking the narrowest span
/// when nested. Skipping `@override` members (e.g. Flutter's `build`) steps
/// directly up to the enclosing class that callers actually instantiate.
pub fn enclosing_entity(file_symbols: &FileSymbols, line: usize) -> Option<&str> {
  file_symbols
    .definitions
    .iter()
    .filter(|d| !d.is_override && d.start_line <= line && line <= d.end_line)
    .min_by_key(|d| d.end_line.saturating_sub(d.start_line))
    .map(|d| d.name.as_str())
}

/// Unique enclosing entity names for `lines` in `file_symbols`, preserving
/// order of first appearance.
pub fn enclosing_entities(file_symbols: Option<&FileSymbols>, lines: &[usize]) -> Vec<String> {
  let Some(fs) = file_symbols else {
    return Vec::new();
  };
  let mut seen = HashSet::new();
  let mut out = Vec::new();
  for &line in lines {
    if let Some(name) = enclosing_entity(fs, line) {
      if seen.insert(name) {
        out.push(name.to_string());
      }
    }
  }
  out
}
