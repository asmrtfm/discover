use super::Page;

/// `completions`'s page, the same for every language, since it runs before any language is chosen.
pub fn completions() -> Page {
  Page {
    summary: "write bash completions to ~/.config/discover/completions/discover.bash",
    synopsis: &["completions"],
    description: &[
      "Generate and write bash completions for discover to $XDG_CONFIG_HOME/discover/completions/discover.bash (or ~/.config/discover/completions/discover.bash). Must be the first argument.",
      "Source the file from ~/.bashrc to enable tab completion.",
    ],
    options: &[],
  }
}
