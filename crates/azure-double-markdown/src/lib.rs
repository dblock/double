//! Reads a Markdown page for the checks that follow links between pages or check its tables.
//!
//! The page is read as `CommonMark` as `pulldown-cmark` implements it, with GitHub's tables and
//! footnotes turned on and heading attributes off; a heading's anchor then follows GitHub's slug
//! rule. Block structure comes from the parser; the crate's own code is the slug rule, reading
//! HTML `id`s and link reference definitions, and decoding a fragment. [`anchors`] is the one
//! place that finds the anchors of a page's headings and HTML `id`s, [`decoded`] reads the `%`
//! escapes of a link's fragment, and [`names`] says whether a fragment names an anchor, so the
//! checks that compare a fragment with a page's anchors find the same anchors and read a
//! fragment the same way.
//! [`outside_code`], [`lines`], and [`without_code`] say which text of a page is prose rather
//! than code, and [`definition`] reads the target of a link reference definition. [`tables`]
//! finds a page's tables and counts the cells of each row as written, and [`cell_texts`] gives the
//! text that each table cell shows.
//!
//! The crate's tests establish which anchors a page has in these cases, and the crate claims
//! nothing beyond them; GitHub's own renderer can read unusual Markdown differently:
//!
//! - A heading's anchor is its text as a reader sees it, in lowercase, with each space as `-`,
//!   and without any character other than `-` and a Unicode word character: a letter, a mark, a
//!   decimal digit, a connector such as `_`, or a joiner, as `regex-syntax` defines `\w`; so `½`,
//!   `²`, a tab, a no-break space, and an emoji go, while `é` written with a combining accent stays.
//!   Emphasis marks, a
//!   link's target, a reference link's label, HTML tags, and an image aren't part of that text.
//!   An `_` that marks no emphasis, as in `foo__bar`, stays. A character reference is the
//!   character it names, and a code span's text counts as written. An emoji shortcode such as
//!   `:rocket:` counts as its text, and a footnote reference as the footnote's number. A heading whose anchor a heading above took gets the smallest `-1`,
//!   `-2`, and so on that no heading took, counting on from the last suffix that anchor got, so
//!   `Setup`, `Setup-1`, `Setup` give `setup`, `setup-1`, `setup-2`; an HTML `id` takes no part.
//!   A heading with nothing in it has no anchor and isn't counted, and one whose text has no word
//!   character, such as `???`, has an empty anchor that no link names but that the next such
//!   heading counts, so it gets `-1`.
//! - ATX and setext headings count, in a list item or a block quote too. A line of `-` underlines
//!   only the text right above it in the same container; after a block quote or a lazy list line
//!   it is a thematic break.
//! - A `#` line in a fenced code block, an indented code block, an HTML block, or an HTML comment
//!   is no heading. A fence in a list item or a block quote, nested or not, ends with its
//!   container, an unclosed fence runs to the end of its container, and a fence line inside an
//!   indented code block opens no fence.
//! - The `id` of an HTML element and the `name` of an `<a>` element are anchors. HTML is read
//!   the way an HTML tokenizer reads tags and comments, across the lines of an HTML block: a tag
//!   can span lines; attributes are read whole, with names in any case, spaces around `=`, and
//!   values in double quotes, single quotes, or none, and the first of a repeated attribute
//!   counts; text inside an attribute's value is no tag, attribute, or comment. A comment runs
//!   from `<!--` outside a tag to the next `-->` (or `--!>`), wherever that is, and `<!-->` and
//!   `<!--->` are whole comments. Other text after `<!` or `<?`, and after `</` and a non-letter,
//!   runs to the next `>`. An `id` inside any of these, or on an end tag, is no anchor.
//! - Only an element that GitHub keeps names an anchor: `a`, `b`, `blockquote`, `br`, `code`,
//!   `dd`, `del`, `details`, `div`, `dl`, `dt`, `em`, `h1` to `h6`, `hr`, `i`, `img`, `ins`, `kbd`,
//!   `li`, `mark`, `ol`, `p`, `picture`, `pre`, `q`, `rp`, `rt`, `ruby`, `s`, `samp`, `section`,
//!   `source`, `span`, `strike`, `strong`, `sub`, `summary`, `sup`, `table`, `tbody`, `td`,
//!   `tfoot`, `th`, `thead`, `tr`, `tt`, `ul`, `var`, and `video`. HTML in an image's description
//!   is the image's text, not an element, so it names nothing; HTML in a link's text does.
//! - An `id` or `name` has its character references decoded the way HTML decodes them in an
//!   attribute: numeric ones with or without `;` (`&#128;` to `&#159;` as Windows-1252), named
//!   ones with `;`, and the legacy names such as `&amp` without `;` unless a letter, a digit, or
//!   `=` follows. It is an anchor as written and in lowercase, as GitHub writes it.
//! - A footnote reference matches its definition's label in any case, folded as Unicode folds
//!   case, so `[^NOTE]` names `[^note]` and `[^STRASSE]` names `[^straße]`; the first of repeated
//!   definitions counts. A label with a space or tab in it is no footnote, and the reference
//!   stays as its text. Footnotes are numbered in order of first reference, counting references
//!   inside footnote definitions too. Only a referenced footnote is shown, after the page and in
//!   number order, so headings and `id`s in it take their anchors after the page's, and an
//!   unreferenced one names nothing. A shown footnote has the `id` `fn-` and its label, and each
//!   shown reference `fnref-` and the label, with `-2`, `-3`, and so on from the second
//!   reference, counting references that aren't shown; the label is as its definition writes
//!   it, with `"`, `<`, `>`, `\`, `^`, `` ` ``, `{`, `|`, `}`, and non-ASCII characters
//!   `%`-escaped.
//! - A fragment's `%` escapes are `%` and two hexadecimal digits, so `%+A` is no escape, and
//!   bytes that aren't UTF-8 become U+FFFD. A fragment names an anchor either as written or
//!   decoded, the two forms HTML tries.
//!
//! It doesn't handle a tag or comment that runs from one HTML block or paragraph into the next,
//! or an element that HTML moves or drops by where it sits, such as a table cell outside a table.
//!
//! ```
//! let page = "# The _Guide_\n\nTools &amp; tips\n---\n\n```\n# Not a heading\n```\n";
//! let anchors = azure_double_markdown::anchors(page);
//!
//! assert!(anchors.contains("the-guide"));
//! assert!(anchors.contains("tools--tips"));
//! assert!(!anchors.contains("not-a-heading"));
//! ```

mod anchors;
mod footnotes;
mod html;
mod lines;
mod percent;
mod tables;

pub use anchors::{anchors, definition};
pub use lines::{lines, outside_code, without_code};
pub use percent::{decoded, names};
pub use tables::{Table, cell_texts, tables};

/// Returns the events of `text` read as `CommonMark` with GitHub's tables and
/// footnotes, as the evidence check reads a description.
fn parser(text: &str) -> pulldown_cmark::Parser<'_> {
    pulldown_cmark::Parser::new_ext(text, options())
}

fn options() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;
    Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES
}
