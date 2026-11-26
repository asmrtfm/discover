//! `callsites`: per-entity liveness within a defining file. Reads entirely from
//! the cached snapshot (`symbols_cache.json` and `importers_cache.json`), walks
//! direct importers and transitive `export` chains, checks internal
//! non-definition usage, and classifies the entity as `used`, `zombie`, or
//! `unused`. With `-r`/`--recursive`, fans out on the enclosing entities of
//! every caller line (and internal reference line) to reveal the full liveness
//! network.

use crate::common::{enclosing_entities, has_definition, non_definition_references};
use crate::graph::{DartLang, Graph, Symbols};
use discover_core::cli::STRICT;
use discover_core::common::{cwd_prefix, file_arg, out_json, strip_path};
use discover_core::graph::{Importers, Lang, Trace};
use serde::Serialize;
use std::collections::{HashSet, VecDeque};

#[derive(Serialize)]
struct EntityImporter {
  file: String,
  directive: String,
  uri: String,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  via: Vec<String>,
  lines: Vec<usize>,
  status: &'static str,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  callers: Vec<CallsitesOut>,
}

#[derive(Serialize)]
struct CallsitesOut {
  entity: String,
  file: String,
  internal_lines: Vec<usize>,
  #[serde(skip_serializing_if = "Vec::is_empty")]
  internal_callers: Vec<CallsitesOut>,
  importers: Vec<EntityImporter>,
  active_count: usize,
  zombie_count: usize,
  status: &'static str,
}

/// Walks direct importers and transitive `export` chains via BFS so direct
/// imports take precedence over longer barrel chains, returning only files
/// that actually reference `entity` according to `symbols`.
fn collect_importers(
  symbols: &Symbols,
  index: &Importers,
  trace: &mut Trace<'_>,
  target_file: &str,
  entity: &str,
) -> Vec<EntityImporter> {
  let mut results = Vec::new();
  let mut seen_importers: HashSet<String> = HashSet::new();
  let mut visited_exports: HashSet<String> = HashSet::from([target_file.to_string()]);
  let mut queue: VecDeque<(String, Vec<String>)> = VecDeque::from([(target_file.to_string(), Vec::new())]);

  while let Some((current, via)) = queue.pop_front() {
    let Some(rows) = index.get(&current) else {
      continue;
    };
    for row in rows {
      if DartLang::is_transitive(&row.directive) {
        if visited_exports.insert(row.file.clone()) {
          let mut next_via = via.clone();
          next_via.push(row.file.clone());
          queue.push_back((row.file.clone(), next_via));
        }
        continue;
      }
      if row.file == target_file || seen_importers.contains(&row.file) {
        continue;
      }
      let lines = non_definition_references(symbols.get(&row.file), entity);
      if lines.is_empty() {
        continue;
      }
      seen_importers.insert(row.file.clone());
      let status = if trace.reachable(&row.file) { "active" } else { "zombie" };
      results.push(EntityImporter {
        file: row.file.clone(),
        directive: row.directive.clone(),
        uri: row.uri.clone(),
        via: via.clone(),
        lines,
        status,
        callers: Vec::new(),
      });
    }
  }

  results.sort_by(|a, b| a.file.cmp(&b.file));
  results
}

fn analyze(
  symbols: &Symbols,
  index: &Importers,
  entries: &HashSet<String>,
  trace: &mut Trace<'_>,
  entity: &str,
  file: &str,
  recursive: bool,
  remaining_depth: Option<usize>,
  visited: &mut HashSet<(String, String)>,
) -> CallsitesOut {
  visited.insert((file.to_string(), entity.to_string()));

  let file_symbols = symbols.get(file);
  let internal_lines = non_definition_references(file_symbols, entity);
  let mut importers = collect_importers(symbols, index, trace, file, entity);

  let active_count = importers.iter().filter(|r| r.status == "active").count();
  let zombie_count = importers.iter().filter(|r| r.status == "zombie").count();
  let file_live = trace.reachable(file);

  let has_live_use = active_count > 0 || (!internal_lines.is_empty() && file_live);
  let has_dead_use = zombie_count > 0 || (!internal_lines.is_empty() && !file_live);
  let status = if has_live_use {
    "used"
  } else if has_dead_use {
    "zombie"
  } else {
    "unused"
  };

  let can_recurse = recursive && !entries.contains(file) && remaining_depth != Some(0);
  let next_depth = remaining_depth.map(|d| d.saturating_sub(1));

  let mut internal_callers = Vec::new();
  if can_recurse {
    for caller in enclosing_entities(file_symbols, &internal_lines) {
      if caller != entity && !visited.contains(&(file.to_string(), caller.clone())) {
        internal_callers.push(analyze(
          symbols,
          index,
          entries,
          trace,
          &caller,
          file,
          true,
          next_depth,
          visited,
        ));
      }
    }
    for importer in &mut importers {
      let caller_symbols = symbols.get(&importer.file);
      for caller in enclosing_entities(caller_symbols, &importer.lines) {
        if !visited.contains(&(importer.file.clone(), caller.clone())) {
          importer.callers.push(analyze(
            symbols,
            index,
            entries,
            trace,
            &caller,
            &importer.file,
            true,
            next_depth,
            visited,
          ));
        }
      }
    }
  }

  CallsitesOut {
    entity: entity.to_string(),
    file: file.to_string(),
    internal_lines,
    internal_callers,
    importers,
    active_count,
    zombie_count,
    status,
  }
}

pub fn cmd_callsites(graph: &Graph, args: &[String]) -> Result<u8, String> {
  let mut recursive = false;
  let mut max_depth: Option<usize> = None;
  let mut positional: Vec<&str> = Vec::new();
  let mut iter = args.iter();
  while let Some(arg) = iter.next() {
    match arg.as_str() {
      "-r" | "--recursive" => recursive = true,
      "-L" | "--depth" => {
        let val = iter
          .next()
          .ok_or_else(|| "-L/--depth requires a non-negative integer".to_string())?;
        let n: usize = val
          .parse()
          .map_err(|_| format!("invalid --depth value: {val}"))?;
        max_depth = Some(n);
        recursive = true;
      }
      flag if flag.starts_with("--depth=") => {
        let val = flag.trim_start_matches("--depth=");
        let n: usize = val
          .parse()
          .map_err(|_| format!("invalid --depth value: {val}"))?;
        max_depth = Some(n);
        recursive = true;
      }
      other => positional.push(other),
    }
  }
  let [entity, file] = positional.as_slice() else {
    return Err(format!(
      "usage: {} callsites [-r|--recursive] [-L|--depth <N>] [--strict] <entity> <file>",
      DartLang::NAME
    ));
  };

  let rel = if *STRICT {
    let (_, rel) = file_arg(&graph.project.root, file)?;
    rel
  } else {
    let cwd = cwd_prefix();
    strip_path(file, cwd.as_deref()).to_string()
  };

  let symbols = graph.symbols(&graph.caches)?;
  if !has_definition(&symbols, &rel, entity) {
    return Err(format!("entity {entity} not found in {rel}"));
  }

  let index = graph.importers()?;
  let entries = graph.entries();
  let mut trace = Trace::new(&index, entries);
  let mut visited = HashSet::new();
  let out = analyze(
    &symbols,
    &index,
    entries,
    &mut trace,
    entity,
    &rel,
    recursive,
    max_depth,
    &mut visited,
  );
  out_json(&out);
  Ok(0)
}
