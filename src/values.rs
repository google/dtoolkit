// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Helper types and traits for property value conversions.

#[cfg(feature = "alloc")]
use alloc::ffi::CString;
#[cfg(feature = "alloc")]
use alloc::string::String;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::ffi::CStr;
use core::mem::{size_of, size_of_val};

use zerocopy::{FromBytes, IntoBytes, big_endian};

use crate::Cells;
use crate::error::PropertyError;

/// An iterator over the strings in a device tree property.
#[derive(Debug, Clone)]
pub struct FdtStringListIterator<'a> {
    pub(crate) value: &'a str,
}

impl<'a> FromPropertyValue<'a> for FdtStringListIterator<'a> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        if !value.is_empty() && !value.ends_with(&[0]) {
            return Err(PropertyError::InvalidString);
        }
        let value = core::str::from_utf8(value).map_err(|_| PropertyError::InvalidString)?;
        Ok(Self { value })
    }
}

impl<'a> Iterator for FdtStringListIterator<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let (head, tail) = self.value.split_once('\0')?;
        self.value = tail;
        Some(head)
    }
}

impl core::iter::FusedIterator for FdtStringListIterator<'_> {}

/// An iterator over the prop-encoded-array elements of a device tree property.
#[derive(Debug, Clone)]
pub struct PropEncodedArrayIterator<'a, const N: usize> {
    chunks: core::slice::ChunksExact<'a, u8>,
    fields_cells: [usize; N],
}

impl<'a, const N: usize> PropEncodedArrayIterator<'a, N> {
    pub(crate) fn new(value: &'a [u8], fields_cells: [usize; N]) -> Result<Self, PropertyError> {
        let chunk_cells = fields_cells
            .iter()
            .fold(0u64, |acc, &cells| acc.saturating_add(cells as u64));
        let chunk_bytes = chunk_cells.saturating_mul(size_of::<u32>() as u64);
        if chunk_cells == 0 || !(value.len() as u64).is_multiple_of(chunk_bytes) {
            return Err(PropertyError::PropEncodedArraySizeMismatch {
                size: value.len(),
                chunk: usize::try_from(chunk_cells).unwrap_or(usize::MAX),
            });
        }
        let chunk_bytes = usize::try_from(chunk_bytes).unwrap_or(usize::MAX);
        Ok(Self {
            chunks: value.chunks_exact(chunk_bytes),
            fields_cells,
        })
    }

    pub(crate) fn empty() -> Self {
        #[expect(
            clippy::chunks_exact_to_as_chunks,
            reason = "PropEncodedArrayIterator stores runtime-sized ChunksExact"
        )]
        let chunks = [].chunks_exact(size_of::<u32>());
        Self {
            chunks,
            fields_cells: [0; N],
        }
    }
}

impl<'a, const N: usize> Iterator for PropEncodedArrayIterator<'a, N> {
    type Item = [Cells<'a>; N];

    fn next(&mut self) -> Option<Self::Item> {
        let chunk = self.chunks.next()?;
        let mut cells_slice = <[big_endian::U32]>::ref_from_bytes(chunk)
            .expect("chunk should be a multiple of 4 bytes because of chunks_exact");

        Some(self.fields_cells.map(|field_cells| {
            let field;
            (field, cells_slice) = cells_slice.split_at(field_cells);
            Cells(field)
        }))
    }
}

/// A trait for types that can be parsed from a device tree property value.
pub trait FromPropertyValue<'a>: Sized {
    /// Parses a value of `Self` from a device tree property byte slice.
    ///
    /// # Errors
    ///
    /// Returns a [`PropertyError`] if the byte slice cannot be converted into
    /// `Self`.
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError>;
}

/// A trait for types that can be serialized into a device tree property value.
pub trait ToPropertyValue {
    /// Returns the length in bytes of the serialized property value.
    ///
    /// Implementations must return the same length across repeated calls on the
    /// same value (until mutated) and must match the exact number of bytes
    /// written by [`write_property_value`](Self::write_property_value).
    /// Violating this contract may cause callers to panic or produce a
    /// malformed device tree.
    #[must_use]
    fn property_value_len(&self) -> usize;

    /// Writes the serialized property value into `buffer`.
    ///
    /// # Panics
    ///
    /// The caller must ensure that `buffer.len() == self.property_value_len()`.
    /// May panic if `buffer.len() != self.property_value_len()`.
    fn write_property_value(&self, buffer: &mut [u8]);
}

impl<T: ToPropertyValue + ?Sized> ToPropertyValue for &T {
    fn property_value_len(&self) -> usize {
        (**self).property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        (**self).write_property_value(buffer);
    }
}

impl<'a> FromPropertyValue<'a> for () {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        if value.is_empty() {
            Ok(())
        } else {
            Err(PropertyError::InvalidLength)
        }
    }
}

impl ToPropertyValue for () {
    fn property_value_len(&self) -> usize {
        0
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        assert_eq!(buffer.len(), 0);
    }
}

impl<'a> FromPropertyValue<'a> for &'a [u8] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Ok(value)
    }
}

impl ToPropertyValue for [u8] {
    fn property_value_len(&self) -> usize {
        self.len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(self);
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for [u8; N] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        value.try_into().map_err(|_| PropertyError::InvalidLength)
    }
}

impl<const N: usize> ToPropertyValue for [u8; N] {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for &'a [u8; N] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        value.try_into().map_err(|_| PropertyError::InvalidLength)
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for Vec<u8> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Ok(value.to_vec())
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for Vec<u8> {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl<'a> FromPropertyValue<'a> for u8 {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        match value {
            [b] => Ok(*b),
            _ => Err(PropertyError::InvalidLength),
        }
    }
}

impl ToPropertyValue for u8 {
    fn property_value_len(&self) -> usize {
        size_of::<u8>()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(&[*self]);
    }
}

impl<'a> FromPropertyValue<'a> for u16 {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        value
            .try_into()
            .map(u16::from_be_bytes)
            .map_err(|_| PropertyError::InvalidLength)
    }
}

impl ToPropertyValue for u16 {
    fn property_value_len(&self) -> usize {
        size_of::<u16>()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(&self.to_be_bytes());
    }
}

impl ToPropertyValue for [u16] {
    fn property_value_len(&self) -> usize {
        size_of_val(self)
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        assert_eq!(buffer.len(), self.property_value_len());
        let (chunks, _) = buffer.as_chunks_mut::<{ size_of::<u16>() }>();
        for (chunk, val) in chunks.iter_mut().zip(self) {
            *chunk = val.to_be_bytes();
        }
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for [u16; N] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        let words = <[big_endian::U16] as FromBytes>::ref_from_bytes(value)
            .map_err(|_| PropertyError::InvalidLength)?;
        let arr: &[big_endian::U16; N] =
            words.try_into().map_err(|_| PropertyError::InvalidLength)?;
        Ok(arr.map(big_endian::U16::get))
    }
}

impl<const N: usize> ToPropertyValue for [u16; N] {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for Vec<u16> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        let words = <[big_endian::U16] as FromBytes>::ref_from_bytes(value)
            .map_err(|_| PropertyError::InvalidLength)?;
        Ok(words.iter().map(|w| w.get()).collect())
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for Vec<u16> {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl<'a> FromPropertyValue<'a> for u32 {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        value
            .try_into()
            .map(u32::from_be_bytes)
            .map_err(|_| PropertyError::InvalidLength)
    }
}

impl ToPropertyValue for u32 {
    fn property_value_len(&self) -> usize {
        size_of::<u32>()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(&self.to_be_bytes());
    }
}

impl<'a> FromPropertyValue<'a> for u64 {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        value
            .try_into()
            .map(u64::from_be_bytes)
            .map_err(|_| PropertyError::InvalidLength)
    }
}

impl ToPropertyValue for u64 {
    fn property_value_len(&self) -> usize {
        size_of::<u64>()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(&self.to_be_bytes());
    }
}

impl<'a> FromPropertyValue<'a> for &'a CStr {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        CStr::from_bytes_with_nul(value).map_err(|_| PropertyError::InvalidString)
    }
}

impl ToPropertyValue for CStr {
    fn property_value_len(&self) -> usize {
        self.to_bytes_with_nul().len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(self.to_bytes_with_nul());
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for CString {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        <&CStr>::from_property_value(value).map(CString::from)
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for CString {
    fn property_value_len(&self) -> usize {
        self.as_c_str().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_c_str().write_property_value(buffer);
    }
}

impl<'a> FromPropertyValue<'a> for &'a str {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        <&CStr>::from_property_value(value)?
            .to_str()
            .map_err(|_| PropertyError::InvalidString)
    }
}

impl ToPropertyValue for str {
    fn property_value_len(&self) -> usize {
        self.len() + 1
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        let len = self.len();
        buffer[..len].copy_from_slice(self.as_bytes());
        buffer[len] = 0;
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for String {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        <&str>::from_property_value(value).map(String::from)
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for String {
    fn property_value_len(&self) -> usize {
        self.as_str().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_str().write_property_value(buffer);
    }
}

impl ToPropertyValue for [u32] {
    fn property_value_len(&self) -> usize {
        size_of_val(self)
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        assert_eq!(buffer.len(), self.property_value_len());
        let (chunks, _) = buffer.as_chunks_mut::<{ size_of::<u32>() }>();
        for (chunk, val) in chunks.iter_mut().zip(self) {
            *chunk = val.to_be_bytes();
        }
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for [u32; N] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Cells::from_property_value(value)?.exactly()
    }
}

impl<const N: usize> ToPropertyValue for [u32; N] {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for Vec<u32> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Ok(Cells::from_property_value(value)?
            .0
            .iter()
            .map(|c| c.get())
            .collect())
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for Vec<u32> {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl ToPropertyValue for [u64] {
    fn property_value_len(&self) -> usize {
        size_of_val(self)
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        assert_eq!(buffer.len(), self.property_value_len());
        let (chunks, _) = buffer.as_chunks_mut::<{ size_of::<u64>() }>();
        for (chunk, val) in chunks.iter_mut().zip(self) {
            *chunk = val.to_be_bytes();
        }
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for [u64; N] {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        let arr = <[big_endian::U64; N] as FromBytes>::ref_from_bytes(value)
            .map_err(|_| PropertyError::InvalidLength)?;
        Ok(arr.map(big_endian::U64::get))
    }
}

impl<const N: usize> ToPropertyValue for [u64; N] {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for Vec<u64> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        let slice = <[big_endian::U64] as FromBytes>::ref_from_bytes(value)
            .map_err(|_| PropertyError::InvalidLength)?;
        Ok(slice.iter().map(|v| v.get()).collect())
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for Vec<u64> {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl ToPropertyValue for [&str] {
    fn property_value_len(&self) -> usize {
        // `[&str]` may contain the same string multiple times, so the sum of
        // the lengths may exceed `usize` without exceeding the available
        // memory.
        self.iter()
            .fold(0usize, |acc, s| acc.saturating_add(s.property_value_len()))
    }

    fn write_property_value(&self, mut buffer: &mut [u8]) {
        for s in self {
            let len = s.property_value_len();
            s.write_property_value(&mut buffer[..len]);
            buffer = &mut buffer[len..];
        }
    }
}

#[cfg(feature = "alloc")]
impl<'a> FromPropertyValue<'a> for Vec<&'a str> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Ok(FdtStringListIterator::from_property_value(value)?.collect())
    }
}

#[cfg(feature = "alloc")]
impl ToPropertyValue for Vec<&str> {
    fn property_value_len(&self) -> usize {
        self.as_slice().property_value_len()
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        self.as_slice().write_property_value(buffer);
    }
}

impl<'a> FromPropertyValue<'a> for Cells<'a> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        let cells = <[big_endian::U32] as FromBytes>::ref_from_bytes(value)
            .map_err(|_| PropertyError::InvalidLength)?;
        Ok(Self(cells))
    }
}

impl ToPropertyValue for Cells<'_> {
    fn property_value_len(&self) -> usize {
        size_of_val(self.0)
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.copy_from_slice(self.0.as_bytes());
    }
}

/// Decodes a property whose value is a sequence of `N`-cell `u32` tuples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tuples<'a, const N: usize>(&'a [[big_endian::U32; N]]);

impl<'a, const N: usize> Tuples<'a, N> {
    pub(crate) fn from_cells(cells: Cells<'a>) -> Result<Self, PropertyError> {
        if N == 0 || !cells.0.len().is_multiple_of(N) {
            return Err(PropertyError::PropEncodedArraySizeMismatch {
                size: size_of_val(cells.0),
                chunk: N,
            });
        }
        let (chunks, remainder) = cells.0.as_chunks::<N>();
        debug_assert_eq!(remainder.len(), 0);
        Ok(Self(chunks))
    }

    /// Returns the number of `N`-cell tuples.
    #[must_use]
    pub const fn len(self) -> usize {
        self.0.len()
    }

    /// Returns `true` if there are no tuples.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// Returns the `N`-cell tuple at `index`, or `None` if out of bounds.
    #[must_use]
    pub fn get(self, index: usize) -> Option<[u32; N]> {
        self.0
            .get(index)
            .map(|chunk| chunk.map(big_endian::U32::get))
    }

    /// Returns an iterator over the decoded `[u32; N]` tuples.
    #[must_use]
    pub fn iter(self) -> TupleIter<'a, N> {
        TupleIter(self.0.iter())
    }
}

impl<'a, const N: usize> FromPropertyValue<'a> for Tuples<'a, N> {
    fn from_property_value(value: &'a [u8]) -> Result<Self, PropertyError> {
        Cells::from_property_value(value)?.tuples()
    }
}

impl<'a, const N: usize> IntoIterator for Tuples<'a, N> {
    type Item = [u32; N];
    type IntoIter = TupleIter<'a, N>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// An iterator over `[u32; N]` tuples yielded by [`Tuples`].
#[derive(Debug, Clone)]
pub struct TupleIter<'a, const N: usize>(core::slice::Iter<'a, [big_endian::U32; N]>);

impl<const N: usize> Iterator for TupleIter<'_, N> {
    type Item = [u32; N];

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|chunk| chunk.map(big_endian::U32::get))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<const N: usize> DoubleEndedIterator for TupleIter<'_, N> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0
            .next_back()
            .map(|chunk| chunk.map(big_endian::U32::get))
    }
}

impl<const N: usize> ExactSizeIterator for TupleIter<'_, N> {}
impl<const N: usize> core::iter::FusedIterator for TupleIter<'_, N> {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prop_encoded_array_zero_cells() {
        assert_eq!(
            PropEncodedArrayIterator::new(&[], [0, 0]).unwrap_err(),
            PropertyError::PropEncodedArraySizeMismatch { size: 0, chunk: 0 }
        );
        assert_eq!(
            PropEncodedArrayIterator::new(&[1, 2, 3, 4], [0, 0, 0]).unwrap_err(),
            PropertyError::PropEncodedArraySizeMismatch { size: 4, chunk: 0 }
        );
    }

    #[test]
    fn prop_encoded_array_cells_overflow() {
        let quarter_plus_one = (usize::MAX / size_of::<u32>()) + 1;
        assert_eq!(
            PropEncodedArrayIterator::new(&[], [quarter_plus_one, 0])
                .unwrap()
                .count(),
            0
        );
        assert_eq!(
            PropEncodedArrayIterator::new(&[1, 2, 3, 4], [quarter_plus_one, 0]).unwrap_err(),
            PropertyError::PropEncodedArraySizeMismatch {
                size: 4,
                chunk: quarter_plus_one,
            }
        );
        assert_eq!(
            PropEncodedArrayIterator::new(&[1, 2, 3, 4], [usize::MAX, 1]).unwrap_err(),
            PropertyError::PropEncodedArraySizeMismatch {
                size: 4,
                chunk: usize::MAX,
            }
        );
    }

    #[test]
    fn u32_array_invalid_length() {
        let bytes = [0, 0, 0, 1, 0, 0, 0, 2, 0]; // 9 bytes, not 8
        assert_eq!(
            <[u32; 2]>::from_property_value(&bytes),
            Err(PropertyError::InvalidLength)
        );
        let short_bytes = [0, 0, 0, 1]; // 4 bytes, needed 8
        assert_eq!(
            <[u32; 2]>::from_property_value(&short_bytes),
            Err(PropertyError::InvalidLength)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn u32_vec_invalid_length() {
        let bytes = [0, 0, 0, 1, 0]; // 5 bytes, not multiple of 4
        assert_eq!(
            <Vec<u32>>::from_property_value(&bytes),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn u8_conversions() {
        let raw = [1u8, 2, 3, 4];
        let mut buf = [0u8; 4];
        raw.write_property_value(&mut buf);
        assert_eq!(buf, raw);
        assert_eq!(raw.property_value_len(), 4);

        let slice: &[u8] = &buf;
        assert_eq!(slice.property_value_len(), 4);
        let mut slice_buf = [0u8; 4];
        slice.write_property_value(&mut slice_buf);
        assert_eq!(slice_buf, raw);
        assert_eq!(<&[u8]>::from_property_value(&buf).unwrap(), &raw[..]);

        let arr: [u8; 4] = FromPropertyValue::from_property_value(&buf).unwrap();
        assert_eq!(arr, raw);
        let arr_ref: &[u8; 4] = FromPropertyValue::from_property_value(&buf).unwrap();
        assert_eq!(arr_ref, &raw);
    }

    #[test]
    fn integer_conversions() {
        let val32: u32 = 0x1234_5678;
        assert_eq!(val32.property_value_len(), 4);
        let mut val32_buf = [0u8; 4];
        val32.write_property_value(&mut val32_buf);
        assert_eq!(val32_buf, [0x12, 0x34, 0x56, 0x78]);

        let val64: u64 = 0x1122_3344_5566_7788;
        assert_eq!(val64.property_value_len(), 8);
        let mut val64_buf = [0u8; 8];
        val64.write_property_value(&mut val64_buf);
        assert_eq!(val64_buf, [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
    }

    #[test]
    fn unit_conversions() {
        assert_eq!(().property_value_len(), 0);
        let mut buf = [];
        ().write_property_value(&mut buf);

        assert_eq!(<()>::from_property_value(&buf), Ok(()));
        assert_eq!(
            <()>::from_property_value(&[0]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn u32_conversions() {
        let u32_slice: &[u32] = &[0x11, 0x22];
        assert_eq!(u32_slice.property_value_len(), 8);
        let mut u32_slice_buf = [0u8; 8];
        u32_slice.write_property_value(&mut u32_slice_buf);
        assert_eq!(u32_slice_buf, [0, 0, 0, 0x11, 0, 0, 0, 0x22]);

        let u32_arr: [u32; 2] = [0x11, 0x22];
        assert_eq!(u32_arr.property_value_len(), 8);
        let mut u32_arr_buf = [0u8; 8];
        u32_arr.write_property_value(&mut u32_arr_buf);
        assert_eq!(u32_arr_buf, [0, 0, 0, 0x11, 0, 0, 0, 0x22]);
        let decoded_arr: [u32; 2] = FromPropertyValue::from_property_value(&u32_arr_buf).unwrap();
        assert_eq!(decoded_arr, u32_arr);
    }

    #[test]
    fn u64_conversions() {
        let expected = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16,
            0x17, 0x18,
        ];
        let u64_slice: &[u64] = &[0x0102_0304_0506_0708, 0x1112_1314_1516_1718];
        assert_eq!(u64_slice.property_value_len(), 16);
        let mut slice_buf = [0u8; 16];
        u64_slice.write_property_value(&mut slice_buf);
        assert_eq!(slice_buf, expected);

        let u64_arr: [u64; 2] = [0x0102_0304_0506_0708, 0x1112_1314_1516_1718];
        assert_eq!(u64_arr.property_value_len(), 16);
        let mut arr_buf = [0u8; 16];
        u64_arr.write_property_value(&mut arr_buf);
        assert_eq!(arr_buf, expected);

        let decoded_arr: [u64; 2] = FromPropertyValue::from_property_value(&arr_buf).unwrap();
        assert_eq!(decoded_arr, u64_arr);
        assert_eq!(
            <[u64; 2]>::from_property_value(&arr_buf[..8]),
            Err(PropertyError::InvalidLength)
        );
        assert_eq!(
            <[u64; 2]>::from_property_value(&[0u8; 17]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn cstr_conversions() {
        let cstr = c"hello";
        assert_eq!(cstr.property_value_len(), 6);
        let mut buf = [0u8; 6];
        cstr.write_property_value(&mut buf);
        assert_eq!(&buf, b"hello\0");
        assert_eq!(<&CStr>::from_property_value(&buf), Ok(cstr));

        // Non-UTF-8 bytes are still valid C strings.
        assert_eq!(
            <&CStr>::from_property_value(b"\xff\0").unwrap().to_bytes(),
            b"\xff"
        );
        assert_eq!(<&CStr>::from_property_value(b"\0"), Ok(c""));

        for invalid in [b"".as_slice(), b"hello", b"foo\0bar\0", b"\0\0"] {
            assert_eq!(
                <&CStr>::from_property_value(invalid),
                Err(PropertyError::InvalidString)
            );
        }
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn cstring_conversions() {
        let cstring = CString::from(c"hello");
        assert_eq!(cstring.property_value_len(), 6);
        let mut buf = [0u8; 6];
        cstring.write_property_value(&mut buf);
        assert_eq!(&buf, b"hello\0");
        assert_eq!(CString::from_property_value(&buf), Ok(cstring));

        for invalid in [b"".as_slice(), b"hello", b"foo\0bar\0"] {
            assert_eq!(
                CString::from_property_value(invalid),
                Err(PropertyError::InvalidString)
            );
        }
    }

    #[test]
    fn str_rejects_inner_nul_and_invalid_values() {
        assert_eq!(<&str>::from_property_value(b"\0"), Ok(""));
        assert_eq!(<&str>::from_property_value(b"hello\0"), Ok("hello"));

        for invalid in [b"".as_slice(), b"hello", b"foo\0bar\0", b"\0\0", b"\xff\0"] {
            assert_eq!(
                <&str>::from_property_value(invalid),
                Err(PropertyError::InvalidString)
            );
            #[cfg(feature = "alloc")]
            assert_eq!(
                String::from_property_value(invalid),
                Err(PropertyError::InvalidString)
            );
        }
    }

    #[test]
    fn str_slice_conversions() {
        let str_list: &[&str] = &["abc", "def"];
        assert_eq!(str_list.property_value_len(), 8);
        let mut str_list_buf = [0u8; 8];
        str_list.write_property_value(&mut str_list_buf);
        assert_eq!(&str_list_buf, b"abc\0def\0");
    }

    #[test]
    fn string_list_validates_trailing_nul_and_utf8() {
        let mut empty = FdtStringListIterator::from_property_value(b"").unwrap();
        assert_eq!(empty.next(), None);
        assert_eq!(empty.next(), None);

        let mut single_empty = FdtStringListIterator::from_property_value(b"\0").unwrap();
        assert_eq!(single_empty.next(), Some(""));
        assert_eq!(single_empty.next(), None);

        let mut list = FdtStringListIterator::from_property_value(b"a\0\0b\0").unwrap();
        assert_eq!(list.next(), Some("a"));
        assert_eq!(list.next(), Some(""));
        assert_eq!(list.next(), Some("b"));
        assert_eq!(list.next(), None);

        for invalid in [
            b"foo".as_slice(),
            b"foo\0bar",
            b"\xff\0",
            b"foo\0\xff\0bar\0",
        ] {
            assert_eq!(
                FdtStringListIterator::from_property_value(invalid).unwrap_err(),
                PropertyError::InvalidString
            );
            #[cfg(feature = "alloc")]
            assert_eq!(
                Vec::<&str>::from_property_value(invalid),
                Err(PropertyError::InvalidString)
            );
        }
    }

    #[test]
    fn cells_conversions() {
        let cells_be = [big_endian::U32::new(0x10), big_endian::U32::new(0x20)];
        let cells = Cells(&cells_be);
        assert_eq!(cells.property_value_len(), 8);
        let mut cells_buf = [0u8; 8];
        cells.write_property_value(&mut cells_buf);
        assert_eq!(cells_buf, [0, 0, 0, 0x10, 0, 0, 0, 0x20]);
        let decoded_cells = Cells::from_property_value(&cells_buf).unwrap();
        assert_eq!(decoded_cells, cells);
        assert_eq!(cells.to_int::<u64>(), Ok(0x10_0000_0020));
    }

    #[test]
    fn u8_scalar_conversions() {
        let mut b1 = [0u8; 1];
        0xabu8.write_property_value(&mut b1);
        assert_eq!(b1, [0xab]);
        assert_eq!(u8::from_property_value(&b1), Ok(0xab));
        assert_eq!(
            u8::from_property_value(&[]),
            Err(PropertyError::InvalidLength)
        );
        assert_eq!(
            u8::from_property_value(&[1, 2]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn u16_scalar_conversions() {
        let mut b2 = [0u8; 2];
        0x1234u16.write_property_value(&mut b2);
        assert_eq!(b2, [0x12, 0x34]);
        assert_eq!(u16::from_property_value(&b2), Ok(0x1234));
        assert_eq!(
            u16::from_property_value(&[1]),
            Err(PropertyError::InvalidLength)
        );
        assert_eq!(
            u16::from_property_value(&[1, 2, 3]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn u16_array_conversions() {
        let u16_arr = [0x0102u16, 0x0304];
        assert_eq!(u16_arr.property_value_len(), 4);
        let mut b4 = [0u8; 4];
        u16_arr.write_property_value(&mut b4);
        assert_eq!(b4, [0x01, 0x02, 0x03, 0x04]);
        assert_eq!(<[u16; 2]>::from_property_value(&b4), Ok(u16_arr));
        assert_eq!(
            <[u16; 2]>::from_property_value(&[0x01, 0x02, 0x03]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn vec_u16_conversions() {
        let v = alloc::vec![0x1122u16, 0x3344];
        let mut vb = [0u8; 4];
        v.write_property_value(&mut vb);
        assert_eq!(Vec::<u16>::from_property_value(&vb), Ok(v));
        assert_eq!(
            Vec::<u16>::from_property_value(&[1, 2, 3]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn cells_inspection_and_u64_decoders() {
        let raw = [0x1122_3344u32, 0x5566_7788, 0x99aa_bbcc, 0xddee_ff00];
        let mut bytes = [0u8; 16];
        raw.write_property_value(&mut bytes);
        let cells = Cells::from_property_value(&bytes).unwrap();

        assert_eq!(cells.len(), 4);
        assert!(!cells.is_empty());
        assert_eq!(cells.get(0), Some(0x1122_3344));
        assert_eq!(cells.get(3), Some(0xddee_ff00));
        assert_eq!(cells.get(4), None);

        let mut it = cells.iter();
        assert_eq!(it.len(), 4);
        assert_eq!(it.next(), Some(0x1122_3344));
        assert_eq!(it.next_back(), Some(0xddee_ff00));

        assert_eq!(cells.u64_lo_hi(0), Some(0x5566_7788_1122_3344));
        assert_eq!(cells.u64_lo_hi(3), None);
        assert_eq!(cells.u64_lo_hi(usize::MAX), None);
    }

    #[test]
    fn tuples_cell_decoder() {
        let raw = [0x1122_3344u32, 0x5566_7788, 0x99aa_bbcc, 0xddee_ff00];
        let mut bytes = [0u8; 16];
        raw.write_property_value(&mut bytes);

        let tuples = Tuples::<2>::from_property_value(&bytes).unwrap();
        assert_eq!(tuples.len(), 2);
        assert!(!tuples.is_empty());
        assert_eq!(tuples.get(0), Some([0x1122_3344, 0x5566_7788]));
        assert_eq!(tuples.get(1), Some([0x99aa_bbcc, 0xddee_ff00]));
        assert_eq!(tuples.get(2), None);

        let mut it = tuples.into_iter();
        assert_eq!(it.len(), 2);
        assert_eq!(it.next_back(), Some([0x99aa_bbcc, 0xddee_ff00]));
        assert_eq!(it.next(), Some([0x1122_3344, 0x5566_7788]));
        assert_eq!(it.next(), None);

        // zero-width tuples never panic, even on empty input
        assert_eq!(
            Tuples::<0>::from_property_value(&[]),
            Err(PropertyError::PropEncodedArraySizeMismatch { size: 0, chunk: 0 })
        );
        assert_eq!(
            Tuples::<0>::from_property_value(&bytes),
            Err(PropertyError::PropEncodedArraySizeMismatch { size: 16, chunk: 0 })
        );
        assert_eq!(
            Tuples::<3>::from_property_value(&bytes),
            Err(PropertyError::PropEncodedArraySizeMismatch { size: 16, chunk: 3 })
        );
        assert_eq!(
            Tuples::<2>::from_property_value(&[1, 2, 3]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[test]
    fn cells_between_bounds() {
        let raw = [0x1122_3344u32, 0x5566_7788, 0x99aa_bbcc, 0xddee_ff00];
        let mut bytes = [0u8; 16];
        raw.write_property_value(&mut bytes);
        let cells = Cells::from_property_value(&bytes).unwrap();

        assert_eq!(cells.between(2, 4), Ok(cells));
        assert_eq!(cells.between(5, 8), Err(PropertyError::InvalidLength));
        // inverted bounds return Err without panicking
        assert_eq!(cells.between(4, 2), Err(PropertyError::InvalidLength));
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn vec_u8_conversions() {
        let vec_u8 = alloc::vec![1u8, 2, 3];
        assert_eq!(vec_u8.property_value_len(), 3);
        let mut vec_u8_buf = [0u8; 3];
        vec_u8.write_property_value(&mut vec_u8_buf);
        assert_eq!(vec_u8_buf, [1, 2, 3]);
        let decoded_vec_u8: Vec<u8> = FromPropertyValue::from_property_value(&vec_u8_buf).unwrap();
        assert_eq!(decoded_vec_u8, vec_u8);
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn string_conversions() {
        let string = String::from("hello");
        assert_eq!(string.property_value_len(), 6);
        let mut str_buf = [0u8; 6];
        string.write_property_value(&mut str_buf);
        assert_eq!(&str_buf, b"hello\0");
        let decoded_string: String = FromPropertyValue::from_property_value(&str_buf).unwrap();
        assert_eq!(decoded_string, string);
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn vec_u32_conversions() {
        let vec_u32 = alloc::vec![0x10, 0x20];
        assert_eq!(vec_u32.property_value_len(), 8);
        let mut vec_u32_buf = [0u8; 8];
        vec_u32.write_property_value(&mut vec_u32_buf);
        assert_eq!(vec_u32_buf, [0, 0, 0, 0x10, 0, 0, 0, 0x20]);
        let decoded_vec_u32: Vec<u32> =
            FromPropertyValue::from_property_value(&vec_u32_buf).unwrap();
        assert_eq!(decoded_vec_u32, vec_u32);
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn vec_u64_conversions() {
        let vec_u64 = alloc::vec![0x0102_0304_0506_0708u64, 0x1112_1314_1516_1718];
        assert_eq!(vec_u64.property_value_len(), 16);
        let mut buf = [0u8; 16];
        vec_u64.write_property_value(&mut buf);
        assert_eq!(
            buf,
            [
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16,
                0x17, 0x18,
            ]
        );

        let decoded: Vec<u64> = FromPropertyValue::from_property_value(&buf).unwrap();
        assert_eq!(decoded, vec_u64);
        assert_eq!(
            <Vec<u64>>::from_property_value(&buf[..9]),
            Err(PropertyError::InvalidLength)
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn vec_str_conversions() {
        let vec_str = alloc::vec!["foo", "bar"];
        assert_eq!(vec_str.property_value_len(), 8);
        let mut vec_str_buf = [0u8; 8];
        vec_str.write_property_value(&mut vec_str_buf);
        assert_eq!(&vec_str_buf, b"foo\0bar\0");
        let decoded_vec_str: Vec<&str> =
            FromPropertyValue::from_property_value(&vec_str_buf).unwrap();
        assert_eq!(decoded_vec_str, vec_str);
    }

    #[cfg(all(feature = "alloc", target_pointer_width = "32"))]
    #[test]
    fn str_slice_property_value_len_overflow_saturates() {
        const ENTRY_SERIALIZED_LEN: usize = 1 << 20;
        const DUPLICATE_COUNT: usize = (usize::MAX / ENTRY_SERIALIZED_LEN) + 1;
        let chunk = "a".repeat(ENTRY_SERIALIZED_LEN - 1);
        let list = alloc::vec![chunk.as_str(); DUPLICATE_COUNT];
        assert_eq!(list.as_slice().property_value_len(), usize::MAX);
    }

    #[cfg(all(feature = "alloc", target_pointer_width = "32"))]
    #[test]
    fn vec_str_property_value_len_overflow_saturates() {
        const ENTRY_SERIALIZED_LEN: usize = 1 << 20;
        const DUPLICATE_COUNT: usize = (usize::MAX / ENTRY_SERIALIZED_LEN) + 1;
        let chunk = "a".repeat(ENTRY_SERIALIZED_LEN - 1);
        let list = alloc::vec![chunk.as_str(); DUPLICATE_COUNT];
        assert_eq!(list.property_value_len(), usize::MAX);
    }
}
