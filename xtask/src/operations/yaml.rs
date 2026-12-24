//! Reads a page's YAML file into nodes that remember their lines, so a table row can link to the
//! line where its entry starts.

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};

use yaml_rust2::scanner::Marker;

use super::Problem;

/// One value of the YAML file and the line it starts on, counted from 1.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) line: usize,
    pub(super) value: Value,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Value {
    /// A scalar's text, whatever its style, so `true` and `7.4` stay text.
    Scalar(String),
    List(Vec<Node>),
    /// The keys in the file's order, each with the node of its key and the node of its value.
    Map(Vec<(Node, Node)>),
}

impl Node {
    pub(super) fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Scalar(text) => Some(text),
            _ => None,
        }
    }
}

/// The single document in `source`, or a message that names the line of the problem.
pub(super) fn load(source: &str) -> Result<Node, Problem> {
    let mut builder = Builder::default();
    Parser::new_from_str(source)
        .load(&mut builder, true)
        .map_err(|error| Problem {
            line: error.marker().line(),
            message: error.info().trim_end_matches('.').to_owned(),
        })?;
    if let Some(problem) = builder.problem {
        return Err(problem);
    }
    let mut documents = builder.documents;
    match (documents.pop(), documents.is_empty()) {
        (Some(document), true) => Ok(document),
        _ => Err(Problem {
            line: 1,
            message: "the file must hold exactly one YAML document".to_owned(),
        }),
    }
}

/// Builds nodes from the parser's events.
#[derive(Default)]
struct Builder {
    /// The open lists and maps, innermost last, each with the line it starts on.
    open: Vec<(usize, Open)>,
    documents: Vec<Node>,
    /// The first construct the pages don't use: an anchor, an alias, or a tag.
    problem: Option<Problem>,
}

enum Open {
    List(Vec<Node>),
    /// The finished entries, and the key node that waits for its value.
    Map(Vec<(Node, Node)>, Option<Node>),
}

impl Builder {
    fn add(&mut self, node: Node) {
        match self.open.last_mut() {
            None => self.documents.push(node),
            Some((_, Open::List(items))) => items.push(node),
            Some((_, Open::Map(entries, pending))) => match pending.take() {
                Some(key) => entries.push((key, node)),
                None => *pending = Some(node),
            },
        }
    }

    fn refuse(&mut self, mark: Marker, what: &str) {
        self.problem.get_or_insert_with(|| Problem {
            line: mark.line(),
            message: format!("the pages don't use {what}; write the value out"),
        });
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, ev: Event, mark: Marker) {
        match ev {
            Event::Alias(_) => self.refuse(mark, "aliases"),
            Event::Scalar(_, _, anchor, _)
            | Event::SequenceStart(anchor, _)
            | Event::MappingStart(anchor, _)
                if anchor != 0 =>
            {
                self.refuse(mark, "anchors");
            }
            Event::Scalar(_, _, _, Some(_))
            | Event::SequenceStart(_, Some(_))
            | Event::MappingStart(_, Some(_)) => self.refuse(mark, "tags"),
            Event::Scalar(text, ..) => self.add(Node {
                line: mark.line(),
                value: Value::Scalar(text),
            }),
            Event::SequenceStart(..) => self.open.push((mark.line(), Open::List(Vec::new()))),
            Event::MappingStart(..) => self.open.push((mark.line(), Open::Map(Vec::new(), None))),
            Event::SequenceEnd | Event::MappingEnd => {
                if let Some((line, open)) = self.open.pop() {
                    let value = match open {
                        Open::List(items) => Value::List(items),
                        Open::Map(entries, _) => Value::Map(entries),
                    };
                    self.add(Node { line, value });
                }
            }
            Event::Nothing
            | Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart
            | Event::DocumentEnd => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(line: usize, text: &str) -> Node {
        Node {
            line,
            value: Value::Scalar(text.to_owned()),
        }
    }

    #[test]
    fn each_key_keeps_its_line_and_the_file_order() {
        let document = load("title: Pages\nrows:\n  - name: one\n    version: 7.4\n").unwrap();
        let Value::Map(entries) = document.value else {
            panic!("not a map: {document:?}");
        };
        assert_eq!(entries[0], (scalar(1, "title"), scalar(1, "Pages")));
        assert_eq!(entries[1].0, scalar(2, "rows"));
        let Value::List(rows) = &entries[1].1.value else {
            panic!("not a list: {:?}", entries[1].1);
        };
        let Value::Map(row) = &rows[0].value else {
            panic!("not a map: {:?}", rows[0]);
        };
        assert_eq!(row[0], (scalar(3, "name"), scalar(3, "one")));
        assert_eq!(row[1], (scalar(4, "version"), scalar(4, "7.4")));
    }

    #[test]
    fn anchors_aliases_tags_and_several_documents_are_refused() {
        for (source, message) in [
            (
                "a: &x 1\nb: *x\n",
                "line 1: the pages don't use anchors; write the value out",
            ),
            (
                "a: !text 1\n",
                "line 1: the pages don't use tags; write the value out",
            ),
            (
                "a: 1\n---\nb: 2\n",
                "line 1: the file must hold exactly one YAML document",
            ),
        ] {
            assert_eq!(load(source).unwrap_err().to_string(), message, "{source}");
        }
    }

    #[test]
    fn a_syntax_error_names_its_line() {
        let error = load("a: 1\nb: [\n").unwrap_err();
        assert_eq!(error.line, 3, "{error}");
    }
}
