//! Turn the parser's mix of literal markup, interpolations and `@if`/`@for`
//! blocks into a small DOM tree for the client code generator.
//!
//! The parser keeps markup as literal text (interpolations are separate nodes),
//! which is perfect for SSR but not for a generator that needs to know where
//! elements start and end. This module re-assembles the literal markup into
//! [`Dom::Element`] nodes so the generator can emit `document.createElement`
//! calls instead of rebuilding HTML strings.
//!
//! A tag may be split across nodes, for example `<div class="{{ cls }}">`, so
//! scanning keeps a partially parsed tag between chunks. Interpolations inside
//! a tag become [`Part::Expr`] attribute parts.

mod entities;
mod markup;

use crate::ast::{Branch as AstBranch, Node};
use std::mem;

use markup::{parse_attributes, starts_tag, tag_name};

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// A node in the client-side DOM tree.
///
/// Every consumer matches on this enum without a wildcard arm on purpose: a
/// new variant makes `client/codegen.rs` fail to compile (`Generator::emit`
/// and `uses_identifier`) instead of silently rendering nothing in the
/// browser while the server still renders it. Keep it that way when adding a
/// directive — the compile error is the checklist.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Dom {
    /// Static text.
    Text(String),
    /// Static HTML comment.
    Comment(String),
    /// A static element with attributes and children.
    Element(Element),
    /// `{{ expression }}` in text position.
    Expr {
        /// Expression source.
        source: String,
        /// `true` for `{{{ }}}`: the browser parses the value as HTML.
        raw: bool,
    },
    /// `@if` / `@else if` / `@else`.
    If {
        /// Branches in source order.
        branches: Vec<Branch>,
    },
    /// `@for item in items`.
    For {
        /// Loop variable name (`__rp_item` for destructuring patterns).
        item: String,
        /// Optional `{ a, b }` destructuring pattern.
        pattern: Option<Vec<String>>,
        /// Optional index variable name.
        index: Option<String>,
        /// Expression producing the array.
        iterable: String,
        /// Loop body.
        body: Vec<Dom>,
        /// Body of the optional `@empty` continuation.
        empty: Vec<Dom>,
    },

    /// `@while condition` loop.
    While {
        /// Loop condition source.
        condition: String,
        /// Loop body.
        body: Vec<Dom>,
    },

    /// `@switch value` with `@case` / `@default` branches.
    Switch {
        /// Subject expression source.
        subject: String,
        /// Branches in source order, the final option being `@default`.
        branches: Vec<Branch>,
    },
}

/// One branch of a [`Dom::If`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Branch {
    /// `None` for the final `@else`.
    pub(crate) condition: Option<String>,
    /// Nodes for this branch.
    pub(crate) body: Vec<Dom>,
}

/// A DOM element.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Element {
    /// Lowercase tag name.
    pub(crate) tag: String,
    /// Attributes in source order.
    pub(crate) attrs: Vec<Attr>,
    /// Child nodes.
    pub(crate) children: Vec<Dom>,
}

/// An element attribute.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Attr {
    /// A literal attribute, for example `class="card"`.
    Static {
        /// Attribute name.
        name: String,
        /// Value; `None` for a bare attribute such as `disabled`.
        value: Option<String>,
    },
    /// An attribute whose value contains at least one interpolation.
    Dynamic {
        /// Attribute name.
        name: String,
        /// Literal and dynamic parts, concatenated at runtime.
        parts: Vec<Part>,
    },
    /// An internal event marker produced by the parser.
    ///
    /// The generator turns it into `addEventListener`; the id refers to
    /// [`crate::ast::Template::events`].
    Event {
        /// Event name, for example `click`.
        kind: String,
        /// Handler id.
        id: usize,
    },
}

/// One piece of a [`Attr::Dynamic`] value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Part {
    /// Literal text, with HTML entities decoded.
    Text(String),
    /// Interpolated expression.
    Expr {
        /// Expression source.
        source: String,
        /// `true` when the interpolation used triple braces.
        raw: bool,
    },
}

/// Build a DOM tree from parsed template nodes.
pub(crate) fn build(nodes: &[Node]) -> Vec<Dom> {
    let mut builder = Builder::default();
    for node in nodes {
        builder.push(node);
    }
    builder.finish()
}

#[derive(Default)]
struct Builder {
    roots: Vec<Dom>,
    stack: Vec<Element>,
    text: String,
    tag: Option<TagScan>,
    comment: Option<String>,
}

#[derive(Default)]
struct TagScan {
    text: String,
    /// Expression sources referenced by placeholders in `text`.
    exprs: Vec<(bool, String)>,
    quote: Option<char>,
}

impl Builder {
    fn push(&mut self, node: &Node) {
        match node {
            Node::Text(text) => self.scan(text),
            Node::Interpolation { expr, raw } => {
                self.push_interpolation(&expr.source, *raw);
            }
            Node::If { branches, .. } => {
                self.flush_pending();
                let branches = branches
                    .iter()
                    .map(|branch: &AstBranch| Branch {
                        condition: branch.condition.as_ref().map(|cond| cond.source.clone()),
                        body: build(&branch.body),
                    })
                    .collect();
                self.append(Dom::If { branches });
            }
            Node::For {
                item,
                pattern,
                index,
                iterable,
                body,
                empty,
                ..
            } => {
                self.flush_pending();
                self.append(Dom::For {
                    item: item.clone(),
                    pattern: pattern.clone(),
                    index: index.clone(),
                    iterable: iterable.source.clone(),
                    body: build(body),
                    empty: build(empty),
                });
            }

            Node::While {
                condition, body, ..
            } => {
                self.flush_pending();
                self.append(Dom::While {
                    condition: condition.source.clone(),
                    body: build(body),
                });
            }

            Node::Switch {
                subject, branches, ..
            } => {
                self.flush_pending();
                self.append(Dom::Switch {
                    subject: subject.source.clone(),
                    branches: branches
                        .iter()
                        .map(|branch| Branch {
                            condition: branch.condition.as_ref().map(|cond| cond.source.clone()),
                            body: build(&branch.body),
                        })
                        .collect(),
                });
            }
        }
    }

    fn scan(&mut self, text: &str) {
        let mut position = 0;

        while position < text.len() {
            let character = text[position..]
                .chars()
                .next()
                .expect("position is inside text");

            if let Some(comment) = self.comment.as_mut() {
                comment.push(character);
                position += character.len_utf8();
                if comment.ends_with("-->") {
                    let raw = mem::take(comment);
                    self.comment = None;
                    let content = raw[..raw.len() - 3].to_string();
                    self.append(Dom::Comment(content));
                }
                continue;
            }

            if self.tag.is_some() {
                let mut finished = false;
                let mut starts_comment = false;
                {
                    let tag = self.tag.as_mut().expect("checked above");
                    tag.text.push(character);

                    match tag.quote {
                        Some(quote) => {
                            if character == quote {
                                tag.quote = None;
                            }
                        }
                        None => {
                            if character == '"' || character == '\'' {
                                tag.quote = Some(character);
                            } else if character == '>' {
                                finished = true;
                            } else if tag.text == "<!--" {
                                starts_comment = true;
                            }
                        }
                    }
                }

                if starts_comment {
                    self.tag = None;
                    self.comment = Some(String::new());
                } else if finished {
                    self.finish_tag();
                }

                position += character.len_utf8();
                continue;
            }

            if character == '<' && starts_tag(&text[position + 1..]) {
                self.flush_text();
                let mut tag = TagScan::default();
                tag.text.push('<');
                self.tag = Some(tag);
                position += 1;
                continue;
            }

            self.text.push(character);
            position += character.len_utf8();
        }
    }

    fn push_interpolation(&mut self, source: &str, raw: bool) {
        if let Some(tag) = self.tag.as_mut() {
            let index = tag.exprs.len();
            tag.exprs.push((raw, source.to_string()));
            tag.text.push('\u{e000}');
            tag.text.push_str(&index.to_string());
            tag.text.push('\u{e001}');
            return;
        }

        if let Some(comment) = self.comment.as_mut() {
            comment.push_str(source);
            return;
        }

        self.flush_text();
        self.append(Dom::Expr {
            source: source.to_string(),
            raw,
        });
    }

    fn flush_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let text = mem::take(&mut self.text);
        self.append(Dom::Text(text));
    }

    fn flush_pending(&mut self) {
        self.flush_text();
        if let Some(tag) = self.tag.take() {
            self.append(Dom::Text(tag.text));
        }
        if let Some(comment) = self.comment.take() {
            self.append(Dom::Comment(comment));
        }
    }

    fn finish(self) -> Vec<Dom> {
        let mut builder = self;
        builder.flush_pending();
        while let Some(element) = builder.stack.pop() {
            builder.append(Dom::Element(element));
        }
        builder.roots
    }

    fn append(&mut self, node: Dom) {
        match self.stack.last_mut() {
            Some(element) => element.children.push(node),
            None => self.roots.push(node),
        }
    }

    fn finish_tag(&mut self) {
        let Some(tag) = self.tag.take() else {
            return;
        };
        let raw = tag.text;
        let inner = raw.trim();

        if let Some(content) = inner.strip_prefix("<!--") {
            self.append(Dom::Comment(content.trim_end_matches("-->").to_string()));
            return;
        }

        if let Some(rest) = inner.strip_prefix("</") {
            let name = tag_name(rest);
            self.close_element(&name);
            return;
        }

        // Doctype and other declarations have no DOM equivalent here.
        if inner.starts_with("<!") {
            return;
        }

        if !inner.starts_with('<') {
            return;
        }

        self.open_element(inner, tag.exprs);
    }

    fn open_element(&mut self, raw: &str, exprs: Vec<(bool, String)>) {
        let mut inner = raw[1..].trim();
        if let Some(stripped) = inner.strip_suffix('>') {
            inner = stripped.trim_end();
        }
        let self_closing = inner.ends_with('/');
        if self_closing {
            inner = inner[..inner.len() - 1].trim_end();
        }

        let name_end = inner
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || character == '-' || character == '_')
            })
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        if name.is_empty() {
            return;
        }

        let tag = name.to_ascii_lowercase();
        let attrs = parse_attributes(&inner[name_end..], &exprs);
        let element = Element {
            tag: tag.clone(),
            attrs,
            children: Vec::new(),
        };

        if self_closing || VOID_ELEMENTS.contains(&tag.as_str()) {
            self.append(Dom::Element(element));
        } else {
            self.stack.push(element);
        }
    }

    fn close_element(&mut self, name: &str) {
        let Some(position) = self.stack.iter().rposition(|element| element.tag == name) else {
            return;
        };
        while self.stack.len() > position {
            let element = self.stack.pop().expect("stack is not empty");
            self.append(Dom::Element(element));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_nodes(source: &str) -> Vec<Node> {
        crate::Template::parse(source)
            .expect("template should parse")
            .nodes
    }

    #[test]
    fn builds_nested_elements() {
        let nodes = parse_nodes("<template><ul class=\"x\"><li>a</li></ul></template>");
        let dom = build(&nodes);
        assert_eq!(dom.len(), 1);

        let Dom::Element(ul) = &dom[0] else {
            panic!("expected element, got {dom:?}");
        };
        assert_eq!(ul.tag, "ul");
        assert_eq!(
            ul.attrs,
            vec![Attr::Static {
                name: "class".into(),
                value: Some("x".into())
            }]
        );
        let Dom::Element(li) = &ul.children[0] else {
            panic!("expected child element");
        };
        assert_eq!(li.tag, "li");
    }

    #[test]
    fn keeps_interpolations_inside_attributes() {
        let nodes = parse_nodes("<template><div class=\"a {{ kind }}\">x</div></template>");
        let dom = build(&nodes);
        let Dom::Element(div) = &dom[0] else {
            panic!("expected element");
        };
        assert_eq!(
            div.attrs,
            vec![Attr::Dynamic {
                name: "class".into(),
                parts: vec![
                    Part::Text("a ".into()),
                    Part::Expr {
                        source: "kind".into(),
                        raw: false
                    }
                ]
            }]
        );
    }

    #[test]
    fn keeps_self_closing_and_void_elements_flat() {
        let nodes = parse_nodes("<template><br><input disabled></template>");
        let dom = build(&nodes);
        assert_eq!(dom.len(), 2);
        let Dom::Element(input) = &dom[1] else {
            panic!("expected element");
        };
        assert_eq!(
            input.attrs,
            vec![Attr::Static {
                name: "disabled".into(),
                value: None
            }]
        );
    }

    #[test]
    fn attaches_directives_to_the_open_element() {
        let nodes = parse_nodes(
            "<template><ul>\n@for item in items\n<li>{{ item }}</li>\n@end\n</ul></template>",
        );
        let dom = build(&nodes);
        let Dom::Element(ul) = &dom[0] else {
            panic!("expected element");
        };
        assert!(ul
            .children
            .iter()
            .any(|child| matches!(child, Dom::For { .. })));
    }
}
