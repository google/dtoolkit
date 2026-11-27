// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use core::fmt::{self, Display, Formatter};
use core::ops::Deref;

use crate::error::PropertyError;
use crate::{Node, Property};

/// Typed wrapper for a `/chosen` node.
#[derive(Debug, Clone, Copy)]
pub struct Chosen<N> {
    node: N,
}

impl<N> Deref for Chosen<N> {
    type Target = N;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl<N: Display> Display for Chosen<N> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.node.fmt(f)
    }
}

impl<'a, N: Node<'a>> Chosen<N> {
    pub(super) const fn new(node: N) -> Self {
        Self { node }
    }

    /// Returns the value of the standard `bootargs` property.
    ///
    /// # Errors
    ///
    /// Returns an [`PropertyError::InvalidString`] if the property's value is
    /// not a null-terminated string or contains invalid UTF-8.
    pub fn bootargs(self) -> Result<Option<&'a str>, PropertyError> {
        self.node
            .property("bootargs")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns the value of the standard `stdout-path` property.
    ///
    /// # Errors
    ///
    /// Returns an [`PropertyError::InvalidString`] if the property's value is
    /// not a null-terminated string or contains invalid UTF-8.
    pub fn stdout_path(self) -> Result<Option<&'a str>, PropertyError> {
        self.node
            .property("stdout-path")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns the value of the standard `stdin-path` property.
    ///
    /// # Errors
    ///
    /// Returns an [`PropertyError::InvalidString`] if the property's value is
    /// not a null-terminated string or contains invalid UTF-8.
    pub fn stdin_path(self) -> Result<Option<&'a str>, PropertyError> {
        self.node
            .property("stdin-path")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns the value of the `linux,initrd-start` property, accepting either
    /// a 32-bit or 64-bit big-endian integer.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidLength`] if the property is neither 4
    /// nor 8 bytes long.
    pub fn initrd_start(self) -> Result<Option<u64>, PropertyError> {
        self.node
            .property("linux,initrd-start")
            .map(parse_u32_or_u64)
            .transpose()
    }

    /// Returns the value of the `linux,initrd-end` property, accepting either a
    /// 32-bit or 64-bit big-endian integer.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidLength`] if the property is neither 4
    /// nor 8 bytes long.
    pub fn initrd_end(self) -> Result<Option<u64>, PropertyError> {
        self.node
            .property("linux,initrd-end")
            .map(parse_u32_or_u64)
            .transpose()
    }

    /// Returns the value of the `kaslr-seed` property.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidLength`] if the property is not 8 bytes
    /// long.
    pub fn kaslr_seed(self) -> Result<Option<u64>, PropertyError> {
        self.node
            .property("kaslr-seed")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns the raw bytes of the `rng-seed` property, if present.
    #[must_use]
    pub fn rng_seed(self) -> Option<&'a [u8]> {
        self.node.property("rng-seed").map(Property::value)
    }
}

fn parse_u32_or_u64<'a, P: Property<'a>>(prop: P) -> Result<u64, PropertyError> {
    match prop.value().len() {
        len if len == size_of::<u32>() => prop.value_as::<u32>().map(u64::from),
        len if len == size_of::<u64>() => prop.value_as::<u64>(),
        _ => Err(PropertyError::InvalidLength),
    }
}
