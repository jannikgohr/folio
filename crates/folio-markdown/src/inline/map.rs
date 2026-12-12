//! The mapping between offsets in the Markdown buffer and offsets in the
//! parsed content.

use std::ops::Range;

use folio_model::Affinity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnitSpan {
    /// Content offset where the unit starts.
    pub content: u32,
    /// Content length: UTF-8 bytes for a character, one for an atom.
    pub len: u32,
    /// The buffer bytes the unit came from. An escaped character covers its
    /// backslash and an atom covers its whole source.
    pub src: Range<usize>,
}

/// Maps between buffer offsets and content offsets. Marker text belongs to
/// no content unit, so a content offset next to markers has two buffer
/// offsets, one on each side. The affinity picks between them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OffsetMap {
    pub(crate) units: Vec<UnitSpan>,
    pub(crate) buffer_len: usize,
    /// Where content lies in the buffer when markers stand around all of
    /// it, as fences do around code. Every content offset maps into it.
    pub(crate) within: Option<std::ops::Range<usize>>,
}

impl OffsetMap {
    pub fn content_len(&self) -> u32 {
        self.units.last().map_or(0, |unit| unit.content + unit.len)
    }

    /// The buffer bytes of each content unit, in the order of the units.
    pub fn sources(&self) -> impl Iterator<Item = &Range<usize>> {
        self.units.iter().map(|unit| &unit.src)
    }

    pub fn buffer_len(&self) -> usize {
        self.buffer_len
    }

    /// The buffer offset for a content offset. `Before` stays with the unit
    /// in front, ahead of any markers that follow it. `After` stays with
    /// the unit behind. An offset inside a unit snaps to the unit's start.
    pub fn to_buffer(&self, offset: u32, affinity: Affinity) -> usize {
        let at = self.to_buffer_unbounded(offset, affinity);
        self.within.as_ref().map_or(at, |within| at.clamp(within.start, within.end))
    }

    fn to_buffer_unbounded(&self, offset: u32, affinity: Affinity) -> usize {
        // The number of units that end at or before the offset.
        let boundary = self.units.partition_point(|unit| unit.content + unit.len <= offset);
        match affinity {
            Affinity::Before => match boundary {
                0 => 0,
                _ => self.units[boundary - 1].src.end,
            },
            Affinity::After => match self.units.get(boundary) {
                Some(unit) => unit.src.start,
                None => self.buffer_len,
            },
        }
    }

    /// The content offset for a buffer offset, with the affinity that maps
    /// back to the same place when the offset touches a unit. An offset
    /// inside a unit's source snaps to the nearer edge.
    pub fn to_content(&self, offset: usize) -> (u32, Affinity) {
        // The first unit that ends after the offset.
        let index = self.units.partition_point(|unit| unit.src.end <= offset);
        let touches_previous = index > 0 && self.units[index - 1].src.end == offset;
        let Some(unit) = self.units.get(index) else {
            let affinity = if touches_previous { Affinity::Before } else { Affinity::After };
            return (self.content_len(), affinity);
        };
        if offset <= unit.src.start {
            let affinity =
                if offset < unit.src.start && touches_previous { Affinity::Before } else { Affinity::After };
            (unit.content, affinity)
        } else if offset - unit.src.start < unit.src.end - offset {
            (unit.content, Affinity::After)
        } else {
            (unit.content + unit.len, Affinity::Before)
        }
    }
}
