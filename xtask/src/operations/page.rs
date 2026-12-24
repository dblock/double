//! Reads a YAML file's status labels and table rows, and writes each table into its page between
//! the table's markers, leaving the rest of the page as written.

use azure_double_markdown::lines;
use std::collections::BTreeSet;
use std::fmt::Write;

use super::Problem;
use super::yaml::{Node, Value};

/// The name of the table that lists the status labels, which the file's `statuses` hold.
const LEGEND: &str = "statuses";

/// The tables that a YAML file holds.
#[derive(Debug)]
pub(super) struct Tables {
    /// Each status label with its meaning, in the file's order.
    statuses: Vec<(String, String)>,
    /// The line of the `statuses` key.
    statuses_line: usize,
    named: Vec<Table>,
}

#[derive(Debug)]
struct Table {
    /// The name that the table's markers carry.
    name: String,
    /// The line of the name.
    line: usize,
    /// The heading of the first column, which names what each row describes.
    item: String,
    /// The path that each row's path continues, which the page names before the table.
    prefix: Option<String>,
    rows: Vec<Row>,
}

#[derive(Debug)]
struct Row {
    /// The line of the row's first key, which the row's link points at.
    line: usize,
    item: String,
    summary: String,
    status: Option<String>,
}

/// Why a page's tables can't be written, at a line of the page or of its YAML file.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unfilled {
    Page(Problem),
    Source(Problem),
}

/// The keys a YAML file and a table may have.
const FILE_KEYS: &[&str] = &["statuses", "tables"];
const TABLE_KEYS: &[&str] = &["item", "prefix", "rows"];

impl Tables {
    /// Reads the tables from the YAML file's document.
    pub(super) fn read(document: &Node) -> Result<Self, Problem> {
        let entries = map(document, FILE_KEYS)?;
        let mut statuses: Vec<(String, String)> = Vec::new();
        let mut statuses_line = 1;
        if let Some(node) = optional(&entries, "statuses") {
            statuses_line = node.line;
            for status in list(node)? {
                let fields = map(status, &["label", "meaning"])?;
                let label = required(&fields, "label", status)?;
                let text = line_text(label)?;
                if statuses.iter().any(|(seen, _)| *seen == text) {
                    return Err(at(label, &format!("the status `{text}` is defined twice")));
                }
                statuses.push((text, line_text(required(&fields, "meaning", status)?)?));
            }
        }
        let labels: BTreeSet<&str> = statuses.iter().map(|(label, _)| label.as_str()).collect();
        let Value::Map(named) = &required(&entries, "tables", document)?.value else {
            return Err(at(document, "`tables` maps each table's name to the table"));
        };
        let mut tables: Vec<Table> = Vec::new();
        for (key, node) in named {
            let name = line_text(key)?;
            if name == LEGEND {
                return Err(at(key, "`statuses` names the table of status labels"));
            }
            if tables.iter().any(|seen| seen.name == name) {
                return Err(at(key, &format!("the table `{name}` is defined twice")));
            }
            tables.push(table(name, key.line, node, &labels)?);
        }
        Ok(Self {
            statuses,
            statuses_line,
            named: tables,
        })
    }

    /// `page` with each table written between its markers. `source` is the YAML file's name,
    /// which each row links to, and `target` is the page's path.
    pub(super) fn fill(&self, page: &str, source: &str, target: &str) -> Result<String, Unfilled> {
        let name = target.rsplit('/').next().unwrap_or(target);
        let mut out = String::new();
        let mut written = BTreeSet::new();
        // A marker in a fenced code block is an example, not a marker.
        let unfenced: BTreeSet<usize> = lines(page).into_iter().map(|(number, _)| number).collect();
        // The table whose markers the line is between, and the line of its start marker.
        let mut open: Option<(&str, usize)> = None;
        for (index, line) in page.split_inclusive('\n').enumerate() {
            let number = index + 1;
            let problem = |message: String| {
                Unfilled::Page(Problem {
                    line: number,
                    message,
                })
            };
            match (marker(line).filter(|_| unfenced.contains(&number)), open) {
                (Some((table, "start")), None) => {
                    let text = self
                        .table_text(table, source)
                        .ok_or_else(|| problem(format!("{source} has no table named `{table}`")))?;
                    if !written.insert(table) {
                        return Err(problem(format!("the table `{table}` is marked twice")));
                    }
                    out.push_str(line.trim_end());
                    out.push('\n');
                    // A link in the YAML file to a heading of the page names the page, so that it
                    // resolves from the YAML file too; on the page it becomes a fragment.
                    out.push_str(&text.replace(&format!("]({name}#"), "](#"));
                    open = Some((table, number));
                }
                (Some((table, "end")), Some((opened, _))) if table == opened => {
                    out.push_str(line);
                    open = None;
                }
                (Some((table, edge)), _) => {
                    return Err(problem(format!(
                        "the `{edge}` marker of the table `{table}` is out of place"
                    )));
                }
                (None, Some(_)) => {}
                (None, None) => out.push_str(line),
            }
        }
        if let Some((table, line)) = open {
            return Err(Unfilled::Page(Problem {
                line,
                message: format!("the table `{table}` has no `end` marker"),
            }));
        }
        let legend = (!self.statuses.is_empty()).then_some((LEGEND, self.statuses_line));
        let unmarked = legend
            .into_iter()
            .chain(
                self.named
                    .iter()
                    .map(|table| (table.name.as_str(), table.line)),
            )
            .find(|(table, _)| !written.contains(table));
        match unmarked {
            Some((table, line)) => Err(Unfilled::Source(Problem {
                line,
                message: format!("{target} has no markers for the table `{table}`"),
            })),
            None => Ok(out),
        }
    }

    /// The Markdown of the table named `name`, or `None` when the file has no such table.
    fn table_text(&self, name: &str, source: &str) -> Option<String> {
        let mut out = String::new();
        if name == LEGEND {
            if self.statuses.is_empty() {
                return None;
            }
            out.push_str("| Status | Meaning |\n| --- | --- |\n");
            for (label, meaning) in &self.statuses {
                let _ = writeln!(out, "| {} | {} |", cell(label), cell(meaning));
            }
        } else {
            let table = self.named.iter().find(|table| table.name == name)?;
            render_table(&mut out, table, source);
        }
        Some(out)
    }
}

/// The table's name and `start` or `end`, when `line` is a table marker.
fn marker(line: &str) -> Option<(&str, &str)> {
    line.trim_end()
        .strip_prefix("<!-- table:")?
        .strip_suffix(" -->")?
        .rsplit_once(':')
        .filter(|(_, edge)| matches!(*edge, "start" | "end"))
}

fn render_table(out: &mut String, table: &Table, source: &str) {
    if let Some(prefix) = &table.prefix {
        let _ = writeln!(out, "Paths are relative to `{prefix}`.\n");
    }
    let statuses = table.rows.iter().any(|row| row.status.is_some());
    let (status_heading, status_rule) = if statuses {
        (" Status |", " --- |")
    } else {
        ("", "")
    };
    let _ = writeln!(
        out,
        "| {} | Summary |{status_heading} Details |\n| --- | --- |{status_rule} --- |",
        cell(&table.item)
    );
    for row in &table.rows {
        let status = if statuses {
            format!(" {} |", cell(row.status.as_deref().unwrap_or_default()))
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "| {} | {} |{status} [Details]({source}#L{}) |",
            cell(&row.item),
            cell(&row.summary),
            row.line
        );
    }
}

/// The text of a table cell, with each `|` escaped so that it doesn't end the cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

fn table(
    name: String,
    line: usize,
    node: &Node,
    labels: &BTreeSet<&str>,
) -> Result<Table, Problem> {
    let entries = map(node, TABLE_KEYS)?;
    let rows = list(required(&entries, "rows", node)?)?;
    if rows.is_empty() {
        return Err(at(node, "a table needs at least one row"));
    }
    let rows = rows
        .iter()
        .map(|row| table_row(row, labels))
        .collect::<Result<Vec<_>, Problem>>()?;
    Ok(Table {
        name,
        line,
        item: line_text(required(&entries, "item", node)?)?,
        prefix: optional(&entries, "prefix").map(line_text).transpose()?,
        rows,
    })
}

fn table_row(node: &Node, labels: &BTreeSet<&str>) -> Result<Row, Problem> {
    let Value::Map(entries) = &node.value else {
        return Err(at(node, "a row maps its fields to their values"));
    };
    let mut seen = BTreeSet::new();
    let mut fields = Vec::new();
    for (index, (key, value)) in entries.iter().enumerate() {
        let key_text = line_text(key)?;
        if !seen.insert(key_text.clone()) {
            return Err(at(key, &format!("the row has `{key_text}` twice")));
        }
        match &value.value {
            Value::Scalar(text) => fields.push((key_text, text.clone())),
            Value::List(_) if index == 0 || key_text == "summary" || key_text == "status" => {
                return Err(at(
                    value,
                    &format!("the row's `{key_text}` is text, not a list"),
                ));
            }
            Value::List(items) if items.iter().all(|item| item.text().is_some()) => {}
            _ => return Err(at(value, "a row field is text or a list of text")),
        }
    }
    let Some((first, item)) = entries.first() else {
        return Err(at(node, "a row needs its item as its first field"));
    };
    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let summary = field("summary").ok_or_else(|| at(node, "the row has no `summary`"))?;
    if summary.contains('\n') || summary.trim().is_empty() {
        return Err(at(node, "the row's `summary` must be one line of text"));
    }
    let status = field("status");
    if let Some(status) = &status
        && !labels.contains(status.as_str())
    {
        return Err(at(
            node,
            &format!("the status `{status}` isn't one of the page's `statuses`"),
        ));
    }
    Ok(Row {
        line: first.line,
        item: line_text(item)?,
        summary,
        status,
    })
}

fn map<'n>(node: &'n Node, keys: &[&str]) -> Result<Vec<(&'n str, &'n Node)>, Problem> {
    let Value::Map(entries) = &node.value else {
        return Err(at(
            node,
            &format!("expected a map with the keys {}", keys.join(", ")),
        ));
    };
    let mut found: Vec<(&str, &Node)> = Vec::new();
    for (key, value) in entries {
        let name = key.text().unwrap_or_default();
        if !keys.contains(&name) {
            return Err(at(
                key,
                &format!("`{name}` isn't one of the keys {}", keys.join(", ")),
            ));
        }
        if found.iter().any(|(seen, _)| *seen == name) {
            return Err(at(key, &format!("`{name}` appears twice")));
        }
        found.push((name, value));
    }
    Ok(found)
}

fn list(node: &Node) -> Result<&[Node], Problem> {
    match &node.value {
        Value::List(items) => Ok(items),
        _ => Err(at(node, "expected a list")),
    }
}

fn optional<'n>(entries: &[(&str, &'n Node)], key: &str) -> Option<&'n Node> {
    entries
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, node)| *node)
}

fn required<'n>(
    entries: &[(&str, &'n Node)],
    key: &str,
    parent: &Node,
) -> Result<&'n Node, Problem> {
    optional(entries, key).ok_or_else(|| at(parent, &format!("`{key}` is missing")))
}

/// The text of a scalar that a heading or a table cell shows on one line.
fn line_text(node: &Node) -> Result<String, Problem> {
    match node.text() {
        Some(text) if !text.contains('\n') => Ok(text.to_owned()),
        Some(_) => Err(at(node, "expected one line of text")),
        None => Err(at(node, "expected text")),
    }
}

fn at(node: &Node, message: &str) -> Problem {
    Problem {
        line: node.line,
        message: message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::yaml::load;
    use super::*;

    const SOURCE: &str = "\
statuses:
  - label: tested
    meaning: A released client | tests it.
tables:
  reads:
    item: Method and path
    rows:
      - route: '`GET /widgets`'
        summary: Lists the widgets, as [Paging](widgets.md#paging) says.
        status: tested
        behavior: Returns every widget.
      - route: '`GET /widgets/{id}`'
        summary: Reads one widget.
";

    const PAGE: &str = "\
# Widgets

<!-- table:statuses:start -->
<!-- table:statuses:end -->

Prose stays, with [a link](widgets.md#paging).

<!-- table:reads:start -->
| an old row |
<!-- table:reads:end -->

After.
";

    fn tables(source: &str) -> Result<Tables, String> {
        load(source)
            .and_then(|document| Tables::read(&document))
            .map_err(|problem| problem.to_string())
    }

    fn filled(source: &str, page: &str) -> Result<String, Unfilled> {
        tables(source).expect("the file is read").fill(
            page,
            "widgets.yaml",
            "docs/services/widgets/widgets.md",
        )
    }

    #[test]
    fn each_table_is_written_between_its_markers_and_the_rest_stays() {
        assert_eq!(
            filled(SOURCE, PAGE).unwrap(),
            "\
# Widgets

<!-- table:statuses:start -->
| Status | Meaning |
| --- | --- |
| tested | A released client \\| tests it. |
<!-- table:statuses:end -->

Prose stays, with [a link](widgets.md#paging).

<!-- table:reads:start -->
| Method and path | Summary | Status | Details |
| --- | --- | --- | --- |
| `GET /widgets` | Lists the widgets, as [Paging](#paging) says. | tested | [Details](widgets.yaml#L8) |
| `GET /widgets/{id}` | Reads one widget. |  | [Details](widgets.yaml#L12) |
<!-- table:reads:end -->

After.
"
        );
    }

    #[test]
    fn a_table_with_a_prefix_names_it_before_the_rows() {
        let source = "tables:\n  reads:\n    item: Route\n    prefix: /api\n    rows:\n      - route: '`GET /widgets`'\n        summary: Lists the widgets.\n";
        assert_eq!(
            filled(
                source,
                "<!-- table:reads:start -->\n<!-- table:reads:end -->\n"
            )
            .unwrap(),
            "<!-- table:reads:start -->\nPaths are relative to `/api`.\n\n| Route | Summary | Details |\n| --- | --- | --- |\n| `GET /widgets` | Lists the widgets. | [Details](widgets.yaml#L6) |\n<!-- table:reads:end -->\n"
        );
    }

    #[test]
    fn a_page_whose_markers_do_not_match_the_tables_names_the_line() {
        let legend = "<!-- table:statuses:start -->\n<!-- table:statuses:end -->\n";
        let reads = "<!-- table:reads:start -->\n<!-- table:reads:end -->\n";
        let on_page = |line, message: &str| {
            Unfilled::Page(Problem {
                line,
                message: message.to_owned(),
            })
        };
        let in_source = |line, message: &str| {
            Unfilled::Source(Problem {
                line,
                message: message.to_owned(),
            })
        };
        for (page, expected) in [
            (
                "<!-- table:writes:start -->\n".to_owned(),
                on_page(1, "widgets.yaml has no table named `writes`"),
            ),
            (
                format!("{reads}{reads}"),
                on_page(3, "the table `reads` is marked twice"),
            ),
            (
                "<!-- table:reads:end -->\n".to_owned(),
                on_page(1, "the `end` marker of the table `reads` is out of place"),
            ),
            (
                "<!-- table:reads:start -->\n<!-- table:statuses:start -->\n".to_owned(),
                on_page(
                    2,
                    "the `start` marker of the table `statuses` is out of place",
                ),
            ),
            (
                "Text.\n<!-- table:reads:start -->\n| row |\n".to_owned(),
                on_page(2, "the table `reads` has no `end` marker"),
            ),
            (
                reads.to_owned(),
                in_source(
                    2,
                    "docs/services/widgets/widgets.md has no markers for the table `statuses`",
                ),
            ),
            (
                legend.to_owned(),
                in_source(
                    5,
                    "docs/services/widgets/widgets.md has no markers for the table `reads`",
                ),
            ),
        ] {
            assert_eq!(filled(SOURCE, &page), Err(expected), "{page}");
        }
    }

    #[test]
    fn a_file_the_tables_cannot_come_from_names_the_line_and_the_problem() {
        let row = "tables:\n  reads:\n    item: Route\n    rows:\n      - route: '`GET /`'\n";
        for (source, message) in [
            (
                "title: T\n",
                "line 1: `title` isn't one of the keys statuses, tables",
            ),
            ("statuses: []\n", "line 1: `tables` is missing"),
            (
                "tables: []\n",
                "line 1: `tables` maps each table's name to the table",
            ),
            (
                "tables:\n  statuses:\n    item: A\n",
                "line 2: `statuses` names the table of status labels",
            ),
            (
                "statuses:\n  - label: tested\n    meaning: A.\n  - label: tested\n    meaning: B.\ntables: {}\n",
                "line 4: the status `tested` is defined twice",
            ),
            (
                &format!("{row}        status: tested\n"),
                "line 5: the row has no `summary`",
            ),
            (
                &format!("{row}        summary: Root.\n        status: tested\n"),
                "line 5: the status `tested` isn't one of the page's `statuses`",
            ),
            (
                &format!("{row}        summary: |\n          Two\n          lines\n"),
                "line 5: the row's `summary` must be one line of text",
            ),
            (
                &format!("{row}        summary: Root.\n        summary: Again.\n"),
                "line 7: the row has `summary` twice",
            ),
            (
                "tables:\n  reads:\n    item: Route\n    rows: []\n",
                "line 3: a table needs at least one row",
            ),
        ] {
            assert_eq!(tables(source).unwrap_err(), message, "{source}");
        }
    }

    #[test]
    fn a_list_where_the_page_shows_text_is_refused() {
        for (old, new, field) in [
            ("status: tested", "status: [tested]", "status"),
            (
                "summary: Reads one widget.",
                "summary: [Reads one widget.]",
                "summary",
            ),
            (
                "route: '`GET /widgets/{id}`'",
                "route: ['`GET /widgets/{id}`']",
                "route",
            ),
        ] {
            let Err(error) = tables(&SOURCE.replace(old, new)) else {
                panic!("a list `{field}` is read");
            };
            assert!(
                error.ends_with(&format!("the row's `{field}` is text, not a list")),
                "{error}"
            );
        }
    }

    #[test]
    fn a_marker_in_a_fenced_code_block_is_an_example() {
        let example = "```markdown\n<!-- table:reads:start -->\n<!-- table:reads:end -->\n```\n";
        let out = filled(SOURCE, &format!("{PAGE}\n{example}")).expect("the page is filled");
        assert!(out.ends_with(example), "{out}");
    }
}
