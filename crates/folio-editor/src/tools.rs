//! The buttons of a toolbar the host draws, such as a bar above the note
//! on the desktop or above the keyboard on a phone. The editor says what
//! each button does, whether it applies at the caret and whether it is on.

use folio_markdown::attr;
use folio_model::{AttrValue, Attrs, Node, kind, mark};

use crate::buffer::EditorError;
use crate::commands::parts_have;
use crate::editor::Editor;
use crate::slash::BlockCommand;

/// A button of the host's toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Undo,
    Redo,
    Bold,
    Italic,
    Strike,
    Code,
    /// Opens the link popover, which is the view's.
    Link,
    /// Puts in a picture the view asks the user for.
    Image,
    Paragraph,
    /// A heading of level 1 to 6.
    Heading(u8),
    BulletList,
    NumberedList,
    TaskList,
    CodeBlock,
    MathBlock,
    /// A code block of Mermaid.
    Diagram,
    Table,
}

/// Whether a button applies at the caret and whether it is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolState {
    pub enabled: bool,
    pub active: bool,
}

impl Tool {
    pub const ALL: [Tool; 22] = [
        Tool::Undo,
        Tool::Redo,
        Tool::Bold,
        Tool::Italic,
        Tool::Strike,
        Tool::Code,
        Tool::Link,
        Tool::Image,
        Tool::Paragraph,
        Tool::Heading(1),
        Tool::Heading(2),
        Tool::Heading(3),
        Tool::Heading(4),
        Tool::Heading(5),
        Tool::Heading(6),
        Tool::BulletList,
        Tool::NumberedList,
        Tool::TaskList,
        Tool::CodeBlock,
        Tool::MathBlock,
        Tool::Diagram,
        Tool::Table,
    ];

    /// The name a host calls it by. A mark's button has the mark's name.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Undo => "undo",
            Tool::Redo => "redo",
            Tool::Bold => mark::STRONG,
            Tool::Italic => mark::EM,
            Tool::Strike => mark::STRIKE,
            Tool::Code => mark::CODE,
            Tool::Link => mark::LINK,
            Tool::Image => "image",
            Tool::Paragraph => "paragraph",
            Tool::Heading(1) => "heading_1",
            Tool::Heading(2) => "heading_2",
            Tool::Heading(3) => "heading_3",
            Tool::Heading(4) => "heading_4",
            Tool::Heading(5) => "heading_5",
            Tool::Heading(_) => "heading_6",
            Tool::BulletList => "bullet_list",
            Tool::NumberedList => "numbered_list",
            Tool::TaskList => "task_list",
            Tool::CodeBlock => "code_block",
            Tool::MathBlock => "math_block",
            Tool::Diagram => "diagram",
            Tool::Table => "table",
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.name() == name)
    }

    fn mark(self) -> Option<&'static str> {
        match self {
            Tool::Bold | Tool::Italic | Tool::Strike | Tool::Code => Some(self.name()),
            _ => None,
        }
    }

    /// The kind and attributes of the block a button turns the caret's
    /// block into.
    fn turn_into(self) -> Option<(&'static str, Attrs)> {
        let attrs =
            |pairs: &[(&str, AttrValue)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
        Some(match self {
            Tool::Paragraph => (kind::PARAGRAPH, Attrs::new()),
            Tool::Heading(level) => (kind::HEADING, attrs(&[(attr::LEVEL, AttrValue::Int(level.into()))])),
            Tool::BulletList => (kind::LIST_ITEM, Attrs::new()),
            Tool::NumberedList => (kind::LIST_ITEM, attrs(&[(attr::ORDERED, AttrValue::Bool(true))])),
            Tool::TaskList => (kind::LIST_ITEM, attrs(&[(attr::CHECKED, AttrValue::Bool(false))])),
            _ => return None,
        })
    }

    /// What a button that puts a new block in runs.
    fn insert(self) -> Option<BlockCommand> {
        let insert = |kind: &str, attrs: &[(&str, &str)]| BlockCommand::Insert {
            kind: kind.to_owned(),
            attrs: attrs.iter().map(|(k, v)| ((*k).to_owned(), AttrValue::from(*v))).collect(),
        };
        Some(match self {
            Tool::CodeBlock => insert(kind::CODE_BLOCK, &[]),
            Tool::MathBlock => insert(kind::MATH, &[]),
            Tool::Diagram => insert(kind::CODE_BLOCK, &[(attr::INFO, "mermaid")]),
            Tool::Table => BlockCommand::Table,
            _ => return None,
        })
    }

    /// Whether a block is what the button makes.
    fn describes(self, block: &Node) -> bool {
        let is_diagram = || {
            matches!(block.attrs.get(attr::INFO), Some(AttrValue::Str(info))
                if info.split_whitespace().next() == Some("mermaid"))
        };
        let has = |key: &str| block.attrs.contains_key(key);
        match self {
            Tool::Paragraph => block.kind == kind::PARAGRAPH,
            Tool::Heading(level) => {
                block.kind == kind::HEADING
                    && block.attrs.get(attr::LEVEL) == Some(&AttrValue::Int(level.into()))
            }
            Tool::BulletList => block.kind == kind::LIST_ITEM && !has(attr::ORDERED) && !has(attr::CHECKED),
            Tool::NumberedList => {
                block.kind == kind::LIST_ITEM
                    && block.attrs.get(attr::ORDERED) == Some(&AttrValue::Bool(true))
            }
            Tool::TaskList => block.kind == kind::LIST_ITEM && has(attr::CHECKED),
            Tool::CodeBlock => block.kind == kind::CODE_BLOCK && !is_diagram(),
            Tool::Diagram => block.kind == kind::CODE_BLOCK && is_diagram(),
            Tool::MathBlock => block.kind == kind::MATH,
            Tool::Table => block.kind == kind::TABLE_CELL,
            _ => false,
        }
    }
}

/// Blocks a button can turn into another kind.
const TURNS: [&str; 3] = [kind::PARAGRAPH, kind::HEADING, kind::LIST_ITEM];

impl Editor {
    pub fn tool_state(&self, tool: Tool) -> ToolState {
        self.tool_states([tool])[0].1
    }

    /// The state of each button, with one look at the caret's block.
    pub fn tool_states(&self, tools: impl IntoIterator<Item = Tool>) -> Vec<(Tool, ToolState)> {
        let tree = self.doc.tree();
        let caret = self.caret().ok();
        let block = caret.as_ref().and_then(|(id, _)| find(&tree.blocks, None, id));
        let (undo, redo) = self.doc.undo_depth();
        let range = self.has_range();
        // Finding the parts reads the whole outline, so only once.
        let parts = self.selected_parts().unwrap_or_default();
        let rich = caret.as_ref().is_some_and(|(id, _)| self.is_rich(id));
        let state = |tool: Tool| match tool {
            Tool::Undo => ToolState { enabled: undo > 0, active: false },
            Tool::Redo => ToolState { enabled: redo > 0, active: false },
            Tool::Image => ToolState { enabled: rich, active: false },
            Tool::Link if range => {
                ToolState { enabled: !parts.is_empty(), active: parts_have(&parts, mark::LINK) }
            }
            Tool::Link => {
                let linked = self.link_href().is_some();
                ToolState { enabled: linked, active: linked }
            }
            _ if tool.mark().is_some() && range => {
                ToolState { enabled: !parts.is_empty(), active: parts_have(&parts, tool.name()) }
            }
            _ if tool.mark().is_some() => {
                let (enabled, active) = self.caret_mark(tool.name());
                ToolState { enabled, active }
            }
            _ => {
                let Some((block, parent)) = block else { return ToolState::default() };
                let enabled = match tool.insert() {
                    Some(command) => {
                        let schema = self.doc.schema();
                        let rule = parent.map_or(schema.root(), |parent| &schema.spec(&parent.kind).children);
                        let kind = match &command {
                            BlockCommand::Insert { kind, .. } => kind.as_str(),
                            _ => kind::TABLE,
                        };
                        schema.accepts(rule, kind)
                    }
                    None => TURNS.contains(&block.kind.as_str()),
                };
                ToolState { enabled, active: tool.describes(block) }
            }
        };
        tools.into_iter().map(|tool| (tool, state(tool))).collect()
    }

    /// Press a button. A button that turns the block into a kind it has
    /// already turns it back into a paragraph. One that puts a block in
    /// takes the place of an empty paragraph, or puts it behind the
    /// block, so no text is lost. Returns whether anything changed.
    pub fn run_tool(&mut self, tool: Tool) -> Result<bool, EditorError> {
        match tool {
            Tool::Undo => return Ok(self.undo()),
            Tool::Redo => return Ok(self.redo()),
            Tool::Link | Tool::Image => return Ok(false),
            _ => {}
        }
        if let Some(name) = tool.mark() {
            return self.toggle_mark(name);
        }
        let state = self.tool_state(tool);
        if !state.enabled {
            return Ok(false);
        }
        if let Some(command) = tool.insert() {
            self.change(false, |editor| editor.run_command(&command))?;
            return Ok(true);
        }
        let target = match state.active {
            true if tool == Tool::Paragraph => return Ok(false),
            true => Tool::Paragraph,
            false => tool,
        };
        let Some((kind, attrs)) = target.turn_into() else { return Ok(false) };
        self.turn_into(kind, attrs)?;
        Ok(true)
    }
}

/// A block and its parent.
fn find<'a>(
    nodes: &'a [Node],
    parent: Option<&'a Node>,
    id: &folio_model::BlockId,
) -> Option<(&'a Node, Option<&'a Node>)> {
    nodes.iter().find_map(|node| {
        if &node.id == id { Some((node, parent)) } else { find(&node.children, Some(node), id) }
    })
}
