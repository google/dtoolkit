// Copyright 2025 Google LLC
// Copyright 2026 Arm Limited and/or its affiliates <open-source-office@arm.com>
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A read-only API for parsing and traversing a [Flattened Device Tree (FDT)].
//!
//! This module provides the [`Fdt`] struct, which is the entry point for
//! parsing and traversing an FDT blob. The API is designed to be safe and
//! efficient, performing no memory allocation and providing a zero-copy view
//! of the FDT data.
//!
//! [Flattened Device Tree (FDT)]: https://devicetree-specification.readthedocs.io/en/latest/chapter5-flattened-format.html

pub(crate) mod event;
pub(crate) mod node;
pub(crate) mod property;
pub(crate) mod raw;

use core::fmt::{self, Debug, Display, Formatter};
use core::iter::FusedIterator;
use core::mem::offset_of;
use core::ptr;

use zerocopy::FromBytes;
use zerocopy::byteorder::big_endian;
// Glob import to avoid duplicate import errors if the `derive` feature is
// enabled on `zerocopy`. See https://github.com/google/zerocopy/issues/1587.
#[allow(
    clippy::wildcard_imports,
    reason = "avoid duplicate import errors if the derive feature is enabled on zerocopy"
)]
use zerocopy_derive::*;

pub use self::event::{FdtEvent, FdtEventIter};
pub use self::node::FdtNode;
pub use self::property::FdtProperty;
use self::raw::{CursorState, RawCursor, RawProperty, RawSubtreeCursor, RawSubtreeEvent};
use crate::error::{FdtErrorKind, FdtParseError, StandardError};
use crate::memreserve::{MemoryReservation, RawMemoryReservation};
use crate::standard::{AddressSpaceProperties, is_valid_phandle};
use crate::{FromPropertyValue, Tree};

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

/// Default maximum allowed node nesting depth (including the root node).
pub(crate) const DEFAULT_MAX_DEPTH: usize = 64;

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

/// Named layout fields for constructing a version 17 [`FdtHeader`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct FdtHeaderLayout {
    pub(crate) totalsize: u32,
    pub(crate) off_dt_struct: u32,
    pub(crate) off_dt_strings: u32,
    pub(crate) off_mem_rsvmap: u32,
    pub(crate) boot_cpuid_phys: u32,
    pub(crate) size_dt_strings: u32,
    pub(crate) size_dt_struct: u32,
}

impl FdtHeader {
    #[must_use]
    pub(crate) const fn new_v17(layout: FdtHeaderLayout) -> Self {
        Self {
            magic: big_endian::U32::new(FDT_MAGIC),
            totalsize: big_endian::U32::new(layout.totalsize),
            off_dt_struct: big_endian::U32::new(layout.off_dt_struct),
            off_dt_strings: big_endian::U32::new(layout.off_dt_strings),
            off_mem_rsvmap: big_endian::U32::new(layout.off_mem_rsvmap),
            version: big_endian::U32::new(FDT_VERSION),
            last_comp_version: big_endian::U32::new(FDT_LAST_COMP_VERSION),
            boot_cpuid_phys: big_endian::U32::new(layout.boot_cpuid_phys),
            size_dt_strings: big_endian::U32::new(layout.size_dt_strings),
            size_dt_struct: big_endian::U32::new(layout.size_dt_struct),
        }
    }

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
    pub(crate) len: big_endian::U32,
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

    pub(crate) fn set_nameoff(&mut self, nameoff: u32) {
        self.nameoff.set(nameoff);
    }
}

/// Configuration options for parsing and validating an [`Fdt`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FdtOptions {
    /// Enforce the Devicetree Specification's 31-character length limit on node
    /// and property names.
    ///
    /// Defaults to `false`.
    pub strict_name_length: bool,
    /// Maximum allowed size (in bytes) of the FDT blob (`totalsize`) when
    /// parsing.
    ///
    /// This limit is only checked during initial parsing and validation; when
    /// constructing an [`FdtMut`](crate::fdt_mut::FdtMut), subsequent mutations
    /// are bounded by the underlying [`FdtBuffer`](crate::fdt_mut::FdtBuffer),
    /// not `max_size`.
    ///
    /// Defaults to `usize::MAX`.
    pub max_size: usize,
    /// Maximum allowed node nesting depth (number of nested nodes, including
    /// the root node) when parsing.
    ///
    /// This limit is only checked during initial parsing and validation. For
    /// example, `1` allows only the root node and `2` allows the root node and
    /// its direct children. Defaults to `64`.
    pub max_depth: usize,
}

impl Default for FdtOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl FdtOptions {
    /// Creates a new [`FdtOptions`] with default settings.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            strict_name_length: false,
            max_size: usize::MAX,
            max_depth: DEFAULT_MAX_DEPTH,
        }
    }

    /// Sets whether to enforce the 31-character length limit on node and
    /// property names.
    #[must_use]
    pub const fn strict_name_length(mut self, strict: bool) -> Self {
        self.strict_name_length = strict;
        self
    }

    /// Sets the maximum allowed size (in bytes) of the FDT blob when parsing.
    ///
    /// See [`FdtOptions::max_size`] for details.
    #[must_use]
    pub const fn max_size(mut self, max_size: usize) -> Self {
        self.max_size = max_size;
        self
    }

    /// Sets the maximum allowed node nesting depth (including the root node).
    #[must_use]
    pub const fn max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }
}

/// A flattened device tree.
#[derive(Clone, Copy)]
pub struct Fdt<'a> {
    pub(crate) data: &'a [u8],
}

impl Debug for Fdt<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(
            f,
            "Fdt {{ data: {} bytes at {:?} }}",
            self.data.len(),
            self.data.as_ptr()
        )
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

/// Fixed-size direct-mapped cache of validated `dt_strings` offsets during
/// [`Fdt::validate`], covering the full `u32` offset space in 256 bytes of
/// stack without heap allocation.
struct ValidatedStringsCache {
    // stores `nameoff + 1` (`0` = empty)
    slots: [u32; Self::SLOTS],
}

impl ValidatedStringsCache {
    const SLOTS: usize = 64;
    const SLOT_SHIFT: u32 = u32::BITS - Self::SLOTS.trailing_zeros();

    const fn new() -> Self {
        Self {
            slots: [0; Self::SLOTS],
        }
    }

    const fn slot_index(nameoff: u32) -> usize {
        (nameoff.wrapping_mul(crate::util::HASH_MULT) >> Self::SLOT_SHIFT) as usize
    }

    fn contains(&self, nameoff: u32) -> bool {
        nameoff
            .checked_add(1)
            .is_some_and(|tag| self.slots[Self::slot_index(nameoff)] == tag)
    }

    fn insert(&mut self, nameoff: u32) {
        if let Some(tag) = nameoff.checked_add(1) {
            self.slots[Self::slot_index(nameoff)] = tag;
        }
    }
}

/// Fixed-depth cache of ancestor `FDT_BEGIN_NODE` offsets recorded during a
/// single-pass `RawSubtreeCursor` walk, falling back to a rescan past
/// [`DEFAULT_MAX_DEPTH`].
struct AncestorStack {
    offsets: [u32; DEFAULT_MAX_DEPTH],
}

impl AncestorStack {
    const fn new() -> Self {
        Self {
            offsets: [0; DEFAULT_MAX_DEPTH],
        }
    }

    fn record(&mut self, depth: usize, offset: u32) {
        if let Some(slot) = self.offsets.get_mut(depth) {
            *slot = offset;
        }
    }

    fn collect_up_to(&mut self, fdt: Fdt<'_>, target_abs: u32) -> Option<usize> {
        let mut cursor = RawSubtreeCursor::new(fdt.root().offset);
        loop {
            let (event, depth) = cursor.next_event(fdt).expect("Fdt should be valid")?;
            if let RawSubtreeEvent::BeginNode(node) = event {
                let off = node.offset_u32();
                if off == target_abs {
                    return Some(depth);
                }
                if off > target_abs {
                    return None;
                }
                self.record(depth, off);
            }
        }
    }

    /// Returns the recorded ancestor offset at `depth`, rescanning from root
    /// when `depth >= DEFAULT_MAX_DEPTH` (`O(depth * N)` if called per ancestor
    /// on blobs validated with a raised `max_depth`).
    fn offset_at(&self, fdt: Fdt<'_>, target_abs: u32, depth: usize) -> u32 {
        self.offsets
            .get(depth)
            .copied()
            .unwrap_or_else(|| fdt.ancestor_at_depth(target_abs, depth))
    }

    fn node_with_parent<'a>(&self, fdt: Fdt<'a>, node_abs: u32, node_depth: usize) -> FdtNode<'a> {
        let Some(parent_depth) = node_depth.checked_sub(1) else {
            return fdt.root();
        };
        let parent_abs = self.offset_at(fdt, node_abs, parent_depth);
        let parent_address_space = FdtNode::new(fdt, parent_abs)
            .address_space_and_first_child()
            .0;
        FdtNode {
            fdt,
            offset: node_abs,
            parent_address_space,
        }
    }
}

/// Kind of phandle-defining property on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PhandleKind {
    /// Standard `phandle` property.
    Standard,
    /// Legacy `linux,phandle` property.
    Legacy,
}

/// Classifies a property as `phandle` or `linux,phandle` via raw `dt_strings`
/// bytes without UTF-8 validation.
pub(crate) fn phandle_kind(fdt: Fdt<'_>, prop: RawProperty) -> Option<PhandleKind> {
    match fdt
        .string_bytes(prop.nameoff() as usize)
        .expect("Fdt should be valid")
    {
        b"phandle" => Some(PhandleKind::Standard),
        b"linux,phandle" => Some(PhandleKind::Legacy),
        _ => None,
    }
}

/// Tracks a node's effective phandle while streaming its properties, enforcing
/// `phandle` over `linux,phandle` precedence and first-occurrence semantics.
///
/// Mirrors [`crate::standard::NodeStandard::phandle`]: if a `phandle` property
/// is present but malformed or reserved, `linux,phandle` is shadowed and
/// [`Self::finish`] returns `None`.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PhandleTracker {
    saw_standard: bool,
    standard: Option<u32>,
    saw_legacy: bool,
    legacy: Option<u32>,
}

impl PhandleTracker {
    pub(crate) fn observe(&mut self, fdt: Fdt<'_>, prop: RawProperty) {
        match phandle_kind(fdt, prop) {
            Some(PhandleKind::Standard) if !self.saw_standard => {
                self.saw_standard = true;
                self.standard = u32::from_property_value(prop.value(fdt))
                    .ok()
                    .filter(|&v| is_valid_phandle(v));
            }
            Some(PhandleKind::Legacy) if !self.saw_legacy => {
                self.saw_legacy = true;
                self.legacy = u32::from_property_value(prop.value(fdt))
                    .ok()
                    .filter(|&v| is_valid_phandle(v));
            }
            _ => {}
        }
    }

    pub(crate) const fn finish(self) -> Option<u32> {
        if self.saw_standard {
            self.standard
        } else {
            self.legacy
        }
    }
}

impl<'a> Tree<'a> for Fdt<'a> {
    type Node = FdtNode<'a>;

    fn root(self) -> FdtNode<'a> {
        let mut cursor = RawCursor::new(self.header().off_dt_struct());
        cursor
            .skip_nops_up_to(self, usize::MAX)
            .expect("Fdt should be valid");
        FdtNode::new(self, cursor.offset_u32())
    }

    fn find_node(self, path: &str) -> Option<FdtNode<'a>> {
        if !path.starts_with('/') {
            return None;
        }
        let mut current_offset = self.root().offset;
        let mut parent_offset = None;

        for component in path.split('/').filter(|s| !s.is_empty()) {
            parent_offset = Some(current_offset);
            let component_bytes = component.as_bytes();
            let mut children = CursorState::Start(current_offset);
            current_offset = loop {
                let child = children.next_child_node(self)?;
                if crate::util::node_name_bytes_matches(child.name_bytes(self), component_bytes) {
                    break child.offset_u32();
                }
            };
        }

        let parent_address_space = match parent_offset {
            Some(off) => FdtNode::new(self, off).address_space_and_first_child().0,
            None => AddressSpaceProperties::default(),
        };
        Some(FdtNode {
            fdt: self,
            offset: current_offset,
            parent_address_space,
        })
    }

    fn find_node_by_phandle_impl(self, phandle: u32) -> Option<FdtNode<'a>> {
        Self::find_node_by_phandle(self, phandle)
    }
}

impl<'a> Fdt<'a> {
    /// Creates a new `Fdt` from the given byte slice.
    ///
    /// # Errors
    ///
    /// Returns an [`FdtErrorKind::InvalidLength`] if `data` is too short to
    /// contain a valid FDT header or if the `totalsize` field in the header
    /// does not match the length of `data`.
    ///
    /// Returns an [`FdtErrorKind::InvalidMagic`] if the `magic` field in the
    /// header is not `0xd00dfeed`.
    ///
    /// Returns an [`FdtErrorKind::UnsupportedVersion`] if the `version` field
    /// in the header is not supported by this library.
    ///
    /// Returns an [`FdtErrorKind::InvalidHeader`] if the header fails to pass
    /// the header integrity checks.
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::Fdt;
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// ```
    pub fn new(data: &'a [u8]) -> Result<Self, FdtParseError> {
        Self::with_options(data, FdtOptions::new())
    }

    /// Creates a new `Fdt` from the given byte slice using the specified
    /// [`FdtOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`FdtErrorKind::InvalidLength`] if `data` is too short to
    /// contain a valid FDT header, if `data.len()` exceeds `options.max_size`,
    /// or if the `totalsize` field in the header does not match the length of
    /// `data`.
    ///
    /// Returns [`FdtErrorKind::InvalidNodeName`] or
    /// [`FdtErrorKind::InvalidPropertyName`] if a node or property name is
    /// invalid (including exceeding 31 characters when
    /// `options.strict_name_length` is `true`).
    ///
    /// Returns [`FdtErrorKind::MaxDepthExceeded`] if node nesting depth exceeds
    /// `options.max_depth`.
    ///
    /// This function can also return any of the other errors returned by
    /// [`Fdt::new`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::{Fdt, FdtOptions};
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let options = FdtOptions::new().strict_name_length(true);
    /// let fdt = Fdt::with_options(dtb, options).unwrap();
    /// ```
    #[expect(
        clippy::needless_pass_by_value,
        reason = "`options` is deliberately !Copy for public API future-proofing"
    )]
    pub fn with_options(data: &'a [u8], options: FdtOptions) -> Result<Self, FdtParseError> {
        let fdt = Self::new_unchecked(data);
        fdt.validate(&options)?;
        Ok(fdt)
    }

    /// Creates a new `Fdt` from the given byte slice without validation.
    ///
    /// The caller must ensure that `data` contains a valid Flattened Device
    /// Tree (FDT) blob. If the blob is invalid, methods on `Fdt` and
    /// related types may panic.
    #[must_use]
    pub fn new_unchecked(data: &'a [u8]) -> Self {
        Self { data }
    }

    /// Creates a new `Fdt` from the given pointer without validation.
    ///
    /// # Safety
    ///
    /// - `data` must be non-null and valid for reading at least
    ///   `size_of::<FdtHeader>()` (40) initialized bytes containing a valid FDT
    ///   header.
    /// - The header's `totalsize` must be at least 40 and at most `isize::MAX`,
    ///   and the memory region starting at `data` and spanning `totalsize`
    ///   bytes must lie within a single allocated object, be initialized, and
    ///   be valid for reads.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); the caller must ensure the memory remains valid and is not
    ///   mutated for the entire lifetime `'a`.
    #[expect(
        unsafe_code,
        reason = "Having a methods that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    #[must_use]
    pub unsafe fn from_raw_unchecked(data: *const u8) -> Self {
        // SAFETY: The caller guarantees that `data` is non-null and valid for
        // reading at least `size_of::<FdtHeader>()` initialized bytes;
        // `read_unaligned` handles arbitrary pointer alignment.
        let header = unsafe { ptr::read_unaligned(data.cast::<FdtHeader>()) };
        let size = header.totalsize();
        // SAFETY: The caller guarantees that `data` spans `totalsize` readable,
        // initialized bytes within one allocated object (with `totalsize <=
        // isize::MAX`) for the lifetime `'a`.
        let slice = unsafe { core::slice::from_raw_parts(data, size as usize) };
        Self::new_unchecked(slice)
    }

    /// Creates a new `Fdt` from the given pointer using the specified
    /// [`FdtOptions`], verifying that the header and `totalsize` fit within
    /// `options.max_size` bytes before reading the rest of the blob.
    ///
    /// # Safety
    ///
    /// - If `data` is non-null and `options.max_size >= size_of::<FdtHeader>()`
    ///   (40 bytes), `data` must be valid for reading at least 8 initialized
    ///   bytes (`magic` and `totalsize`).
    /// - If the header contains a valid FDT magic number and `40 <= totalsize
    ///   <= options.max_size` (and `totalsize <= isize::MAX`), the memory
    ///   region starting at `data` and spanning `totalsize` bytes must lie
    ///   within a single allocated object, be initialized, and be valid for
    ///   reads.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); the caller must ensure the memory remains valid and is not
    ///   mutated (neither through mutable references nor through raw pointers
    ///   or external writes) for the entire lifetime `'a`.
    ///
    /// # Errors
    ///
    /// Returns [`FdtErrorKind::NullPointer`] if `data` is null (when
    /// `options.max_size` is at least the header size).
    ///
    /// Returns [`FdtErrorKind::InvalidLength`] if `options.max_size` is smaller
    /// than an FDT header, or if the `totalsize` field in the header is smaller
    /// than an FDT header, exceeds `options.max_size`, or exceeds `isize::MAX`
    /// bytes.
    ///
    /// This function can also return any of the errors returned by
    /// [`Fdt::with_options`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::{Fdt, FdtOptions};
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let ptr = dtb.as_ptr();
    /// let options = FdtOptions::new().max_size(dtb.len());
    /// let fdt = unsafe { Fdt::from_raw_with_options(ptr, options).unwrap() };
    /// ```
    #[expect(
        unsafe_code,
        reason = "Having a method that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    pub unsafe fn from_raw_with_options(
        data: *const u8,
        options: FdtOptions,
    ) -> Result<Self, FdtParseError> {
        // SAFETY: The caller guarantees that when `data` is non-null and
        // `options.max_size >= size_of::<FdtHeader>()`, at least the 8-byte
        // `(magic, totalsize)` prefix at `data` is initialized and readable.
        let size = unsafe { Self::raw_totalsize(data, options.max_size)? };

        // SAFETY: `raw_totalsize` verified that `data` is non-null, the header
        // magic is valid, and `size` is at least `size_of::<FdtHeader>()` and
        // at most `options.max_size` (and `isize::MAX`). The caller guarantees
        // that `data` is valid for reading `totalsize` bytes when
        // `40 <= totalsize <= options.max_size`.
        let slice = unsafe { core::slice::from_raw_parts(data, size) };
        Self::with_options(slice, options)
    }

    /// Creates a new `Fdt` from the given pointer.
    ///
    /// # Safety
    ///
    /// - If `data` is non-null, `data` must be valid for reading at least 8
    ///   initialized bytes (`magic` and `totalsize`).
    /// - If the header contains a valid FDT magic number and `40 <= totalsize
    ///   <= isize::MAX`, the memory region starting at `data` and spanning
    ///   `totalsize` bytes must lie within a single allocated object, be
    ///   initialized, and be valid for reads.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); the caller must ensure the memory remains valid and is not
    ///   mutated (neither through mutable references nor through raw pointers
    ///   or external writes) for the entire lifetime `'a`.
    ///
    /// # Errors
    ///
    /// Returns [`FdtErrorKind::NullPointer`] if `data` is null.
    ///
    /// Returns [`FdtErrorKind::InvalidLength`] if the `totalsize` field in the
    /// header exceeds `isize::MAX` bytes.
    ///
    /// This function can also return any of the errors returned by
    /// [`Fdt::new`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::Fdt;
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let ptr = dtb.as_ptr();
    /// let fdt = unsafe { Fdt::from_raw(ptr).unwrap() };
    /// ```
    #[expect(
        unsafe_code,
        reason = "Having a methods that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    pub unsafe fn from_raw(data: *const u8) -> Result<Self, FdtParseError> {
        // SAFETY: The caller guarantees that `data` (if non-null) points to a
        // readable FDT header and spans `totalsize` bytes when the header is
        // valid.
        unsafe { Self::from_raw_with_options(data, FdtOptions::new()) }
    }

    /// Validates only the 40-byte FDT header at `data` and returns its
    /// `totalsize` in bytes without walking the rest of the blob.
    ///
    /// This is useful when a caller only needs the blob size (for example, to
    /// clean caches or size a buffer) before performing full validation.
    ///
    /// # Safety
    ///
    /// - If `data` is non-null and `max_size >= size_of::<FdtHeader>()` (40
    ///   bytes), `data` must be valid for reading at least 8 initialized bytes
    ///   (`magic` and `totalsize`).
    /// - If the header contains a valid FDT magic number and `40 <= totalsize
    ///   <= max_size` (and `totalsize <= isize::MAX`), `data` must be valid for
    ///   reading at least `size_of::<FdtHeader>()` (40) initialized bytes.
    ///
    /// # Errors
    ///
    /// Returns [`FdtErrorKind::NullPointer`] if `data` is null (when `max_size`
    /// is at least the header size).
    ///
    /// Returns [`FdtErrorKind::InvalidLength`], [`FdtErrorKind::InvalidMagic`],
    /// [`FdtErrorKind::UnsupportedVersion`], or [`FdtErrorKind::InvalidHeader`]
    /// if the header is invalid or `totalsize` exceeds `max_size`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::Fdt;
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let size = unsafe { Fdt::totalsize_from_raw(dtb.as_ptr(), dtb.len()).unwrap() };
    /// assert_eq!(size, dtb.len());
    /// ```
    #[expect(
        unsafe_code,
        reason = "Probing an FDT header from a raw pointer is needed in firmware before mapping \
        or cache-cleaning the full blob."
    )]
    pub unsafe fn totalsize_from_raw(
        data: *const u8,
        max_size: usize,
    ) -> Result<usize, FdtParseError> {
        // SAFETY: The caller guarantees that when `data` is non-null and
        // `max_size >= size_of::<FdtHeader>()`, at least 8 bytes at `data` are
        // initialized and readable.
        let size = unsafe { Self::raw_totalsize(data, max_size)? };
        // SAFETY: `raw_totalsize` verified valid magic and
        // `40 <= size <= max_size.min(isize::MAX)`. The caller guarantees at
        // least `size_of::<FdtHeader>()` bytes at `data` are initialized and
        // readable.
        let header = unsafe { ptr::read_unaligned(data.cast::<FdtHeader>()) };
        Self::validate_header_fields(&header, size, max_size)?;
        Ok(size)
    }

    #[expect(
        unsafe_code,
        reason = "Shared 8-byte raw FDT prefix probe for from_raw constructors."
    )]
    unsafe fn raw_totalsize(data: *const u8, max_size: usize) -> Result<usize, FdtParseError> {
        if max_size < size_of::<FdtHeader>() {
            return Err(FdtParseError::new(FdtErrorKind::InvalidLength, 0));
        }
        if data.is_null() {
            return Err(FdtParseError::new(FdtErrorKind::NullPointer, 0));
        }

        // SAFETY: `data` is non-null, `max_size >= size_of::<FdtHeader>()`, and
        // the caller guarantees that at least the 8-byte `(magic, totalsize)`
        // prefix at `data` is initialized and valid for reading.
        let [magic, totalsize] =
            unsafe { ptr::read_unaligned(data.cast::<[big_endian::U32; 2]>()) };

        if magic.get() != FDT_MAGIC {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidMagic,
                offset_of!(FdtHeader, magic),
            ));
        }

        let size = totalsize.get() as usize;
        // `core::slice::from_raw_parts` requires that the total slice size
        // does not exceed `isize::MAX` bytes.
        let max_valid_len = max_size.min(isize::MAX.cast_unsigned());
        if !(size_of::<FdtHeader>()..=max_valid_len).contains(&size) {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidLength,
                offset_of!(FdtHeader, totalsize),
            ));
        }

        Ok(size)
    }

    fn validate(self, options: &FdtOptions) -> Result<(), FdtParseError> {
        if self.data.len() < size_of::<FdtHeader>() {
            return Err(FdtParseError::new(FdtErrorKind::InvalidLength, 0));
        }

        let header = self.header();
        Self::validate_header_fields(header, self.data.len(), options.max_size)?;
        self.validate_mem_reservations()?;

        // Validate structure block
        let off_dt_struct = header.off_dt_struct();
        let struct_end = off_dt_struct as usize + header.size_dt_struct() as usize;
        let mut start_cursor = RawCursor::new(off_dt_struct);
        start_cursor.skip_nops_up_to(self, struct_end - off_dt_struct as usize)?;
        let offset = start_cursor.offset();
        // Check root node
        self.expect_token(offset, FdtToken::BeginNode)?;

        let end_offset = self.validate_structure(start_cursor.offset_u32(), options)?;
        let end_offset_u32 = u32::try_from(end_offset)
            .map_err(|_| FdtParseError::new(FdtErrorKind::InvalidOffset, end_offset))?;
        let mut end_cursor = RawCursor::new(end_offset_u32);
        end_cursor.skip_nops_up_to(self, struct_end.saturating_sub(end_offset))?;
        let end_offset = end_cursor.offset();

        // Check FDT_END
        self.expect_token(end_offset, FdtToken::End)?;

        // Validate that the entire structure block fits within what the header
        // declares in `size_dt_struct`.
        if end_offset + FDT_TAGSIZE > struct_end {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("struct block does not contain FDT_END"),
                offset_of!(FdtHeader, size_dt_struct),
            ));
        }

        Ok(())
    }

    fn validate_mem_reservations(self) -> Result<(), FdtParseError> {
        let mut iter = self.memory_reservations();
        loop {
            match iter.try_next() {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(()),
                Err(kind) => return Err(FdtParseError::new(kind, self.subslice_offset(iter.data))),
            }
        }
    }

    fn expect_token(self, offset: usize, expected: FdtToken) -> Result<(), FdtParseError> {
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

    fn validate_structure(
        self,
        start_offset: u32,
        options: &FdtOptions,
    ) -> Result<usize, FdtParseError> {
        let mut cursor = RawSubtreeCursor::new(start_offset);
        let mut validated_strings = ValidatedStringsCache::new();

        while let Some((event, depth)) = cursor.next_event(self)? {
            match event {
                RawSubtreeEvent::BeginNode(node) => {
                    if depth >= options.max_depth {
                        return Err(FdtParseError::new(
                            FdtErrorKind::MaxDepthExceeded,
                            node.offset(),
                        ));
                    }
                    let name = node.name_bytes(self);
                    let valid = if depth == 0 {
                        name.is_empty()
                    } else {
                        crate::validate::is_valid_node_name_bytes(name, options.strict_name_length)
                    };
                    if !valid {
                        let kind = if core::str::from_utf8(name).is_err() {
                            FdtErrorKind::InvalidString
                        } else {
                            FdtErrorKind::InvalidNodeName
                        };
                        return Err(FdtParseError::new(kind, node.name_offset()));
                    }
                }
                RawSubtreeEvent::Property(prop) => {
                    if !validated_strings.contains(prop.nameoff()) {
                        let raw = self.string_bytes(prop.nameoff() as usize)?;
                        if !crate::validate::is_valid_property_name_bytes(
                            raw,
                            options.strict_name_length,
                        ) {
                            if core::str::from_utf8(raw).is_err() {
                                return Err(FdtParseError::new(
                                    FdtErrorKind::InvalidString,
                                    self.header().off_dt_strings() as usize
                                        + prop.nameoff() as usize,
                                ));
                            }
                            return Err(FdtParseError::new(
                                FdtErrorKind::InvalidPropertyName,
                                prop.offset() + core::mem::offset_of!(FdtPropertyHeader, nameoff),
                            ));
                        }
                        validated_strings.insert(prop.nameoff());
                    }
                }
                RawSubtreeEvent::EndNode => {}
            }
        }

        Ok(cursor.offset())
    }

    fn validate_header_fields(
        header: &FdtHeader,
        data_len: usize,
        max_size: usize,
    ) -> Result<(), FdtParseError> {
        if header.magic() != FDT_MAGIC {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidMagic,
                offset_of!(FdtHeader, magic),
            ));
        }
        if !(header.last_comp_version()..=header.version()).contains(&FDT_VERSION) {
            return Err(FdtParseError::new(
                FdtErrorKind::UnsupportedVersion(header.version()),
                offset_of!(FdtHeader, version),
            ));
        }

        let totalsize = header.totalsize() as usize;
        if totalsize != data_len || totalsize > max_size {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidLength,
                offset_of!(FdtHeader, totalsize),
            ));
        }

        let off_mem_rsvmap = header.off_mem_rsvmap() as usize;
        let off_dt_struct = header.off_dt_struct() as usize;
        let off_dt_strings = header.off_dt_strings() as usize;

        if off_mem_rsvmap < size_of::<FdtHeader>() {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("memrsvmap not after header"),
                offset_of!(FdtHeader, off_mem_rsvmap),
            ));
        }

        if off_mem_rsvmap > off_dt_struct {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("dt_struct not after memrsvmap"),
                offset_of!(FdtHeader, off_mem_rsvmap),
            ));
        }

        if !off_mem_rsvmap.is_multiple_of(size_of::<u64>()) {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("memrsvmap is not 8-byte aligned"),
                offset_of!(FdtHeader, off_mem_rsvmap),
            ));
        }

        if off_dt_struct > data_len {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("struct offset out of bounds"),
                offset_of!(FdtHeader, off_dt_struct),
            ));
        }

        if !off_dt_struct.is_multiple_of(FDT_TAGSIZE) {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("struct offset is not 4-byte aligned"),
                offset_of!(FdtHeader, off_dt_struct),
            ));
        }

        if off_dt_strings > data_len {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("strings offset out of bounds"),
                offset_of!(FdtHeader, off_dt_strings),
            ));
        }

        let size_dt_struct = header.size_dt_struct() as usize;
        let size_dt_strings = header.size_dt_strings() as usize;
        if size_dt_struct > data_len - off_dt_struct {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("struct block overflows"),
                offset_of!(FdtHeader, size_dt_struct),
            ));
        }
        if size_dt_strings > data_len - off_dt_strings {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("strings block overflows"),
                offset_of!(FdtHeader, size_dt_strings),
            ));
        }
        if off_dt_struct + size_dt_struct > off_dt_strings {
            return Err(FdtParseError::new(
                FdtErrorKind::InvalidHeader("strings block not after struct block"),
                offset_of!(FdtHeader, off_dt_strings),
            ));
        }

        Ok(())
    }

    /// Returns the header of the device tree.
    pub(crate) fn header(self) -> &'a FdtHeader {
        let (header, _remaining_bytes) = FdtHeader::ref_from_prefix(self.data)
            .expect("new() checks if the slice is at least as big as the header");
        header
    }

    /// Returns the underlying data slice of the FDT.
    #[must_use]
    pub fn data(self) -> &'a [u8] {
        self.data
    }

    /// Returns the version of the FDT.
    #[must_use]
    pub fn version(self) -> u32 {
        self.header().version()
    }

    /// Returns the last compatible version of the FDT.
    #[must_use]
    pub fn last_comp_version(self) -> u32 {
        self.header().last_comp_version()
    }

    /// Returns the physical ID of the boot CPU.
    #[must_use]
    pub fn boot_cpuid_phys(self) -> u32 {
        self.header().boot_cpuid_phys()
    }

    /// Returns an iterator over the memory reservation block.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    #[must_use]
    pub fn memory_reservations(self) -> MemoryReservationIter<'a> {
        let header = self.header();
        let start = header.off_mem_rsvmap() as usize;
        let end = header.off_dt_struct() as usize;
        MemoryReservationIter {
            data: &self.data[start..end],
        }
    }

    /// Returns the node at the given byte offset relative to the start of the
    /// `dt_struct` block, or `None` if `offset` does not point to a node's
    /// `FDT_BEGIN_NODE` tag.
    ///
    /// This offset representation matches `libfdt` node offsets (where the root
    /// node `/` is at offset `0` when not preceded by `FDT_NOP` tags).
    ///
    /// # Performance
    ///
    /// This method traverses the device tree in linear time to resolve the
    /// parent node's address space and to verify that `offset` points to the
    /// beginning of an FDT node (rather than a property value or other data).
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_traversal.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// assert_eq!(fdt.node_at_offset(0).unwrap().name(), "");
    ///
    /// let node = fdt.find_node("/a/b/c").unwrap();
    /// let by_offset = fdt.node_at_offset(node.offset()).unwrap();
    /// assert_eq!(by_offset.name(), "c");
    /// ```
    #[must_use]
    pub fn node_at_offset(self, offset: usize) -> Option<FdtNode<'a>> {
        let header = self.header();
        let struct_size = header.size_dt_struct() as usize;
        if offset >= struct_size || !offset.is_multiple_of(FDT_TAGSIZE) {
            return None;
        }

        let target_abs = header
            .off_dt_struct()
            .checked_add(u32::try_from(offset).ok()?)?;
        let root_abs = self.root().offset;
        if target_abs < root_abs {
            return None;
        }

        let mut ancestors = AncestorStack::new();
        let target_depth = ancestors.collect_up_to(self, target_abs)?;

        Some(ancestors.node_with_parent(self, target_abs, target_depth))
    }

    /// Finds the first node in the tree with the given `phandle` (or legacy
    /// `linux,phandle`) value.
    ///
    /// Reserved phandle values `0` and `u32::MAX` always return `None`.
    ///
    /// # Performance
    ///
    /// Walks the structure block iteratively in a single linear pass using
    /// constant stack space.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    #[must_use]
    pub fn find_node_by_phandle(self, phandle: u32) -> Option<FdtNode<'a>> {
        if !is_valid_phandle(phandle) {
            return None;
        }

        let mut ancestors = AncestorStack::new();
        let mut cursor = RawSubtreeCursor::new(self.root().offset);
        let mut in_props = false;
        let mut current_abs = 0u32;
        let mut current_depth = 0usize;
        let mut tracker = PhandleTracker::default();

        while let Some((event, depth)) = cursor.next_event(self).expect("Fdt should be valid") {
            match event {
                RawSubtreeEvent::BeginNode(node) => {
                    if in_props && tracker.finish() == Some(phandle) {
                        return Some(ancestors.node_with_parent(self, current_abs, current_depth));
                    }
                    in_props = true;
                    current_abs = node.offset_u32();
                    current_depth = depth;
                    tracker = PhandleTracker::default();
                    ancestors.record(depth, current_abs);
                }
                RawSubtreeEvent::Property(prop) => tracker.observe(self, prop),
                RawSubtreeEvent::EndNode => {
                    if in_props {
                        in_props = false;
                        if tracker.finish() == Some(phandle) {
                            return Some(ancestors.node_with_parent(
                                self,
                                current_abs,
                                current_depth,
                            ));
                        }
                    }
                }
            }
        }

        None
    }

    pub(super) fn translate_node_address(
        self,
        node_offset: u32,
        bus_addr: u64,
        kind: crate::standard::AddressRangeKind,
    ) -> Result<Option<u64>, StandardError> {
        let mut ancestors = AncestorStack::new();
        let Some(target_depth) = ancestors.collect_up_to(self, node_offset) else {
            return Ok(None);
        };

        let buses = (1..target_depth).rev().map(|depth| {
            let bus_abs = ancestors.offset_at(self, node_offset, depth);
            ancestors.node_with_parent(self, bus_abs, depth)
        });
        crate::standard::translate_bus_chain(buses, bus_addr, kind)
    }

    pub(crate) fn parent_offset(self, target_abs: u32) -> Option<u32> {
        let mut ancestors = AncestorStack::new();
        let target_depth = ancestors.collect_up_to(self, target_abs)?;
        let parent_depth = target_depth.checked_sub(1)?;
        Some(ancestors.offset_at(self, target_abs, parent_depth))
    }

    fn ancestor_at_depth(self, target_abs: u32, parent_depth: usize) -> u32 {
        let root_abs = self.root().offset;
        let mut last_parent = root_abs;
        let mut cursor = RawSubtreeCursor::new(root_abs);
        while let Some((event, depth)) = cursor.next_event(self).expect("Fdt should be valid") {
            if let RawSubtreeEvent::BeginNode(node) = event {
                let off = node.offset_u32();
                if off >= target_abs {
                    break;
                }
                if depth == parent_depth {
                    last_parent = off;
                }
            }
        }
        last_parent
    }

    /// Returns an iterator over the events in the structure block of the
    /// device tree: the start of a node, a property, and the end of a node.
    ///
    /// This is the same as `self.root().events()`; see [`FdtNode::events`]
    /// for details. The first event is the start of the root node, and the
    /// last one is its end.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Property;
    /// use dtoolkit::fdt::{Fdt, FdtEvent};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_traversal.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    ///
    /// let mut nodes = Vec::new();
    /// let mut properties = Vec::new();
    /// for event in fdt.events() {
    ///     match event {
    ///         FdtEvent::BeginNode { name, depth, .. } => nodes.push((depth, name)),
    ///         FdtEvent::Property(property) => properties.push(property.name()),
    ///         FdtEvent::EndNode { .. } => {}
    ///     }
    /// }
    ///
    /// assert_eq!(nodes, [(0, ""), (1, "a"), (2, "b"), (3, "c"), (1, "d")]);
    /// assert_eq!(properties, ["prop"]);
    /// ```
    #[must_use]
    pub fn events(self) -> FdtEventIter<'a> {
        self.root().events()
    }

    pub(crate) fn read_token(self, offset: usize) -> Result<FdtToken, FdtParseError> {
        let val = big_endian::U32::ref_from_prefix(self.data_at_offset(offset)?)
            .map(|(val, _)| val.get())
            .map_err(|_e| FdtParseError::new(FdtErrorKind::InvalidLength, offset))?;
        FdtToken::try_from(val).map_err(|t| FdtParseError::new(FdtErrorKind::BadToken(t), offset))
    }

    /// Returns the raw `dt_strings` block byte slice.
    pub(crate) fn strings_block(self) -> &'a [u8] {
        let header = self.header();
        let start = header.off_dt_strings() as usize;
        let end = start + header.size_dt_strings() as usize;
        &self.data[start..end]
    }

    /// Returns the raw node name bytes (without trailing NUL) for the
    /// `FDT_BEGIN_NODE` at `struct_off`.
    pub(crate) fn node_name_bytes_at(self, struct_off: u32) -> &'a [u8] {
        let mut cursor = RawCursor::new(struct_off);
        cursor
            .enter_node(self)
            .expect("Fdt should be valid")
            .name_bytes(self)
    }

    /// Returns the blob-relative byte offset of the terminating `(0, 0)` memory
    /// reservation entry, or `None` if no terminator precedes `dt_struct`.
    pub(crate) fn memreserve_terminator_offset(self) -> Option<usize> {
        let header = self.header();
        let mut offset = header.off_mem_rsvmap() as usize;
        let end = header.off_dt_struct() as usize;
        while offset + size_of::<RawMemoryReservation>() <= end {
            let (raw, _) = RawMemoryReservation::read_from_prefix(&self.data[offset..]).ok()?;
            if raw == RawMemoryReservation::TERMINATOR {
                return Some(offset);
            }
            offset += size_of::<RawMemoryReservation>();
        }
        None
    }

    /// Returns raw NUL-terminated bytes (without the NUL) from `dt_strings`.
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

        let str_start = str_block_start + string_block_offset;
        let str_block_end = str_block_start + str_block_size;
        let slice = self
            .data
            .get(str_start..str_block_end)
            .ok_or(FdtParseError::new(FdtErrorKind::InvalidOffset, str_start))?;
        let nul_pos = slice
            .iter()
            .position(|&b| b == 0)
            .ok_or(FdtParseError::new(FdtErrorKind::InvalidString, str_start))?;
        Ok(&slice[..nul_pos])
    }

    /// Returns a string from the string block.
    pub(crate) fn string(self, string_block_offset: usize) -> Result<&'a str, FdtParseError> {
        let raw = self.string_bytes(string_block_offset)?;
        core::str::from_utf8(raw).map_err(|_| {
            FdtParseError::new(
                FdtErrorKind::InvalidString,
                self.header().off_dt_strings() as usize + string_block_offset,
            )
        })
    }

    pub(crate) fn find_string_end(self, start: usize) -> Result<usize, FdtParseError> {
        let mut offset = start;
        loop {
            match self.data.get(offset) {
                Some(0) => return Ok(offset + 1),
                Some(_) => {}
                None => return Err(FdtParseError::new(FdtErrorKind::InvalidString, start)),
            }
            offset += 1;
        }
    }

    pub(crate) fn data_at_offset(&self, offset: usize) -> Result<&[u8], FdtParseError> {
        self.data
            .get(offset..)
            .ok_or_else(|| FdtParseError::new(FdtErrorKind::InvalidOffset, offset))
    }

    pub(crate) const fn align_tag_offset(offset: usize) -> usize {
        debug_assert!(offset <= isize::MAX.cast_unsigned());
        offset.next_multiple_of(FDT_TAGSIZE)
    }

    pub(crate) const fn align_tag_u64(len: u64) -> Option<u64> {
        len.checked_next_multiple_of(FDT_TAGSIZE as u64)
    }

    /// Returns the byte offset of `subslice` within `self.data`.
    ///
    /// `subslice` must be a subslice of `self.data`.
    fn subslice_offset(self, subslice: &[u8]) -> usize {
        let base = self.data.as_ptr_range();
        let sub = subslice.as_ptr_range();
        debug_assert!(sub.start.addr() >= base.start.addr() && sub.end.addr() <= base.end.addr());
        sub.start.addr() - base.start.addr()
    }
}

/// An iterator over the memory reservations of a device tree.
///
/// Returned by [`Fdt::memory_reservations`].
#[derive(Debug, Clone)]
pub struct MemoryReservationIter<'a> {
    data: &'a [u8],
}

impl MemoryReservationIter<'_> {
    fn try_next(&mut self) -> Result<Option<MemoryReservation>, FdtErrorKind> {
        let (reservation, rest) = RawMemoryReservation::read_from_prefix(self.data)
            .map_err(|_| FdtErrorKind::MemReserveNotTerminated)?;
        if reservation == RawMemoryReservation::TERMINATOR {
            return Ok(None);
        }
        self.data = rest;
        Ok(Some(MemoryReservation::from_raw(reservation)))
    }
}

impl Iterator for MemoryReservationIter<'_> {
    type Item = MemoryReservation;

    fn next(&mut self) -> Option<Self::Item> {
        self.try_next().expect("Fdt should be valid")
    }
}

impl FusedIterator for MemoryReservationIter<'_> {}

/// Formats the device tree as DTS source.
///
/// The exact output may change between minor versions of this library, but it
/// should always be valid DTS.
impl Display for Fdt<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        writeln!(f, "/dts-v1/;")?;
        for reservation in self.memory_reservations() {
            writeln!(
                f,
                "/memreserve/ {:#x} {:#x};",
                reservation.address(),
                reservation.size()
            )?;
        }
        writeln!(f)?;
        let root = self.root();
        root.fmt_recursive(f, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Node;
    use crate::error::FdtErrorKind;

    const FDT_HEADER_OK: &[u8] = &[
        0xd0, 0x0d, 0xfe, 0xed, // magic
        0x00, 0x00, 0x00, 0x48, // totalsize = 72
        0x00, 0x00, 0x00, 0x38, // off_dt_struct = 56
        0x00, 0x00, 0x00, 0x48, // off_dt_strings = 72
        0x00, 0x00, 0x00, 0x28, // off_mem_rsvmap = 40
        0x00, 0x00, 0x00, 0x11, // version = 17
        0x00, 0x00, 0x00, 0x10, // last_comp_version = 16
        0x00, 0x00, 0x00, 0x00, // boot_cpuid_phys = 0
        0x00, 0x00, 0x00, 0x00, // size_dt_strings = 0
        0x00, 0x00, 0x00, 0x10, // size_dt_struct = 16
        0x00, 0x00, 0x00, 0x00, // memory reservation
        0x00, 0x00, 0x00, 0x00, // ...
        0x00, 0x00, 0x00, 0x00, // ...
        0x00, 0x00, 0x00, 0x00, // ...
        0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
        0x00, 0x00, 0x00, 0x00, // ""
        0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
        0x00, 0x00, 0x00, 0x09, // FDT_END
    ];

    #[test]
    fn header_is_parsed_correctly() {
        let fdt = Fdt::new(FDT_HEADER_OK).unwrap();
        let header = fdt.header();

        assert_eq!(header.totalsize(), 72);
        assert_eq!(header.off_dt_struct(), 56);
        assert_eq!(header.off_dt_strings(), 72);
        assert_eq!(header.off_mem_rsvmap(), 40);
        assert_eq!(header.version(), 17);
        assert_eq!(header.last_comp_version(), 16);
        assert_eq!(header.boot_cpuid_phys(), 0);
        assert_eq!(header.size_dt_strings(), 0);
        assert_eq!(header.size_dt_struct(), 16);
    }

    #[test]
    fn invalid_magic() {
        let mut header = FDT_HEADER_OK.to_vec();
        header[0] = 0x00;
        let result = Fdt::new(&header);
        assert!(matches!(result, Err(e) if matches!(e.kind, FdtErrorKind::InvalidMagic)));
    }

    #[test]
    fn invalid_length() {
        let header = &FDT_HEADER_OK[..10];
        let result = Fdt::new(header);
        assert!(matches!(result, Err(e) if matches!(e.kind, FdtErrorKind::InvalidLength)));
    }

    #[test]
    fn unsupported_version() {
        let mut header = FDT_HEADER_OK.to_vec();
        header[23] = 0x10;
        let result = Fdt::new(&header);
        assert!(matches!(result, Err(e) if matches!(e.kind, FdtErrorKind::UnsupportedVersion(16))));
    }

    #[test]
    fn next_property_offset_out_of_bounds() {
        #[rustfmt::skip]
        let data: [u8; 79] = [
            // Header (0..40)
            0xd0, 0x0d, 0xfe, 0xed, // magic
            0x00, 0x00, 0x00, 79,   // totalsize = 79
            0x00, 0x00, 0x00, 0x38, // off_dt_struct = 56
            0x00, 0x00, 0x00, 77,   // off_dt_strings = 77
            0x00, 0x00, 0x00, 0x28, // off_mem_rsvmap = 40
            0x00, 0x00, 0x00, 0x11, // version = 17
            0x00, 0x00, 0x00, 0x10, // last_comp_version = 16
            0x00, 0x00, 0x00, 0x00, // boot_cpuid_phys = 0
            0x00, 0x00, 0x00, 0x02, // size_dt_strings = 2
            0x00, 0x00, 0x00, 21,   // size_dt_struct = 21
            // Memreserve (40..56)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR)
            // Structure block (56..77)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x03, // FDT_PROP
            0x00, 0x00, 0x00, 0x01, // len = 1
            0x00, 0x00, 0x00, 0x00, // nameoff = 0
            0x42, // data = 0x42
            // Strings block (77..79)
            b'a', 0x00,
            // advancing the offset by FDT_TAGSIZE makes offset point after this part,
            // raising an error
        ];

        let result = Fdt::new(&data);
        let err = result.unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::InvalidOffset, 80));
    }

    #[test]
    fn property_len_u32_wrap_rejected() {
        #[rustfmt::skip]
        let data: [u8; 84] = [
            // Header (0..40)
            0xd0, 0x0d, 0xfe, 0xed, // magic
            0x00, 0x00, 0x00, 84,   // totalsize = 84
            0x00, 0x00, 0x00, 56,   // off_dt_struct = 56
            0x00, 0x00, 0x00, 80,   // off_dt_strings = 80
            0x00, 0x00, 0x00, 40,   // off_mem_rsvmap = 40
            0x00, 0x00, 0x00, 17,   // version = 17
            0x00, 0x00, 0x00, 16,   // last_comp_version = 16
            0x00, 0x00, 0x00, 0,    // boot_cpuid_phys = 0
            0x00, 0x00, 0x00, 4,    // size_dt_strings = 4
            0x00, 0x00, 0x00, 24,   // size_dt_struct = 24
            // Memreserve (40..56)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            // Structure block (56..80)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE (56..60)
            0x00, 0x00, 0x00, 0x00, // "" (60..64)
            0x00, 0x00, 0x00, 0x03, // FDT_PROP (64..68)
            0xff, 0xff, 0xff, 0xfc, // len = 0xffff_fffc (68..72)
            0x00, 0x00, 0x00, 0x02, // nameoff = 2 == FDT_END_NODE (72..76)
            0x00, 0x00, 0x00, 0x09, // FDT_END (76..80)
            // Strings block (80..84)
            b'x', 0x00, b'a', 0x00,
        ];

        let prop_tag_offset =
            size_of::<FdtHeader>() + size_of::<RawMemoryReservation>() + 2 * FDT_TAGSIZE;
        assert_eq!(
            Fdt::new(&data).unwrap_err(),
            FdtParseError::new(
                FdtErrorKind::InvalidLength,
                prop_tag_offset + size_of::<FdtPropertyHeader>(),
            )
        );
    }

    #[test]
    fn property_nameoff_u32_wrap_rejected() {
        #[rustfmt::skip]
        let data: [u8; 88] = [
            // Header (0..40)
            0xd0, 0x0d, 0xfe, 0xed, // magic
            0x00, 0x00, 0x00, 88,   // totalsize = 88
            0x00, 0x00, 0x00, 56,   // off_dt_struct = 56
            0x00, 0x00, 0x00, 84,   // off_dt_strings = 84
            0x00, 0x00, 0x00, 40,   // off_mem_rsvmap = 40
            0x00, 0x00, 0x00, 17,   // version = 17
            0x00, 0x00, 0x00, 16,   // last_comp_version = 16
            0x00, 0x00, 0x00, 0,    // boot_cpuid_phys = 0
            0x00, 0x00, 0x00, 4,    // size_dt_strings = 4
            0x00, 0x00, 0x00, 28,   // size_dt_struct = 28
            // Memreserve (40..56)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            // Structure block (56..84)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE (56..60)
            0x00, b'a', 0x00, 0x00, // "" + "a\0" in padding at offset 61 (60..64)
            0x00, 0x00, 0x00, 0x03, // FDT_PROP (64..68)
            0x00, 0x00, 0x00, 0x00, // len = 0 (68..72)
            0xff, 0xff, 0xff, 0xe9, // nameoff = 0xffff_ffe9 (84 + nameoff wraps to 61 on 32-bit)
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE (76..80)
            0x00, 0x00, 0x00, 0x09, // FDT_END (80..84)
            // Strings block (84..88)
            b'b', 0x00, 0x00, 0x00,
        ];

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(err.kind, FdtErrorKind::InvalidLength);
    }

    #[test]
    #[expect(unsafe_code, reason = "Testing unsafe from_raw_with_options")]
    fn from_raw_with_options_validates_before_slicing() {
        // SAFETY: `max_size` is smaller than `FdtHeader`, so
        // `from_raw_with_options` returns an error without dereferencing
        // `data`.
        let err = unsafe {
            Fdt::from_raw_with_options(
                ptr::null(),
                FdtOptions::new().max_size(size_of::<FdtHeader>() - 1),
            )
        }
        .unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::InvalidLength, 0));

        // Corrupt magic with huge totalsize in an 8-byte buffer is rejected
        // before reading 40 bytes or slicing totalsize.
        let mut bad_magic = [0u8; 8];
        bad_magic[0..FDT_TAGSIZE].copy_from_slice(&0xdead_beefu32.to_be_bytes());
        bad_magic[FDT_TAGSIZE..2 * FDT_TAGSIZE].copy_from_slice(&u32::MAX.to_be_bytes());
        // SAFETY: `bad_magic` has 8 readable bytes, and the invalid magic is
        // rejected before reading past byte 8.
        let err = unsafe { Fdt::from_raw_with_options(bad_magic.as_ptr(), FdtOptions::default()) }
            .unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::InvalidMagic, offset_of!(FdtHeader, magic))
        );
        // SAFETY: `bad_magic` has 8 readable bytes, and the invalid magic is
        // rejected before reading past byte 8.
        let err = unsafe { Fdt::from_raw(bad_magic.as_ptr()) }.unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::InvalidMagic, offset_of!(FdtHeader, magic))
        );

        // totalsize smaller than header or exceeding max_size in an 8-byte
        // buffer is rejected before reading 40 bytes or slicing.
        for bad_size in [
            0u32,
            u32::try_from(size_of::<FdtHeader>() - 1).unwrap(),
            u32::try_from(FDT_HEADER_OK.len()).unwrap() + 1,
            u32::MAX,
        ] {
            let mut hdr = [0u8; 8];
            hdr[0..FDT_TAGSIZE].copy_from_slice(&FDT_MAGIC.to_be_bytes());
            hdr[FDT_TAGSIZE..2 * FDT_TAGSIZE].copy_from_slice(&bad_size.to_be_bytes());
            // SAFETY: `hdr` has 8 readable bytes and `bad_size` is outside
            // `size_of::<FdtHeader>()..=FDT_HEADER_OK.len()`.
            let err = unsafe {
                Fdt::from_raw_with_options(
                    hdr.as_ptr(),
                    FdtOptions::new().max_size(FDT_HEADER_OK.len()),
                )
            }
            .unwrap_err();
            assert_eq!(
                err,
                FdtParseError::new(
                    FdtErrorKind::InvalidLength,
                    offset_of!(FdtHeader, totalsize)
                )
            );
        }

        // SAFETY: `FDT_HEADER_OK` is a valid FDT of length
        // `FDT_HEADER_OK.len()`.
        let fdt = unsafe {
            Fdt::from_raw_with_options(
                FDT_HEADER_OK.as_ptr(),
                FdtOptions::new().max_size(FDT_HEADER_OK.len()),
            )
        }
        .unwrap();
        assert_eq!(fdt.data().len(), FDT_HEADER_OK.len());
        // SAFETY: `FDT_HEADER_OK` is a valid FDT of `totalsize ==
        // FDT_HEADER_OK.len() <= max_size`.
        let fdt = unsafe {
            Fdt::from_raw_with_options(
                FDT_HEADER_OK.as_ptr(),
                FdtOptions::new().max_size(FDT_HEADER_OK.len() + 64),
            )
        }
        .unwrap();
        assert_eq!(fdt.data().len(), FDT_HEADER_OK.len());
    }

    #[test]
    #[expect(unsafe_code, reason = "Testing null pointer handling in from_raw")]
    fn from_raw_rejects_null_pointer() {
        // SAFETY: null pointers are rejected before any dereference.
        let err = unsafe { Fdt::from_raw(ptr::null()) }.unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::NullPointer, 0));

        // SAFETY: null pointers are rejected before any dereference.
        let err =
            unsafe { Fdt::from_raw_with_options(ptr::null(), FdtOptions::new()) }.unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::NullPointer, 0));

        // SAFETY: null pointers are rejected before any dereference.
        let err = unsafe { Fdt::totalsize_from_raw(ptr::null(), usize::MAX) }.unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::NullPointer, 0));
    }

    #[test]
    #[expect(unsafe_code, reason = "Testing unsafe totalsize_from_raw")]
    fn totalsize_from_raw_rejects_max_size_below_header() {
        // SAFETY: `max_size < size_of::<FdtHeader>()`, so `data` is not read.
        let err = unsafe { Fdt::totalsize_from_raw(ptr::null(), size_of::<FdtHeader>() - 1) }
            .unwrap_err();
        assert_eq!(err, FdtParseError::new(FdtErrorKind::InvalidLength, 0));
    }

    #[test]
    #[expect(unsafe_code, reason = "Testing unsafe totalsize_from_raw")]
    fn totalsize_from_raw_reads_only_header_bytes() {
        let header_only = &FDT_HEADER_OK[..size_of::<FdtHeader>()];
        // SAFETY: `header_only` contains 40 initialized header bytes.
        let size = unsafe { Fdt::totalsize_from_raw(header_only.as_ptr(), usize::MAX) }.unwrap();
        assert_eq!(size, FDT_HEADER_OK.len());
    }

    #[test]
    #[expect(unsafe_code, reason = "Testing unsafe totalsize_from_raw")]
    fn totalsize_from_raw_rejects_unsupported_version() {
        let mut bad_version = [0u8; size_of::<FdtHeader>()];
        bad_version.copy_from_slice(&FDT_HEADER_OK[..size_of::<FdtHeader>()]);
        bad_version
            [offset_of!(FdtHeader, version)..offset_of!(FdtHeader, version) + size_of::<u32>()]
            .copy_from_slice(&16u32.to_be_bytes());
        // SAFETY: `bad_version` contains 40 initialized header bytes.
        let err = unsafe { Fdt::totalsize_from_raw(bad_version.as_ptr(), usize::MAX) }.unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(
                FdtErrorKind::UnsupportedVersion(16),
                offset_of!(FdtHeader, version),
            )
        );
    }

    /// Builds an FDT blob for the memory reservation tests below.
    ///
    /// The header is placed at 0..40 with `off_mem_rsvmap = 40`, version 17
    /// and last compatible version 16. `body` is everything from offset 40 to
    /// the end of the blob. The structure block runs from `off_dt_struct` to
    /// the end of the blob, and the strings block is empty and starts right
    /// after it, so every header field is consistent with the data length.
    fn memreserve_test_blob(off_dt_struct: u32, body: &[u8]) -> Vec<u8> {
        let totalsize = u32::try_from(size_of::<FdtHeader>() + body.len()).unwrap();
        let size_dt_struct = totalsize - off_dt_struct;
        let off_dt_strings = totalsize;
        let mut data = Vec::new();
        for value in [
            FDT_MAGIC,
            totalsize,
            off_dt_struct,
            off_dt_strings,
            40, // off_mem_rsvmap
            17, // version
            16, // last_comp_version
            0,  // boot_cpuid_phys
            0,  // size_dt_strings
            size_dt_struct,
        ] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        assert_eq!(data.len(), size_of::<FdtHeader>());
        data.extend_from_slice(body);
        data
    }

    #[test]
    fn memreserve_terminator_spills_8_bytes_into_struct() {
        #[rustfmt::skip]
        let body: [u8; 32] = [
            // Memreserve (40..56), structure block starts at 48
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR), overlaps struct
            // Rest of the structure block (56..72)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(48, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 40)
        );
    }

    #[test]
    fn memreserve_terminator_spills_4_bytes_into_struct() {
        #[rustfmt::skip]
        let body: [u8; 32] = [
            // Memreserve (40..56), structure block starts at 52
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR), high half
            0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR), low half, overlaps struct
            // Rest of the structure block (56..72)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(52, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 40)
        );
    }

    #[test]
    fn memreserve_terminator_spills_12_bytes_into_struct() {
        #[rustfmt::skip]
        let body: [u8; 32] = [
            // Memreserve (40..56), structure block starts at 44
            0x00, 0x00, 0x00, 0x00, // address = 0 (TERMINATOR), high half
            0x00, 0x00, 0x00, 0x00, // address = 0 (TERMINATOR), low half, overlaps struct
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR), overlaps struct
            // Rest of the structure block (56..72)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(44, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 40)
        );
    }

    #[test]
    fn memreserve_terminator_after_entry_spills_into_struct() {
        #[rustfmt::skip]
        let body: [u8; 48] = [
            // Memreserve entry (40..56)
            0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, // address = 0x8000_0000
            0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, // size = 0x10_0000
            // Memreserve terminator (56..72), structure block starts at 64
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR), overlaps struct
            // Rest of the structure block (72..88)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(64, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 56)
        );
    }

    #[test]
    fn memreserve_non_terminator_entry_spills_into_struct() {
        #[rustfmt::skip]
        let body: [u8; 24] = [
            // Memreserve entry (40..56), structure block starts at 48
            0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, // address = 0x8000_0000
            0x00, 0x00, 0x00, 0x01, // size high half, also FDT_BEGIN_NODE at 48
            0x00, 0x00, 0x00, 0x00, // size low half, also "" at 52
            // Rest of the structure block (56..64)
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(48, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 40)
        );
    }

    #[test]
    fn memreserve_block_empty() {
        #[rustfmt::skip]
        let body: [u8; 16] = [
            // No memreserve block, structure block starts at 40 (40..56)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(40, &body);

        let err = Fdt::new(&data).unwrap_err();
        assert_eq!(
            err,
            FdtParseError::new(FdtErrorKind::MemReserveNotTerminated, 40)
        );
    }

    #[test]
    fn memreserve_entry_and_terminator_fit_exactly() {
        #[rustfmt::skip]
        let body: [u8; 48] = [
            // Memreserve entry (40..56)
            0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, // address = 0x8000_0000
            0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, // size = 0x10_0000
            // Memreserve terminator (56..72)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR)
            // Structure block (72..88)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(72, &body);

        let fdt = Fdt::new(&data).unwrap();
        let mut reservations = fdt.memory_reservations();
        let reservation = reservations.next().unwrap();
        assert_eq!(reservation.address(), 0x8000_0000);
        assert_eq!(reservation.size(), 0x10_0000);
        assert!(reservations.next().is_none());
    }

    #[test]
    fn memreserve_padding_before_struct() {
        #[rustfmt::skip]
        let body: [u8; 40] = [
            // Memreserve terminator (40..56)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // address = 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // size = 0 (TERMINATOR)
            // Padding (56..64)
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            // Structure block (64..80)
            0x00, 0x00, 0x00, 0x01, // FDT_BEGIN_NODE
            0x00, 0x00, 0x00, 0x00, // ""
            0x00, 0x00, 0x00, 0x02, // FDT_END_NODE
            0x00, 0x00, 0x00, 0x09, // FDT_END
        ];
        let data = memreserve_test_blob(64, &body);

        let fdt = Fdt::new(&data).unwrap();
        assert_eq!(fdt.memory_reservations().count(), 0);
    }

    #[test]
    fn leading_and_trailing_nops_allowed() {
        let struct_start = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>();
        let mut data = FDT_HEADER_OK[..struct_start].to_vec();
        data.extend_from_slice(&FDT_NOP.to_be_bytes());
        // BEGIN_NODE, "", END_NODE from FDT_HEADER_OK
        data.extend_from_slice(&FDT_HEADER_OK[struct_start..struct_start + 3 * FDT_TAGSIZE]);
        data.extend_from_slice(&FDT_NOP.to_be_bytes());
        data.extend_from_slice(&FDT_END.to_be_bytes());

        let new_struct_size = u32::try_from(data.len() - struct_start).unwrap();
        let new_totalsize = u32::try_from(data.len()).unwrap();
        let (header, _) = FdtHeader::mut_from_prefix(&mut data).unwrap();
        header.totalsize.set(new_totalsize);
        header.off_dt_strings.set(new_totalsize);
        header.size_dt_struct.set(new_struct_size);

        let fdt = Fdt::new(&data).unwrap();
        assert_eq!(fdt.root().name(), "");
        assert_eq!(fdt.root().offset(), FDT_TAGSIZE);
        assert!(fdt.node_at_offset(0).is_none());
        assert_eq!(fdt.node_at_offset(FDT_TAGSIZE).unwrap().name(), "");
    }

    #[test]
    fn string_offset_overflow_rejected() {
        let fdt = Fdt::new(FDT_HEADER_OK).unwrap();
        assert_eq!(
            fdt.string(usize::MAX).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidLength, usize::MAX)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn root_node_non_utf8_name_returns_invalid_string() {
        let off_dt_struct = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>();
        let mut s = Vec::new();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[0xff, 0x00, 0x00, 0x00]);
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END.to_be_bytes());
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &[])).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidString, off_dt_struct + FDT_TAGSIZE)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn root_node_non_empty_ascii_name_returns_invalid_node_name() {
        let off_dt_struct = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>();
        let mut s = Vec::new();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(b"abc\0");
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END.to_be_bytes());
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &[])).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidNodeName, off_dt_struct + FDT_TAGSIZE)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn child_node_non_utf8_name_returns_invalid_string() {
        let off_dt_struct = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>();
        let mut s = Vec::new();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[0u8; FDT_TAGSIZE]);
        let child_off = off_dt_struct + s.len();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[b'a', 0xff, 0x00, 0x00]);
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END.to_be_bytes());
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &[])).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidString, child_off + FDT_TAGSIZE)
        );
    }

    #[cfg(feature = "alloc")]
    fn single_prop_structure() -> (Vec<u8>, usize, usize) {
        let off_dt_struct = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>();
        let mut s = Vec::new();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[0u8; FDT_TAGSIZE]);
        let prop_off = off_dt_struct + s.len();
        s.extend_from_slice(&FDT_PROP.to_be_bytes());
        s.extend_from_slice(&0u32.to_be_bytes());
        s.extend_from_slice(&0u32.to_be_bytes());
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END.to_be_bytes());
        let off_dt_strings = off_dt_struct + s.len();
        (s, prop_off, off_dt_strings)
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn property_name_non_utf8_returns_invalid_string() {
        let (s, _, off_dt_strings) = single_prop_structure();
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &[0xff, 0x00])).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidString, off_dt_strings)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn property_name_invalid_ascii_returns_invalid_property_name() {
        let (s, prop_off, _) = single_prop_structure();
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, b"bad name\0")).unwrap_err(),
            FdtParseError::new(
                FdtErrorKind::InvalidPropertyName,
                prop_off + core::mem::offset_of!(FdtPropertyHeader, nameoff),
            )
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn property_name_unterminated_returns_invalid_string() {
        let (s, _, off_dt_strings) = single_prop_structure();
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, b"no-nul")).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidString, off_dt_strings)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn property_name_out_of_bounds_returns_invalid_length() {
        let (s, _, off_dt_strings) = single_prop_structure();
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &[])).unwrap_err(),
            FdtParseError::new(FdtErrorKind::InvalidLength, off_dt_strings)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn property_name_at_large_string_offset_validated() {
        let padding_len = 70_000usize;
        let nameoff = u32::try_from(padding_len).unwrap();

        let mut s = Vec::new();
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[0u8; FDT_TAGSIZE]);
        let prop_off = size_of::<FdtHeader>() + size_of::<RawMemoryReservation>() + s.len();
        // reference the same high offset twice to exercise cache hit path
        for _ in 0..2 {
            s.extend_from_slice(&FDT_PROP.to_be_bytes());
            s.extend_from_slice(&0u32.to_be_bytes());
            s.extend_from_slice(&nameoff.to_be_bytes());
        }
        s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        s.extend_from_slice(&FDT_END.to_be_bytes());

        let mut strings_valid = alloc::vec![0u8; padding_len];
        strings_valid.extend_from_slice(b"valid-prop\0");
        assert!(Fdt::new(&build_raw_blob(&s, &strings_valid)).is_ok());

        let mut strings_invalid = alloc::vec![0u8; padding_len];
        strings_invalid.extend_from_slice(b"bad prop\0");
        assert_eq!(
            Fdt::new(&build_raw_blob(&s, &strings_invalid)).unwrap_err(),
            FdtParseError::new(
                FdtErrorKind::InvalidPropertyName,
                prop_off + core::mem::offset_of!(FdtPropertyHeader, nameoff),
            )
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn node_at_offset_deep_fallback_resolves_parent_address_space() {
        const DEPTH: usize = DEFAULT_MAX_DEPTH + 4;
        let cell_len = u32::try_from(size_of::<u32>()).unwrap();
        let mut s = Vec::new();
        let strings = b"#address-cells\0#size-cells\0";
        let size_cells_off = u32::try_from(b"#address-cells\0".len()).unwrap();

        // root
        s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
        s.extend_from_slice(&[0u8; FDT_TAGSIZE]);
        let mut leaf_rel_off = 0usize;
        for level in 0..DEPTH {
            if level == DEPTH - 1 {
                leaf_rel_off = s.len();
            }
            s.extend_from_slice(&FDT_BEGIN_NODE.to_be_bytes());
            s.extend_from_slice(b"n\0\0\0");
            if level == DEPTH - 2 {
                // parent of deepest node uses (1, 0) cells
                s.extend_from_slice(&FDT_PROP.to_be_bytes());
                s.extend_from_slice(&cell_len.to_be_bytes());
                s.extend_from_slice(&0u32.to_be_bytes());
                s.extend_from_slice(&1u32.to_be_bytes());
                s.extend_from_slice(&FDT_PROP.to_be_bytes());
                s.extend_from_slice(&cell_len.to_be_bytes());
                s.extend_from_slice(&size_cells_off.to_be_bytes());
                s.extend_from_slice(&0u32.to_be_bytes());
            }
        }
        for _ in 0..=DEPTH {
            s.extend_from_slice(&FDT_END_NODE.to_be_bytes());
        }
        s.extend_from_slice(&FDT_END.to_be_bytes());

        let blob = build_raw_blob(&s, strings);
        let fdt =
            Fdt::with_options(&blob, FdtOptions::new().max_depth(DEFAULT_MAX_DEPTH * 2)).unwrap();
        let leaf = fdt.node_at_offset(leaf_rel_off).unwrap();
        assert_eq!(
            leaf.parent_address_space(),
            AddressSpaceProperties {
                address_cells: 1,
                size_cells: 0,
            }
        );
    }

    #[cfg(feature = "alloc")]
    fn build_raw_blob(structure: &[u8], strings: &[u8]) -> Vec<u8> {
        let off_mem_rsvmap =
            u32::try_from(size_of::<FdtHeader>()).expect("header size fits in u32");
        let off_dt_struct = off_mem_rsvmap
            + u32::try_from(size_of::<RawMemoryReservation>()).expect("rsv size fits in u32");
        let size_dt_struct = u32::try_from(structure.len()).expect("structure length fits in u32");
        let off_dt_strings = off_dt_struct + size_dt_struct;
        let size_dt_strings = u32::try_from(strings.len()).expect("strings length fits in u32");
        let totalsize = off_dt_strings + size_dt_strings;

        let mut data = Vec::with_capacity(totalsize as usize);
        for value in [
            FDT_MAGIC,
            totalsize,
            off_dt_struct,
            off_dt_strings,
            off_mem_rsvmap,
            FDT_VERSION,
            FDT_LAST_COMP_VERSION,
            0,
            size_dt_strings,
            size_dt_struct,
        ] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        data.extend_from_slice(&[0u8; size_of::<RawMemoryReservation>()]);
        data.extend_from_slice(structure);
        data.extend_from_slice(strings);
        data
    }
}
