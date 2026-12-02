// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Low-level FDT wire types and token cursors over `dt_struct`.
//!
//! This module defines common FDT parsing primitives that are deliberately
//! lightweight and only parse whatever is strictly needed (e.g. strings are not
//! UTF-8 decoded, property names are not resolved in the strings block, etc.).
//!
//! The idea is to ensure fast parsing for consumers that do not need all the
//! details, and unifying common parsing code to limit the bug surface.

use core::ffi::CStr;
use core::mem::offset_of;

use zerocopy::FromBytes;
use zerocopy::byteorder::big_endian;
#[allow(
    clippy::wildcard_imports,
    reason = "glob import avoids duplicate import errors when zerocopy derive feature is enabled (zerocopy#1587)"
)]
use zerocopy_derive::*;

use crate::error::{FdtErrorKind, FdtParseError};

/// Version of the FDT specification supported by this library.
pub(crate) const FDT_VERSION: u32 = 17;
pub(crate) const FDT_LAST_COMP_VERSION: u32 = 16;
pub(crate) const FDT_TAGSIZE: usize = size_of::<u32>();
pub(crate) const FDT_MAGIC: u32 = 0xd00d_feed;
pub(crate) const FDT_BEGIN_NODE: u32 = 0x1;
pub(crate) const FDT_END_NODE: u32 = 0x2;
pub(crate) const FDT_END: u32 = 0x9;
pub(crate) const FDT_PROP: u32 = 0x3;
pub(crate) const FDT_NOP: u32 = 0x4;

#[repr(C, packed)]
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Unaligned, Immutable, KnownLayout)]
pub(crate) struct FdtHeader {
    /// Magic number of the device tree.
    pub(crate) magic: big_endian::U32,
    /// Total size of the device tree.
    pub(crate) totalsize: big_endian::U32,
    /// Offset of the device tree structure.
    pub(crate) off_dt_struct: big_endian::U32,
    /// Offset of the device tree strings.
    pub(crate) off_dt_strings: big_endian::U32,
    /// Offset of the memory reservation map.
    pub(crate) off_mem_rsvmap: big_endian::U32,
    /// Version of the device tree.
    pub(crate) version: big_endian::U32,
    /// Last compatible version of the device tree.
    pub(crate) last_comp_version: big_endian::U32,
    /// Physical ID of the boot CPU.
    pub(crate) boot_cpuid_phys: big_endian::U32,
    /// Size of the device tree strings.
    pub(crate) size_dt_strings: big_endian::U32,
    /// Size of the device tree structure.
    pub(crate) size_dt_struct: big_endian::U32,
}

impl FdtHeader {
    pub(crate) fn magic(&self) -> u32 {
        self.magic.get()
    }

    pub(crate) fn totalsize(&self) -> u32 {
        self.totalsize.get()
    }

    pub(crate) fn off_dt_struct(&self) -> u32 {
        self.off_dt_struct.get()
    }

    pub(crate) fn off_dt_strings(&self) -> u32 {
        self.off_dt_strings.get()
    }

    pub(crate) fn off_mem_rsvmap(&self) -> u32 {
        self.off_mem_rsvmap.get()
    }

    pub(crate) fn version(&self) -> u32 {
        self.version.get()
    }

    pub(crate) fn last_comp_version(&self) -> u32 {
        self.last_comp_version.get()
    }

    pub(crate) fn boot_cpuid_phys(&self) -> u32 {
        self.boot_cpuid_phys.get()
    }

    pub(crate) fn size_dt_strings(&self) -> u32 {
        self.size_dt_strings.get()
    }

    pub(crate) fn size_dt_struct(&self) -> u32 {
        self.size_dt_struct.get()
    }
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Unaligned, Immutable, KnownLayout)]
pub(crate) struct FdtPropertyHeader {
    tag: big_endian::U32,
    len: big_endian::U32,
    pub(crate) nameoff: big_endian::U32,
}

impl FdtPropertyHeader {
    #[must_use]
    pub(crate) fn new(len: u32, nameoff: u32) -> Self {
        Self {
            tag: FDT_PROP.into(),
            len: len.into(),
            nameoff: nameoff.into(),
        }
    }

    #[must_use]
    pub(crate) fn len(&self) -> u32 {
        self.len.get()
    }

    #[must_use]
    pub(crate) fn nameoff(&self) -> u32 {
        self.nameoff.get()
    }
}

/// A token in the device tree structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FdtToken {
    BeginNode,
    EndNode,
    Prop,
    Nop,
    End,
}

impl FdtToken {
    pub(crate) const fn tag(self) -> u32 {
        match self {
            Self::BeginNode => FDT_BEGIN_NODE,
            Self::EndNode => FDT_END_NODE,
            Self::Prop => FDT_PROP,
            Self::Nop => FDT_NOP,
            Self::End => FDT_END,
        }
    }
}

impl TryFrom<u32> for FdtToken {
    type Error = u32;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            FDT_BEGIN_NODE => Ok(FdtToken::BeginNode),
            FDT_END_NODE => Ok(FdtToken::EndNode),
            FDT_PROP => Ok(FdtToken::Prop),
            FDT_NOP => Ok(FdtToken::Nop),
            FDT_END => Ok(FdtToken::End),
            _ => Err(value),
        }
    }
}

/// Unvalidated view over raw FDT bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawFdt<'a>(&'a [u8]);

impl<'a> RawFdt<'a> {
    pub(crate) const fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub(crate) const fn data(self) -> &'a [u8] {
        self.0
    }

    /// Returns the FDT header.
    ///
    /// # Panics
    ///
    /// Panics if the underlying slice is shorter than `size_of::<FdtHeader>()`.
    pub(crate) fn header(self) -> &'a FdtHeader {
        let (header, _remaining_bytes) = FdtHeader::ref_from_prefix(self.0)
            .expect("Fdt data should be large enough to contain a header");
        header
    }

    pub(crate) fn read_token(self, offset: usize) -> Result<FdtToken, FdtParseError> {
        let val = big_endian::U32::ref_from_prefix(self.data_at_offset(offset)?)
            .map(|(val, _)| val.get())
            .map_err(|_e| FdtParseError::new(FdtErrorKind::InvalidLength, offset))?;
        FdtToken::try_from(val).map_err(|t| FdtParseError::new(FdtErrorKind::BadToken(t), offset))
    }

    pub(crate) fn expect_token(
        self,
        offset: usize,
        expected: FdtToken,
    ) -> Result<(), FdtParseError> {
        let token = self.read_token(offset)?;
        if token == expected {
            Ok(())
        } else {
            Err(FdtParseError::new(
                FdtErrorKind::BadToken(token.tag()),
                offset,
            ))
        }
    }

    /// Returns the raw bytes (excluding the NUL terminator) of a string from
    /// the string block.
    ///
    /// # Panics
    ///
    /// Panics if the underlying slice is shorter than `size_of::<FdtHeader>()`.
    pub(crate) fn string_bytes(
        self,
        string_block_offset: usize,
    ) -> Result<&'a [u8], FdtParseError> {
        let header = self.header();
        let str_block_start = header.off_dt_strings() as usize;
        let str_block_size = header.size_dt_strings() as usize;
        if string_block_offset >= str_block_size {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidLength,
                str_block_start.saturating_add(string_block_offset),
            ));
        }

        let str_block_end = str_block_start + str_block_size;
        let str_start = str_block_start + string_block_offset;
        let slice = self
            .0
            .get(str_start..str_block_end)
            .ok_or(FdtParseError::new(FdtErrorKind::InvalidOffset, str_start))?;

        CStr::from_bytes_until_nul(slice)
            .map(CStr::to_bytes)
            .map_err(|_| FdtParseError::new(FdtErrorKind::InvalidString, str_start))
    }

    /// Returns a UTF-8 string from the string block.
    ///
    /// # Panics
    ///
    /// Panics if the underlying slice is shorter than `size_of::<FdtHeader>()`.
    pub(crate) fn string(self, string_block_offset: usize) -> Result<&'a str, FdtParseError> {
        let bytes = self.string_bytes(string_block_offset)?;
        core::str::from_utf8(bytes).map_err(|_| {
            let str_start = self.header().off_dt_strings() as usize + string_block_offset;
            FdtParseError::new(FdtErrorKind::InvalidString, str_start)
        })
    }

    pub(crate) fn find_string_end(self, start: usize) -> Result<usize, FdtParseError> {
        let mut offset = start;
        loop {
            match self.0.get(offset) {
                Some(0) => return Ok(offset + 1),
                Some(_) => {}
                None => return Err(FdtParseError::new(FdtErrorKind::InvalidString, start)),
            }
            offset += 1;
        }
    }

    pub(crate) fn data_at_offset(self, offset: usize) -> Result<&'a [u8], FdtParseError> {
        self.0
            .get(offset..)
            .ok_or_else(|| FdtParseError::new(FdtErrorKind::InvalidOffset, offset))
    }

    pub(crate) fn align_tag_offset(offset: usize) -> usize {
        debug_assert!(offset <= isize::MAX.cast_unsigned());
        offset.next_multiple_of(FDT_TAGSIZE)
    }

    pub(crate) fn validate_structure(
        self,
        start_offset: u32,
        strict_name_length: bool,
        max_depth: usize,
    ) -> Result<usize, FdtParseError> {
        let mut cursor = RawSubtreeCursor::new(start_offset);

        while let Some((event, depth)) = cursor.next_event(self)? {
            match event {
                RawSubtreeEvent::BeginNode(node) => {
                    if depth >= max_depth {
                        return Err(FdtParseError::new(
                            FdtErrorKind::MaxDepthExceeded,
                            node.offset(),
                        ));
                    }
                    let name = core::str::from_utf8(node.name_bytes(self)).map_err(|_| {
                        FdtParseError::new(FdtErrorKind::InvalidString, node.name_offset())
                    })?;
                    if depth == 0 {
                        if !name.is_empty() {
                            return Err(FdtParseError::new(
                                FdtErrorKind::InvalidNodeName,
                                node.name_offset(),
                            ));
                        }
                    } else if name.is_empty()
                        || !crate::validate::is_valid_node_name(name, strict_name_length)
                    {
                        return Err(FdtParseError::new(
                            FdtErrorKind::InvalidNodeName,
                            node.name_offset(),
                        ));
                    }
                }
                RawSubtreeEvent::Property(prop) => {
                    let name = self.string(prop.nameoff() as usize)?;
                    if !crate::validate::is_valid_property_name(name, strict_name_length) {
                        return Err(FdtParseError::new(
                            FdtErrorKind::InvalidPropertyName,
                            prop.offset() + offset_of!(FdtPropertyHeader, nameoff),
                        ));
                    }
                }
                RawSubtreeEvent::EndNode => {}
            }
        }

        Ok(cursor.offset())
    }
}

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
    pub(crate) fn node_body(fdt: RawFdt<'_>, node_offset: u32) -> Result<Self, FdtParseError> {
        let mut cursor = Self::new(node_offset);
        cursor.enter_node(fdt)?;
        Ok(cursor)
    }

    /// Constructs a cursor at the first child (or `FDT_END_NODE`) of the node
    /// at `parent_offset`, invoking `on_prop` for each skipped property of the
    /// parent.
    fn node_children_with(
        fdt: RawFdt<'_>,
        parent_offset: u32,
        mut on_prop: impl FnMut(RawProperty),
    ) -> Result<Self, FdtParseError> {
        let mut cursor = Self::node_body(fdt, parent_offset)?;
        while let Some(prop) = cursor.next_property(fdt)? {
            on_prop(prop);
        }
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
        fdt: RawFdt<'_>,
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
    pub(crate) fn peek(self, fdt: RawFdt<'_>) -> Result<RawFdtEvent, FdtParseError> {
        let mut cur = self;
        let token = cur.skip_nops_and_read_token(fdt)?;
        cur.decode_token(fdt, token)
    }

    /// Skips consecutive NOPs and returns the next non-NOP token without
    /// advancing past it.
    fn skip_nops_and_read_token(&mut self, fdt: RawFdt<'_>) -> Result<FdtToken, FdtParseError> {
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

    fn read_property(self, fdt: RawFdt<'_>) -> Result<RawProperty, FdtParseError> {
        let offset = self.offset();
        let (header, _) = FdtPropertyHeader::ref_from_prefix(fdt.data_at_offset(offset)?)
            .map_err(|_e| FdtParseError::new(FdtErrorKind::InvalidLength, offset))?;
        RawProperty::new(fdt, self.offset, header.nameoff(), header.len())
    }

    fn decode_token(self, fdt: RawFdt<'_>, token: FdtToken) -> Result<RawFdtEvent, FdtParseError> {
        let (offset, offset_u32) = (self.offset(), self.offset);
        match token {
            FdtToken::Nop => unreachable!("unbounded NOP skip stops at a non-NOP token"),
            FdtToken::BeginNode => {
                let name_start = offset + FDT_TAGSIZE;
                let end = fdt.find_string_end(name_start)?;
                let name_len = end - name_start - 1;
                Ok(RawFdtEvent::BeginNode(RawBeginNode {
                    offset: offset_u32,
                    name_len: checked_u32(name_len, FdtErrorKind::InvalidLength, name_start)?,
                }))
            }
            FdtToken::Prop => Ok(RawFdtEvent::Property(self.read_property(fdt)?)),
            FdtToken::EndNode => Ok(RawFdtEvent::EndNode(offset_u32)),
            FdtToken::End => Ok(RawFdtEvent::End(offset_u32)),
        }
    }

    fn advance_token(
        &mut self,
        fdt: RawFdt<'_>,
        token: FdtToken,
    ) -> Result<RawFdtEvent, FdtParseError> {
        let event = self.decode_token(fdt, token)?;
        self.set_offset(event.next_offset())?;
        Ok(event)
    }

    /// Reads the next non-NOP token and advances past it.
    pub(crate) fn next(&mut self, fdt: RawFdt<'_>) -> Result<RawFdtEvent, FdtParseError> {
        let event = self.peek(fdt)?;
        self.set_offset(event.next_offset())?;
        Ok(event)
    }

    /// Advances past a previously yielded item during mutable iteration.
    ///
    /// If removal replaced it with NOPs, skipping them suffices; otherwise
    /// calls `skip_present` to advance past the still-present item.
    fn skip_yielded(
        &mut self,
        fdt: RawFdt<'_>,
        skip_present: impl FnOnce(&mut Self) -> Result<(), FdtParseError>,
    ) -> Result<(), FdtParseError> {
        if self.skip_nops_up_to(fdt, usize::MAX)? == 0 {
            skip_present(self)?;
        }
        Ok(())
    }

    /// Consumes an `FDT_BEGIN_NODE` and stops at its body.
    pub(crate) fn enter_node(&mut self, fdt: RawFdt<'_>) -> Result<RawBeginNode, FdtParseError> {
        match self.next(fdt)? {
            RawFdtEvent::BeginNode(node) => Ok(node),
            other => Err(other.bad_token_error()),
        }
    }

    /// Peeks the next `RawProperty`.
    fn peek_property(&mut self, fdt: RawFdt<'_>) -> Result<Option<RawProperty>, FdtParseError> {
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
        fdt: RawFdt<'_>,
    ) -> Result<Option<RawProperty>, FdtParseError> {
        let prop = self.peek_property(fdt)?;
        if let Some(prop) = prop {
            self.set_offset(prop.next_offset())?;
        }
        Ok(prop)
    }

    /// Peeks the next child node, stopping at it, or returns `None` at
    /// `FDT_END_NODE`.
    fn peek_child(&mut self, fdt: RawFdt<'_>) -> Result<Option<u32>, FdtParseError> {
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

    /// Skips the node subtree at `self.offset`, stopping after its matching
    /// `FDT_END_NODE`.
    fn skip_node(&mut self, fdt: RawFdt<'_>) -> Result<(), FdtParseError> {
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

    pub(crate) const fn name_offset(self) -> usize {
        self.offset as usize + FDT_TAGSIZE
    }

    pub(crate) fn name_bytes(self, fdt: RawFdt<'_>) -> &[u8] {
        let start = self.name_offset();
        &fdt.data()[start..start + self.name_len as usize]
    }

    pub(crate) fn name(self, fdt: RawFdt<'_>) -> &str {
        core::str::from_utf8(self.name_bytes(fdt)).expect("Fdt should be valid")
    }

    pub(crate) fn next_offset(self) -> usize {
        RawFdt::align_tag_offset(self.name_offset() + self.name_len as usize + 1)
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
        fdt: RawFdt<'_>,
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
            .is_none_or(|end| end > fdt.data().len())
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

    pub(crate) fn value(self, fdt: RawFdt<'_>) -> &[u8] {
        let start = self.value_offset();
        &fdt.data()[start..start + self.len as usize]
    }

    pub(crate) fn name(self, fdt: RawFdt<'_>) -> &str {
        fdt.string(self.nameoff as usize)
            .expect("Fdt should be valid")
    }

    pub(crate) fn next_offset(self) -> usize {
        RawFdt::align_tag_offset(self.value_offset() + self.len as usize)
    }

    pub(crate) fn next_offset_u32(self) -> u32 {
        u32::try_from(self.next_offset()).expect("Fdt should be valid")
    }
}

/// Shared state machine for property and child iterators.
///
/// The `*_mut` methods leave the cursor at the yielded item instead of past it,
/// so resizing or removing (overwriting with NOPs) the item works between
/// steps.
#[derive(Debug, Clone, Copy)]
pub(crate) enum CursorState {
    Start(u32),
    Active(RawCursor),
    Done,
}

impl CursorState {
    fn step<T>(
        &mut self,
        init: impl FnOnce(u32) -> Result<RawCursor, FdtParseError>,
        advance: impl FnOnce(&mut RawCursor) -> Result<(), FdtParseError>,
        read: impl FnOnce(&mut RawCursor) -> Result<Option<T>, FdtParseError>,
    ) -> Option<T> {
        let mut cursor = match core::mem::replace(self, Self::Done) {
            Self::Start(off) => init(off).expect("Fdt should be valid"),
            Self::Active(mut c) => {
                advance(&mut c).expect("Fdt should be valid");
                c
            }
            Self::Done => return None,
        };
        let item = read(&mut cursor).expect("Fdt should be valid")?;
        *self = Self::Active(cursor);
        Some(item)
    }

    pub(crate) fn next_property(&mut self, fdt: RawFdt<'_>) -> Option<RawProperty> {
        self.step(
            |off| RawCursor::node_body(fdt, off),
            |_| Ok(()),
            |c| c.next_property(fdt),
        )
    }

    pub(crate) fn next_property_mut(&mut self, fdt: RawFdt<'_>) -> Option<RawProperty> {
        self.step(
            |off| RawCursor::node_body(fdt, off),
            |c| {
                c.skip_yielded(fdt, |c| {
                    assert!(c.next_property(fdt)?.is_some(), "Fdt should be valid");
                    Ok(())
                })
            },
            |c| c.peek_property(fdt),
        )
    }

    pub(crate) fn next_child(
        &mut self,
        fdt: RawFdt<'_>,
        on_prop: impl FnMut(RawProperty),
    ) -> Option<u32> {
        self.step(
            |parent| RawCursor::node_children_with(fdt, parent, on_prop),
            |c| c.skip_node(fdt),
            |c| c.peek_child(fdt),
        )
    }

    pub(crate) fn next_child_mut(
        &mut self,
        fdt: RawFdt<'_>,
        on_prop: impl FnMut(RawProperty),
    ) -> Option<u32> {
        self.step(
            |parent| RawCursor::node_children_with(fdt, parent, on_prop),
            |c| c.skip_yielded(fdt, |c| c.skip_node(fdt)),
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
        fdt: RawFdt<'_>,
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

    pub(crate) fn end_offset(mut self, fdt: RawFdt<'_>) -> Result<usize, FdtParseError> {
        while self.next_event(fdt)?.is_some() {}
        Ok(self.offset())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dtb::{build_dtb, push_begin_node, push_prop, push_token};

    fn overwrite_with_nops(buf: &mut [u8], start: usize, end: usize) {
        let (chunks, rem) = buf[start..end].as_chunks_mut::<FDT_TAGSIZE>();
        assert_eq!(rem, []);
        for chunk in chunks {
            *chunk = FDT_NOP.to_be_bytes();
        }
    }

    fn shrink_prop(dtb: &mut [u8], prop: RawProperty, new_len: u32) {
        let len_off = prop.offset() + offset_of!(FdtPropertyHeader, len);
        dtb[len_off..len_off + FDT_TAGSIZE].copy_from_slice(&new_len.to_be_bytes());
        let new_end = RawFdt::align_tag_offset(prop.value_offset() + new_len as usize);
        overwrite_with_nops(dtb, new_end, prop.next_offset());
    }

    fn node_with_props(props: &[(&str, &[u8])]) -> Vec<u8> {
        let mut strings = Vec::new();
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        for (name, value) in props {
            let off = u32::try_from(strings.len()).unwrap();
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
            push_prop(&mut s, off, value);
        }
        push_token(&mut s, FDT_END_NODE);
        push_token(&mut s, FDT_END);
        build_dtb(&s, &strings)
    }

    fn node_with_children(children: &[&str]) -> Vec<u8> {
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        for name in children {
            push_begin_node(&mut s, name);
            push_token(&mut s, FDT_END_NODE);
        }
        push_token(&mut s, FDT_END_NODE);
        push_token(&mut s, FDT_END);
        build_dtb(&s, &[])
    }

    #[test]
    fn peek_skips_nops_and_reports_offsets() {
        let mut s = Vec::new();
        let mut expected = Vec::new();
        push_token(&mut s, FDT_NOP);
        expected.push((FDT_BEGIN_NODE, s.len()));
        push_begin_node(&mut s, "n");
        push_token(&mut s, FDT_NOP);
        expected.push((FDT_PROP, s.len()));
        push_prop(&mut s, 0, &[1, 2, 3, 4]);
        push_token(&mut s, FDT_NOP);
        expected.push((FDT_END_NODE, s.len()));
        push_token(&mut s, FDT_END_NODE);
        push_token(&mut s, FDT_NOP);
        expected.push((FDT_END, s.len()));
        push_token(&mut s, FDT_END);

        let raw = RawFdt::new(&s);
        let mut cur = RawCursor::new(0);
        let first = cur.peek(raw).unwrap();
        assert_eq!((first.tag(), first.offset()), expected[0]);
        assert_eq!(cur.offset(), 0);

        for exp in expected {
            let ev = cur.next(raw).unwrap();
            assert_eq!((ev.tag(), ev.offset()), exp);
        }
    }

    #[test]
    fn skip_nops_up_to_respects_max_bytes() {
        let mut s = Vec::new();
        for _ in 0..3 {
            push_token(&mut s, FDT_NOP);
        }
        push_token(&mut s, FDT_END);
        let raw = RawFdt::new(&s);

        let mut cur = RawCursor::new(0);
        assert_eq!(
            cur.skip_nops_up_to(raw, FDT_TAGSIZE + 2).unwrap(),
            FDT_TAGSIZE
        );
        assert_eq!(
            cur.skip_nops_up_to(raw, 10 * FDT_TAGSIZE).unwrap(),
            2 * FDT_TAGSIZE
        );
        assert_eq!(cur.offset(), 3 * FDT_TAGSIZE);
    }

    #[test]
    fn raw_property_rejects_value_past_end() {
        let raw = RawFdt::new(&[0u8; 16]);
        let value_off = size_of::<FdtPropertyHeader>();
        assert_eq!(
            RawProperty::new(raw, 0, 0, 5).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidLength, value_off)
        );
    }

    #[test]
    fn subtree_cursor_rejects_property_before_root() {
        let mut s = Vec::new();
        push_token(&mut s, FDT_NOP);
        let prop_off = s.len();
        push_prop(&mut s, 0, &[]);

        assert_eq!(
            RawSubtreeCursor::new(0)
                .next_event(RawFdt::new(&s))
                .unwrap_err(),
            FdtParseError::new(FdtErrorKind::BadToken(FDT_PROP), prop_off)
        );
    }

    #[test]
    fn subtree_cursor_rejects_property_after_child() {
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        push_begin_node(&mut s, "c");
        push_token(&mut s, FDT_END_NODE);
        push_token(&mut s, FDT_NOP);
        let prop_off = s.len();
        push_token(&mut s, FDT_PROP);
        push_token(&mut s, u32::MAX);

        let raw = RawFdt::new(&s);
        let mut cur = RawSubtreeCursor::new(0);
        for _ in 0..3 {
            assert!(cur.next_event(raw).unwrap().is_some());
        }
        assert_eq!(
            cur.next_event(raw).unwrap_err(),
            FdtParseError::new(FdtErrorKind::BadToken(FDT_PROP), prop_off)
        );
    }

    #[test]
    fn subtree_cursor_rejects_end_node_at_depth_zero() {
        let mut s = Vec::new();
        push_token(&mut s, FDT_END_NODE);
        assert_eq!(
            RawSubtreeCursor::new(0)
                .next_event(RawFdt::new(&s))
                .unwrap_err(),
            FdtParseError::new(FdtErrorKind::BadToken(FDT_END_NODE), 0)
        );
    }

    #[test]
    fn subtree_cursor_rejects_end_inside_subtree() {
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        let end_off = s.len();
        push_token(&mut s, FDT_END);

        let raw = RawFdt::new(&s);
        let mut cur = RawSubtreeCursor::new(0);
        assert!(cur.next_event(raw).unwrap().is_some());
        assert_eq!(
            cur.next_event(raw).unwrap_err(),
            FdtParseError::new(FdtErrorKind::BadToken(FDT_END), end_off)
        );
    }

    #[test]
    fn subtree_cursor_end_offset_lands_after_matching_end_node() {
        let mut s = Vec::new();
        push_begin_node(&mut s, "parent");
        push_begin_node(&mut s, "child");
        push_token(&mut s, FDT_END_NODE);
        push_token(&mut s, FDT_END_NODE);
        let after_parent = s.len();
        push_begin_node(&mut s, "sibling");
        push_token(&mut s, FDT_END_NODE);

        assert_eq!(
            RawSubtreeCursor::new(0)
                .end_offset(RawFdt::new(&s))
                .unwrap(),
            after_parent
        );
    }

    #[test]
    fn node_children_with_visits_props_across_nops() {
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        push_token(&mut s, FDT_NOP);
        push_prop(&mut s, 0, &[1]);
        push_token(&mut s, FDT_NOP);
        push_prop(&mut s, 4, &[2, 3]);
        push_token(&mut s, FDT_NOP);
        let child_off = s.len();
        push_begin_node(&mut s, "c");
        push_token(&mut s, FDT_END_NODE);

        let mut seen = Vec::new();
        let cur = RawCursor::node_children_with(RawFdt::new(&s), 0, |p| {
            seen.push((p.nameoff(), p.len()));
        })
        .unwrap();
        assert_eq!(seen, [(0, 1), (4, 2)]);
        assert_eq!(cur.offset(), child_off);
    }

    #[test]
    fn skip_yielded_skips_present_item() {
        let mut s = Vec::new();
        push_prop(&mut s, 0, &[1, 2, 3, 4]);
        let second_off = s.len();
        push_prop(&mut s, 0, &[5, 6, 7, 8]);

        let raw = RawFdt::new(&s);
        let mut cur = RawCursor::new(0);
        cur.skip_yielded(raw, |c| {
            assert!(c.next_property(raw)?.is_some());
            Ok(())
        })
        .unwrap();
        assert_eq!(cur.offset(), second_off);
    }

    #[test]
    fn skip_yielded_skips_nops_when_removed() {
        let mut s = Vec::new();
        push_prop(&mut s, 0, &[1, 2, 3, 4]);
        let second_off = s.len();
        push_prop(&mut s, 0, &[5, 6, 7, 8]);
        overwrite_with_nops(&mut s, 0, second_off);

        let mut cur = RawCursor::new(0);
        cur.skip_yielded(RawFdt::new(&s), |_| panic!("should not be called"))
            .unwrap();
        assert_eq!(cur.offset(), second_off);
    }

    #[test]
    fn cursor_state_property_mut_handles_removal_and_resize() {
        let mut dtb = node_with_props(&[("p1", &[1; 4]), ("p2", &[2; 8]), ("p3", &[99])]);
        let mut state = CursorState::Start(RawFdt::new(&dtb).header().off_dt_struct());

        let p1 = state.next_property_mut(RawFdt::new(&dtb)).unwrap();
        overwrite_with_nops(&mut dtb, p1.offset(), p1.next_offset());

        let p2 = state.next_property_mut(RawFdt::new(&dtb)).unwrap();
        shrink_prop(&mut dtb, p2, 4);

        let p3 = state.next_property_mut(RawFdt::new(&dtb)).unwrap();
        assert_eq!(
            (p3.name(RawFdt::new(&dtb)), p3.value(RawFdt::new(&dtb))),
            ("p3", &[99][..])
        );
        assert!(state.next_property_mut(RawFdt::new(&dtb)).is_none());
    }

    #[test]
    fn cursor_state_child_mut_handles_removal() {
        let mut dtb = node_with_children(&["c1", "c2"]);
        let mut state = CursorState::Start(RawFdt::new(&dtb).header().off_dt_struct());

        let c1 = state.next_child_mut(RawFdt::new(&dtb), |_| {}).unwrap();
        let c1_end = RawSubtreeCursor::new(c1)
            .end_offset(RawFdt::new(&dtb))
            .unwrap();
        overwrite_with_nops(&mut dtb, c1 as usize, c1_end);

        let c2 = state.next_child_mut(RawFdt::new(&dtb), |_| {}).unwrap();
        assert_eq!(
            RawCursor::new(c2)
                .enter_node(RawFdt::new(&dtb))
                .unwrap()
                .name(RawFdt::new(&dtb)),
            "c2"
        );
        assert!(state.next_child_mut(RawFdt::new(&dtb), |_| {}).is_none());
    }
}
