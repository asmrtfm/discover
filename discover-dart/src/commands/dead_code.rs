//! `dead-code`: finds unused and zombie definitions inside live files.
//! Runs 100% from the cached snapshot (`symbols_cache.json`, `importers_cache.json`,
//! `live_cache.txt`) with fixed-point propagation so dead call chains inside live
//! files are detected together.

use crate::common::{enclosing_entity, generated_extension_keys, is_top_level_kind, non_definition_references};
use crate::graph::{CachedDef, DartLang, Graph, Symbols};
use crate::project::is_generated;
use discover_core::cli::STRICT;
use discover_core::common::{cwd_prefix, file_arg, out_json, strip_path};
use discover_core::graph::{Importers, Lang};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Serialize)]
struct DeadEntity {
  entity: String,
  kind: String,
  line: usize,
  status: &'static str,
}

#[derive(Serialize)]
struct DeadCodeOut {
  file: String,
  dead_count: usize,
  dead: Vec<DeadEntity>,
}

struct Candidate {
  file: String,
  name: String,
  kind: String,
  line: usize,
  end_line: usize,
}

/// Every file that imports `target_file` directly or through any `export` chain.
fn export_importers(index: &Importers, target_file: &str) -> Vec<String> {
  let mut importers = Vec::new();
  let mut seen_importers: HashSet<String> = HashSet::new();
  let mut visited_exports: HashSet<String> = HashSet::from([target_file.to_string()]);
  let mut queue: VecDeque<String> = VecDeque::from([target_file.to_string()]);

  while let Some(current) = queue.pop_front() {
    let Some(rows) = index.get(&current) else {
      continue;
    };
    for row in rows {
      if DartLang::is_transitive(&row.directive) {
        if visited_exports.insert(row.file.clone()) {
          queue.push_back(row.file.clone());
        }
        continue;
      }
      if row.file != target_file && seen_importers.insert(row.file.clone()) {
        importers.push(row.file.clone());
      }
    }
  }
  importers
}

/// Whether `line` in `caller_file` is inside a live (non-dead) caller.
fn line_is_live_caller(
  symbols: &Symbols,
  caller_file: &str,
  line: usize,
  self_key: Option<(&str, &str)>,
  dead_defs: &HashSet<(String, String)>,
) -> bool {
  let Some(fs) = symbols.get(caller_file) else {
    return true;
  };
  match enclosing_entity(fs, line) {
    None => true,
    Some(caller) => {
      if self_key.is_some_and(|(sf, sn)| sf == caller_file && sn == caller) {
        return false;
      }
      !dead_defs.contains(&(caller_file.to_string(), caller.to_string()))
    }
  }
}

/// Whether `imp` (or any of its generated extensions `*.g.dart`, `*.freezed.dart`)
/// has a live non-dead caller referencing `name`.
fn importer_has_live_ref(
  symbols: &Symbols,
  imp: &str,
  name: &str,
  dead_defs: &HashSet<(String, String)>,
) -> bool {
  let check_file = |f: &str| {
    let lines = non_definition_references(symbols.get(f), name);
    lines
      .iter()
      .any(|&l| line_is_live_caller(symbols, f, l, None, dead_defs))
  };
  check_file(imp) || generated_extension_keys(imp).iter().any(|g| check_file(g))
}

/// Whether `imp` (or any of its generated extensions) has any non-definition
/// reference to `name`.
fn importer_has_any_ref(symbols: &Symbols, imp: &str, name: &str) -> bool {
  !non_definition_references(symbols.get(imp), name).is_empty()
    || generated_extension_keys(imp)
      .iter()
      .any(|g| !non_definition_references(symbols.get(g), name).is_empty())
}

/// Whether any generated extension of `file` (`*.g.dart`, `*.freezed.dart`)
/// connects `name` (through 1 or more hops inside the generated file, e.g.
/// `CommentsMarqueeCards` -> `CommentsMarqueeCardsFamily` ->
/// `commentsMarqueeCardsProvider`) to a generated entity that has a live
/// non-dead caller in `file` or its live importers.
fn used_via_generated(
  symbols: &Symbols,
  file: &str,
  name: &str,
  live_importers: &[String],
  dead_defs: &HashSet<(String, String)>,
) -> bool {
  for gen_key in generated_extension_keys(file) {
    let Some(gen_fs) = symbols.get(&gen_key) else {
      continue;
    };
    let mut visited: HashSet<String> = HashSet::from([name.to_string()]);
    let mut queue: VecDeque<String> = VecDeque::from([name.to_string()]);

    while let Some(current) = queue.pop_front() {
      let gen_lines = non_definition_references(Some(gen_fs), &current);
      for line in gen_lines {
        let Some(gen_entity) = enclosing_entity(gen_fs, line) else {
          continue;
        };
        if !visited.insert(gen_entity.to_string()) {
          continue;
        }
        // Check if any live importer of `file` references this generated entity.
        if live_importers
          .iter()
          .any(|imp| importer_has_live_ref(symbols, imp, gen_entity, dead_defs))
        {
          return true;
        }
        // Also check internal references to the generated entity in `file` itself.
        let self_lines = non_definition_references(symbols.get(file), gen_entity);
        if self_lines
          .iter()
          .any(|&l| line_is_live_caller(symbols, file, l, Some((file, name)), dead_defs))
        {
          return true;
        }
        queue.push_back(gen_entity.to_string());
      }
    }
  }
  false
}

/// Whether a definition should be skipped as a dead-code candidate.
fn skip_definition(def: &CachedDef, file: &str, entries: &HashSet<String>) -> bool {
  def.is_override || def.kind == "constructor" || (def.name == "main" && entries.contains(file))
}

pub fn cmd_dead_code(graph: &Graph, args: &[String]) -> Result<u8, String> {
  let symbols = graph.symbols(&graph.caches)?;
  let index = graph.importers()?;
  let live_list = graph.live()?;
  let live_set: HashSet<String> = live_list.iter().cloned().collect();
  let entries = graph.entries();

  // Target files to report on (defaults to all non-generated live files).
  let target_files: Vec<String> = if args.is_empty() {
    live_list
      .iter()
      .filter(|f| !is_generated(f))
      .cloned()
      .collect()
  } else if *STRICT {
    let mut out = Vec::with_capacity(args.len());
    for arg in args {
      let (_, rel) = file_arg(&graph.project.root, arg)?;
      if !is_generated(&rel) {
        out.push(rel);
      }
    }
    out
  } else {
    let cwd = cwd_prefix();
    args
      .iter()
      .map(|a| strip_path(a, cwd.as_deref()).to_string())
      .filter(|f| !is_generated(f))
      .collect()
  };
  let target_set: HashSet<String> = target_files.iter().cloned().collect();

  // Collect all candidate definitions across all live non-generated files so
  // fixed-point propagation sees dead callers even outside `target_files`.
  let mut candidates: Vec<Candidate> = Vec::new();
  for file in &live_list {
    if is_generated(file) {
      continue;
    }
    let Some(fs) = symbols.get(file) else {
      continue;
    };
    let mut seen_names: HashSet<&str> = HashSet::new();
    for def in &fs.definitions {
      if skip_definition(def, file, entries) || !seen_names.insert(&def.name) {
        continue;
      }
      candidates.push(Candidate {
        file: file.clone(),
        name: def.name.clone(),
        kind: def.kind.clone(),
        line: def.start_line,
        end_line: def.end_line,
      });
    }
  }

  // Precompute export-expanded importers per live file, split into live & dead.
  let mut live_importers_map: HashMap<String, Vec<String>> = HashMap::new();
  let mut dead_importers_map: HashMap<String, Vec<String>> = HashMap::new();
  for file in &live_list {
    if is_generated(file) {
      continue;
    }
    let all = export_importers(&index, file);
    let (live_imps, dead_imps): (Vec<String>, Vec<String>) =
      all.into_iter().partition(|imp| live_set.contains(imp));
    live_importers_map.insert(file.clone(), live_imps);
    dead_importers_map.insert(file.clone(), dead_imps);
  }

  // Precompute reverse non-definition references across all live and dead files
  // (including generated part files) for class members.
  let mut live_member_refs: HashMap<String, Vec<(String, Vec<usize>)>> = HashMap::new();
  let mut dead_member_refs: HashSet<String> = HashSet::new();
  for (file, fs) in &symbols {
    let is_live = live_set.contains(file);
    for name in fs.references.keys() {
      let lines = non_definition_references(Some(fs), name);
      if lines.is_empty() {
        continue;
      }
      if is_live {
        live_member_refs
          .entry(name.clone())
          .or_default()
          .push((file.clone(), lines));
      } else {
        dead_member_refs.insert(name.clone());
      }
    }
  }

  // Fixed-point loop: mark definitions dead when they have no remaining live
  // non-dead callers.
  let mut dead_defs: HashSet<(String, String)> = HashSet::new();
  loop {
    let mut newly_dead: Vec<(String, String)> = Vec::new();
    for cand in &candidates {
      let key = (cand.file.clone(), cand.name.clone());
      if dead_defs.contains(&key) {
        continue;
      }

      // 1. Internal non-definition references inside the defining file.
      let internal = non_definition_references(symbols.get(&cand.file), &cand.name);
      let has_live_internal = internal.iter().any(|&line| {
        line_is_live_caller(
          &symbols,
          &cand.file,
          line,
          Some((&cand.file, &cand.name)),
          &dead_defs,
        )
      });
      if has_live_internal {
        continue;
      }

      // 2. External live callers.
      let live_imps = live_importers_map
        .get(&cand.file)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

      let has_live_external = if is_top_level_kind(&cand.kind) {
        live_imps
          .iter()
          .any(|imp| importer_has_live_ref(&symbols, imp, &cand.name, &dead_defs))
          || used_via_generated(&symbols, &cand.file, &cand.name, live_imps, &dead_defs)
      } else {
        let own_gens = generated_extension_keys(&cand.file);
        live_member_refs
          .get(&cand.name)
          .is_some_and(|entries| {
            entries.iter().any(|(imp, lines)| {
              imp != &cand.file
                && !own_gens.contains(imp)
                && lines
                  .iter()
                  .any(|&line| line_is_live_caller(&symbols, imp, line, None, &dead_defs))
            })
          })
          || used_via_generated(&symbols, &cand.file, &cand.name, live_imps, &dead_defs)
      };

      if !has_live_external {
        // In Dart, extension members are invoked on the extended type without
        // naming the extension; keep the extension alive while any member is live.
        let has_live_extension_member = cand.kind == "extension"
          && symbols.get(&cand.file).is_some_and(|fs| {
            fs.definitions.iter().any(|m| {
              m.name != cand.name
                && !skip_definition(m, &cand.file, entries)
                && cand.line <= m.start_line
                && m.end_line <= cand.end_line
                && !dead_defs.contains(&(cand.file.clone(), m.name.clone()))
            })
          });
        if !has_live_extension_member {
          newly_dead.push(key);
        }
      }
    }

    if newly_dead.is_empty() {
      break;
    }
    dead_defs.extend(newly_dead);
  }

  // Group dead definitions by file for `target_files`, tagging each as
  // "zombie" (referenced by dead files or dead callers) or "unused" (0 refs).
  let mut by_file: HashMap<String, Vec<DeadEntity>> = HashMap::new();
  for cand in &candidates {
    if !target_set.contains(&cand.file) || !dead_defs.contains(&(cand.file.clone(), cand.name.clone())) {
      continue;
    }

    let internal_non_self = non_definition_references(symbols.get(&cand.file), &cand.name)
      .into_iter()
      .any(|line| {
        enclosing_entity(symbols.get(&cand.file).unwrap(), line) != Some(cand.name.as_str())
      });

    let has_dead_or_chain_ref = internal_non_self
      || if is_top_level_kind(&cand.kind) {
        let dead_imps = dead_importers_map
          .get(&cand.file)
          .map(Vec::as_slice)
          .unwrap_or(&[]);
        let live_imps = live_importers_map
          .get(&cand.file)
          .map(Vec::as_slice)
          .unwrap_or(&[]);
        dead_imps
          .iter()
          .chain(live_imps.iter())
          .any(|imp| importer_has_any_ref(&symbols, imp, &cand.name))
      } else {
        let own_gens = generated_extension_keys(&cand.file);
        dead_member_refs.contains(&cand.name)
          || live_member_refs
            .get(&cand.name)
            .is_some_and(|refs| refs.iter().any(|(imp, _)| imp != &cand.file && !own_gens.contains(imp)))
      };

    let status = if has_dead_or_chain_ref { "zombie" } else { "unused" };
    by_file.entry(cand.file.clone()).or_default().push(DeadEntity {
      entity: cand.name.clone(),
      kind: cand.kind.clone(),
      line: cand.line,
      status,
    });
  }

  for file in &target_files {
    if let Some(mut dead) = by_file.remove(file) {
      dead.sort_by_key(|d| d.line);
      let dead_count = dead.len();
      out_json(&DeadCodeOut {
        file: file.clone(),
        dead_count,
        dead,
      });
    }
  }

  Ok(0)
}
