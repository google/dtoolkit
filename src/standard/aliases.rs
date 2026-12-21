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

/// Typed wrapper for an `/aliases` node.
#[derive(Debug, Clone, Copy)]
pub struct Aliases<N> {
    node: N,
}

impl<N> Deref for Aliases<N> {
    type Target = N;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl<N: Display> Display for Aliases<N> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.node.fmt(f)
    }
}

impl<'a, N: Node<'a>> Aliases<N> {
    pub(super) const fn new(node: N) -> Self {
        Self { node }
    }

    /// Returns the target path for the given alias name, if present.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidString`] if the property's value is not
    /// a null-terminated UTF-8 string.
    pub fn get(self, name: &str) -> Result<Option<&'a str>, PropertyError> {
        self.node.property(name).map(Property::value_as).transpose()
    }

    /// Returns an iterator over `(alias, path)` entries in `/aliases`.
    pub fn iter(
        self,
    ) -> impl Iterator<Item = (&'a str, Result<&'a str, PropertyError>)> + use<'a, N> {
        self.node
            .properties()
            .map(|prop| (prop.name(), prop.value_as::<&'a str>()))
    }
}
