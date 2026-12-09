//! The page rules of the HTML check: what every page must carry, read off the
//! document as a browser builds it.
//!
//! html5ever, linked into the tool, parses a file by the HTML standard: its
//! tokenizer and its tree construction, with scripting off, so that what a
//! `<noscript>` holds is read as markup. The rules look at the tree it builds
//! ([`Tree`]), and a finding stands at the line and column of the name in the
//! start tag of the element it is about (`<head>` is found at its `head`),
//! counted in characters from 1.
//!
//! A page is a file that holds a doctype, or whose `<html>` root is written as
//! a tag. Any other HTML file, such as a fragment or a header that a generator
//! includes, is no page, and the rules find nothing in it. Every page has
//!
//! - a title: a `<title>` element with text in it (a `<title>` of an inline
//!   `<svg>` belongs to the image, not to the page);
//! - a description: `<meta name="description">` with a content that is not
//!   empty;
//! - exactly one `<h1>`;
//! - alternative text on every image: an `alt` attribute, which may be empty
//!   (`alt=""`) for an image that only decorates.
//!
//! What a `<template>` holds counts as part of the page. A finding about the
//! whole page stands at its `<head>`, else at its `<html>`, else at the first
//! element written in the file, else at the file's first line; a missing
//! `<h1>` stands at the `<body>` where one is written. An element the parser
//! adds without a tag, such as the `<head>` of a page that writes none, has no
//! place in the file, so a finding never stands there.
//!
//! Nothing in the file switches a rule off: no configuration of the
//! repository is read, and no comment reaches them. Only an `[[exclude]]`
//! entry of the declaration takes a page out.
//!
//! The same tree tells the build `asciidoctor` what a page it built would
//! load by an address ([`loads`]).

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use html5ever::interface::ElemName;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{
    ElementFlags, NodeOrText, QuirksMode, TreeBuilder, TreeBuilderOpts, TreeSink,
};
use html5ever::{Attribute, LocalName, Namespace, QualName, TokenizerResult, local_name, ns};

use crate::run::Finding;

/// The name the rules go by, as `page/<rule>` in front of every finding.
pub const NAME: &str = "page";

/// One node of a [`Tree`]: the document, an element, a text, or anything
/// else the parser makes (a comment, a fragment), which the rules pass over.
#[derive(Debug)]
struct Node {
    /// The node it hangs from; none for the document, a fragment and a node
    /// not placed yet.
    parent: Option<usize>,
    /// The nodes that hang from it, in order.
    children: Vec<usize>,
    /// The element's name; empty for every other node.
    name: QualName,
    /// The element's attributes.
    attributes: Vec<Attribute>,
    /// What a text holds; none for every other node.
    text: Option<String>,
    /// What a `<template>` holds: a fragment of its own.
    contents: Option<usize>,
    /// Where the name in the element's start tag begins, as a byte offset
    /// into the file; none for an element the parser adds without a tag.
    written: Option<usize>,
}

impl Node {
    /// A node with no name, no text and no place yet.
    fn new() -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            name: QualName::new(None, ns!(), local_name!("")),
            attributes: Vec::new(),
            text: None,
            contents: None,
            written: None,
        }
    }

    /// Whether it is the HTML element of this name.
    fn is(&self, local: &str) -> bool {
        self.name.ns == ns!(html) && &*self.name.local == local
    }

    /// The value of an attribute without a namespace.
    fn attribute(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name.ns == ns!() && &*attribute.name.local == local)
            .map(|attribute| &*attribute.value)
    }
}

/// The name of an element, as html5ever asks for it.
#[derive(Debug)]
pub struct Name(QualName);

impl ElemName for Name {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

/// The tree html5ever builds a document into: every node in the order it was
/// made, the document first. The page rules read it; it serves nothing else.
#[derive(Debug)]
pub struct Tree {
    nodes: RefCell<Vec<Node>>,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            nodes: RefCell::new(vec![Node::new()]),
        }
    }
}

impl Tree {
    /// Adds a node and gives back its handle.
    fn add(&self, node: Node) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(node);
        nodes.len() - 1
    }

    /// Takes a node from the node it hangs from, if any.
    fn detach(nodes: &mut [Node], child: usize) {
        if let Some(parent) = nodes[child].parent.take() {
            nodes[parent].children.retain(|&each| each != child);
        }
    }

    /// Puts a node or a text into `parent` at `index` of its children. A
    /// text that would follow a text is joined to it, as the standard builds
    /// the tree.
    fn insert(&self, parent: usize, index: usize, child: NodeOrText<usize>) {
        let node = match child {
            NodeOrText::AppendNode(node) => node,
            NodeOrText::AppendText(text) => {
                let mut nodes = self.nodes.borrow_mut();
                let before = index.checked_sub(1).map(|at| nodes[parent].children[at]);
                if let Some(joined) = before.and_then(|at| nodes[at].text.as_mut()) {
                    joined.push_str(&text);
                    return;
                }
                drop(nodes);
                let mut node = Node::new();
                node.text = Some(text.to_string());
                self.add(node)
            }
        };
        let mut nodes = self.nodes.borrow_mut();
        Self::detach(&mut nodes, node);
        nodes[node].parent = Some(parent);
        nodes[parent].children.insert(index, node);
    }
}

impl TreeSink for Tree {
    type Handle = usize;
    type Output = Self;
    type ElemName<'a> = Name;

    fn finish(self) -> Self {
        self
    }

    // Whether the file breaks the rules of HTML is no page rule.
    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> usize {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> Name {
        Name(self.nodes.borrow()[*target].name.clone())
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> usize {
        // The fragment first, so that the element is the last node made for
        // its tag (see `Watch`).
        let contents = flags.template.then(|| self.add(Node::new()));
        let mut node = Node::new();
        node.name = name;
        node.attributes = attrs;
        node.contents = contents;
        self.add(node)
    }

    fn create_comment(&self, _: StrTendril) -> usize {
        self.add(Node::new())
    }

    fn create_pi(&self, _: StrTendril, _: StrTendril) -> usize {
        self.add(Node::new())
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        let index = self.nodes.borrow()[*parent].children.len();
        self.insert(*parent, index, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &usize,
        prev_element: &usize,
        child: NodeOrText<usize>,
    ) {
        if self.nodes.borrow()[*element].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    // The doctype is seen as a token (see `Watch`), wherever it stands.
    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    fn get_template_contents(&self, target: &usize) -> usize {
        self.nodes.borrow()[*target].contents.unwrap_or(*target)
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &usize, new_node: NodeOrText<usize>) {
        let nodes = self.nodes.borrow();
        let place = nodes[*sibling].parent.map(|parent| {
            let index = nodes[parent]
                .children
                .iter()
                .position(|&child| child == *sibling)
                .unwrap_or_default();
            (parent, index)
        });
        drop(nodes);
        if let Some((parent, index)) = place {
            self.insert(parent, index, new_node);
        }
    }

    fn add_attrs_if_missing(&self, target: &usize, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        let attributes = &mut nodes[*target].attributes;
        for attribute in attrs {
            if !attributes.iter().any(|each| each.name == attribute.name) {
                attributes.push(attribute);
            }
        }
    }

    fn remove_from_parent(&self, target: &usize) {
        Self::detach(&mut self.nodes.borrow_mut(), *target);
    }

    fn reparent_children(&self, node: &usize, new_parent: &usize) {
        let mut nodes = self.nodes.borrow_mut();
        let children = std::mem::take(&mut nodes[*node].children);
        for &child in &children {
            nodes[child].parent = Some(*new_parent);
        }
        nodes[*new_parent].children.extend(children);
    }
}

/// What stands between html5ever's tokenizer and its tree builder: it hands
/// every token on, and notes what the tree does not keep, namely whether the
/// file holds a doctype and where the start tag of each element begins.
///
/// The file is fed in pieces, each beginning at a `<` ([`parse`]), and every
/// such `<` is noted in `starts` before its piece is fed. A tag, a comment and
/// a doctype are each handed on when their `>` is read. So the `<` of a start
/// tag is the first noted one after the last of them that its name follows:
/// what lies between them is text, where a `<` before a letter opens a tag,
/// and a `<` inside a value of the tag's attributes comes after its own. The
/// element made for the tag is the last node the tree builder makes for it:
/// what the standard adds without a tag, such as a `<tbody>` around a `<tr>`,
/// is made before it.
struct Watch<'s> {
    /// The tree builder, with the [`Tree`] it builds.
    builder: TreeBuilder<usize, Tree>,
    /// The file.
    source: &'s str,
    /// The byte offset of every `<` fed so far.
    starts: RefCell<Vec<usize>>,
    /// How many of `starts` were noted when the last tag, comment or doctype
    /// was handed on.
    closed: Cell<usize>,
    /// Whether a doctype was read.
    doctype: Cell<bool>,
}

impl Watch<'_> {
    /// Where the name of the start tag just read begins: after the first `<`
    /// since the last tag, comment or doctype that is followed by `name`, in
    /// any case, and then by what ends a name.
    fn written(&self, name: &str) -> Option<usize> {
        let bytes = self.source.as_bytes();
        let starts = self.starts.borrow();
        starts[self.closed.get()..].iter().find_map(|&start| {
            let from = start + 1;
            let end = from + name.len();
            let named = bytes
                .get(from..end)
                .is_some_and(|written| written.eq_ignore_ascii_case(name.as_bytes()));
            let ended = bytes.get(end).is_none_or(|byte| {
                matches!(byte, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' | b'/' | b'>')
            });
            (named && ended).then_some(from)
        })
    }

    /// Notes that a tag, a comment or a doctype was handed on.
    fn close(&self) {
        self.closed.set(self.starts.borrow().len());
    }
}

impl TokenSink for Watch<'_> {
    type Handle = usize;

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<usize> {
        // For a start tag, where its name begins, if it can be found.
        let start = match &token {
            Token::TagToken(tag) => {
                let start = (tag.kind == TagKind::StartTag).then(|| self.written(&tag.name));
                self.close();
                start
            }
            Token::CommentToken(_) => {
                self.close();
                None
            }
            Token::DoctypeToken(_) => {
                self.doctype.set(true);
                self.close();
                None
            }
            _ => None,
        };
        let first = self.builder.sink.nodes.borrow().len();
        let result = self.builder.process_token(token, line_number);
        if let Some(written) = start {
            let mut nodes = self.builder.sink.nodes.borrow_mut();
            let made = nodes.len();
            if let Some(element) = nodes[first..made]
                .last_mut()
                .filter(|node| !node.name.local.is_empty())
            {
                element.written = written;
            }
        }
        result
    }

    fn end(&self) {
        self.builder.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.builder
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// A document as parsed: its nodes and whether it holds a doctype.
struct Parsed {
    nodes: Vec<Node>,
    doctype: bool,
}

/// Parses a file, fed in pieces that each begin at a `<` (see [`Watch`]).
fn parse(source: &str) -> Parsed {
    let options = TreeBuilderOpts {
        scripting_enabled: false,
        ..TreeBuilderOpts::default()
    };
    let watch = Watch {
        builder: TreeBuilder::new(Tree::default(), options),
        source,
        starts: RefCell::new(Vec::new()),
        closed: Cell::new(0),
        doctype: Cell::new(false),
    };
    let tokenizer = Tokenizer::new(watch, TokenizerOpts::default());
    let queue = BufferQueue::default();
    // The tokenizer stops after a `</script>`, for a script to run, and goes
    // on when it is fed again.
    let feed = |piece: &str| {
        queue.push_back(StrTendril::from_slice(piece));
        while !matches!(tokenizer.feed(&queue), TokenizerResult::Done) {}
    };
    let mut from = 0;
    for (at, _) in source.match_indices('<') {
        feed(&source[from..at]);
        tokenizer.sink.starts.borrow_mut().push(at);
        from = at;
    }
    feed(&source[from..]);
    tokenizer.end();
    let Watch {
        builder, doctype, ..
    } = tokenizer.sink;
    Parsed {
        nodes: builder.sink.nodes.into_inner(),
        doctype: doctype.get(),
    }
}

/// Where each line of a file begins, to turn a byte offset into a line and a
/// column. A line ends at a line feed, a carriage return, or both together.
struct Lines<'s> {
    source: &'s str,
    starts: Vec<usize>,
}

impl<'s> Lines<'s> {
    fn new(source: &'s str) -> Self {
        let bytes = source.as_bytes();
        let mut starts = vec![0];
        for (at, byte) in bytes.iter().enumerate() {
            let ends = *byte == b'\n' || (*byte == b'\r' && bytes.get(at + 1) != Some(&b'\n'));
            if ends {
                starts.push(at + 1);
            }
        }
        Self { source, starts }
    }

    /// The line and the column of a byte offset, both from 1, the column in
    /// characters.
    fn position(&self, offset: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|&start| start <= offset);
        let begins = self.starts[line - 1];
        let column = self.source[begins..offset].chars().count() + 1;
        (line, column)
    }
}

impl Parsed {
    /// Every element and text in the order of the tree, what a `<template>`
    /// holds right after it.
    fn order(&self) -> Vec<usize> {
        let mut order = Vec::new();
        let mut stack = vec![0];
        while let Some(node) = stack.pop() {
            order.push(node);
            let node = &self.nodes[node];
            stack.extend(node.children.iter().rev());
            if let Some(contents) = node.contents {
                stack.extend(self.nodes[contents].children.iter().rev());
            }
        }
        order
    }

    /// The text a node holds, with the text of every node below it.
    fn text(&self, node: usize) -> String {
        let node = &self.nodes[node];
        let mut text = node.text.clone().unwrap_or_default();
        for &child in &node.children {
            text.push_str(&self.text(child));
        }
        text
    }

    /// What the page rules find, at their places; nothing for a file that is
    /// no page.
    fn findings(&self, lines: &Lines<'_>) -> Vec<Finding> {
        let order = self.order();
        let elements = |local: &'static str| {
            order
                .iter()
                .map(|&node| &self.nodes[node])
                .filter(move |node| node.is(local))
        };
        let written = |local: &'static str| elements(local).find_map(|node| node.written);
        if !self.doctype && written("html").is_none() {
            return Vec::new();
        }
        let first = order
            .iter()
            .filter_map(|&node| self.nodes[node].written)
            .min();
        let at = |offset: Option<usize>| offset.map(|offset| lines.position(offset));
        // A file with no element written: its first line.
        let page = at(written("head").or_else(|| written("html")).or(first)).or(Some((1, 1)));
        let mut findings: Vec<Finding> = Vec::new();
        let mut report = |position: Option<(usize, usize)>, rule: &str, message: String| {
            findings.push(Finding {
                position,
                message: format!("{NAME}/{rule}: {message}"),
            });
        };

        let titled = order
            .iter()
            .filter(|&&node| self.nodes[node].is("title"))
            .any(|&node| !self.text(node).trim().is_empty());
        if !titled {
            report(
                page,
                "title",
                "the page has no title: give it a <title> element with text in it".to_owned(),
            );
        }

        let described = elements("meta").any(|meta| {
            meta.attribute("name")
                .is_some_and(|name| name.to_lowercase() == "description")
                && meta
                    .attribute("content")
                    .is_some_and(|content| !content.trim().is_empty())
        });
        if !described {
            report(
                page,
                "description",
                "the page has no description: give it <meta name=\"description\" content=\"...\"> \
                 with text in the content"
                    .to_owned(),
            );
        }

        let headings: Vec<&Node> = elements("h1").collect();
        match headings.split_first() {
            None => report(
                at(written("body")).or(page),
                "one-h1",
                "the page has no <h1>, and a page has exactly one".to_owned(),
            ),
            Some((_, more)) => {
                for heading in more {
                    report(
                        at(heading.written),
                        "one-h1",
                        format!(
                            "the page has {} <h1> elements, and a page has exactly one; this is \
                             one too many",
                            headings.len()
                        ),
                    );
                }
            }
        }

        for image in elements("img").filter(|image| image.attribute("alt").is_none()) {
            let named = image
                .attribute("src")
                .filter(|source| !source.is_empty())
                .map_or_else(
                    || "this image".to_owned(),
                    |source| format!("the image {source}"),
                );
            report(
                at(image.written),
                "image-alt",
                format!(
                    "{named} has no alternative text: give it an alt attribute, alt=\"\" where it \
                     only decorates"
                ),
            );
        }

        // In the order of the file, each rule in its order where two stand
        // at one place.
        findings.sort_by_key(|finding| finding.position);
        findings
    }
}

/// What the page rules find in a file, each at its line and column. A file
/// that is not UTF-8 is read with every byte that is not replaced, and a byte
/// order mark it opens with is no part of it.
#[must_use]
pub fn findings(bytes: &[u8]) -> Vec<Finding> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    parse(text).findings(&Lines::new(text))
}

/// One thing a page would load or run by itself to be shown, which keeps it
/// from standing alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load {
    /// Something it names by an address rather than embeds.
    Address {
        /// Where the page names it: an element with the attribute, such as
        /// `<img src>`, or `@import` or `url()` in the style of an element.
        what: String,
        /// The address, as the page writes it.
        address: String,
    },
    /// A script it runs, which can load whatever it likes.
    Script {
        /// The `<script>` element, or the element with its event-handler
        /// attribute, such as `<img onerror>`.
        what: String,
    },
}

impl Load {
    /// The same, found in a document a frame holds (`srcdoc`), and so named
    /// with the frame.
    fn within(self, frame: &str) -> Self {
        match self {
            Self::Address { what, address } => Self::Address {
                what: format!("{what} in {frame}"),
                address,
            },
            Self::Script { what } => Self::Script {
                what: format!("{what} in {frame}"),
            },
        }
    }
}

/// The values of `rel` that only name a link the reader follows, or say
/// something about one, and load nothing by themselves. A `<link>` whose
/// `rel` holds any other value, such as `stylesheet`, `icon` or `preload`,
/// loads what it names.
pub const FOLLOWED: &[&str] = &[
    "alternate",
    "author",
    "bookmark",
    "canonical",
    "external",
    "help",
    "license",
    "me",
    "next",
    "nofollow",
    "noopener",
    "noreferrer",
    "opener",
    "prev",
    "search",
    "tag",
];

/// The HTML elements whose attributes name what the browser loads by itself
/// to show the page, with those attributes. An attribute that holds a list of
/// candidates (`srcset`) is read as one.
pub const LOADING: &[(&str, &[&str])] = &[
    ("audio", &["src"]),
    ("embed", &["src"]),
    ("frame", &["src"]),
    ("iframe", &["src"]),
    ("img", &["src", "srcset"]),
    ("input", &["src"]),
    ("object", &["data"]),
    ("source", &["src", "srcset"]),
    ("track", &["src"]),
    ("video", &["src", "poster"]),
];

/// The SVG elements that load what their `href` or `xlink:href` names.
pub const SVG_LOADING: &[&str] = &["feImage", "image", "use"];

/// What a value names when it is an address: [`None`] for a value that is
/// empty, that is a fragment of the page itself (`#…`), or that embeds what
/// it names (`data:`).
fn address(value: &str) -> Option<&str> {
    let value = value.trim();
    let embedded = value
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
    (!value.is_empty() && !value.starts_with('#') && !embedded).then_some(value)
}

/// The addresses of a `srcset`: each candidate is an address up to the next
/// white space, with a comma at its end taken off, and the descriptors after
/// it up to the next comma.
fn candidates(srcset: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return found;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let candidate = rest[..end].trim_end_matches(',');
        found.push(candidate);
        rest = if rest[..end].ends_with(',') {
            &rest[end..]
        } else {
            rest[end..]
                .find(',')
                .map_or("", |comma| &rest[end + comma..])
        };
    }
}

/// A string of CSS that opens at `chars[at]`, its quote: what it holds, with
/// every escaped character taken as written, and where it ends. A line break
/// that is not escaped ends it, as CSS ends a string there.
fn string(chars: &[char], at: usize) -> (String, usize) {
    let quote = chars[at];
    let mut value = String::new();
    let mut next = at + 1;
    while let Some(&c) = chars.get(next) {
        match c {
            '\\' => {
                value.extend(chars.get(next + 1));
                next += 2;
            }
            '\n' | '\r' | '\x0c' => return (value, next),
            _ if c == quote => return (value, next + 1),
            _ => {
                value.push(c);
                next += 1;
            }
        }
    }
    (value, next)
}

/// Whether `chars` holds `word` at `at`, in any case.
fn holds(chars: &[char], at: usize, word: &str) -> bool {
    word.chars().enumerate().all(|(index, w)| {
        chars
            .get(at + index)
            .is_some_and(|c| c.eq_ignore_ascii_case(&w))
    })
}

/// Where the white space that starts at `at` ends.
fn blank(chars: &[char], at: usize) -> usize {
    let mut next = at;
    while chars.get(next).is_some_and(|c| c.is_whitespace()) {
        next += 1;
    }
    next
}

/// Where the white space and the comments that start at `at` end.
fn gap(chars: &[char], at: usize) -> usize {
    let mut next = blank(chars, at);
    while holds(chars, next, "/*") {
        next = comment(chars, next);
        next = blank(chars, next);
    }
    next
}

/// Where the comment that opens at `at` ends: after its `*/`, or at the end.
fn comment(chars: &[char], at: usize) -> usize {
    let mut end = at + 2;
    while end < chars.len() && !holds(chars, end, "*/") {
        end += 1;
    }
    end + 2
}

/// What the argument of a `url(` that ends at `at` names, and where it ends.
fn argument(chars: &[char], at: usize) -> (String, usize) {
    let mut next = blank(chars, at);
    if matches!(chars.get(next), Some('"' | '\'')) {
        return string(chars, next);
    }
    let mut value = String::new();
    while let Some(&c) = chars.get(next) {
        if c == ')' || c.is_whitespace() {
            break;
        }
        value.push(c);
        next += 1;
    }
    (value, next)
}

/// What a text of CSS loads: the argument of every `url(` and the string of
/// every `@import`, outside comments and strings, each with how it is named.
/// The `url()` of an `@namespace` names a namespace and loads nothing. A name
/// written with an escape, such as `u\72l(`, is not seen.
fn css(text: &str) -> Vec<(&'static str, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if holds(&chars, at, "/*") {
            at = comment(&chars, at);
        } else if holds(&chars, at, "@namespace") {
            at += chars[at..].iter().position(|&c| c == ';').unwrap_or(0) + 1;
        } else if c == '"' || c == '\'' {
            at = string(&chars, at).1;
        } else if c == '\\' {
            at += 2;
        } else if holds(&chars, at, "url(") {
            let (value, end) = argument(&chars, at + 4);
            found.push(("url()", value));
            at = end;
        } else if holds(&chars, at, "@import") {
            let next = gap(&chars, at + 7);
            // `@import url(…)` is read as a `url(` next.
            if matches!(chars.get(next), Some('"' | '\'')) {
                let (value, end) = string(&chars, next);
                found.push(("@import", value));
                at = end;
            } else {
                at = next;
            }
        } else {
            at += 1;
        }
    }
    found
}

impl Node {
    /// The value of an attribute of this local name, in any namespace, such
    /// as `href` or `xlink:href`.
    fn attribute_named(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| &*attribute.name.local == local)
            .map(|attribute| &*attribute.value)
    }

    /// Whether a `<link>` loads what it names: its `rel` holds a value that is
    /// not only about a link the reader follows.
    fn loads(&self) -> bool {
        self.attribute("rel").is_none_or(|rel| {
            rel.split_ascii_whitespace()
                .any(|value| !FOLLOWED.contains(&value.to_ascii_lowercase().as_str()))
        })
    }
}

/// Everything a page would load or run by itself to be shown, in the order
/// of the page:
///
/// - every script it runs: a `script` element, in any namespace and with or
///   without an address, and an event-handler attribute, one whose name
///   starts with `on`, of any element;
/// - the address of a `<link>` that loads what it names, such as a
///   stylesheet or an icon, but not one the reader follows ([`FOLLOWED`]),
///   in its `href` and every candidate of its `imagesrcset`;
/// - the address in an attribute of an element that loads it ([`LOADING`]),
///   and in the `href` or `xlink:href` of an SVG element that loads it
///   ([`SVG_LOADING`]);
/// - the address in a `background` attribute;
/// - the address of every `@import` and `url()` in a `<style>` element and in
///   a `style` attribute, read outside comments and strings;
/// - everything the document of a frame's `srcdoc` would load or run, read
///   as a page of its own.
///
/// What a value embeds (`data:`), an empty value and a fragment of the page
/// itself (`#…`) are no address. A file that is not UTF-8 is read with every
/// byte that is not replaced.
#[must_use]
pub fn loads(bytes: &[u8]) -> Vec<Load> {
    let text = String::from_utf8_lossy(bytes);
    let parsed = parse(&text);
    let mut found = Vec::new();
    for &index in &parsed.order() {
        let node = &parsed.nodes[index];
        let local = &*node.name.local;
        let mut add = |what: String, value: &str| {
            if let Some(address) = address(value) {
                found.push(Load::Address {
                    what,
                    address: address.to_owned(),
                });
            }
        };
        if node.is("link") && node.loads() {
            add(
                "<link href>".to_owned(),
                node.attribute("href").unwrap_or_default(),
            );
            let srcset = node.attribute("imagesrcset").unwrap_or_default();
            for candidate in candidates(srcset) {
                add("<link imagesrcset>".to_owned(), candidate);
            }
        }
        if node.name.ns == ns!(html) {
            for (element, attributes) in LOADING.iter().filter(|(element, _)| *element == local) {
                for attribute in *attributes {
                    let value = node.attribute(attribute).unwrap_or_default();
                    let what = format!("<{element} {attribute}>");
                    if *attribute == "srcset" {
                        for candidate in candidates(value) {
                            add(what.clone(), candidate);
                        }
                    } else {
                        add(what, value);
                    }
                }
            }
            let background = node.attribute("background").unwrap_or_default();
            add(format!("<{local} background>"), background);
        }
        if node.name.ns == ns!(svg) && SVG_LOADING.contains(&local) {
            let href = node.attribute_named("href").unwrap_or_default();
            add(format!("<{local} href>"), href);
        }
        let mut styles = Vec::new();
        if local == "style" {
            styles.push((format!("<{local}>"), parsed.text(index)));
        }
        if let Some(style) = node.attribute("style") {
            styles.push((format!("<{local} style>"), style.to_owned()));
        }
        for (place, style) in styles {
            for (name, value) in css(&style) {
                add(format!("{name} in {place}"), &value);
            }
        }
        if local == "script" {
            found.push(Load::Script {
                what: "<script>".to_owned(),
            });
        }
        for attribute in &node.attributes {
            let name = attribute.name.local.to_ascii_lowercase();
            if name.starts_with("on") {
                found.push(Load::Script {
                    what: format!("<{local} {name}>"),
                });
            }
        }
        if let Some(document) = node.attribute("srcdoc") {
            let frame = format!("<{local} srcdoc>");
            found.extend(
                loads(document.as_bytes())
                    .into_iter()
                    .map(|load| load.within(&frame)),
            );
        }
    }
    found
}
