//! A block without an identity: what a Markdown file or the clipboard holds.

use crate::inline::Inline;
use crate::tree::{AttrValue, Attrs, Node};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: String,
    pub attrs: Attrs,
    pub text: Inline,
    pub children: Vec<Block>,
}

impl Block {
    pub fn new(kind: impl Into<String>) -> Self {
        Block { kind: kind.into(), attrs: Attrs::new(), text: Inline::new(), children: Vec::new() }
    }

    pub fn text(mut self, text: Inline) -> Self {
        self.text = text;
        self
    }

    pub fn attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }

    pub fn child(mut self, child: Block) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: Vec<Block>) -> Self {
        self.children = children;
        self
    }
}

impl From<&Node> for Block {
    fn from(node: &Node) -> Self {
        Block {
            kind: node.kind.clone(),
            attrs: node.attrs.clone(),
            text: node.text.clone(),
            children: node.children.iter().map(Block::from).collect(),
        }
    }
}
