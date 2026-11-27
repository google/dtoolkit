// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Low-level token cursors over `dt_struct`.
//!
//! This module defines common FDT parsing primitives that are deliberately
//! lightweight and only parse whatever is strictly needed (e.g. strings are not
//! UTF-8 decoded, property names are not resolved in the strings block, etc.).
//!
//! The idea is to ensure fast parsing for consumers that do not need all the
//! details, and unifying common parsing code to limit the bug surface.

use zerocopy::FromBytes;

use super::{
    FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, FDT_PROP, FDT_TAGSIZE, Fdt, FdtProperty,
    FdtPropertyHeader, FdtToken,
};
use crate::error::{FdtErrorKind, FdtParseError};

/// Offset-only cursor over `dt_struct`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawCursor {
    offset: u32,
}

impl RawCursor {
    pub(crate) const fn new(offset: u32) -> Self {
        Self { offset }
    }

    /// Constructs a cursor inside the node body at `node_offset` (after the
    /// `FDT_BEGIN_NODE` tag and the node name).
    pub(crate) fn node_body(fdt: Fdt<'_>, node_offset: u32) -> Result<Self, FdtParseError> {
        let mut cursor = Self::new(node_offset);
        cursor.enter_node(fdt)?;
        Ok(cursor)
    }

    /// Constructs a cursor at the first child (or `FDT_END_NODE`) of the node
    /// at `parent_offset`.
    fn node_children(fdt: Fdt<'_>, parent_offset: u32) -> Result<Self, FdtParseError> {
        let mut cursor = Self::node_body(fdt, parent_offset)?;
        cursor.skip_properties(fdt)?;
        Ok(cursor)
    }

    pub(crate) const fn offset(self) -> usize {
        self.offset as usize
    }

    pub(crate) const fn offset_u32(self) -> u32 {
        self.offset
    }

    fn set_offset(&mut self, offset: usize) -> Result<(), FdtParseError> {
        self.offset = checked_u32(offset, FdtErrorKind::InvalidOffset, offset)?;
        Ok(())
    }

    /// Skips up to `max_bytes` of consecutive NOPs and returns bytes skipped.
    pub(crate) fn skip_nops_up_to(
        &mut self,
        fdt: Fdt<'_>,
        max_bytes: usize,
    ) -> Result<usize, FdtParseError> {
        let mut offset = self.offset as usize;
        let mut count = 0usize;
        while max_bytes - count >= FDT_TAGSIZE && fdt.read_token(offset)? == FdtToken::Nop {
            offset += FDT_TAGSIZE;
            count += FDT_TAGSIZE;
        }
        self.set_offset(offset)?;
        Ok(count)
    }

    /// Peeks the next non-NOP token without advancing.
    pub(crate) fn peek(mut self, fdt: Fdt<'_>) -> Result<RawFdtEvent, FdtParseError> {
        let token = self.skip_nops_and_read_token(fdt)?;
        self.decode_token(fdt, token)
    }

    /// Skips consecutive NOPs and returns the next non-NOP token without
    /// advancing past it.
    fn skip_nops_and_read_token(&mut self, fdt: Fdt<'_>) -> Result<FdtToken, FdtParseError> {
        let mut offset = self.offset as usize;
        let token = loop {
            let token = fdt.read_token(offset)?;
            if token != FdtToken::Nop {
                break token;
            }
            offset += FDT_TAGSIZE;
        };
        self.set_offset(offset)?;
        Ok(token)
    }

    fn read_property(self, fdt: Fdt<'_>) -> Result<RawProperty, FdtParseError> {
        let offset = self.offset();
        let (header, _) = FdtPropertyHeader::ref_from_prefix(fdt.data_at_offset(offset)?)
            .map_err(|_e| FdtParseError::new(FdtErrorKind::InvalidLength, offset))?;
        RawProperty::new(fdt, self.offset, header.nameoff(), header.len())
    }

    #[inline]
    fn read_begin_node(self, fdt: Fdt<'_>) -> Result<RawBeginNode, FdtParseError> {
        let name_start = self.offset() + FDT_TAGSIZE;
        let end = fdt.find_string_end(name_start)?;
        let name_len = end - name_start - 1;
        Ok(RawBeginNode {
            offset: self.offset,
            name_len: checked_u32(name_len, FdtErrorKind::InvalidLength, name_start)?,
        })
    }

    fn decode_token(self, fdt: Fdt<'_>, token: FdtToken) -> Result<RawFdtEvent, FdtParseError> {
        let offset_u32 = self.offset;
        match token {
            FdtToken::Nop => unreachable!("unbounded NOP skip stops at a non-NOP token"),
            FdtToken::BeginNode => Ok(RawFdtEvent::BeginNode(self.read_begin_node(fdt)?)),
            FdtToken::Prop => Ok(RawFdtEvent::Property(self.read_property(fdt)?)),
            FdtToken::EndNode => Ok(RawFdtEvent::EndNode(offset_u32)),
            FdtToken::End => Ok(RawFdtEvent::End(offset_u32)),
        }
    }

    fn advance_token(
        &mut self,
        fdt: Fdt<'_>,
        token: FdtToken,
    ) -> Result<RawFdtEvent, FdtParseError> {
        let event = self.decode_token(fdt, token)?;
        self.set_offset(event.next_offset())?;
        Ok(event)
    }

    /// Reads the next non-NOP token and advances past it.
    pub(crate) fn next(&mut self, fdt: Fdt<'_>) -> Result<RawFdtEvent, FdtParseError> {
        let event = self.peek(fdt)?;
        self.set_offset(event.next_offset())?;
        Ok(event)
    }

    /// Advances past a previously yielded item during mutable iteration.
    ///
    /// Relies on mutations never shifting bytes at or before `self.offset`, and
    /// removals overwriting the tag with at least one `FDT_NOP` (so skipping
    /// any NOPs suffices when removed; otherwise `skip_present` advances past
    /// the still-present item).
    fn skip_yielded(
        &mut self,
        fdt: Fdt<'_>,
        skip_present: impl FnOnce(&mut Self) -> Result<(), FdtParseError>,
    ) -> Result<(), FdtParseError> {
        if self.skip_nops_up_to(fdt, usize::MAX)? == 0 {
            skip_present(self)?;
        }
        Ok(())
    }

    /// Consumes an `FDT_BEGIN_NODE` and stops at its body.
    pub(crate) fn enter_node(&mut self, fdt: Fdt<'_>) -> Result<RawBeginNode, FdtParseError> {
        match self.next(fdt)? {
            RawFdtEvent::BeginNode(node) => Ok(node),
            other => Err(other.bad_token_error()),
        }
    }

    /// Peeks the next `RawProperty`.
    fn peek_property(&mut self, fdt: Fdt<'_>) -> Result<Option<RawProperty>, FdtParseError> {
        if self.skip_nops_and_read_token(fdt)? == FdtToken::Prop {
            Ok(Some(self.read_property(fdt)?))
        } else {
            Ok(None)
        }
    }

    /// Reads the next `RawProperty` and advances past it, or stops at the first
    /// non-NOP token if property is not present.
    pub(crate) fn next_property(
        &mut self,
        fdt: Fdt<'_>,
    ) -> Result<Option<RawProperty>, FdtParseError> {
        let prop = self.peek_property(fdt)?;
        if let Some(prop) = prop {
            self.set_offset(prop.next_offset())?;
        }
        Ok(prop)
    }

    /// Peeks the next child node, stopping at it, or returns `None` at
    /// `FDT_END_NODE`.
    fn peek_child(&mut self, fdt: Fdt<'_>) -> Result<Option<u32>, FdtParseError> {
        match self.skip_nops_and_read_token(fdt)? {
            FdtToken::BeginNode => Ok(Some(self.offset)),
            FdtToken::EndNode => Ok(None),
            FdtToken::Nop => unreachable!("unbounded NOP skip stops at a non-NOP token"),
            other => Err(FdtParseError::new(
                FdtErrorKind::BadToken(other.tag()),
                self.offset(),
            )),
        }
    }

    /// Peeks the next child node header without re-reading its tag token.
    fn peek_child_node(&mut self, fdt: Fdt<'_>) -> Result<Option<RawBeginNode>, FdtParseError> {
        if self.peek_child(fdt)?.is_some() {
            Ok(Some(self.read_begin_node(fdt)?))
        } else {
            Ok(None)
        }
    }

    /// Skips consecutive `FDT_PROP` (and NOP) tokens.
    fn skip_properties(&mut self, fdt: Fdt<'_>) -> Result<(), FdtParseError> {
        while self.next_property(fdt)?.is_some() {}
        Ok(())
    }

    /// Skips the node subtree at `self.offset`, stopping after its matching
    /// `FDT_END_NODE`.
    fn skip_node(&mut self, fdt: Fdt<'_>) -> Result<(), FdtParseError> {
        let end = RawSubtreeCursor::new(self.offset).end_offset(fdt)?;
        self.set_offset(end)
    }
}

fn checked_u32(val: usize, kind: FdtErrorKind, offset: usize) -> Result<u32, FdtParseError> {
    u32::try_from(val).map_err(|_| FdtParseError::new(kind, offset))
}

/// A non-NOP token with metadata in `dt_struct`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RawFdtEvent {
    BeginNode(RawBeginNode),
    Property(RawProperty),
    EndNode(u32),
    End(u32),
}

impl RawFdtEvent {
    pub(crate) const fn offset(self) -> usize {
        match self {
            Self::BeginNode(n) => n.offset(),
            Self::Property(p) => p.offset(),
            Self::EndNode(off) | Self::End(off) => off as usize,
        }
    }

    pub(crate) const fn tag(self) -> u32 {
        match self {
            Self::BeginNode(_) => FDT_BEGIN_NODE,
            Self::Property(_) => FDT_PROP,
            Self::EndNode(_) => FDT_END_NODE,
            Self::End(_) => FDT_END,
        }
    }

    fn bad_token_error(self) -> FdtParseError {
        FdtParseError::new(FdtErrorKind::BadToken(self.tag()), self.offset())
    }

    pub(crate) fn next_offset(self) -> usize {
        match self {
            Self::BeginNode(n) => n.next_offset(),
            Self::Property(p) => p.next_offset(),
            Self::EndNode(off) | Self::End(off) => off as usize + FDT_TAGSIZE,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RawBeginNode {
    offset: u32,
    name_len: u32,
}

impl RawBeginNode {
    pub(crate) const fn offset(self) -> usize {
        self.offset as usize
    }

    pub(crate) const fn offset_u32(self) -> u32 {
        self.offset
    }

    pub(crate) const fn name_offset(self) -> usize {
        self.offset as usize + FDT_TAGSIZE
    }

    pub(crate) fn name_bytes(self, fdt: Fdt<'_>) -> &[u8] {
        let start = self.name_offset();
        &fdt.data[start..start + self.name_len as usize]
    }

    pub(crate) fn name(self, fdt: Fdt<'_>) -> &str {
        core::str::from_utf8(self.name_bytes(fdt)).expect("Fdt should be valid")
    }

    pub(crate) fn next_offset(self) -> usize {
        Fdt::align_tag_offset(self.name_offset() + self.name_len as usize + 1)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RawProperty {
    offset: u32,
    nameoff: u32,
    len: u32,
}

impl RawProperty {
    pub(crate) fn new(
        fdt: Fdt<'_>,
        offset: u32,
        nameoff: u32,
        len: u32,
    ) -> Result<Self, FdtParseError> {
        let value_offset = (offset as usize)
            .checked_add(size_of::<FdtPropertyHeader>())
            .ok_or(FdtParseError::new(
                FdtErrorKind::InvalidOffset,
                offset as usize,
            ))?;
        if value_offset
            .checked_add(len as usize)
            .is_none_or(|end| end > fdt.data.len())
        {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidLength,
                value_offset,
            ));
        }
        Ok(Self {
            offset,
            nameoff,
            len,
        })
    }

    pub(crate) const fn offset(self) -> usize {
        self.offset as usize
    }

    pub(crate) const fn nameoff(self) -> u32 {
        self.nameoff
    }

    pub(crate) const fn len(self) -> u32 {
        self.len
    }

    /// Updates `len` after an in-place resize.
    pub(crate) fn set_len(&mut self, new_len: u32) {
        self.len = new_len;
    }

    pub(crate) const fn value_offset(self) -> usize {
        self.offset as usize + size_of::<FdtPropertyHeader>()
    }

    pub(crate) fn value(self, fdt: Fdt<'_>) -> &[u8] {
        let start = self.value_offset();
        &fdt.data[start..start + self.len as usize]
    }

    pub(crate) fn name(self, fdt: Fdt<'_>) -> &str {
        fdt.string(self.nameoff as usize)
            .expect("Fdt should be valid")
    }

    pub(crate) fn to_property(self, fdt: Fdt<'_>) -> FdtProperty<'_> {
        FdtProperty {
            name: self.name(fdt),
            value: self.value(fdt),
        }
    }

    pub(crate) fn next_offset(self) -> usize {
        Fdt::align_tag_offset(self.value_offset() + self.len as usize)
    }

    pub(crate) fn next_offset_u32(self) -> u32 {
        u32::try_from(self.next_offset()).expect("Fdt should be valid")
    }
}

/// Shared state machine for property and child iterators.
///
/// Leaves the cursor at the yielded item instead of past it, so resizing or
/// removing (overwriting with NOPs) the item works between steps.
#[derive(Debug, Clone, Copy)]
pub(crate) enum CursorState {
    Start(u32),
    Active(RawCursor),
    Done,
}

impl CursorState {
    fn step<T>(
        &mut self,
        fdt: Fdt<'_>,
        init: impl FnOnce(u32) -> Result<RawCursor, FdtParseError>,
        skip_present: impl FnOnce(&mut RawCursor) -> Result<(), FdtParseError>,
        peek: impl FnOnce(&mut RawCursor) -> Result<Option<T>, FdtParseError>,
    ) -> Option<T> {
        let mut cursor = match core::mem::replace(self, Self::Done) {
            Self::Start(off) => init(off).expect("Fdt should be valid"),
            Self::Active(mut c) => {
                c.skip_yielded(fdt, skip_present)
                    .expect("Fdt should be valid");
                c
            }
            Self::Done => return None,
        };
        let item = peek(&mut cursor).expect("Fdt should be valid")?;
        *self = Self::Active(cursor);
        Some(item)
    }

    pub(crate) fn next_property(&mut self, fdt: Fdt<'_>) -> Option<RawProperty> {
        self.step(
            fdt,
            |off| RawCursor::node_body(fdt, off),
            |c| {
                assert!(c.next_property(fdt)?.is_some(), "Fdt should be valid");
                Ok(())
            },
            |c| c.peek_property(fdt),
        )
    }

    pub(crate) fn next_child(&mut self, fdt: Fdt<'_>) -> Option<u32> {
        self.step(
            fdt,
            |parent| RawCursor::node_children(fdt, parent),
            |c| c.skip_node(fdt),
            |c| c.peek_child(fdt),
        )
    }

    /// Like [`Self::next_child`], but also decodes the child's
    /// [`RawBeginNode`].
    pub(crate) fn next_child_node(&mut self, fdt: Fdt<'_>) -> Option<RawBeginNode> {
        self.step(
            fdt,
            |parent| RawCursor::node_children(fdt, parent),
            |c| c.skip_node(fdt),
            |c| c.peek_child_node(fdt),
        )
    }

    /// Like [`Self::next_child`], but `Start` holds the offset of the first
    /// child (or `FDT_END_NODE`) rather than the parent node.
    pub(crate) fn next_child_from_first(&mut self, fdt: Fdt<'_>) -> Option<u32> {
        self.step(
            fdt,
            |first_child| Ok(RawCursor::new(first_child)),
            |c| c.skip_node(fdt),
            |c| c.peek_child(fdt),
        )
    }
}

/// Subtree cursor enforcing nesting and property-child ordering.
#[derive(Debug, Clone)]
pub(crate) struct RawSubtreeCursor {
    cursor: RawCursor,
    depth: u32,
    state: RawSubtreeCursorState,
}

impl RawSubtreeCursor {
    pub(crate) const fn new(node_offset: u32) -> Self {
        Self {
            cursor: RawCursor::new(node_offset),
            depth: 0,
            state: RawSubtreeCursorState::InsideNodes,
        }
    }

    pub(crate) const fn offset(&self) -> usize {
        self.cursor.offset()
    }

    /// Returns the next `(event, depth)` in the subtree.
    #[inline(always)]
    pub(crate) fn next_event(
        &mut self,
        fdt: Fdt<'_>,
    ) -> Result<Option<(RawSubtreeEvent, usize)>, FdtParseError> {
        use RawSubtreeCursorState::{Finished, InsideNodes, InsideProperties};

        if self.state == Finished {
            return Ok(None);
        }
        let token = self.cursor.skip_nops_and_read_token(fdt)?;
        if self.state != InsideProperties && token == FdtToken::Prop {
            return Err(FdtParseError::new(
                FdtErrorKind::BadToken(FDT_PROP),
                self.cursor.offset(),
            ));
        }

        match self.cursor.advance_token(fdt, token)? {
            RawFdtEvent::BeginNode(node) => {
                let node_depth = self.depth;
                // can't overflow: depth is bounded by roughly u32::MAX / 8
                // (max FDT size / BeginNode size)
                self.depth = node_depth + 1;
                self.state = InsideProperties;
                Ok(Some((
                    RawSubtreeEvent::BeginNode(node),
                    node_depth as usize,
                )))
            }
            RawFdtEvent::Property(prop) => {
                Ok(Some((RawSubtreeEvent::Property(prop), self.depth as usize)))
            }
            event @ RawFdtEvent::EndNode(_) => {
                let Some(next_depth) = self.depth.checked_sub(1) else {
                    return Err(event.bad_token_error());
                };
                self.depth = next_depth;
                if next_depth == 0 {
                    self.state = Finished;
                } else {
                    self.state = InsideNodes;
                }
                Ok(Some((RawSubtreeEvent::EndNode, next_depth as usize)))
            }
            event @ RawFdtEvent::End(_) => Err(event.bad_token_error()),
        }
    }

    pub(crate) fn end_offset(mut self, fdt: Fdt<'_>) -> Result<usize, FdtParseError> {
        while self.next_event(fdt)?.is_some() {}
        Ok(self.offset())
    }

    /// Skips remaining properties, descendants, and the closing `FDT_END_NODE`
    /// of the currently open node.
    pub(crate) fn skip_current_node(&mut self, fdt: Fdt<'_>) -> Result<(), FdtParseError> {
        if self.state == RawSubtreeCursorState::Finished {
            return Ok(());
        }
        let Some(target_depth) = (self.depth as usize).checked_sub(1) else {
            return Ok(());
        };
        while let Some((event, depth)) = self.next_event(fdt)? {
            if matches!(event, RawSubtreeEvent::EndNode) && depth == target_depth {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum RawSubtreeCursorState {
    /// Currently at the list of properties
    InsideProperties,
    /// Currently at the list of children (it's invalid to see `FDT_PROP` in
    /// this state)
    InsideNodes,
    /// Finished traversal
    Finished,
}

/// A non-NOP token yielded by [`RawSubtreeCursor`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum RawSubtreeEvent {
    BeginNode(RawBeginNode),
    Property(RawProperty),
    EndNode,
}
