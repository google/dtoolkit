// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A read-only API for inspecting a device tree property.

use core::fmt::{self, Display, Formatter, Write};
use core::mem::size_of;

use super::Fdt;
use super::raw::{CursorState, RawFdt, RawProperty};
use crate::Property;
use crate::util::write_indent;

/// A property of a device tree node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FdtProperty<'a> {
    pub(crate) name: &'a str,
    pub(crate) value: &'a [u8],
}

impl<'a> Property<'a> for FdtProperty<'a> {
    fn name(self) -> &'a str {
        self.name
    }

    fn value(self) -> &'a [u8] {
        self.value
    }
}

impl<'a> FdtProperty<'a> {
    pub(crate) fn from_raw(raw: RawProperty, fdt: RawFdt<'a>) -> Self {
        Self {
            name: raw.name(fdt),
            value: raw.value(fdt),
        }
    }
}

impl FdtProperty<'_> {
    pub(crate) fn fmt(&self, f: &mut Formatter, indent: usize) -> fmt::Result {
        write_indent(f, indent)?;
        write!(f, "{}", self.name)?;

        if self.value.is_empty() {
            writeln!(f, ";")?;
            return Ok(());
        }

        let is_printable = self
            .value
            .iter()
            .all(|&ch| ch.is_ascii_graphic() || ch == b' ' || ch == 0);
        let has_empty = self.value.windows(2).any(|window| window == [0, 0]);
        if is_printable && self.value.ends_with(&[0]) && !has_empty {
            let mut strings = (*self)
                .value_as::<crate::values::FdtStringListIterator>()
                .map_err(|_| fmt::Error)?;
            if let Some(first) = strings.next() {
                write!(f, " = \"{}\"", EscapedStr(first))?;
                for s in strings {
                    write!(f, ", \"{}\"", EscapedStr(s))?;
                }
                writeln!(f, ";")?;
                return Ok(());
            }
        }

        if self.value.len().is_multiple_of(size_of::<u32>()) {
            write!(f, " = <")?;
            let (chunks, remainder) = self.value.as_chunks::<{ size_of::<u32>() }>();
            debug_assert_eq!(remainder, []);
            for (i, chunk) in chunks.iter().enumerate() {
                if i > 0 {
                    write!(f, " ")?;
                }
                let val = u32::from_be_bytes(*chunk);
                write!(f, "0x{val:02x}")?;
            }
            writeln!(f, ">;")?;
        } else {
            write!(f, " = [")?;
            for (i, byte) in self.value.iter().enumerate() {
                if i > 0 {
                    write!(f, " ")?;
                }
                write!(f, "{byte:02x}")?;
            }
            writeln!(f, "];")?;
        }

        Ok(())
    }
}

/// Formats the property as a line of DTS source, e.g. `model = "foo";`.
///
/// The exact output may change between minor versions of this library, but it
/// should always be a valid DTS property.
impl Display for FdtProperty<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.fmt(f, 0)
    }
}

/// Displays a string with `"` and `\` escaped, so it can be put inside a DTS
/// string literal.
struct EscapedStr<'a>(&'a str);

impl Display for EscapedStr<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        for ch in self.0.chars() {
            if matches!(ch, '"' | '\\') {
                f.write_char('\\')?;
            }
            f.write_char(ch)?;
        }
        Ok(())
    }
}

/// An iterator over the properties of a device tree node.
#[derive(Debug, Clone)]
pub struct FdtPropIter<'a> {
    fdt: Fdt<'a>,
    state: CursorState,
}

impl<'a> FdtPropIter<'a> {
    pub(crate) const fn new(fdt: Fdt<'a>, node_offset: u32) -> Self {
        Self {
            fdt,
            state: CursorState::Start(node_offset),
        }
    }
}

impl<'a> Iterator for FdtPropIter<'a> {
    type Item = FdtProperty<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let raw = self.fdt.raw;
        self.state
            .next_property(raw)
            .map(|p| FdtProperty::from_raw(p, raw))
    }
}

impl core::iter::FusedIterator for FdtPropIter<'_> {}
