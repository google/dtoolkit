// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Sequential, zero-allocation Flattened Device Tree (FDT) builder.
//!
//! This module provides [`FdtWriter`], which emits a valid DTB blob in a single
//! forward pass without shifting data during writes.

use core::fmt::{self, Debug, Formatter};

use zerocopy::IntoBytes;

use crate::error::{BufferError, FdtWriterError};
use crate::fdt::{
    FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, FDT_TAGSIZE, Fdt, FdtEvent, FdtHeader, FdtHeaderLayout,
    FdtNode, FdtOptions, FdtPropertyHeader,
};
use crate::fdt_mut::{EMPTY_FDT_SIZE, FdtBuffer, FdtMut};
use crate::memreserve::{MemoryReservation, RawMemoryReservation};
use crate::util::{const_u32, find_string_in_block};
use crate::{Property, ToPropertyValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriterState {
    Reservations,
    InTree,
    RootClosed,
}

#[derive(Debug, Clone, Copy)]
struct WriterCursor {
    state: WriterState,
    rsvmap_pos: u32,
    off_dt_struct: u32,
    struct_pos: u32,
    strings_len: u32,
    depth: usize,
    props_allowed: bool,
}

impl WriterCursor {
    const fn new() -> Self {
        Self {
            state: WriterState::Reservations,
            rsvmap_pos: const_u32(size_of::<FdtHeader>()),
            off_dt_struct: 0,
            struct_pos: 0,
            strings_len: 0,
            depth: 0,
            props_allowed: false,
        }
    }

    const fn head_pos(self) -> u32 {
        match self.state {
            WriterState::Reservations => self.rsvmap_pos,
            WriterState::InTree | WriterState::RootClosed => self.struct_pos,
        }
    }
}

/// A sequential, zero-allocation Flattened Device Tree (FDT) builder.
///
/// `FdtWriter` writes the memory reservation and structure blocks forward from
/// the start of the buffer while growing the string table backward from the end
/// of the buffer, avoiding intermediate shifts while building the tree. Calling
/// [`finish`](Self::finish) packs the string table flush against the structure
/// block in first-insertion order, writes the canonical version 17 header, and
/// resizes the buffer to the exact `totalsize`.
///
/// Because `FdtWriter` streams tokens in a single pass without indexing open
/// nodes, it validates token ordering, nesting depth, and names, but does not
/// reject duplicate sibling node or property names; callers are responsible for
/// avoiding duplicates when required.
///
/// Like [`FdtMut`], the backing storage is abstracted by [`FdtBuffer`], so
/// `FdtWriter` works on fixed-size buffers (`&mut [u8]`, `[u8; N]`) without
/// `alloc` as well as growable containers such as `Vec<u8>`.
///
/// # Examples
///
/// ```
/// use dtoolkit::writer::FdtWriter;
/// use dtoolkit::{Node, Property, Tree};
///
/// let mut buf = [0u8; 256];
/// let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
/// writer.begin_node("").unwrap();
/// writer.property("model", "example").unwrap();
/// writer.begin_node("chosen").unwrap();
/// writer.property("bootargs", "console=ttyS0").unwrap();
/// writer.end_node().unwrap();
/// writer.end_node().unwrap();
/// let fdt_mut = writer.finish().unwrap();
///
/// let fdt = fdt_mut.as_read_only();
/// assert_eq!(
///     fdt.root()
///         .property("model")
///         .unwrap()
///         .value_as::<&str>()
///         .unwrap(),
///     "example"
/// );
/// assert_eq!(
///     fdt.find_node("/chosen")
///         .unwrap()
///         .property("bootargs")
///         .unwrap()
///         .value_as::<&str>()
///         .unwrap(),
///     "console=ttyS0"
/// );
/// ```
pub struct FdtWriter<B> {
    buf: B,
    cursor: WriterCursor,
    boot_cpuid_phys: u32,
    options: FdtOptions,
}

impl<B> FdtWriter<B> {
    /// Consumes the writer and returns the underlying buffer without
    /// finalizing the FDT.
    #[must_use]
    pub fn into_inner(self) -> B {
        self.buf
    }

    /// Sets the `boot_cpuid_phys` field to be written to the FDT header.
    pub fn set_boot_cpuid_phys(&mut self, cpuid: u32) {
        self.boot_cpuid_phys = cpuid;
    }
}

impl<B: FdtBuffer> FdtWriter<B> {
    /// Creates a new `FdtWriter` backed by `buf` using default [`FdtOptions`].
    ///
    /// Any existing contents of `buf` are overwritten. Fixed-size buffers must
    /// have capacity for at least [`EMPTY_FDT_SIZE`] bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BufferError`] if initializing `buf` fails.
    pub fn new(buf: B) -> Result<Self, BufferError> {
        Self::with_options(buf, FdtOptions::new())
    }

    /// Creates a new `FdtWriter` backed by `buf` with custom validation
    /// [`FdtOptions`] (`max_depth` and `strict_name_length`).
    ///
    /// Any existing contents of `buf` are overwritten. Fixed-size buffers must
    /// have capacity for at least [`EMPTY_FDT_SIZE`] bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BufferError`] if initializing `buf` fails.
    pub fn with_options(mut buf: B, options: FdtOptions) -> Result<Self, BufferError> {
        let initial_len = buf.capacity().clamp(EMPTY_FDT_SIZE, u32::MAX as usize);
        buf.try_resize(initial_len)?;

        Ok(Self {
            buf,
            cursor: WriterCursor::new(),
            boot_cpuid_phys: 0,
            options,
        })
    }

    /// Adds a memory reservation entry.
    ///
    /// All memory reservations must be added before opening the root node with
    /// [`begin_node`](Self::begin_node). Leaves the writer unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtWriterError::MemoryReservationAfterRoot`] if the root node
    /// has already been started, or [`FdtWriterError::Resize`] if the buffer
    /// cannot fit the reservation.
    pub fn add_memory_reservation(
        &mut self,
        reservation: MemoryReservation,
    ) -> Result<(), FdtWriterError> {
        if self.cursor.state != WriterState::Reservations {
            return Err(FdtWriterError::MemoryReservationAfterRoot);
        }
        let rsv_size = size_of::<RawMemoryReservation>();
        self.ensure_space(rsv_size as u64)?;
        let start = self.cursor.rsvmap_pos as usize;
        self.buf.data_mut()[start..start + rsv_size]
            .copy_from_slice(reservation.to_raw().as_bytes());
        self.cursor.rsvmap_pos += const_u32(rsv_size);
        Ok(())
    }

    /// Begins a new node with the given `name`.
    ///
    /// The first node opened must be the root node with an empty name (`""`).
    /// Leaves the writer unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtWriterError::RootAlreadyClosed`] if the root node has
    /// already been closed, [`FdtWriterError::MaxDepthExceeded`] if nesting
    /// depth would exceed `options.max_depth`,
    /// [`FdtWriterError::InvalidNodeName`] if `name` is invalid, or
    /// [`FdtWriterError::Resize`] if the buffer cannot fit the node header.
    pub fn begin_node(&mut self, name: &str) -> Result<(), FdtWriterError> {
        match self.cursor.state {
            WriterState::RootClosed => return Err(FdtWriterError::RootAlreadyClosed),
            WriterState::Reservations => {
                if !name.is_empty() {
                    return Err(FdtWriterError::InvalidNodeName);
                }
            }
            WriterState::InTree => {
                if !crate::validate::is_valid_node_name(name, self.options.strict_name_length) {
                    return Err(FdtWriterError::InvalidNodeName);
                }
            }
        }

        if self.cursor.depth >= self.options.max_depth {
            return Err(FdtWriterError::MaxDepthExceeded);
        }

        let name_slot = align_u32((name.len() as u64).saturating_add(1))?;
        let rsv_term = if self.cursor.state == WriterState::Reservations {
            size_of::<RawMemoryReservation>() as u64
        } else {
            0
        };
        let needed = rsv_term
            .saturating_add(FDT_TAGSIZE as u64)
            .saturating_add(u64::from(name_slot));
        self.ensure_space(needed)?;

        let data = self.buf.data_mut();
        if self.cursor.state == WriterState::Reservations {
            let start = self.cursor.rsvmap_pos as usize;
            let rsv_size = size_of::<RawMemoryReservation>();
            data[start..start + rsv_size]
                .copy_from_slice(RawMemoryReservation::TERMINATOR.as_bytes());
            let struct_start = self.cursor.rsvmap_pos + const_u32(rsv_size);
            self.cursor.off_dt_struct = struct_start;
            self.cursor.struct_pos = struct_start;
            self.cursor.state = WriterState::InTree;
        }

        let pos = self.cursor.struct_pos as usize;
        data[pos..pos + FDT_TAGSIZE].copy_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        let name_start = pos + FDT_TAGSIZE;
        data[name_start..name_start + name.len()].copy_from_slice(name.as_bytes());
        data[name_start + name.len()..name_start + name_slot as usize].fill(0);

        self.cursor.struct_pos += const_u32(FDT_TAGSIZE) + name_slot;
        self.cursor.depth += 1;
        self.cursor.props_allowed = true;
        Ok(())
    }

    /// Writes a property on the currently open node.
    ///
    /// Properties must be written before any child nodes are opened on the
    /// same parent node. Property names are deduplicated in the string table.
    /// Leaves the writer unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtWriterError::NoOpenNode`] if no node is open,
    /// [`FdtWriterError::PropertyAfterChild`] if a child node has already been
    /// written on the current node, [`FdtWriterError::InvalidPropertyName`] if
    /// `name` is invalid, or [`FdtWriterError::Resize`] if the buffer cannot
    /// fit the property or its name.
    pub fn property<T: ToPropertyValue>(
        &mut self,
        name: &str,
        value: T,
    ) -> Result<(), FdtWriterError> {
        if self.cursor.state != WriterState::InTree || self.cursor.depth == 0 {
            return Err(FdtWriterError::NoOpenNode);
        }
        if !self.cursor.props_allowed {
            return Err(FdtWriterError::PropertyAfterChild);
        }
        if !crate::validate::is_valid_property_name(name, self.options.strict_name_length) {
            return Err(FdtWriterError::InvalidPropertyName);
        }

        let val_len = value.property_value_len();
        let val_len_u32 = u32::try_from(val_len).map_err(|_| BufferError::FdtLimitExceeded {
            requested: val_len as u64,
        })?;
        let padded_val = align_u32(u64::from(val_len_u32))?;

        let existing_off = self.find_string_off(name);
        let extra_string = if existing_off.is_some() {
            0
        } else {
            (name.len() as u64).saturating_add(1)
        };
        let needed = (size_of::<FdtPropertyHeader>() as u64)
            .saturating_add(u64::from(padded_val))
            .saturating_add(extra_string);
        self.ensure_space(needed)?;

        let nameoff = existing_off.unwrap_or_else(|| self.push_string(name));
        let header = FdtPropertyHeader::new(val_len_u32, nameoff);

        let pos = self.cursor.struct_pos as usize;
        let val_start = pos + size_of::<FdtPropertyHeader>();
        let data = self.buf.data_mut();
        data[pos..val_start].copy_from_slice(header.as_bytes());
        value.write_property_value(&mut data[val_start..val_start + val_len]);
        data[val_start + val_len..val_start + padded_val as usize].fill(0);

        self.cursor.struct_pos += const_u32(size_of::<FdtPropertyHeader>()) + padded_val;
        Ok(())
    }

    /// Closes the currently open node.
    ///
    /// Leaves the writer unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtWriterError::NoOpenNode`] if no node is open, or
    /// [`FdtWriterError::Resize`] if the buffer cannot fit the `FDT_END_NODE`
    /// tag.
    pub fn end_node(&mut self) -> Result<(), FdtWriterError> {
        if self.cursor.state != WriterState::InTree || self.cursor.depth == 0 {
            return Err(FdtWriterError::NoOpenNode);
        }
        self.ensure_space(FDT_TAGSIZE as u64)?;

        let pos = self.cursor.struct_pos as usize;
        self.buf.data_mut()[pos..pos + FDT_TAGSIZE].copy_from_slice(&FDT_END_NODE.to_be_bytes());
        self.cursor.struct_pos += const_u32(FDT_TAGSIZE);
        self.cursor.depth -= 1;
        self.cursor.props_allowed = false;
        if self.cursor.depth == 0 {
            self.cursor.state = WriterState::RootClosed;
        }
        Ok(())
    }

    /// Copies `node` and all of its properties and descendants into this
    /// writer in a single non-recursive pass.
    ///
    /// If `node` is a root node (empty name), this must be called before
    /// opening the root node; otherwise it must be called while a parent node
    /// is open. Leaves the writer unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns any [`FdtWriterError`] produced while emitting the subtree's
    /// nodes and properties.
    ///
    /// # Panics
    ///
    /// Panics if the source [`Fdt`] was constructed using an `*_unchecked`
    /// constructor and is not valid.
    pub fn copy_subtree(&mut self, node: FdtNode<'_>) -> Result<(), FdtWriterError> {
        let saved = self.cursor;
        let result = (|| {
            for event in node.events() {
                match event {
                    FdtEvent::BeginNode { name, .. } => self.begin_node(name)?,
                    FdtEvent::Property(prop) => self.property(prop.name(), prop.value())?,
                    FdtEvent::EndNode { .. } => self.end_node()?,
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.cursor = saved;
        }
        result
    }

    /// Finalizes the FDT blob and returns it as an [`FdtMut`] backed by the
    /// underlying buffer sized to the exact `totalsize`.
    ///
    /// Use [`try_finish`](Self::try_finish) if you need to recover the writer
    /// and backing buffer on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtWriterError::EmptyTree`] if the root node was never
    /// started, [`FdtWriterError::UnclosedNode`] if any nodes remain open, or
    /// [`FdtWriterError::Resize`] if the buffer cannot fit the trailing
    /// `FDT_END` token.
    pub fn finish(self) -> Result<FdtMut<B>, FdtWriterError> {
        self.try_finish().map_err(|(_, err)| err)
    }

    /// Finalizes the FDT blob, returning `self` along with the error if
    /// finalization fails so callers can recover the backing buffer or close
    /// remaining nodes.
    ///
    /// # Errors
    ///
    /// Returns `(self, err)` with [`FdtWriterError::EmptyTree`] if the root
    /// node was never started, [`FdtWriterError::UnclosedNode`] if any nodes
    /// remain open, or [`FdtWriterError::Resize`] if the buffer cannot fit the
    /// trailing `FDT_END` token.
    #[expect(
        clippy::missing_panics_doc,
        reason = "shrinking an FdtBuffer via try_resize is infallible"
    )]
    pub fn try_finish(mut self) -> Result<FdtMut<B>, (Self, FdtWriterError)> {
        match self.cursor.state {
            WriterState::Reservations => return Err((self, FdtWriterError::EmptyTree)),
            WriterState::InTree => return Err((self, FdtWriterError::UnclosedNode)),
            WriterState::RootClosed => {}
        }

        if let Err(err) = self.ensure_space(FDT_TAGSIZE as u64) {
            return Err((self, err.into()));
        }
        let pos = self.cursor.struct_pos as usize;
        self.buf.data_mut()[pos..pos + FDT_TAGSIZE].copy_from_slice(&FDT_END.to_be_bytes());
        self.cursor.struct_pos += const_u32(FDT_TAGSIZE);

        let strings_len = self.cursor.strings_len as usize;
        if strings_len > 0 {
            let buf_len = self.buf.data().len();
            let strings_start = buf_len - strings_len;
            let struct_end = self.cursor.struct_pos as usize;
            let data = self.buf.data_mut();
            if strings_start != struct_end {
                data.copy_within(strings_start..buf_len, struct_end);
            }
            reverse_nul_strings(&mut data[struct_end..struct_end + strings_len]);
        }

        let size_dt_struct = self.cursor.struct_pos - self.cursor.off_dt_struct;
        let totalsize = self.cursor.struct_pos + self.cursor.strings_len;
        let header = FdtHeader::new_v17(FdtHeaderLayout {
            totalsize,
            off_dt_struct: self.cursor.off_dt_struct,
            off_dt_strings: self.cursor.struct_pos,
            off_mem_rsvmap: const_u32(size_of::<FdtHeader>()),
            boot_cpuid_phys: self.boot_cpuid_phys,
            size_dt_strings: self.cursor.strings_len,
            size_dt_struct,
        });

        self.buf.data_mut()[..size_of::<FdtHeader>()].copy_from_slice(header.as_bytes());
        self.buf
            .try_resize(totalsize as usize)
            .expect("shrinking never fails");

        let fdt = FdtMut::new_unchecked(self.buf);
        debug_assert!(
            Fdt::with_options(
                fdt.as_read_only().data(),
                FdtOptions::new()
                    .max_depth(self.options.max_depth)
                    .strict_name_length(self.options.strict_name_length),
            )
            .is_ok()
        );
        Ok(fdt)
    }

    fn find_string_off(&self, name: &str) -> Option<u32> {
        let data = self.buf.data();
        let strings_start = data.len() - self.cursor.strings_len as usize;
        let rel = find_string_in_block(&data[strings_start..], name)?;
        let end_rel = u32::try_from(rel + name.len() + 1).expect("string offset fits in u32");
        Some(self.cursor.strings_len - end_rel)
    }

    fn push_string(&mut self, name: &str) -> u32 {
        let entry_len = u32::try_from(name.len() + 1).expect("entry_len checked by ensure_space");
        let offset = self.cursor.strings_len;
        let new_strings_len = offset + entry_len;
        let data = self.buf.data_mut();
        let dst = data.len() - new_strings_len as usize;
        data[dst..dst + name.len()].copy_from_slice(name.as_bytes());
        data[dst + name.len()] = 0;
        self.cursor.strings_len = new_strings_len;
        offset
    }

    fn ensure_space(&mut self, needed: u64) -> Result<(), BufferError> {
        let cur_len = self.buf.data().len();
        let used =
            u64::from(self.cursor.head_pos()).saturating_add(u64::from(self.cursor.strings_len));
        let min_needed = used.saturating_add(needed);
        if min_needed <= cur_len as u64 {
            return Ok(());
        }

        let min_needed_u32 =
            u32::try_from(min_needed).map_err(|_| BufferError::FdtLimitExceeded {
                requested: min_needed,
            })?;
        let min_needed_usize =
            usize::try_from(min_needed_u32).map_err(|_| BufferError::FdtLimitExceeded {
                requested: min_needed,
            })?;

        let target_u64 = (cur_len as u64)
            .saturating_mul(2)
            .max(min_needed)
            .min(u64::from(u32::MAX));
        let target = usize::try_from(target_u64).unwrap_or(min_needed_usize);

        if let Err(err) = self.buf.try_resize(target) {
            if target == min_needed_usize {
                return Err(err);
            }
            self.buf.try_resize(min_needed_usize)?;
        }

        let new_len = self.buf.data().len();
        let strings_len = self.cursor.strings_len as usize;
        if strings_len > 0 && new_len != cur_len {
            let old_strings_start = cur_len - strings_len;
            let new_strings_start = new_len - strings_len;
            self.buf
                .data_mut()
                .copy_within(old_strings_start..cur_len, new_strings_start);
        }
        Ok(())
    }
}

/// Reverses the order of NUL-terminated entries in `block` in place.
///
/// Strings are pushed backward from the end of the buffer, so reversing
/// `block[..len - 1]` and then each NUL-delimited slice restores
/// first-insertion order without moving the trailing NUL.
fn reverse_nul_strings(block: &mut [u8]) {
    debug_assert!(block.is_empty() || block.last() == Some(&0));
    let Some((&mut 0, body)) = block.split_last_mut() else {
        return;
    };
    body.reverse();
    for entry in body.split_mut(|&b| b == 0) {
        entry.reverse();
    }
}

fn align_u32(len: u64) -> Result<u32, BufferError> {
    let aligned =
        Fdt::align_tag_u64(len).ok_or(BufferError::FdtLimitExceeded { requested: len })?;
    u32::try_from(aligned).map_err(|_| BufferError::FdtLimitExceeded { requested: aligned })
}

impl<B: FdtBuffer> Debug for FdtWriter<B> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("FdtWriter")
            .field("state", &self.cursor.state)
            .field("depth", &self.cursor.depth)
            .field("head_pos", &self.cursor.head_pos())
            .field("strings_len", &self.cursor.strings_len)
            .field("capacity", &self.buf.capacity())
            .finish_non_exhaustive()
    }
}
