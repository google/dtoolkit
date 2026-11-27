// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A library for parsing and manipulating Flattened Device Tree (FDT) blobs.
//!
//! This library provides:
//!
//! - Parsing, editing, and creating DTBs in place without memory allocation.
//! - A sequential writer ([`FdtWriter`](writer::FdtWriter)) for building DTBs
//!   from scratch without memory allocation.
//! - Full up-front validation with configurable limits for untrusted inputs.
//! - Typed helpers for standard device tree nodes and properties.
//! - An optional in-memory tree representation for heavier edits and DTB
//!   serialization.
//! - Inspecting and applying device tree overlays.
//! - Outputting device trees in DTS source format.
//! - Support for 32-bit and 64-bit targets.
//! - `#![deny(unsafe_code)]` across the crate, with documented `unsafe` only in
//!   the raw pointer constructors.
//!
//! The library is written purely in Rust and is `#![no_std]` compatible. Both
//! read-only parsing ([`Fdt`](fdt::Fdt)) and in-place editing
//! ([`FdtMut`](fdt_mut::FdtMut)) work without `alloc`; only the `alloc`,
//! `write`, and `overlay` features require an allocator (see
//! [Cargo Features](#cargo-features)).
//!
//! ## In-place API
//!
//! The in-place API is centered around the [`Fdt`](fdt::Fdt) struct for
//! read-only operations, and the [`FdtMut`](fdt_mut::FdtMut) struct for mutable
//! operations over any [`FdtBuffer`](fdt_mut::FdtBuffer). Both provide a safe,
//! zero-copy view of an FDT blob. You can use this API to traverse the device
//! tree, inspect nodes and properties, create new blobs, and edit nodes or
//! properties in-place. Removals overwrite tokens with `FDT_NOP` tags, which
//! can be reclaimed with [`FdtMut::compact`](fdt_mut::FdtMut::compact).
//!
//! [`Fdt`](fdt::Fdt) and `DeviceTree` both implement the
//! [`Tree`], [`Node`], and [`Property`] traits. You can call
//! [`FdtMut::as_read_only`](fdt_mut::FdtMut::as_read_only) or
//! [`FdtNodeMut::as_read_only`](fdt_mut::FdtNodeMut::as_read_only) for a
//! read-only view.
//!
//! Note that because these structs operate directly on the serialized format,
//! certain operations such as node or property lookups run in linear time (use
//! [`Fdt::events`](fdt::Fdt::events) for a single-pass traversal). If you need
//! to perform lookups often, and you can spare extra memory, it might be
//! beneficial to convert from [`Fdt`](fdt::Fdt) to `DeviceTree` first.
//!
//! ## Sequential Writer API
//!
//! The [`writer`] module provides [`FdtWriter`](writer::FdtWriter) for building
//! FDT blobs in a single forward pass without memory allocation or intermediate
//! shifts, backed by any [`FdtBuffer`](fdt_mut::FdtBuffer).
//!
//! ## Intermediate Representation API
//!
//! The intermediate representation API is centered around the `DeviceTree`
//! struct (available with the `write` feature), which provides a mutable
//! representation of a device tree built upon order-preserving hash maps. You
//! can use this API to create new device trees from scratch, modify existing
//! ones, and serialize them back to an FDT blob.
//!
//! ## Cargo Features
//!
//! | Feature | Requires `alloc` | Description |
//! | --- | --- | --- |
//! | `default` | No | Empty by default (`#![no_std]`, no `alloc`). |
//! | `alloc` | Yes | Owned [`FromPropertyValue`] / [`ToPropertyValue`] conversions (`alloc::string::String`, `alloc::ffi::CString`, `alloc::vec::Vec`) and [`FdtBuffer`](fdt_mut::FdtBuffer) for `Vec<u8>`. |
//! | `arrayvec07` | No | [`FdtBuffer`](fdt_mut::FdtBuffer) for `arrayvec::ArrayVec<u8, N>`. |
//! | `heapless09` | No | [`FdtBuffer`](fdt_mut::FdtBuffer) for `heapless::Vec<u8, N>`. |
//! | `write` | Yes | In-memory `model::DeviceTree` model (`model`). |
//! | `overlay` | Yes | Overlay inspection (`overlay`), and overlay application (`model::overlay::OverlayApplier`) when combined with `write`. |
//!
//! # Examples
//!
//! ## Read-only parsing and typed helpers
//!
//! ```
//! use dtoolkit::fdt::{Fdt, FdtOptions};
//! use dtoolkit::standard::{NodeStandard, TreeStandard};
//! use dtoolkit::{Node, Property, Tree};
//!
//! # let dtb = include_bytes!("../tests/dtb/test_standard.dtb");
//! let options = FdtOptions::new().max_size(1024 * 1024).max_depth(32);
//! let fdt = Fdt::with_options(dtb, options)?;
//!
//! // Raw tree traversal and property access.
//! let root_children: Vec<_> = fdt.root().children().map(Node::name).collect();
//! assert_eq!(root_children, ["chosen", "cpus"]);
//!
//! let cpu0 = fdt.find_node("/cpus/cpu@0").unwrap();
//! let release_addr = cpu0
//!     .property("cpu-release-addr")
//!     .unwrap()
//!     .value_as::<u64>()?;
//! assert_eq!(release_addr, 0x1234_5678_9abc_def0);
//!
//! // Typed helpers from the `standard` module.
//! let bootargs = fdt.chosen().unwrap().bootargs()?;
//! assert_eq!(bootargs, Some("console=ttyS0 root=/dev/ram0"));
//!
//! let cpus = fdt.cpus()?;
//! let first_cpu = cpus.cpus().next().unwrap();
//! assert!(first_cpu.is_compatible("arm,cortex-a9"));
//! let cpu_id = first_cpu.ids()?.next().unwrap().to_int::<u32>()?;
//! assert_eq!(cpu_id, 0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## General usage with the Intermediate Representation API
//!
//! ```
//! # #[cfg(feature = "write")]
//! # {
//! use dtoolkit::fdt::Fdt;
//! use dtoolkit::model::{DeviceTree, DeviceTreeNode, DeviceTreeProperty};
//! use dtoolkit::{Node, Property, Tree};
//!
//! // Create a new device tree from scratch.
//! let mut tree = DeviceTree::new();
//!
//! // Add a child node to the root.
//! let child = DeviceTreeNode::builder("child")?
//!     .property(DeviceTreeProperty::new("my-property", "hello")?)
//!     .build();
//! tree.root.add_child(child);
//!
//! // Serialize the device tree to a DTB.
//! let dtb = tree.to_dtb();
//!
//! // Parse the DTB with the read-only API.
//! let fdt = Fdt::new(&dtb)?;
//!
//! // Find the child node and read its property.
//! let child_node = fdt.find_node("/child").unwrap();
//! let prop = child_node.property("my-property").unwrap();
//! let val = prop.value_as::<&str>()?;
//! assert_eq!(val, "hello");
//!
//! // Display the DTS
//! println!("{fdt}");
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## In-place editing API
//!
//! ```
//! use dtoolkit::Property;
//! use dtoolkit::fdt_mut::FdtMut;
//!
//! # let dtb = *include_bytes!("../tests/dtb/test_props.dtb");
//! let mut fdt = FdtMut::new(dtb)?;
//!
//! let mut node = fdt.find_node_mut("/test-props").unwrap();
//! node.property_mut("str-prop")
//!     .unwrap()
//!     .set_value("hello rust")?;
//! assert_eq!(
//!     node.property("str-prop").unwrap().value_as::<&str>()?,
//!     "hello rust"
//! );
//! assert!(node.remove_property("u32-prop"));
//!
//! // Reclaim `FDT_NOP` space left by the removal.
//! let size_before = fdt.as_read_only().data().len();
//! fdt.compact();
//! assert!(fdt.as_read_only().data().len() < size_before);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## Applying Device Tree Overlays
//!
//! ```
//! # #[cfg(all(feature = "write", feature = "overlay"))]
//! # {
//! use dtoolkit::fdt::Fdt;
//! use dtoolkit::model::DeviceTree;
//! use dtoolkit::model::overlay::OverlayApplier;
//! use dtoolkit::standard::{NodeStandard, Status};
//! use dtoolkit::{Node, Property};
//!
//! # let base_dtb = include_bytes!("../tests/dtb/overlay_target_path_base.dtb");
//! # let overlay_dtb = include_bytes!("../tests/dtb/overlay_target_path_overlay.dtb");
//! let mut base = DeviceTree::from_fdt(&Fdt::new(base_dtb)?);
//! let overlay = Fdt::new(overlay_dtb)?;
//!
//! let mut applier = OverlayApplier::new(&mut base);
//! applier.apply_overlay(&overlay)?;
//!
//! let soc = base.find_node("/soc").unwrap();
//! assert_eq!(soc.status()?, Status::Okay);
//! assert_eq!(soc.property("new-prop").unwrap().value_as::<&str>()?, "foo");
//! let merged_dtb = base.to_dtb();
//! Fdt::new(&merged_dtb)?;
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![cfg_attr(not(test), no_std)]
#![warn(missing_docs, rustdoc::missing_crate_level_docs)]
#![deny(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod error;
pub mod fdt;
pub mod fdt_mut;
pub mod index;
pub mod memreserve;
#[cfg(feature = "write")]
pub mod model;
#[cfg(feature = "overlay")]
pub mod overlay;
mod scratch;
pub mod standard;
mod util;
mod validate;
mod values;
pub mod writer;
use core::fmt::{self, Display, Formatter};
use core::ops::{BitOr, Shl};

use zerocopy::big_endian;

use crate::error::{PropertyError, StandardError};
use crate::standard::AddressSpaceProperties;
pub use crate::values::{
    FdtStringListIterator, FromPropertyValue, PropEncodedArrayIterator, ToPropertyValue, TupleIter,
    Tuples,
};

/// A device tree.
///
/// This trait abstracts over both the zero-copy [`Fdt`](fdt::Fdt) view and the
/// in-memory `model::DeviceTree` representation, allowing code to inspect trees
/// generically.
///
/// # Examples
///
/// ```
/// use dtoolkit::fdt::Fdt;
/// # #[cfg(feature = "write")]
/// use dtoolkit::model::DeviceTree;
/// use dtoolkit::{Node, Tree};
///
/// fn find_leaf_name<'a>(tree: impl Tree<'a>) -> Option<&'a str> {
///     Some(tree.find_node("/a/b/c")?.name())
/// }
///
/// # let dtb = include_bytes!("../tests/dtb/test_traversal.dtb");
/// let fdt = Fdt::new(dtb).unwrap();
/// assert_eq!(find_leaf_name(fdt), Some("c"));
///
/// # #[cfg(feature = "write")]
/// # {
/// let model = DeviceTree::from_fdt(&fdt);
/// assert_eq!(find_leaf_name(&model), Some("c"));
/// # }
/// ```
pub trait Tree<'a>: Copy {
    /// The type used for nodes of the device tree.
    type Node: Node<'a>;

    /// Returns the root node of the device tree.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let root = fdt.root();
    /// assert_eq!(root.name(), "");
    /// ```
    #[must_use]
    fn root(self) -> Self::Node;

    /// Finds a node by its path.
    ///
    /// If a name in the given path contains a _unit-address_ (the part after
    /// the `@` sign) then both the _node-name_ and _unit-address_ must
    /// match. If it doesn't have a _unit-address_, then nodes with any
    /// _unit-address_ or none will be allowed.
    ///
    /// For example, searching for `/cpus/cpu` would match either `/cpus/cpu`,
    /// `/cpus/cpu@0` or `/cpus/cpu@1`, while `/cpus/cpu@1` would match only the
    /// latter.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_traversal.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/a/b/c").unwrap();
    /// assert_eq!(node.name(), "c");
    /// ```
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_children.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/child2").unwrap();
    /// assert_eq!(node.name(), "child2@42");
    /// let node = fdt.find_node("/child2@42").unwrap();
    /// assert_eq!(node.name(), "child2@42");
    /// ```
    #[must_use]
    fn find_node(self, path: &str) -> Option<Self::Node> {
        if !path.starts_with('/') {
            return None;
        }
        let mut current_node = self.root();
        if path == "/" {
            return Some(current_node);
        }
        for component in path.split('/').filter(|s| !s.is_empty()) {
            current_node = current_node.child(component)?;
        }
        Some(current_node)
    }

    #[doc(hidden)]
    #[must_use]
    fn find_node_by_phandle_impl(self, phandle: u32) -> Option<Self::Node> {
        standard::find_phandle_default(self, phandle)
    }
}

/// A device tree node.
pub trait Node<'a>: Copy {
    /// The type used for properties of the node.
    type Property: Property<'a>;

    /// The type used for the properties iterator.
    type Properties: Iterator<Item = Self::Property>;

    /// The type used for the children iterator.
    type Children: Iterator<Item = Self>;

    /// Returns the name of this node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_children.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let root = fdt.root();
    /// let child = root.child("child1").unwrap();
    /// assert_eq!(child.name(), "child1");
    /// ```
    #[must_use]
    fn name(self) -> &'a str;

    /// Returns the name of this node without the unit address, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_children.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let child = fdt.root().child("child2@42").unwrap();
    /// assert_eq!(child.name(), "child2@42");
    /// assert_eq!(child.name_without_address(), "child2");
    /// ```
    #[must_use]
    fn name_without_address(self) -> &'a str {
        util::name_without_address(self.name())
    }

    /// Returns the property with the given name, if any.
    ///
    /// # Performance
    ///
    /// This default implementation iterates through all properties of the node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Property, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/test-props").unwrap();
    /// let prop = node.property("str-prop").unwrap();
    /// assert_eq!(prop.value_as::<&str>().unwrap(), "hello world");
    /// ```
    #[must_use]
    fn property(self, name: &str) -> Option<Self::Property> {
        self.properties().find(|property| property.name() == name)
    }

    /// Returns an iterator over the properties of this node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Property, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/test-props").unwrap();
    /// let mut props = node.properties();
    /// assert_eq!(props.next().unwrap().name(), "u32-prop");
    /// assert_eq!(props.next().unwrap().name(), "u64-prop");
    /// assert_eq!(props.next().unwrap().name(), "str-prop");
    /// ```
    fn properties(self) -> Self::Properties;

    /// Returns a child node by its name.
    ///
    /// If the given name contains a _unit-address_ (the part after the `@`
    /// sign) then both the _node-name_ and _unit-address_ must match. If it
    /// doesn't have a _unit-address_, then nodes with any _unit-address_ or
    /// none will be allowed.
    ///
    /// For example, searching for `memory` as a child of `/` would match either
    /// `/memory` or `/memory@4000`, while `memory@4000` would match only the
    /// latter.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_children.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let root = fdt.root();
    /// assert_eq!(root.child("child2").unwrap().name(), "child2@42");
    /// assert_eq!(root.child("child2@42").unwrap().name(), "child2@42");
    /// assert!(root.child("child2@99").is_none());
    /// ```
    #[must_use]
    fn child(self, name: &str) -> Option<Self> {
        self.children()
            .find(|child| util::node_name_matches(child.name(), name))
    }

    /// Returns an iterator over the children of this node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_children.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let root = fdt.root();
    /// let mut children = root.children();
    /// assert_eq!(children.next().unwrap().name(), "child1");
    /// assert_eq!(children.next().unwrap().name(), "child2@42");
    /// assert!(children.next().is_none());
    /// ```
    fn children(self) -> Self::Children;

    /// Returns the `#address-cells` and `#size-cells` properties of this
    /// node's parent node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::AddressSpaceProperties;
    /// use dtoolkit::{Node, Tree};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/standard-props").unwrap();
    /// assert_eq!(
    ///     node.parent_address_space(),
    ///     AddressSpaceProperties {
    ///         address_cells: 2,
    ///         size_cells: 2,
    ///     }
    /// );
    /// ```
    #[must_use]
    fn parent_address_space(self) -> AddressSpaceProperties;
}

/// A property of a device tree node.
pub trait Property<'a>: Copy {
    /// Returns the name of this property.
    #[must_use]
    fn name(self) -> &'a str;

    /// Returns the value of this property.
    #[must_use]
    fn value(self) -> &'a [u8];

    /// Returns the value of this property as a given type.
    ///
    /// # Errors
    ///
    /// Returns an error if the value cannot be parsed or has invalid length.
    fn value_as<T: FromPropertyValue<'a>>(self) -> Result<T, PropertyError> {
        T::from_property_value(self.value())
    }

    /// Returns an iterator over the elements of the property interpreted as a
    /// `prop-encoded-array`.
    ///
    /// Each element of the array will have the same number of fields, where
    /// each field has the number of cells specified by the corresponding entry
    /// in `fields_cells`.
    ///
    /// # Errors
    ///
    /// Returns an error if the property's value's length can't be divided into
    /// a multiple of the given cells.
    fn as_prop_encoded_array<const N: usize>(
        self,
        fields_cells: [usize; N],
    ) -> Result<PropEncodedArrayIterator<'a, N>, PropertyError> {
        PropEncodedArrayIterator::new(self.value(), fields_cells)
    }
}

/// An integer value split into several big-endian u32 parts.
///
/// This is generally used in prop-encoded-array properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Cells<'a>(pub(crate) &'a [big_endian::U32]);

impl<'a> Cells<'a> {
    /// Returns the number of 32-bit cells.
    #[must_use]
    pub const fn len(self) -> usize {
        self.0.len()
    }

    /// Returns `true` if there are no cells.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// Returns the cell at `index`, or `None` if out of bounds.
    #[must_use]
    pub fn get(self, index: usize) -> Option<u32> {
        self.0.get(index).map(|c| c.get())
    }

    /// Returns an iterator over the decoded `u32` cell values.
    pub fn iter(
        self,
    ) -> impl ExactSizeIterator<Item = u32> + DoubleEndedIterator + core::iter::FusedIterator + 'a
    {
        self.0.iter().map(|c| c.get())
    }

    /// Decodes two consecutive cells starting at `index` as a little-word-order
    /// `[lo, hi]` `u64`, returning `None` if fewer than 2 cells remain.
    #[must_use]
    pub fn u64_lo_hi(self, index: usize) -> Option<u64> {
        let next = index.checked_add(1)?;
        let lo = self.get(index)?;
        let hi = self.get(next)?;
        Some((u64::from(hi) << u32::BITS) | u64::from(lo))
    }

    /// Decodes exactly `N` cells into an array.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidLength`] if `self.len() != N`.
    pub fn exactly<const N: usize>(self) -> Result<[u32; N], PropertyError> {
        let arr: &[big_endian::U32; N] = self
            .0
            .try_into()
            .map_err(|_| PropertyError::InvalidLength)?;
        Ok(arr.map(big_endian::U32::get))
    }

    /// Views `self` as a sequence of `N`-cell tuples.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::PropEncodedArraySizeMismatch`] if `N == 0` or
    /// `self.len()` is not a multiple of `N`.
    pub fn tuples<const N: usize>(self) -> Result<Tuples<'a, N>, PropertyError> {
        Tuples::from_cells(self)
    }

    /// Validates that `self.len()` is within `min..=max` and returns `self`.
    ///
    /// # Errors
    ///
    /// Returns [`PropertyError::InvalidLength`] if `min > max` or `self.len()`
    /// is outside `min..=max`.
    pub fn between(self, min: usize, max: usize) -> Result<Self, PropertyError> {
        if (min..=max).contains(&self.0.len()) {
            Ok(self)
        } else {
            Err(PropertyError::InvalidLength)
        }
    }

    /// Converts the value to the given integer type.
    ///
    /// # Errors
    ///
    /// Returns [`StandardError::TooManyCells`] if the value has too many cells
    /// to fit in the given type.
    pub fn to_int<T: Default + From<u32> + Shl<usize, Output = T> + BitOr<Output = T>>(
        self,
    ) -> Result<T, StandardError> {
        if size_of::<T>() < self.0.len() * size_of::<u32>() {
            Err(StandardError::TooManyCells {
                cells: self.0.len(),
            })
        } else if let [size] = self.0 {
            Ok(size.get().into())
        } else {
            let mut value = Default::default();
            for cell in self.0 {
                value = value << 32 | cell.get().into();
            }
            Ok(value)
        }
    }
}

impl Display for Cells<'_> {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("0x")?;
        for part in self.0 {
            write!(f, "{part:08x}")?;
        }
        Ok(())
    }
}

// test the Rust code in README.md
#[cfg(all(doctest, feature = "write", feature = "overlay"))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
