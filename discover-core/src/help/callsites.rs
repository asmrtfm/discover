use super::Page;

/// `callsites`'s generic page.
pub fn callsites() -> Page {
  Page {
    summary: "determine whether a single entity is used, zombie or unused",
    synopsis: &["callsites [-r|--recursive] [-L|--depth N] [--strict] ENTITY FILE"],
    description: &["Print a JSON document for ENTITY defined in FILE: non-definition internal references in FILE, direct and transitive importers that actually reference ENTITY (each tagged active or zombie), and the final status: used (referenced by a live importer or internally in a live FILE), zombie (only referenced by dead importers or internally in a dead FILE), or unused."],
    options: &[
      ("-r, --recursive", "Fan out on the enclosing entities of every caller line (and internal reference line) until reaching an entry point, revealing the liveness network."),
      ("-L, --depth N", "Limit recursive fan-out to N levels (implies -r)."),
      ("--strict", "Fail if FILE does not exist on disk."),
    ],
  }
}
