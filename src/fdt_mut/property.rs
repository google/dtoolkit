// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use core::fmt;
use core::fmt::{Display, Formatter};
use core::ops::Range;

use zerocopy::{FromBytes, big_endian};

use crate::error::FdtMutError;
use crate::fdt::raw::{CursorState, RawCursor, RawProperty};
use crate::fdt::{FDT_TAGSIZE, Fdt, FdtProperty};
use crate::fdt_mut::FdtMut;
use crate::fdt_mut::buffer::FdtBuffer;
use crate::{Property, ToPropertyValue};

/// A mutable property of a device tree node.
#[derive(Debug)]
pub struct FdtPropertyMut<'a, B: FdtBuffer> {
    data: &'a mut FdtMut<B>,
    raw: RawProperty,
}

impl<'a, B: FdtBuffer> FdtPropertyMut<'a, B> {
    pub(crate) const fn new(data: &'a mut FdtMut<B>, raw: RawProperty) -> Self {
        Self { data, raw }
    }

    pub(crate) fn into_value_mut(self) -> &'a mut [u8] {
        let range = self.value_range();
        &mut self.data.data_mut()[range]
    }
}

impl<B: FdtBuffer> FdtPropertyMut<'_, B> {
    /// Sets the value of the property.
    ///
    /// # Performance
    ///
    /// If the new value is too big to fit into available space, this results in
    /// growing the buffer and shifting the data placed after the property. This
    /// requires time linear in the buffer size.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::Resize`] if growing the buffer is required and it
    /// fails, or if the new value's length or resulting FDT size exceeds
    /// `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using
    /// [`FdtMut::new_unchecked`] or [`FdtMut::from_raw_unchecked`] and the FDT
    /// is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b/c").unwrap();
    /// assert_eq!(node.property("prop").unwrap().value(), b"\0\0\x04\xd2");
    /// node.property_mut("prop").unwrap().set_value(b"foo\0");
    /// assert_eq!(node.property("prop").unwrap().value(), b"foo\0");
    /// ```
    pub fn set_value<T: ToPropertyValue>(&mut self, new_value: T) -> Result<(), FdtMutError> {
        let new_len = new_value.property_value_len();
        self.resize_raw(new_len)?;
        self.data.write_property_value_with_padding(
            &new_value,
            new_len,
            Fdt::align_tag_offset(new_len),
            self.raw.value_offset(),
        );
        Ok(())
    }

    /// Resizes the property value in place to `new_len` bytes and returns a
    /// mutable slice over the value bytes.
    ///
    /// Preserves the first `min(current_len, new_len)` bytes, zeroes newly
    /// added bytes and alignment padding, and replaces freed tag-aligned slots
    /// with `FDT_NOP` when shrinking. Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::Resize`] if growing the buffer fails or if
    /// `new_len` or the resulting FDT size exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    /// use dtoolkit::{Node, Property};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// let mut prop = root.add_property("bootargs", "a").unwrap();
    /// let slot = prop.resize(4).unwrap();
    /// slot[1..].copy_from_slice(b" b\0");
    /// assert_eq!(prop.as_read_only().value_as::<&str>().unwrap(), "a b");
    /// ```
    pub fn resize(&mut self, new_len: usize) -> Result<&mut [u8], FdtMutError> {
        let old_len = self.raw.len() as usize;
        self.resize_raw(new_len)?;
        let value_offset = self.raw.value_offset();
        let preserve_len = old_len.min(new_len);
        let new_padded = Fdt::align_tag_offset(new_len);
        self.data.data_mut()[value_offset + preserve_len..value_offset + new_padded].fill(0);
        Ok(self.value_mut())
    }

    pub(crate) fn reset_zeroed(&mut self, new_len: usize) -> Result<(), FdtMutError> {
        self.resize_raw(new_len)?;
        let value_offset = self.raw.value_offset();
        let new_padded = Fdt::align_tag_offset(new_len);
        self.data.data_mut()[value_offset..value_offset + new_padded].fill(0);
        Ok(())
    }

    fn resize_raw(&mut self, new_len: usize) -> Result<(), FdtMutError> {
        let value_offset = self.raw.value_offset();
        let old_padded = Fdt::align_tag_offset(self.raw.len() as usize);
        let new_padded_u64 = (new_len as u64)
            .checked_next_multiple_of(FDT_TAGSIZE as u64)
            .unwrap_or(u64::MAX);

        if new_padded_u64 > old_padded as u64 {
            let needed_bytes = new_padded_u64 - old_padded as u64;
            let mut after = RawCursor::new(self.raw.next_offset_u32());
            let available_nops = after
                .skip_nops_up_to(
                    self.data.as_read_only(),
                    usize::try_from(needed_bytes).unwrap_or(usize::MAX),
                )
                .expect("Fdt should be valid");

            if (available_nops as u64) < needed_bytes {
                let shift_amount = needed_bytes - available_nops as u64;

                self.data
                    .shift_dt_struct(after.offset(), shift_amount)
                    .map_err(FdtMutError::Resize)?;
            }
        }
        let new_padded = Fdt::align_tag_offset(new_len);
        let new_len_u32 = u32::try_from(new_len).expect("length should fit in u32");

        // Update the length in the FDT property header
        let (len_bytes, _) = <big_endian::U32>::mut_from_prefix(
            &mut self.data.data_mut()[self.raw.offset() + FDT_TAGSIZE..],
        )
        .expect("Fdt should be valid");
        len_bytes.set(new_len_u32);

        if new_padded < old_padded {
            self.data
                .replace_with_nops(value_offset + new_padded, value_offset + old_padded);
        }

        debug_assert!(value_offset + new_len <= self.data.as_read_only().data().len());
        self.raw.set_len(new_len_u32);

        Ok(())
    }

    /// Returns a read only view of this property.
    ///
    /// # Panics
    ///
    /// Panics if the underlying device tree data is invalid.
    #[must_use]
    pub fn as_read_only(&self) -> FdtProperty<'_> {
        self.raw.to_property(self.data.as_read_only())
    }

    const fn value_range(&self) -> Range<usize> {
        let start = self.raw.value_offset();
        start..start + self.raw.len() as usize
    }

    /// Returns a mutable slice over the raw value bytes of this property.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b/c").unwrap();
    /// let mut prop = node.property_mut("prop").unwrap();
    /// prop.value_mut()
    ///     .copy_from_slice(&0xdead_beefu32.to_be_bytes());
    /// assert_eq!(prop.as_read_only().value_as::<u32>(), Ok(0xdead_beef));
    /// ```
    #[must_use]
    pub fn value_mut(&mut self) -> &mut [u8] {
        let range = self.value_range();
        &mut self.data.data_mut()[range]
    }

    /// Removes the property by overwriting its structure with `NOP` tags.
    ///
    /// The memory previously occupied by this property will be replaced with
    /// `NOP` tags, rendering it invisible to Device Tree iterators
    /// without requiring data to be shifted.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b/c").unwrap();
    /// let prop = node.property_mut("prop").unwrap();
    /// prop.remove();
    /// assert!(node.property("prop").is_none());
    /// ```
    pub fn remove(self) {
        self.data
            .replace_with_nops(self.raw.offset(), self.raw.next_offset());
    }
}

/// Formats the property as a line of DTS source, e.g. `model = "foo";`.
///
/// The exact output may change between minor versions of this library, but it
/// should always be a valid DTS property.
impl<B: FdtBuffer> Display for FdtPropertyMut<'_, B> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(f, "{}", self.as_read_only())
    }
}

impl<'a, B: FdtBuffer> Property<'a> for &'a FdtPropertyMut<'_, B> {
    fn name(self) -> &'a str {
        self.as_read_only().name()
    }

    fn value(self) -> &'a [u8] {
        self.as_read_only().value()
    }
}

/// A mutable iterator over the properties of a device tree node.
#[derive(Debug)]
pub struct FdtPropMutIter<'a, B: FdtBuffer> {
    data: &'a mut FdtMut<B>,
    state: CursorState,
}

impl<'a, B: FdtBuffer> FdtPropMutIter<'a, B> {
    pub(super) const fn new(data: &'a mut FdtMut<B>, node_offset: u32) -> Self {
        Self {
            data,
            state: CursorState::Start(node_offset),
        }
    }

    /// Returns the next mutable property.
    ///
    /// # Panics
    ///
    /// Panics if the underlying device tree data is invalid.
    pub fn next(&mut self) -> Option<FdtPropertyMut<'_, B>> {
        let raw = self.state.next_property(self.data.as_read_only())?;
        Some(FdtPropertyMut::new(self.data, raw))
    }
}
