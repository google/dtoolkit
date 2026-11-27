// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A read-only API for inspecting a device tree node.

use core::fmt::{self, Display, Formatter};

use super::Fdt;
use crate::Node;
use crate::error::StandardError;
use crate::fdt::event::FdtEventIter;
use crate::fdt::property::{FdtPropIter, FdtProperty};
use crate::fdt::raw::RawCursor;
use crate::standard::{AddressRangeKind, AddressSpaceProperties, AddressSpaceTracker};
use crate::util::write_indent;

/// A node in a flattened device tree.
#[derive(Debug, Clone, Copy)]
pub struct FdtNode<'a> {
    pub(crate) fdt: Fdt<'a>,
    pub(crate) offset: u32,
    /// The `#address-cells` and `#size-cells` properties of this node's parent
    /// node.
    pub(crate) parent_address_space: AddressSpaceProperties,
}

impl<'a> Node<'a> for FdtNode<'a> {
    type Property = FdtProperty<'a>;
    type Properties = FdtPropIter<'a>;
    type Children = private::FdtChildIter<'a>;

    /// Returns the name of this node.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    fn name(self) -> &'a str {
        RawCursor::new(self.offset)
            .enter_node(self.fdt)
            .expect("Fdt should be valid")
            .name(self.fdt)
    }

    fn properties(self) -> FdtPropIter<'a> {
        FdtPropIter::new(self.fdt, self.offset)
    }

    /// Returns an iterator over the children of this node.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid.
    fn children(self) -> private::FdtChildIter<'a> {
        let (address_space, first_child) = self.address_space_and_first_child();
        private::FdtChildIter::from_first_child(self.fdt, first_child.offset_u32(), address_space)
    }

    fn parent_address_space(self) -> AddressSpaceProperties {
        self.parent_address_space
    }
}

impl<'a> FdtNode<'a> {
    pub(crate) fn new(fdt: Fdt<'a>, offset: u32) -> Self {
        Self {
            fdt,
            offset,
            parent_address_space: AddressSpaceProperties::default(),
        }
    }

    /// Reads `#address-cells` and `#size-cells` while advancing past all
    /// properties to the node's first child (or `FDT_END_NODE`) in one pass.
    pub(crate) fn address_space_and_first_child(self) -> (AddressSpaceProperties, RawCursor) {
        let mut cursor = RawCursor::node_body(self.fdt, self.offset).expect("Fdt should be valid");
        let mut tracker = AddressSpaceTracker::default();
        while let Some(prop) = cursor.next_property(self.fdt).expect("Fdt should be valid") {
            if !tracker.is_complete() {
                let name = self
                    .fdt
                    .string_bytes(prop.nameoff() as usize)
                    .expect("Fdt should be valid");
                tracker.observe(name, prop.value(self.fdt));
            }
        }
        (tracker.finish(), cursor)
    }

    /// Returns the byte offset of this node's `FDT_BEGIN_NODE` tag relative to
    /// the start of the `dt_struct` block.
    ///
    /// This matches the node offset representation used by `libfdt` (where the
    /// root node `/` is at offset `0` when not preceded by `FDT_NOP` tags).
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
    /// # let dtb = include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// assert_eq!(fdt.root().offset(), 0);
    ///
    /// let node = fdt.find_node("/a/b/c").unwrap();
    /// let by_offset = fdt.node_at_offset(node.offset()).unwrap();
    /// assert_eq!(by_offset.name(), "c");
    /// ```
    #[must_use]
    pub fn offset(self) -> usize {
        self.offset as usize - self.fdt.header().off_dt_struct() as usize
    }

    /// Returns an iterator over the events in the structure block of the
    /// device tree that belong to this node: the start of a node, a property,
    /// and the end of a node.
    ///
    /// This walks the subtree of this node in a single pass, in depth-first
    /// order, following the flat layout of the structure block. A node's
    /// events are its [`FdtEvent::BeginNode`], one [`FdtEvent::Property`] for
    /// each of its properties, the events of each of its children, and its
    /// [`FdtEvent::EndNode`]. The first event is the start of this node, and
    /// the last one is its end. Each `BeginNode` and `EndNode` carries the
    /// depth of its node below this node, which is 0 for this node itself.
    ///
    /// The events do not carry an [`FdtNode`], because an `FdtNode` needs the
    /// `#address-cells` and `#size-cells` properties of its parent, which a
    /// single pass without memory allocation cannot provide. The `offset` of
    /// [`FdtEvent::BeginNode`] can be passed to [`Fdt::node_at_offset`] to
    /// get the node (in linear time).
    ///
    /// # Performance
    ///
    /// Iterating over all the events runs in time linear in the size of the
    /// subtree in the structure block and does not allocate memory. In
    /// contrast, visiting every node through [`Node::children`] recursively
    /// takes time quadratic in the depth of the tree, because finding the
    /// next sibling of a node requires walking through the entire subtree of
    /// that node.
    ///
    /// # Panics
    ///
    /// Panics if the [`Fdt`] structure was constructed using
    /// [`Fdt::new_unchecked`] or [`Fdt::from_raw_unchecked`] and the FDT is not
    /// valid, for example if an `FDT_END` token comes before the end of this
    /// node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Tree;
    /// use dtoolkit::fdt::{Fdt, FdtEvent};
    ///
    /// # let dtb = include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/a/b").unwrap();
    ///
    /// let nodes: Vec<_> = node
    ///     .events()
    ///     .filter_map(|event| match event {
    ///         FdtEvent::BeginNode { name, depth, .. } => Some((depth, name)),
    ///         _ => None,
    ///     })
    ///     .collect();
    /// assert_eq!(nodes, [(0, "b"), (1, "c")]);
    /// ```
    ///
    /// [`FdtEvent::BeginNode`]: super::FdtEvent::BeginNode
    /// [`FdtEvent::Property`]: super::FdtEvent::Property
    /// [`FdtEvent::EndNode`]: super::FdtEvent::EndNode
    #[must_use]
    pub fn events(self) -> FdtEventIter<'a> {
        FdtEventIter::new(self)
    }

    /// Translates `bus_addr` (an address in this node's parent bus address
    /// space, such as an entry from its `reg` property) through ancestor
    /// `ranges` properties up to the root `/` address space.
    ///
    /// Empty `ranges;` properties are treated as 1:1 identity mappings. Returns
    /// `Ok(None)` if an intermediate bus omits `ranges`, no range covers the
    /// address, or a translated address overflows `u64`.
    ///
    /// # Performance
    ///
    /// Runs in a single linear pass up to the default nesting depth (`64`);
    /// deeper blobs parsed with a raised `max_depth` fall back to rescanning
    /// ancestors beyond depth `64` (`O(depth * N)`).
    ///
    /// # Errors
    ///
    /// Returns [`StandardError`] if an ancestor
    /// `ranges` property is malformed or has a field exceeding 2 cells (`u64`).
    pub fn translate_address(self, bus_addr: u64) -> Result<Option<u64>, StandardError> {
        self.fdt
            .translate_node_address(self.offset, bus_addr, AddressRangeKind::Ranges)
    }

    /// Translates `bus_addr` from this node's parent bus address space through
    /// ancestor `dma-ranges` properties up to the root `/` address space.
    ///
    /// # Performance
    ///
    /// Runs in a single linear pass up to the default nesting depth (`64`);
    /// deeper blobs parsed with a raised `max_depth` fall back to rescanning
    /// ancestors beyond depth `64` (`O(depth * N)`).
    ///
    /// # Errors
    ///
    /// Returns [`StandardError`] if an ancestor
    /// `dma-ranges` property is malformed or has a field exceeding 2 cells
    /// (`u64`).
    pub fn translate_dma_address(self, bus_addr: u64) -> Result<Option<u64>, StandardError> {
        self.fdt
            .translate_node_address(self.offset, bus_addr, AddressRangeKind::DmaRanges)
    }

    pub(crate) fn fmt_recursive(&self, f: &mut Formatter, indent: usize) -> fmt::Result {
        let name = self.name();
        if name.is_empty() {
            write_indent(f, indent)?;
            writeln!(f, "/ {{")?;
        } else {
            write_indent(f, indent)?;
            writeln!(f, "{name} {{")?;
        }

        let mut has_properties = false;
        for prop in self.properties() {
            has_properties = true;
            prop.fmt(f, indent + 4)?;
        }

        let mut first_child = true;
        for child in self.children() {
            if !first_child || has_properties {
                writeln!(f)?;
            }

            first_child = false;
            child.fmt_recursive(f, indent + 4)?;
        }

        write_indent(f, indent)?;
        writeln!(f, "}};")
    }
}

impl Display for FdtNode<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        self.fmt_recursive(f, 0)
    }
}

pub(crate) mod private {
    use crate::fdt::raw::CursorState;
    use crate::fdt::{Fdt, FdtNode};
    use crate::standard::AddressSpaceProperties;

    /// An iterator over the children of a device tree node.
    #[derive(Debug, Clone)]
    pub struct FdtChildIter<'a> {
        fdt: Fdt<'a>,
        state: CursorState,
        parent_address_space: AddressSpaceProperties,
    }

    impl<'a> FdtChildIter<'a> {
        pub(super) const fn from_first_child(
            fdt: Fdt<'a>,
            first_child_offset: u32,
            parent_address_space: AddressSpaceProperties,
        ) -> Self {
            Self {
                fdt,
                state: CursorState::Start(first_child_offset),
                parent_address_space,
            }
        }
    }

    impl<'a> Iterator for FdtChildIter<'a> {
        type Item = FdtNode<'a>;

        fn next(&mut self) -> Option<Self::Item> {
            let offset = self.state.next_child_from_first(self.fdt)?;
            Some(FdtNode {
                fdt: self.fdt,
                offset,
                parent_address_space: self.parent_address_space,
            })
        }
    }

    impl core::iter::FusedIterator for FdtChildIter<'_> {}
}
