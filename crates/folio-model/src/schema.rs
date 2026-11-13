//! Node kinds and the rules for nesting them.

use std::collections::BTreeMap;

pub mod kind {
    pub const PARAGRAPH: &str = "paragraph";
    pub const HEADING: &str = "heading";
    pub const LIST_ITEM: &str = "list_item";
    pub const QUOTE: &str = "quote";
    pub const CODE_BLOCK: &str = "code_block";
    pub const DIVIDER: &str = "divider";
    pub const OPAQUE: &str = "opaque";
    pub const FRONTMATTER: &str = "frontmatter";
    /// A formula on lines of its own, as LaTeX.
    pub const MATH: &str = "math";
    pub const TABLE: &str = "table";
    pub const TABLE_ROW: &str = "table_row";
    pub const TABLE_CELL: &str = "table_cell";
}

/// What a block's text holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    /// The block has no text of its own.
    None,
    /// Text with marks and atoms, edited through the Markdown buffer.
    Rich,
    /// Raw text without marks, such as code or opaque source.
    Plain,
}

/// Which kinds a block, or the document root, accepts as children.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Children {
    None,
    /// Every kind registered with `flow: true`.
    Flow,
    /// Exactly these kinds.
    Only(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeSpec {
    pub text: TextKind,
    pub children: Children,
    /// Whether the kind may appear wherever ordinary blocks may.
    pub flow: bool,
}

#[derive(Clone, Debug)]
pub struct Schema {
    nodes: BTreeMap<String, NodeSpec>,
    unknown: NodeSpec,
}

impl Schema {
    pub fn empty() -> Self {
        Schema {
            nodes: BTreeMap::new(),
            unknown: NodeSpec { text: TextKind::Plain, children: Children::None, flow: true },
        }
    }

    /// The built-in kinds.
    pub fn core() -> Self {
        use kind::*;
        let leaf = |text| NodeSpec { text, children: Children::None, flow: true };
        let only = |kinds: &[&str]| Children::Only(kinds.iter().map(|k| (*k).to_owned()).collect());
        let mut schema = Self::empty();
        schema.register(PARAGRAPH, leaf(TextKind::Rich));
        schema.register(HEADING, leaf(TextKind::Rich));
        schema.register(LIST_ITEM, NodeSpec { text: TextKind::Rich, children: Children::Flow, flow: true });
        schema.register(QUOTE, NodeSpec { text: TextKind::None, children: Children::Flow, flow: true });
        schema.register(CODE_BLOCK, leaf(TextKind::Plain));
        schema.register(MATH, leaf(TextKind::Plain));
        schema.register(DIVIDER, leaf(TextKind::None));
        schema.register(OPAQUE, leaf(TextKind::Plain));
        schema.register(FRONTMATTER, leaf(TextKind::Plain));
        schema.register(TABLE, NodeSpec { text: TextKind::None, children: only(&[TABLE_ROW]), flow: true });
        schema.register(
            TABLE_ROW,
            NodeSpec { text: TextKind::None, children: only(&[TABLE_CELL]), flow: false },
        );
        schema.register(TABLE_CELL, NodeSpec { text: TextKind::Rich, children: Children::None, flow: false });
        schema
    }

    pub fn register(&mut self, kind: impl Into<String>, spec: NodeSpec) {
        self.nodes.insert(kind.into(), spec);
    }

    pub fn is_known(&self, kind: &str) -> bool {
        self.nodes.contains_key(kind)
    }

    /// The spec for a kind. An unknown kind is an opaque leaf.
    pub fn spec(&self, kind: &str) -> &NodeSpec {
        self.nodes.get(kind).unwrap_or(&self.unknown)
    }

    pub fn root(&self) -> &Children {
        &Children::Flow
    }

    pub fn accepts(&self, rule: &Children, kind: &str) -> bool {
        match rule {
            Children::None => false,
            Children::Flow => self.spec(kind).flow,
            Children::Only(kinds) => kinds.iter().any(|k| k == kind),
        }
    }
}
