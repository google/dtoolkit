// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A read-write API for modifying a Flattened Device Tree (FDT) in-place.
//!
//! This module provides the `FdtMut` struct, which is the entry point for
//! modifying an FDT blob without converting to an intermediate representation.

mod buffer;
mod node;
mod property;

use core::fmt::{self, Debug, Display, Formatter};
use core::ptr;

pub use buffer::FdtBuffer;
pub use node::FdtNodeMut;
pub use property::FdtPropertyMut;
use zerocopy::{FromBytes, IntoBytes, big_endian};

use crate::error::{BufferError, FdtParseError};
use crate::fdt::raw::{RawCursor, RawFdtEvent, RawProperty};
use crate::fdt::{
    FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, FDT_LAST_COMP_VERSION, FDT_MAGIC, FDT_NOP, FDT_TAGSIZE,
    FDT_VERSION, Fdt, FdtHeader, FdtOptions, FdtPropertyHeader,
};
use crate::memreserve::{MemoryReservation, RawMemoryReservation};
use crate::{ToPropertyValue, Tree};

const EMPTY_FDT_MEMRSV_OFFSET: usize = size_of::<FdtHeader>();
const EMPTY_FDT_STRUCT_OFFSET: usize = EMPTY_FDT_MEMRSV_OFFSET + size_of::<RawMemoryReservation>();
const EMPTY_FDT_STRUCT_SIZE: usize = size_of_val(&EMPTY_FDT_TOKENS);

/// Size in bytes of an empty FDT blob created by [`FdtMut::create`].
pub const EMPTY_FDT_SIZE: usize = EMPTY_FDT_STRUCT_OFFSET + EMPTY_FDT_STRUCT_SIZE;

const STRING_BITMAP_WORDS: usize = 64;
const STRING_BITMAP_WORD_BITS: usize = u64::BITS as usize;
const STRING_WINDOW_BYTES: usize = STRING_BITMAP_WORDS * STRING_BITMAP_WORD_BITS;

/// 4 KiB (`512` B stack) window bitmap used during in-place `dt_strings` GC.
struct StringWindowBitmap {
    words: [u64; STRING_BITMAP_WORDS],
}

impl StringWindowBitmap {
    const fn new() -> Self {
        Self {
            words: [0; STRING_BITMAP_WORDS],
        }
    }

    const fn word_mask(lo: usize, hi: usize, word_idx: usize) -> u64 {
        let first_word = lo / STRING_BITMAP_WORD_BITS;
        let last_word = (hi - 1) / STRING_BITMAP_WORD_BITS;
        let mut mask = !0u64;
        if word_idx == first_word {
            mask &= !0u64 << (lo % STRING_BITMAP_WORD_BITS);
        }
        let hi_rem = hi % STRING_BITMAP_WORD_BITS;
        if word_idx == last_word && hi_rem != 0 {
            mask &= (1u64 << hi_rem) - 1;
        }
        mask
    }

    fn set(&mut self, bit: usize) {
        self.words[bit / STRING_BITMAP_WORD_BITS] |= 1u64 << (bit % STRING_BITMAP_WORD_BITS);
    }

    fn first_set_in(&self, lo: usize, hi: usize) -> Option<usize> {
        if lo >= hi {
            return None;
        }
        let first_word = lo / STRING_BITMAP_WORD_BITS;
        let last_word = (hi - 1) / STRING_BITMAP_WORD_BITS;
        for (idx, &raw) in self.words[first_word..=last_word].iter().enumerate() {
            let word_idx = first_word + idx;
            let w = raw & Self::word_mask(lo, hi, word_idx);
            if w != 0 {
                return Some(word_idx * STRING_BITMAP_WORD_BITS + w.trailing_zeros() as usize);
            }
        }
        None
    }

    fn set_range(&mut self, lo: usize, hi: usize) {
        if lo >= hi {
            return;
        }
        let first_word = lo / STRING_BITMAP_WORD_BITS;
        let last_word = (hi - 1) / STRING_BITMAP_WORD_BITS;
        for (idx, word) in self.words[first_word..=last_word].iter_mut().enumerate() {
            *word |= Self::word_mask(lo, hi, first_word + idx);
        }
    }

    fn prefix_counts(&self) -> [u16; STRING_BITMAP_WORDS] {
        let mut prefix = [0u16; STRING_BITMAP_WORDS];
        let mut acc = 0u16;
        for (dst, &w) in prefix.iter_mut().zip(&self.words) {
            *dst = acc;
            acc += u16::try_from(w.count_ones()).expect("popcount fits in u16");
        }
        prefix
    }

    fn kept_before(&self, prefix: &[u16; STRING_BITMAP_WORDS], bit: usize) -> usize {
        let word = bit / STRING_BITMAP_WORD_BITS;
        let rem = bit % STRING_BITMAP_WORD_BITS;
        usize::from(prefix[word]) + (self.words[word] & ((1u64 << rem) - 1)).count_ones() as usize
    }
}

const EMPTY_FDT_HEADER: FdtHeader = {
    const fn to_u32(val: usize) -> big_endian::U32 {
        assert!(val <= u32::MAX as usize);
        #[expect(clippy::cast_possible_truncation, reason = "asserted above")]
        big_endian::U32::new(val as u32)
    }

    FdtHeader {
        magic: big_endian::U32::new(FDT_MAGIC),
        totalsize: to_u32(EMPTY_FDT_SIZE),
        off_dt_struct: to_u32(EMPTY_FDT_STRUCT_OFFSET),
        off_dt_strings: to_u32(EMPTY_FDT_SIZE),
        off_mem_rsvmap: to_u32(EMPTY_FDT_MEMRSV_OFFSET),
        version: big_endian::U32::new(FDT_VERSION),
        last_comp_version: big_endian::U32::new(FDT_LAST_COMP_VERSION),
        boot_cpuid_phys: big_endian::U32::new(0),
        size_dt_strings: big_endian::U32::new(0),
        size_dt_struct: to_u32(EMPTY_FDT_STRUCT_SIZE),
    }
};

const EMPTY_FDT_TOKENS: [big_endian::U32; 4] = [
    big_endian::U32::new(FDT_BEGIN_NODE),
    big_endian::U32::new(0),
    big_endian::U32::new(FDT_END_NODE),
    big_endian::U32::new(FDT_END),
];

/// A mutable flattened device tree.
///
/// This is the read-write counterpart to [`Fdt`], providing in-place access to
/// nodes ([`FdtNodeMut`]) and properties ([`FdtPropertyMut`]) backed by an
/// [`FdtBuffer`].
///
/// # Backing buffer
///
/// The backing storage is abstracted by [`FdtBuffer`]. Fixed-size buffers such
/// as `&mut [u8]` and `[u8; N]` use the FDT header's `totalsize` as the active
/// length, treat any trailing bytes as spare capacity for growth, and never
/// reallocate.
///
/// Growable containers such as `Vec<u8>` instead track the active length
/// themselves and resize as needed. Because of this, passing `&mut vec` and
/// passing `&mut vec[..]` (or `vec.as_mut_slice()`) behave differently:
/// `&mut vec` grows or shrinks the vector, while `&mut vec[..]` uses the
/// fixed-capacity `[u8]` implementation.
///
/// The `from_raw*` constructors ([`FdtMut::from_raw`],
/// [`FdtMut::from_raw_with_options`], and [`FdtMut::from_raw_unchecked`])
/// conservatively take `totalsize` as the maximum buffer size, leaving no spare
/// capacity for growth. If you know that more writable memory is available,
/// construct the slice yourself (e.g. with [`core::slice::from_raw_parts_mut`])
/// and pass it to [`FdtMut::new`] (or [`FdtMut::with_options`] /
/// [`FdtMut::new_unchecked`]).
pub struct FdtMut<B> {
    pub(crate) data: B,
}

impl<B> FdtMut<B> {
    /// Consumes the `FdtMut`, returning the underlying buffer.
    #[must_use]
    pub fn into_inner(self) -> B {
        self.data
    }
}

impl<B: FdtBuffer> FdtMut<B> {
    /// Initializes an empty device tree (containing only the root node `/`) in
    /// `data`.
    ///
    /// Any existing contents of `data` are overwritten. The buffer must be able
    /// to hold at least [`EMPTY_FDT_SIZE`] bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BufferError`] if resizing `data` to [`EMPTY_FDT_SIZE`]
    /// fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    /// use dtoolkit::{Node, Property, Tree};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 64]).unwrap();
    /// fdt.root_mut().add_property("model", "example").unwrap();
    /// let ro = fdt.as_read_only();
    /// let prop = ro.root().property("model").unwrap();
    /// assert_eq!(prop.value_as::<&str>().unwrap(), "example");
    /// ```
    pub fn create(mut data: B) -> Result<Self, BufferError> {
        data.try_resize(EMPTY_FDT_SIZE)?;

        let bytes = data.data_mut();
        bytes[..EMPTY_FDT_MEMRSV_OFFSET].copy_from_slice(EMPTY_FDT_HEADER.as_bytes());
        bytes[EMPTY_FDT_MEMRSV_OFFSET..EMPTY_FDT_STRUCT_OFFSET]
            .copy_from_slice(RawMemoryReservation::TERMINATOR.as_bytes());
        bytes[EMPTY_FDT_STRUCT_OFFSET..EMPTY_FDT_SIZE].copy_from_slice(EMPTY_FDT_TOKENS.as_bytes());

        let fdt = Self { data };
        debug_assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
        Ok(fdt)
    }

    /// Creates a new mutable FDT from a buffer.
    ///
    /// # Errors
    ///
    /// Returns an [`FdtParseError`] if the data is not a valid device tree.
    pub fn new(data: B) -> Result<Self, FdtParseError> {
        Self::with_options(data, FdtOptions::new())
    }

    /// Creates a new mutable FDT from a buffer using the specified
    /// [`FdtOptions`].
    ///
    /// The `options` (including [`FdtOptions::max_size`],
    /// [`FdtOptions::max_depth`], and [`FdtOptions::strict_name_length`]) are
    /// only used during initial parsing and validation; they are not enforced
    /// on subsequent mutations. To cap growth during mutations, use a
    /// fixed-capacity [`FdtBuffer`].
    ///
    /// # Errors
    ///
    /// Returns an [`FdtParseError`] if the data is not a valid device tree
    /// according to `options`.
    pub fn with_options(data: B, options: FdtOptions) -> Result<Self, FdtParseError> {
        Fdt::with_options(data.data(), options)?;
        Ok(Self { data })
    }

    /// Creates a new `FdtMut` from the given buffer without validation.
    ///
    /// The caller must ensure that `data` contains a valid Flattened Device
    /// Tree (FDT) blob. If the blob is invalid, methods on `FdtMut` and
    /// related types may panic.
    #[must_use]
    pub fn new_unchecked(data: B) -> Self {
        Self { data }
    }

    /// Returns the data of this FDT as a mutable slice.
    ///
    /// Modifying the returned bytes directly bypasses all FDT validation.
    /// Corrupting the FDT header (including `totalsize`), structure block,
    /// strings block, or memory reservation block may cause subsequent calls on
    /// this `FdtMut` and any views derived from it to panic or produce invalid
    /// results.
    pub fn data_mut(&mut self) -> &mut [u8] {
        self.data.data_mut()
    }

    /// Appends `reservation` to the memory reservation block.
    ///
    /// Reuses any spare padding between the terminator and `dt_struct` before
    /// shifting `dt_struct` and `dt_strings` right by 16 bytes. Leaves the FDT
    /// unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns a [`BufferError`] if growing the buffer fails or if the
    /// resulting FDT size exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if `FdtMut` was constructed using an `*_unchecked` constructor
    /// with an invalid FDT blob.
    pub fn add_memory_reservation(
        &mut self,
        reservation: MemoryReservation,
    ) -> Result<(), BufferError> {
        const RSV_SIZE: usize = size_of::<RawMemoryReservation>();

        let term_off = self.mem_rsvmap_terminator_offset();
        let header = self.as_read_only().header();
        let off_dt_struct = header.off_dt_struct() as usize;
        let off_dt_strings = header.off_dt_strings() as usize;
        let size_dt_strings = header.size_dt_strings() as usize;

        if term_off + 2 * RSV_SIZE > off_dt_struct {
            let strings_end = off_dt_strings + size_dt_strings;
            let required_size = (strings_end as u64).saturating_add(RSV_SIZE as u64);
            self.ensure_totalsize(required_size)?;

            self.data
                .data_mut()
                .copy_within(off_dt_struct..strings_end, off_dt_struct + RSV_SIZE);

            let rsv_u32 = u32::try_from(RSV_SIZE).expect("reservation size fits in u32");
            let header = self.header_mut();
            header
                .off_dt_struct
                .set(header.off_dt_struct.get() + rsv_u32);
            header
                .off_dt_strings
                .set(header.off_dt_strings.get() + rsv_u32);
        }

        let data = self.data.data_mut();
        data[term_off..term_off + RSV_SIZE].copy_from_slice(reservation.to_raw().as_bytes());
        data[term_off + RSV_SIZE..term_off + 2 * RSV_SIZE]
            .copy_from_slice(RawMemoryReservation::TERMINATOR.as_bytes());
        Ok(())
    }

    /// Removes and returns the memory reservation at `index`, or `None` if
    /// `index` is out of bounds.
    ///
    /// Shifts subsequent reservation entries left without moving `dt_struct`,
    /// preserving node offsets; calling [`Self::compact`] or a subsequent
    /// [`Self::add_memory_reservation`] reclaims or reuses the freed space.
    ///
    /// # Panics
    ///
    /// Panics if `FdtMut` was constructed using an `*_unchecked` constructor
    /// with an invalid FDT blob.
    pub fn remove_memory_reservation(&mut self, index: usize) -> Option<MemoryReservation> {
        const RSV_SIZE: usize = size_of::<RawMemoryReservation>();

        let off_mem_rsvmap = self.as_read_only().header().off_mem_rsvmap() as usize;
        let term_off = self.mem_rsvmap_terminator_offset();
        let count = (term_off - off_mem_rsvmap) / RSV_SIZE;
        if index >= count {
            return None;
        }

        let entry_off = off_mem_rsvmap + index * RSV_SIZE;
        let (raw, _) = RawMemoryReservation::read_from_prefix(&self.data.data()[entry_off..])
            .expect("Fdt should be valid");
        let removed = MemoryReservation::from_raw(raw);

        let data = self.data.data_mut();
        data.copy_within(entry_off + RSV_SIZE..term_off + RSV_SIZE, entry_off);
        data[term_off..term_off + RSV_SIZE].fill(0);
        Some(removed)
    }

    fn mem_rsvmap_terminator_offset(&self) -> usize {
        const RSV_SIZE: usize = size_of::<RawMemoryReservation>();

        let header = self.as_read_only().header();
        let mut offset = header.off_mem_rsvmap() as usize;
        let end = header.off_dt_struct() as usize;
        let data = self.data.data();
        while offset + RSV_SIZE <= end {
            let (raw, _) = RawMemoryReservation::read_from_prefix(&data[offset..])
                .expect("Fdt should be valid");
            if raw == RawMemoryReservation::TERMINATOR {
                return offset;
            }
            offset += RSV_SIZE;
        }
        panic!("Fdt should be valid");
    }

    /// Returns a read-only view of this FDT.
    #[must_use]
    pub fn as_read_only(&self) -> Fdt<'_> {
        Fdt {
            data: self.data.data(),
        }
    }

    /// Sets the physical ID of the system's boot CPU in the FDT header.
    ///
    /// # Panics
    ///
    /// Panics if `FdtMut` was constructed using an `*_unchecked` constructor
    /// with an invalid FDT blob.
    pub fn set_boot_cpuid_phys(&mut self, boot_cpuid_phys: u32) {
        self.header_mut().boot_cpuid_phys.set(boot_cpuid_phys);
    }

    /// Returns the root node of the device tree.
    pub fn root_mut(&mut self) -> FdtNodeMut<'_, B> {
        let root = self.as_read_only().root();
        FdtNodeMut::new(self, root.offset, root.parent_address_space)
    }

    /// Finds a node by its path.
    ///
    /// For more details, refer to [`Fdt::find_node`].
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = *include_bytes!("../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b/c").unwrap();
    /// assert_eq!(node.property("prop").unwrap().value(), b"\0\0\x04\xd2");
    /// node.property_mut("prop").unwrap().set_value(b"foo\0");
    /// assert_eq!(node.property("prop").unwrap().value(), b"foo\0");
    /// ```
    pub fn find_node_mut(&mut self, path: &str) -> Option<FdtNodeMut<'_, B>> {
        let node = self.as_read_only().find_node(path)?;
        Some(FdtNodeMut::new(
            self,
            node.offset,
            node.parent_address_space,
        ))
    }

    /// Returns a mutable node at the given byte offset relative to the start of
    /// the `dt_struct` block, or `None` if `offset` does not point to a node's
    /// `FDT_BEGIN_NODE` tag.
    ///
    /// Note that mutating the FDT in a way that removes the node or shifts,
    /// grows, or compacts the `dt_struct` block may invalidate previously saved
    /// offsets.
    ///
    /// For more details, refer to [`Fdt::node_at_offset`].
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let dtb = *include_bytes!("../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let offset = fdt.find_node_mut("/a/b/c").unwrap().offset();
    /// let node = fdt.node_at_offset_mut(offset).unwrap();
    /// assert_eq!(node.name(), "c");
    /// ```
    #[must_use]
    pub fn node_at_offset_mut(&mut self, offset: usize) -> Option<FdtNodeMut<'_, B>> {
        let node = self.as_read_only().node_at_offset(offset)?;
        Some(FdtNodeMut::new(
            self,
            node.offset,
            node.parent_address_space,
        ))
    }

    /// Makes room in `dt_struct` and adds `name` to the `dt_strings` block.
    ///
    /// If the string is already present, it returns the existing offset without
    /// modifying the block to deduplicate data. Leaves the FDT unchanged on
    /// error.
    pub(crate) fn insert_dt_struct_and_string(
        &mut self,
        insert_offset: usize,
        struct_growth: u64,
        name: &str,
    ) -> Result<u32, BufferError> {
        let existing = self.find_existing_string(name);
        let extra_strings = if existing.is_some() {
            0
        } else {
            name.len() as u64 + 1
        };
        self.shift_dt_struct_and_reserve_strings(insert_offset, struct_growth, extra_strings)?;
        Ok(existing.unwrap_or_else(|| self.append_raw_string(name)))
    }

    fn find_existing_string(&self, name: &str) -> Option<u32> {
        let header = self.as_read_only().header();
        let str_block_offset = header.off_dt_strings() as usize;
        let str_block_size = header.size_dt_strings() as usize;
        let str_block = &self.data.data()[str_block_offset..str_block_offset + str_block_size];

        // Comparing raw bytes to avoid decoding UTF-8 (validation only covers
        // strings referenced by properties, so the string block may contain
        // strings that are not valid UTF-8).
        let mut curr_offset = 0;
        for s in str_block.split_inclusive(|&b| b == b'\0') {
            if s.strip_suffix(b"\0") == Some(name.as_bytes()) {
                return Some(u32::try_from(curr_offset).expect("string offset fits in u32"));
            }
            curr_offset += s.len();
        }

        None
    }

    fn append_raw_string(&mut self, name: &str) -> u32 {
        let header = self.as_read_only().header();
        let str_block_offset = header.off_dt_strings() as usize;
        let str_block_size = header.size_dt_strings() as usize;

        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() + 1; // plus null terminator
        let target = str_block_offset + str_block_size;

        self.data.data_mut()[target..target + name_bytes.len()].copy_from_slice(name_bytes);
        self.data.data_mut()[target + name_bytes.len()] = 0;

        let header = self.header_mut();
        header.size_dt_strings.set(
            u32::try_from(str_block_size).expect("size_dt_strings fits in u32")
                + u32::try_from(name_len).expect("name_len fits in u32"),
        );

        u32::try_from(str_block_size).expect("str_block_size fits in u32")
    }

    /// Shifts `dt_struct` starting at `offset` right by `amount` bytes.
    fn shift_dt_struct(&mut self, offset: usize, amount: u64) -> Result<(), BufferError> {
        self.shift_dt_struct_and_reserve_strings(offset, amount, 0)
    }

    /// Ensures `needed_bytes` of free space immediately starting at
    /// `after_offset` in `dt_struct`, consuming adjacent `FDT_NOP` tokens first
    /// and shifting the remainder of `dt_struct` only if needed.
    pub(crate) fn grow_slot_in_struct(
        &mut self,
        after_offset: u32,
        needed_bytes: u64,
    ) -> Result<(), BufferError> {
        let mut after = RawCursor::new(after_offset);
        let available_nops = after
            .skip_nops_up_to(
                self.as_read_only(),
                usize::try_from(needed_bytes).unwrap_or(usize::MAX),
            )
            .expect("Fdt should be valid");
        if (available_nops as u64) < needed_bytes {
            self.shift_dt_struct(after.offset(), needed_bytes - available_nops as u64)?;
        }
        Ok(())
    }

    /// Grows `dt_struct` by `amount` bytes at `offset` and reserves
    /// `extra_strings` bytes at the end of `dt_strings`.
    ///
    /// Reuses an existing inter-block gap or trailing slack before growing the
    /// backing buffer; leaves the FDT unchanged on error.
    fn shift_dt_struct_and_reserve_strings(
        &mut self,
        offset: usize,
        amount: u64,
        extra_strings: u64,
    ) -> Result<(), BufferError> {
        debug_assert!(
            {
                let header = self.as_read_only().header();
                let struct_start = header.off_dt_struct() as usize;
                let struct_end = struct_start + header.size_dt_struct() as usize;
                (struct_start..=struct_end).contains(&offset)
            },
            "offset must be within the structure block"
        );

        let header = self.as_read_only().header();
        let old_off_dt_struct = header.off_dt_struct.get();
        let old_size_dt_struct = header.size_dt_struct.get();
        let old_off_dt_strings = header.off_dt_strings.get();
        let size_dt_strings = header.size_dt_strings.get();

        let struct_end = old_off_dt_struct as usize + old_size_dt_struct as usize;
        let strings_start = old_off_dt_strings as usize;
        let strings_end = strings_start + size_dt_strings as usize;
        let new_struct_end = (struct_end as u64).saturating_add(amount);
        let old_size = self.data.data().len() as u64;

        // keep dt_strings in place when an inter-block gap fits struct growth
        // and trailing space fits extra_strings; otherwise pack dt_strings
        // right after the grown structure block
        let keep_strings = strings_start > struct_end
            && new_struct_end <= strings_start as u64
            && (strings_end as u64).saturating_add(extra_strings) <= old_size;
        let new_strings_u64 = if keep_strings {
            strings_start as u64
        } else {
            new_struct_end
        };
        let required_size = new_strings_u64
            .saturating_add(u64::from(size_dt_strings))
            .saturating_add(extra_strings);
        self.ensure_totalsize(required_size)?;

        let amount_u32 = u32::try_from(amount).expect("amount should fit in u32");
        let new_off_dt_strings =
            u32::try_from(new_strings_u64).expect("new dt_strings offset should fit in u32");
        let new_strings = new_off_dt_strings as usize;
        let data = self.data.data_mut();
        if new_strings > strings_start {
            // move strings right first so struct growth cannot overwrite it
            data.copy_within(strings_start..strings_end, new_strings);
        }
        data.copy_within(offset..struct_end, offset + amount_u32 as usize);
        if new_strings < strings_start {
            data.copy_within(strings_start..strings_end, new_strings);
        }

        let header = self.header_mut();
        header.size_dt_struct.set(old_size_dt_struct + amount_u32);
        header.off_dt_strings.set(new_off_dt_strings);

        Ok(())
    }

    /// Resizes the backing buffer to `new_len` and updates `header.totalsize`.
    fn set_blob_len(&mut self, new_len: u32) -> Result<(), BufferError> {
        self.data.try_resize(new_len as usize)?;
        self.header_mut().totalsize.set(new_len);
        Ok(())
    }

    /// Ensures the underlying buffer and `totalsize` are large enough to hold
    /// at least `required_size` bytes, dynamically expanding and updating
    /// the header where necessary.
    fn ensure_totalsize(&mut self, required_size: u64) -> Result<(), BufferError> {
        let required_u32 =
            u32::try_from(required_size).map_err(|_| BufferError::FdtLimitExceeded {
                requested: required_size,
            })?;
        if (required_u32 as usize) > self.data.data().len() {
            self.set_blob_len(required_u32)?;
        }
        Ok(())
    }

    /// Compacts the device tree by removing all `NOP` tags, unused memory
    /// reservation padding, unreferenced strings in `dt_strings`, inter-block
    /// gaps, and trailing slack.
    ///
    /// Shifts the structure block flush against the memory reservation
    /// terminator, garbage-collects dead entries from the strings block in
    /// place without allocating, and truncates the underlying buffer to the new
    /// total size.
    ///
    /// If there is any data stored in the free space after the strings block,
    /// it will be lost.
    ///
    /// # Performance
    ///
    /// Runs without heap allocation in
    /// `O(size_dt_struct * ceil(size_dt_strings / 4096))` time using a 4 KiB
    /// stack-allocated marking window (one `dt_struct` walk per window when
    /// strings do not move, two when they do).
    ///
    /// # Panics
    ///
    /// Panics if `FdtMut` was constructed using [`Self::new_unchecked`] but
    /// contains an invalid FDT blob.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let dtb = *include_bytes!("../tests/dtb/test_props.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let initial_size = fdt.as_read_only().data().len();
    ///
    /// // Removing a property replaces its data with NOP tags.
    /// let mut node = fdt.find_node_mut("/test-props").unwrap();
    /// node.remove_property("str-prop");
    /// assert_eq!(fdt.as_read_only().data().len(), initial_size);
    ///
    /// // Compacting the tree removes the NOP tags and shrinks the buffer.
    /// fdt.compact();
    /// assert!(fdt.as_read_only().data().len() < initial_size);
    /// ```
    pub fn compact(&mut self) {
        let header = self.as_read_only().header();
        let off_dt_struct_u32 = header.off_dt_struct();
        let off_dt_struct = off_dt_struct_u32 as usize;
        let size_dt_struct = header.size_dt_struct() as usize;
        let off_dt_strings = header.off_dt_strings() as usize;
        let size_dt_strings = header.size_dt_strings() as usize;

        let new_off_dt_struct =
            self.mem_rsvmap_terminator_offset() + size_of::<RawMemoryReservation>();
        let struct_end = off_dt_struct + size_dt_struct;
        let mut cursor = RawCursor::new(off_dt_struct_u32);
        let mut write_offset = new_off_dt_struct;
        let mut run_start = off_dt_struct;

        while cursor.offset() < struct_end {
            let prev_end = cursor.offset();
            if cursor
                .skip_nops_up_to(self.as_read_only(), struct_end - prev_end)
                .expect("Fdt should be valid")
                > 0
            {
                self.copy_compacted_run(run_start, prev_end, &mut write_offset);
                run_start = cursor.offset();
                if cursor.offset() >= struct_end {
                    break;
                }
            }

            let event = cursor
                .next(self.as_read_only())
                .expect("Fdt should be valid");
            if matches!(event, RawFdtEvent::End(_)) {
                break;
            }
        }
        self.copy_compacted_run(run_start, cursor.offset(), &mut write_offset);

        let new_size_dt_struct = write_offset - new_off_dt_struct;
        if new_off_dt_struct != off_dt_struct || new_size_dt_struct != size_dt_struct {
            let header = self.header_mut();
            header
                .off_dt_struct
                .set(u32::try_from(new_off_dt_struct).expect("struct offset should fit in u32"));
            header
                .size_dt_struct
                .set(u32::try_from(new_size_dt_struct).expect("struct size should fit in u32"));
        }

        let new_size_dt_strings = self.compact_strings(
            new_off_dt_struct,
            write_offset,
            off_dt_strings,
            size_dt_strings,
        );
        let new_totalsize = write_offset + new_size_dt_strings;

        if new_off_dt_struct == off_dt_struct
            && new_size_dt_struct == size_dt_struct
            && off_dt_strings == write_offset
            && new_size_dt_strings == size_dt_strings
            && self.data.data().len() == new_totalsize
        {
            return;
        }

        let header = self.header_mut();
        header
            .off_dt_strings
            .set(u32::try_from(write_offset).expect("strings offset should fit in u32"));
        header
            .size_dt_strings
            .set(u32::try_from(new_size_dt_strings).expect("strings size should fit in u32"));

        let new_totalsize_u32 =
            u32::try_from(new_totalsize).expect("new totalsize should fit in u32");
        self.set_blob_len(new_totalsize_u32)
            .expect("shrinking is infallible");
    }

    /// Garbage-collects unreferenced entries in `dt_strings` in place,
    /// preserving suffix-shared string references without heap allocation.
    fn compact_strings(
        &mut self,
        struct_start: usize,
        struct_end: usize,
        old_off_dt_strings: usize,
        size_dt_strings: usize,
    ) -> usize {
        let mut str_write_off = 0usize;
        let mut win_start = 0usize;

        while win_start < size_dt_strings {
            let tail = &self.data.data()
                [old_off_dt_strings + win_start..old_off_dt_strings + size_dt_strings];
            let max_in_window = tail.len().min(STRING_WINDOW_BYTES);
            let win_end =
                if let Some(last_nul) = tail[..max_in_window].iter().rposition(|&b| b == 0) {
                    win_start + last_nul + 1
                } else if let Some(first_nul) = tail.iter().position(|&b| b == 0) {
                    // single entry wider than the 4 KiB marking window
                    win_start + first_nul + 1
                } else {
                    break;
                };

            let win_write_start = str_write_off;
            if win_end - win_start <= STRING_WINDOW_BYTES {
                let mut bitmap = StringWindowBitmap::new();
                self.visit_props_mut(struct_start, struct_end, |prop| {
                    let off = prop.nameoff() as usize;
                    if (win_start..win_end).contains(&off) {
                        bitmap.set(off - win_start);
                    }
                    None
                });

                let mut entry_start = win_start;
                while entry_start < win_end {
                    let entry_tail = &self.data.data()
                        [old_off_dt_strings + entry_start..old_off_dt_strings + win_end];
                    let nul_pos = entry_tail
                        .iter()
                        .position(|&b| b == 0)
                        .expect("window ends on NUL");
                    let entry_end = entry_start + nul_pos + 1;

                    if let Some(min_rel) =
                        bitmap.first_set_in(entry_start - win_start, entry_end - win_start)
                    {
                        let min_ref = win_start + min_rel;
                        // bits below min_rel are already zero, so filling
                        // min_rel..entry_end converts refs into the kept-byte
                        // bitmap in place
                        bitmap.set_range(min_rel, entry_end - win_start);
                        str_write_off += self.copy_live_string_span(
                            old_off_dt_strings + min_ref,
                            struct_end + str_write_off,
                            entry_end - min_ref,
                        );
                    }
                    entry_start = entry_end;
                }

                let any_live = str_write_off > win_write_start;
                let any_moved = win_write_start != win_start || str_write_off != win_end;
                if any_live && any_moved {
                    let prefix = bitmap.prefix_counts();
                    self.visit_props_mut(struct_start, struct_end, |prop| {
                        let off = prop.nameoff() as usize;
                        (win_start..win_end).contains(&off).then(|| {
                            let new_off =
                                win_write_start + bitmap.kept_before(&prefix, off - win_start);
                            u32::try_from(new_off).expect("string offset fits in u32")
                        })
                    });
                }
            } else {
                let mut min_ref = None;
                self.visit_props_mut(struct_start, struct_end, |prop| {
                    let off = prop.nameoff() as usize;
                    if (win_start..win_end).contains(&off) {
                        min_ref = Some(min_ref.map_or(off, |cur: usize| cur.min(off)));
                    }
                    None
                });

                if let Some(min_ref) = min_ref {
                    let live_len = self.copy_live_string_span(
                        old_off_dt_strings + min_ref,
                        struct_end + str_write_off,
                        win_end - min_ref,
                    );
                    if str_write_off != min_ref {
                        let delta =
                            u32::try_from(min_ref - str_write_off).expect("delta fits in u32");
                        let range = u32::try_from(min_ref).expect("offset fits in u32")
                            ..u32::try_from(win_end).expect("offset fits in u32");
                        self.visit_props_mut(struct_start, struct_end, |prop| {
                            let off = prop.nameoff();
                            range.contains(&off).then(|| off - delta)
                        });
                    }
                    str_write_off += live_len;
                }
            }

            win_start = win_end;
        }

        str_write_off
    }

    fn copy_live_string_span(&mut self, src: usize, dst: usize, live_len: usize) -> usize {
        debug_assert!(dst <= src);
        if dst != src {
            self.data.data_mut().copy_within(src..src + live_len, dst);
        }
        live_len
    }

    /// Walks every property in `struct_start..struct_end`; whenever `f` returns
    /// `Some(new_off)`, rewrites that property's `nameoff` in place.
    fn visit_props_mut(
        &mut self,
        struct_start: usize,
        struct_end: usize,
        mut f: impl FnMut(RawProperty) -> Option<u32>,
    ) {
        let mut cursor =
            RawCursor::new(u32::try_from(struct_start).expect("struct offset fits in u32"));
        while cursor.offset() < struct_end {
            match cursor.next(self.as_read_only()).expect("valid FDT token") {
                RawFdtEvent::Property(prop) => {
                    if let Some(new_off) = f(prop) {
                        let (header, _) = FdtPropertyHeader::mut_from_prefix(
                            &mut self.data.data_mut()[prop.offset()..],
                        )
                        .expect("Fdt should be valid");
                        header.set_nameoff(new_off);
                    }
                }
                RawFdtEvent::End(_) => break,
                RawFdtEvent::BeginNode(_) | RawFdtEvent::EndNode(_) => {}
            }
        }
    }

    /// Expands `totalsize` and the active buffer length to the full spare
    /// capacity of the underlying [`FdtBuffer`] (capped at `u32::MAX`),
    /// zero-initializing any newly exposed trailing bytes.
    ///
    /// This is useful when handing the blob to external consumers such as C
    /// `libfdt` that treat `totalsize` as the maximum writable size of the
    /// buffer. Subsequent mutations through `FdtMut` reuse this trailing slack
    /// without growing further, and [`Self::compact`] strips it back down.
    ///
    /// # Panics
    ///
    /// Panics if `FdtMut` was constructed using [`Self::new_unchecked`] with an
    /// invalid FDT blob or if the [`FdtBuffer`] implementation violates
    /// [`FdtBuffer::capacity`].
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    ///
    /// let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    /// let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    /// assert_eq!(fdt.as_read_only().data().len(), EMPTY_FDT_SIZE);
    ///
    /// fdt.expand_to_capacity();
    /// assert_eq!(fdt.as_read_only().data().len(), EMPTY_FDT_SIZE + 128);
    ///
    /// fdt.compact();
    /// assert_eq!(fdt.as_read_only().data().len(), EMPTY_FDT_SIZE);
    /// ```
    pub fn expand_to_capacity(&mut self) {
        let target = self.data.capacity().min(u32::MAX as usize);
        self.ensure_totalsize(target as u64)
            .expect("expanding within capacity is infallible");
    }

    fn copy_compacted_run(&mut self, run_start: usize, run_end: usize, write_offset: &mut usize) {
        let run_len = run_end - run_start;
        if run_len > 0 {
            if *write_offset != run_start {
                self.data
                    .data_mut()
                    .copy_within(run_start..run_end, *write_offset);
            }
            *write_offset += run_len;
        }
    }

    fn header_mut(&mut self) -> &mut FdtHeader {
        let (header, _) =
            FdtHeader::mut_from_prefix(self.data.data_mut()).expect("Fdt should be valid");
        header
    }

    fn replace_with_nops(&mut self, start: usize, end: usize) {
        let nop_bytes = FDT_NOP.to_be_bytes();

        let mut offset = start;
        while offset < end {
            self.data.data_mut()[offset..offset + FDT_TAGSIZE].copy_from_slice(&nop_bytes);
            offset += FDT_TAGSIZE;
        }
    }

    fn write_property_value_with_padding<T: ToPropertyValue + ?Sized>(
        &mut self,
        value: &T,
        val_len: usize,
        padded_val_len: usize,
        val_offset: usize,
    ) {
        let data = self.data_mut();
        value.write_property_value(&mut data[val_offset..val_offset + val_len]);
        data[val_offset + val_len..val_offset + padded_val_len].fill(0);
    }
}

#[expect(
    clippy::needless_lifetimes,
    reason = "named lifetime is referenced in safety documentation"
)]
impl<'a> FdtMut<&'a mut [u8]> {
    /// Creates a new `FdtMut` from the given pointer without validation.
    ///
    /// The backing buffer of the returned `FdtMut` is sized to `totalsize`
    /// bytes, leaving no spare capacity for in-place expansion. Callers with a
    /// larger writable buffer that want to use the remaining space should
    /// construct a slice manually (e.g. with
    /// [`core::slice::from_raw_parts_mut`]) and pass it to
    /// [`FdtMut::new_unchecked`] or [`FdtMut::new`].
    ///
    /// # Safety
    ///
    /// - `data` must be non-null and valid for reading at least
    ///   `size_of::<FdtHeader>()` (40) initialized bytes containing a valid FDT
    ///   header.
    /// - The header's `totalsize` must be at least 40 and at most `isize::MAX`,
    ///   and the memory region starting at `data` and spanning `totalsize`
    ///   bytes must lie within a single allocated object, be initialized, and
    ///   be valid for both reads and writes.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); access to this memory region must be exclusive, with no
    ///   other references or pointer accesses (reads or writes) to the same
    ///   memory for the entire lifetime `'a`.
    #[expect(
        unsafe_code,
        reason = "Having a methods that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    #[must_use]
    pub unsafe fn from_raw_unchecked(data: *mut u8) -> Self {
        // SAFETY: The caller guarantees that `data` is non-null and valid for
        // reading at least `size_of::<FdtHeader>()` initialized bytes;
        // `read_unaligned` handles arbitrary pointer alignment.
        let header = unsafe { ptr::read_unaligned(data.cast::<FdtHeader>()) };
        let size = header.totalsize() as usize;
        // SAFETY: The caller guarantees exclusive read/write access to
        // `totalsize` initialized bytes within one allocated object (with
        // `totalsize <= isize::MAX`) for the lifetime `'a`.
        let slice = unsafe { core::slice::from_raw_parts_mut(data, size) };
        Self::new_unchecked(slice)
    }

    /// Creates a new `FdtMut` from the given pointer using the specified
    /// [`FdtOptions`], verifying that the header and `totalsize` fit within
    /// `options.max_size` bytes before reading the rest of the blob.
    ///
    /// The backing buffer of the returned `FdtMut` is sized to `totalsize`
    /// bytes (not `options.max_size`), leaving no spare capacity for in-place
    /// expansion. Callers with a larger writable buffer that want to use the
    /// remaining space should construct a slice manually (e.g. with
    /// [`core::slice::from_raw_parts_mut`]) and pass it to
    /// [`FdtMut::with_options`] or [`FdtMut::new`]. `options` are only applied
    /// during initial parsing and validation.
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
    ///   both reads and writes.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); access to this memory region must be exclusive, with no
    ///   other references or pointer accesses (reads or writes) to the same
    ///   memory for the entire lifetime `'a`.
    ///
    /// # Errors
    ///
    /// This function can return the same errors as
    /// [`Fdt::from_raw_with_options`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt::FdtOptions;
    /// # use dtoolkit::fdt_mut::FdtMut;
    /// # let mut dtb = include_bytes!("../tests/dtb/test.dtb").to_vec();
    /// let options = FdtOptions::new().max_size(dtb.len());
    /// let ptr = dtb.as_mut_ptr();
    /// let fdt = unsafe { FdtMut::from_raw_with_options(ptr, options).unwrap() };
    /// ```
    #[expect(
        unsafe_code,
        reason = "Having a method that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    pub unsafe fn from_raw_with_options(
        data: *mut u8,
        options: FdtOptions,
    ) -> Result<Self, FdtParseError> {
        // SAFETY: The caller guarantees that `data` (if non-null) points to a
        // readable FDT header prefix (when
        // `options.max_size >= size_of::<FdtHeader>()`) and spans `totalsize`
        // writable bytes when the FDT is valid and
        // `40 <= totalsize <= options.max_size`.
        let size = unsafe { Fdt::from_raw_with_options(data.cast_const(), options)? }
            .data()
            .len();
        // SAFETY: `Fdt::from_raw_with_options` validated the entire `size`-byte
        // FDT blob and verified `size <= options.max_size` (and
        // `size <= isize::MAX`).
        let slice = unsafe { core::slice::from_raw_parts_mut(data, size) };
        Ok(Self::new_unchecked(slice))
    }

    /// Creates a new `FdtMut` from the given pointer.
    ///
    /// The backing buffer of the returned `FdtMut` is sized to `totalsize`
    /// bytes, leaving no spare capacity for in-place expansion. Callers with a
    /// larger writable buffer that want to use the remaining space should
    /// construct a slice manually (e.g. with
    /// [`core::slice::from_raw_parts_mut`]) and pass it to [`FdtMut::new`].
    ///
    /// # Safety
    ///
    /// - If `data` is non-null, `data` must be valid for reading at least 8
    ///   initialized bytes (`magic` and `totalsize`).
    /// - If the header contains a valid FDT magic number and `40 <= totalsize
    ///   <= isize::MAX`, the memory region starting at `data` and spanning
    ///   `totalsize` bytes must lie within a single allocated object, be
    ///   initialized, and be valid for both reads and writes.
    /// - The returned lifetime `'a` is unbounded (not tied to any input
    ///   lifetime); access to this memory region must be exclusive, with no
    ///   other references or pointer accesses (reads or writes) to the same
    ///   memory for the entire lifetime `'a`.
    ///
    /// # Errors
    ///
    /// This function can return the same errors as [`Fdt::from_raw`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::fdt_mut::FdtMut;
    /// # let mut dtb = include_bytes!("../tests/dtb/test.dtb").to_vec();
    /// let ptr = dtb.as_mut_ptr();
    /// let fdt = unsafe { FdtMut::from_raw(ptr).unwrap() };
    /// ```
    #[expect(
        unsafe_code,
        reason = "Having a methods that reads a Device Tree from a raw pointer is useful for \
        embedded applications, where the binary only gets a pointer to DT from the firmware or \
        a bootloader. The user must ensure it trusts the data."
    )]
    pub unsafe fn from_raw(data: *mut u8) -> Result<Self, FdtParseError> {
        // SAFETY: The caller guarantees that `data` points to a readable FDT
        // header and spans `totalsize` writable bytes when the header is valid.
        unsafe { Self::from_raw_with_options(data, FdtOptions::new()) }
    }
}

impl<B: FdtBuffer> Debug for FdtMut<B> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let slice = self.data.data();
        write!(
            f,
            "FdtMut {{ data: {} bytes at {:?} }}",
            slice.len(),
            slice.as_ptr()
        )
    }
}

/// Formats the device tree as DTS source.
///
/// The exact output may change between minor versions of this library, but it
/// should always be valid DTS.
impl<B: FdtBuffer> Display for FdtMut<B> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(f, "{}", self.as_read_only())
    }
}

impl<'a> From<FdtMut<&'a mut [u8]>> for Fdt<'a> {
    fn from(fdt: FdtMut<&'a mut [u8]>) -> Self {
        let len = fdt.data.data().len();
        Self::new_unchecked(&fdt.data[..len])
    }
}

impl<'a, const N: usize> From<FdtMut<&'a mut [u8; N]>> for Fdt<'a> {
    fn from(fdt: FdtMut<&'a mut [u8; N]>) -> Self {
        let len = fdt.data.data().len();
        Self::new_unchecked(&fdt.data[..len])
    }
}
