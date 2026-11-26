use super::Page;

/// `dead-code`'s generic page.
pub fn dead_code() -> Page {
  Page {
    summary: "find unused and zombie entities inside live files",
    synopsis: &["dead-code [--strict] [FILE...]"],
    description: &["Print one JSON document per live file that contains dead definitions, listing each dead entity with its kind, start line, and status (unused or zombie). Runs from the cached snapshot with fixed-point dead-chain propagation, skipping @override members, constructors, generated files, and entry-point main functions. When FILE arguments are given, only those files are reported."],
    options: &[("--strict", "Fail if any given FILE does not exist on disk.")],
  }
}
