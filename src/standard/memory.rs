// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use core::fmt::{self, Display, Formatter};
use core::ops::Deref;

use crate::error::{PropertyError, StandardError};
use crate::fdt::Fdt;
use crate::fdt::FdtNode;
use crate::standard::Reg;
use crate::{Cells, Node, Property};
use crate::Tree;

impl<'a> Fdt<'a> {
    /// Returns an iterator over all `/memory` nodes.
    ///
    /// The Device Tree specification allows multiple memory nodes. This method
    /// returns all memory nodes at the root level (nodes named "memory" or
    /// "memory@*").
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    ///
    /// # let dtb = include_bytes!("../../tests/dtb/test_pretty_print.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let memory_nodes: Vec<_> = fdt.memory_nodes().collect();
    /// assert!(!memory_nodes.is_empty());
    /// ```
    pub fn memory_nodes(self) -> impl Iterator<Item = Memory<FdtNode<'a>>> + 'a {
        self.root().children().filter_map(|node| {
            let name = node.name();
            if name == "memory" || name.starts_with("memory@") {
                Some(Memory { node })
            } else {
                None
            }
        })
    }
}
/// Typed wrapper for a `/memory` node.
#[derive(Debug, Clone, Copy)]
pub struct Memory<N> {
    node: N,
}

impl<N> Deref for Memory<N> {
    type Target = N;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl<N: Display> Display for Memory<N> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.node.fmt(f)
    }
}

impl<'a, N: Node<'a>> Memory<N> {
    pub(super) const fn new(node: N) -> Self {
        Self { node }
    }

    /// Returns the value of the standard `initial-mapped-area` property of the
    /// memory node.
    ///
    /// # Errors
    ///
    /// Returns an error if the size of the value isn't a multiple of 5 cells.
    pub fn initial_mapped_area(
        self,
    ) -> Result<Option<impl Iterator<Item = InitialMappedArea> + use<'a, N>>, PropertyError> {
        if let Some(property) = self.node.property("initial-mapped-area") {
            Ok(Some(
                property
                    .as_prop_encoded_array([2, 2, 1])?
                    .map(InitialMappedArea::from_cells),
            ))
        } else {
            Ok(None)
        }
    }

    /// Returns the value of the standard `hotpluggable` property of the memory
    /// node.
    #[must_use]
    pub fn hotpluggable(self) -> bool {
        self.node.property("hotpluggable").is_some()
    }
}

/// The value of an `initial-mapped-area` property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct InitialMappedArea {
    /// The effective address.
    pub effective_address: u64,
    /// The physical address.
    pub physical_address: u64,
    /// The size of the area.
    pub size: u32,
}

impl InitialMappedArea {
    /// Creates an `InitialMappedArea` from an array of three `Cells` containing
    /// the effective address, physical address and size respectively.
    ///
    /// These `Cells` must contain 2, 2 and 1 cells respectively, or the method
    /// will panic.
    #[expect(
        clippy::unwrap_used,
        reason = "The Cells passed are always the correct size"
    )]
    fn from_cells([ea, pa, size]: [Cells<'_>; 3]) -> Self {
        Self {
            effective_address: ea.to_int().unwrap(),
            physical_address: pa.to_int().unwrap(),
            size: size.to_int().unwrap(),
        }
    }
}

/// Typed wrapper for a `/reserved-memory/*` node.
#[derive(Debug, Clone, Copy)]
pub struct ReservedMemory<N> {
    node: N,
}

impl<N> Deref for ReservedMemory<N> {
    type Target = N;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

impl<N: Display> Display for ReservedMemory<N> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.node.fmt(f)
    }
}

impl<'a, N: Node<'a>> ReservedMemory<N> {
    pub(super) const fn new(node: N) -> Self {
        Self { node }
    }

    /// Returns the value of the standard `size` property of the reserved memory
    /// node, if it is present.
    ///
    /// # Errors
    ///
    /// Returns an error if the value of the property isn't a multiple of 4
    /// bytes long.
    pub fn size(self) -> Result<Option<Cells<'a>>, PropertyError> {
        self.node
            .property("size")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns the value of the standard `alignment` property of the reserved
    /// memory node, if it is present.
    ///
    /// # Errors
    ///
    /// Returns an error if the value of the property isn't a multiple of 4
    /// bytes long.
    pub fn alignment(self) -> Result<Option<Cells<'a>>, PropertyError> {
        self.node
            .property("alignment")
            .map(Property::value_as)
            .transpose()
    }

    /// Returns whether the standard `no-map` property is present.
    pub fn no_map(self) -> bool {
        self.node.property("no-map").is_some()
    }

    /// Returns whether the standard `no-map-fixup` property is present.
    pub fn no_map_fixup(self) -> bool {
        self.node.property("no-map-fixup").is_some()
    }

    /// Returns whether the standard `reusable` property is present.
    pub fn reusable(self) -> bool {
        self.node.property("reusable").is_some()
    }

    /// Returns the value of the standard `alloc-ranges` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the size of the value isn't a multiple of the
    /// expected number of address and size cells.
    pub fn alloc_ranges(
        self,
    ) -> Result<Option<impl Iterator<Item = Reg<'a>> + use<'a, N>>, StandardError> {
        let parent_address_space = self.node.parent_address_space();
        let address_cells = parent_address_space.address_cells as usize;
        let size_cells = parent_address_space.size_cells as usize;
        if let Some(property) = self.node.property("alloc-ranges") {
            Ok(Some(
                property
                    .as_prop_encoded_array([address_cells, size_cells])?
                    .map(Reg::from_cells),
            ))
        } else {
            Ok(None)
        }
    }
}
