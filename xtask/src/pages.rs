//! Writes the documentation pages that are generated from their sources, as
//! `cargo xtask pages`, and finds each page that differs from what its sources
//! give, for `cargo xtask pages --check` and `cargo xtask lint-content`. The
//! pages are each page in `PAGES` and each service page with tables from a
//! YAML file, which `crate::operations` writes.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::workspace_root;

/// The command that writes every generated page.
pub(crate) const COMMAND: &str = "cargo xtask pages";

const USAGE: &str = "Usage: cargo xtask pages [--check] [<workspace root>]";

/// A page that a task generates from its sources.
pub(crate) struct Page {
    /// The page's path from the workspace root.
    pub(crate) path: &'static str,
    /// Renders the page from the sources under the workspace root.
    pub(crate) render: fn(&Path) -> Result<String, Box<dyn Error>>,
}

/// Every generated page.
pub(crate) const PAGES: &[Page] = &[crate::client_endpoints::PAGE];

/// Writes each generated page whose text differs from what its sources give,
/// and prints its path, or with `--check` fails naming each such page instead.
///
/// # Errors
///
/// Returns an error when an argument other than `--check` and one workspace
/// root is given, a page's sources can't be read or rendered, a page can't be
/// written, or with `--check` a page differs from what its sources give.
pub(crate) fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let mut args = args.into_iter().peekable();
    let check = args.next_if(|arg| arg == "--check").is_some();
    let root = match (args.next(), args.next()) {
        (None, _) => workspace_root().to_path_buf(),
        (Some(root), None) if !root.to_string_lossy().starts_with('-') => PathBuf::from(root),
        _ => return Err(USAGE.into()),
    };
    if !check {
        write(&root, PAGES, &mut io::stdout())?;
        return crate::operations::write(&root, &mut io::stdout());
    }
    let mut lines: Vec<String> = stale(&root, PAGES)?
        .iter()
        .map(|(path, reason)| format!("{path}: {reason}"))
        .collect();
    lines.extend(crate::operations::stale(&root)?);
    if lines.is_empty() {
        writeln!(io::stdout(), "The generated pages are current.")?;
        return Ok(());
    }
    Err(lines.join("\n").into())
}

fn write(root: &Path, pages: &[Page], out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    for page in pages {
        let current = current(root, page)?;
        let rendered = (page.render)(root).map_err(|error| format!("{}: {error}", page.path))?;
        if rendered == current {
            writeln!(out, "{} is current.", page.path)?;
        } else {
            fs::write(root.join(page.path), rendered)?;
            writeln!(out, "Wrote {}.", page.path)?;
        }
    }
    Ok(())
}

/// The path of each page in `pages` under `root` whose text differs from what
/// its sources give, with the reason.
pub(crate) fn stale<'a>(
    root: &Path,
    pages: impl IntoIterator<Item = &'a Page>,
) -> Result<Vec<(&'static str, String)>, io::Error> {
    let mut stale = Vec::new();
    for page in pages {
        let current = current(root, page)?;
        match (page.render)(root) {
            Ok(rendered) if rendered == current => {}
            Ok(_) => stale.push((
                page.path,
                format!(
                    "The page differs from what its sources give. Run `{COMMAND}` and commit the result."
                ),
            )),
            Err(error) => stale.push((
                page.path,
                format!(
                    "The page can't be generated from its sources: {error}. Fix the sources, then run `{COMMAND}`."
                ),
            )),
        }
    }
    Ok(stale)
}

/// The page's text with Unix line endings, or empty when it doesn't exist.
fn current(root: &Path, page: &Page) -> Result<String, io::Error> {
    match fs::read_to_string(root.join(page.path)) {
        Ok(text) => Ok(text.replace("\r\n", "\n")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// A Markdown table with the header `header` and one row for each item of
/// `rows`. A `|` in a cell is escaped, so it doesn't end the cell.
pub(crate) fn table<const N: usize>(
    header: [&str; N],
    rows: impl IntoIterator<Item = [String; N]>,
) -> String {
    let line = |cells: &mut dyn Iterator<Item = &str>| {
        let cells: Vec<String> = cells.map(|cell| cell.replace('|', "\\|")).collect();
        format!("| {} |\n", cells.join(" | "))
    };
    let mut table = line(&mut header.iter().copied());
    table.push('|');
    table.push_str(&"---|".repeat(N));
    table.push('\n');
    for row in rows {
        table.push_str(&line(&mut row.iter().map(String::as_str)));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory that is removed when dropped, also when an assertion fails.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the test harness chooses its scratch directory"
    )]
    fn scratch(name: &str) -> Scratch {
        let directory =
            std::env::temp_dir().join(format!("xtask-pages-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("the test setup succeeds");
        Scratch(directory)
    }

    fn from_source(root: &Path) -> Result<String, Box<dyn Error>> {
        Ok(format!(
            "# Page\n\n{}",
            fs::read_to_string(root.join("source.txt"))?
        ))
    }

    const FROM_SOURCE: Page = Page {
        path: "page.md",
        render: from_source,
    };

    #[test]
    fn a_table_has_a_header_a_separator_and_escaped_cells() {
        let table = table(["Name", "Value"], [["`a|b`".to_owned(), "one".to_owned()]]);
        assert_eq!(table, "| Name | Value |\n|---|---|\n| `a\\|b` | one |\n");
    }

    #[test]
    fn a_page_that_differs_from_its_sources_is_stale_until_written() {
        let scratch = scratch("stale");
        let root = &scratch.0;
        fs::write(root.join("source.txt"), "new\n").expect("the test setup succeeds");
        fs::write(root.join("page.md"), "# Page\n\nold\n").expect("the test setup succeeds");
        let stale_pages = stale(root, &[FROM_SOURCE]).expect("the pages are read");
        assert_eq!(
            stale_pages,
            [(
                "page.md",
                "The page differs from what its sources give. Run `cargo xtask pages` and commit the result."
                    .to_owned()
            )]
        );

        let mut out = Vec::new();
        write(root, &[FROM_SOURCE], &mut out).expect("the page is written");
        assert_eq!(String::from_utf8_lossy(&out), "Wrote page.md.\n");
        assert_eq!(
            fs::read_to_string(root.join("page.md")).expect("the page exists"),
            "# Page\n\nnew\n"
        );
        assert_eq!(stale(root, &[FROM_SOURCE]).expect("the pages are read"), []);
        let mut out = Vec::new();
        write(root, &[FROM_SOURCE], &mut out).expect("the page is checked");
        assert_eq!(String::from_utf8_lossy(&out), "page.md is current.\n");
    }

    #[test]
    fn a_page_whose_sources_fail_to_render_is_reported_with_the_reason() {
        let scratch = scratch("broken");
        let root = &scratch.0;
        let stale_pages = stale(root, &[FROM_SOURCE]).expect("the pages are read");
        assert_eq!(stale_pages.len(), 1);
        assert!(
            stale_pages[0]
                .1
                .starts_with("The page can't be generated from its sources: "),
            "{}",
            stale_pages[0].1
        );
    }
}
