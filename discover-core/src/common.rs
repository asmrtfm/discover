use crate::project::{relative, to_abs};
use serde::Serialize;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Writes a line to stdout; a closed pipe (`| head`) ends the run quietly.
pub fn out(line: &str) {
  let mut stdout = io::stdout().lock();
  if writeln!(stdout, "{line}").is_err() {
    std::process::exit(0);
  }
}

/// Collapses multi-line JSON arrays whose elements are purely numbers onto one
/// line (`[1, 2, 3]`), leaving string literals and all other arrays untouched.
fn compact_number_arrays(json: &str) -> String {
  let bytes = json.as_bytes();
  let mut out = String::with_capacity(json.len());
  let mut i = 0;
  let mut in_string = false;

  while i < bytes.len() {
    let b = bytes[i];
    if in_string {
      if b == b'\\' && i + 1 < bytes.len() {
        out.push_str(&json[i..i + 2]);
        i += 2;
        continue;
      }
      if b == b'"' {
        in_string = false;
      }
      let ch = json[i..].chars().next().unwrap();
      out.push(ch);
      i += ch.len_utf8();
      continue;
    }

    if b == b'"' {
      in_string = true;
      out.push('"');
      i += 1;
      continue;
    }

    if b == b'[' && bytes.get(i + 1) == Some(&b'\n') {
      if let Some(close) = bytes[i + 1..].iter().position(|&c| c == b']') {
        let inner = &json[i + 1..i + 1 + close];
        if inner
          .bytes()
          .all(|c| c.is_ascii_digit() || matches!(c, b',' | b'-' | b'.' | b' ' | b'\n' | b'\r' | b'\t'))
        {
          out.push('[');
          let mut first = true;
          for item in inner.split(',') {
            let trimmed = item.trim();
            if trimmed.is_empty() {
              continue;
            }
            if !first {
              out.push_str(", ");
            }
            out.push_str(trimmed);
            first = false;
          }
          out.push(']');
          i += 1 + close + 1;
          continue;
        }
      }
    }

    let ch = json[i..].chars().next().unwrap();
    out.push(ch);
    i += ch.len_utf8();
  }

  out
}

/// Whether a `"directive"` value (e.g. `"import"`) is redundant inside an array
/// named `array_key` (e.g. `"importers"`).
fn directive_matches_array(array_key: &str, directive: &str) -> bool {
  array_key == directive
    || array_key.strip_suffix("ers") == Some(directive)
    || array_key.strip_suffix('s') == Some(directive)
}

/// Output filter for JSON values (skipped under `-v`/`--verbose`):
/// 1. Strips `"directive"` from objects inside an array when every element's
///    `"directive"` matches the enclosing array's key name.
/// 2. Drops empty array fields from objects.
/// 3. Places non-array fields before array fields while preserving relative order.
fn filter_json(value: &mut serde_json::Value) {
  match value {
    serde_json::Value::Array(items) => {
      for item in items {
        filter_json(item);
      }
    }
    serde_json::Value::Object(map) => {
      for (key, val) in map.iter_mut() {
        if let serde_json::Value::Array(items) = val {
          let all_redundant = !items.is_empty()
            && items.iter().all(|item| {
              item
                .as_object()
                .and_then(|obj| obj.get("directive"))
                .and_then(|d| d.as_str())
                .is_some_and(|d| directive_matches_array(key, d))
            });
          if all_redundant {
            for item in items.iter_mut() {
              if let Some(obj) = item.as_object_mut() {
                obj.shift_remove("directive");
              }
            }
          }
        }
        filter_json(val);
      }

      let entries: Vec<(String, serde_json::Value)> = std::mem::take(map).into_iter().collect();
      let mut scalars = Vec::new();
      let mut arrays = Vec::new();
      for (k, v) in entries {
        match &v {
          serde_json::Value::Array(a) if a.is_empty() => continue,
          serde_json::Value::Array(_) => arrays.push((k, v)),
          _ => scalars.push((k, v)),
        }
      }
      for (k, v) in scalars.into_iter().chain(arrays) {
        map.insert(k, v);
      }
    }
    _ => {}
  }
}

/// Pretty JSON, indented like jq's default output, with output filtering (unless
/// `-v`/`--verbose`) and numeric arrays compacted onto one line.
pub fn out_json<T: Serialize>(value: &T) {
  let mut val = serde_json::to_value(value).expect("serializable");
  if !*crate::cli::VERBOSE {
    filter_json(&mut val);
  }
  let pretty = serde_json::to_string_pretty(&val).expect("serializable");
  out(&compact_number_arrays(&pretty));
}

/// Builds the current working directory prefix that `strip_path` removes, or None when it can't be read.
pub fn cwd_prefix() -> Option<String> {
  // Appends the separator so only whole leading directories are stripped.
  std::env::current_dir().ok().map(|dir| format!("{}/", dir.display()))
}

/// Removes a leading `./`, or else a leading working directory, leaving any other string as it is.
pub fn strip_path<'a>(maybe_file: &'a str, cwd: Option<&str>) -> &'a str {
  maybe_file
    // Tries the `./` prefix first.
    .strip_prefix("./")
    // Tries the working directory prefix when `./` wasn't there.
    .or_else(|| maybe_file.strip_prefix(cwd?))
    // Falls back to the string as given.
    .unwrap_or(maybe_file)
}

/// Returns the strings whose existence as a file equals `constraint`, and prints a warning containing `msg` for each of the others.
pub(crate) fn collect_files(constraint: bool, msg: &str, strings: &[String]) -> Vec<String> {
  // Holds the strings that satisfy the constraint.
  let mut files = Vec::with_capacity(strings.len());
  // Builds the current working directory prefix, or None when it can't be read.
  let cwd = cwd_prefix();
  // Visits every string, in argument order.
  for maybe_file in strings {
    // Removes a leading `./`, or else a leading working directory.
    let stripped = strip_path(maybe_file, cwd.as_deref());
    // Compares whether the path is a file with the constraint.
    if Path::new(stripped).is_file() == constraint {
      // Keeps an owned copy of the stripped form of a string that satisfies the constraint.
      files.push(stripped.to_string());
    } else {
      // Warns about a string that doesn't satisfy the constraint.
      eprintln!("warning: {maybe_file} {msg}");
    }
  }
  // Returns the strings that were kept.
  files
}

/// An existing file argument as (canonical path, repo-relative path).
pub fn file_arg(root: &Path, file: &str) -> Result<(PathBuf, String), String> {
  let abs = to_abs(root, file);
  if !abs.is_file() {
    return Err(format!("file not found: {file}"));
  }
  let canonical = std::fs::canonicalize(&abs).map_err(|e| format!("{file}: {e}"))?;
  let rel = relative(root, &canonical);
  Ok((canonical, rel))
}
