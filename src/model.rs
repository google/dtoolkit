// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A read-write, in-memory representation of a device tree.
//!
//! This module provides the [`DeviceTree`], [`DeviceTreeNode`], and
//! [`DeviceTreeProperty`] structs, which can be used to create or modify a
//! device tree in memory. The [`DeviceTree`] can then be serialized to a
//! flattened device tree blob.

mod node;
#[cfg(feature = "overlay")]
pub mod overlay;
mod property;
mod writer;

use alloc::vec::Vec;
use core::fmt::Display;

pub use node::{DeviceTreeNode, DeviceTreeNodeBuilder, DeviceTreeNodeRef};
pub use property::DeviceTreeProperty;

use crate::Tree;
use crate::fdt::{Fdt, FdtOptions};
use crate::memreserve::MemoryReservation;

/// A mutable, in-memory representation of a device tree.
///
/// This struct provides a high-level API for creating and modifying a device
/// tree. It can be created from scratch or by parsing an existing FDT blob.
///
/// # Examples
///
/// ```
/// # use dtoolkit::model::{DeviceTree, DeviceTreeNode};
/// let mut tree = DeviceTree::new();
/// tree.root.add_child(DeviceTreeNode::new("child").unwrap());
/// let child = tree.find_node_mut("/child").unwrap();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeviceTree {
    /// The root node for this device tree.
    pub root: DeviceTreeNode,
    /// The memory reservations for this device tree.
    pub memory_reservations: Vec<MemoryReservation>,
    boot_cpuid_phys: u32,
}

impl<'a> Tree<'a> for &'a DeviceTree {
    type Node = DeviceTreeNodeRef<'a>;

    fn root(self) -> DeviceTreeNodeRef<'a> {
        self.root.as_read_only()
    }
}

impl DeviceTree {
    /// Creates a new `DeviceTree` with the given root node.
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::model::{DeviceTree, DeviceTreeNode};
    /// let tree = DeviceTree::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            root: DeviceTreeNode::new_unchecked(""),
            memory_reservations: Vec::new(),
            boot_cpuid_phys: 0,
        }
    }

    /// Creates a new `DeviceTree` from a `Fdt`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use dtoolkit::{fdt::Fdt, model::DeviceTree};
    /// # let dtb = include_bytes!("../tests/dtb/test.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let tree = DeviceTree::from_fdt(&fdt);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error if the root node of the `Fdt` cannot be parsed.
    #[must_use]
    pub fn from_fdt(fdt: &Fdt<'_>) -> Self {
        let root = DeviceTreeNode::from_node(fdt.root());
        let memory_reservations: Vec<_> = fdt.memory_reservations().collect();
        DeviceTree {
            root,
            memory_reservations,
            boot_cpuid_phys: fdt.boot_cpuid_phys(),
        }
    }

    /// Returns the physical ID of the system's boot CPU.
    #[must_use]
    pub fn boot_cpuid_phys(&self) -> u32 {
        self.boot_cpuid_phys
    }

    /// Sets the physical ID of the system's boot CPU.
    pub fn set_boot_cpuid_phys(&mut self, boot_cpuid_phys: u32) {
        self.boot_cpuid_phys = boot_cpuid_phys;
    }

    /// Returns a read-only view of the root node of the device tree.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::model::DeviceTree;
    ///
    /// let tree = DeviceTree::new();
    /// assert_eq!(tree.root().name(), "");
    /// ```
    #[must_use]
    pub fn root(&self) -> DeviceTreeNodeRef<'_> {
        Tree::root(self)
    }

    /// Finds a node by its path and returns a read-only view of it.
    ///
    /// If a name in the given path contains a _unit-address_ (the part after
    /// the `@` sign) then both the _node-name_ and _unit-address_ must
    /// match. If it doesn't have a _unit-address_, then nodes with any
    /// _unit-address_ or none will be allowed.
    ///
    /// # Performance
    ///
    /// This method traverses the device tree, but since child lookup by full
    /// name is a constant-time operation, performance is linear in the number
    /// of path segments.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::model::{DeviceTree, DeviceTreeNode};
    ///
    /// let mut tree = DeviceTree::new();
    /// tree.root.add_child(
    ///     DeviceTreeNode::builder("soc")
    ///         .unwrap()
    ///         .child(DeviceTreeNode::new("serial@1000").unwrap())
    ///         .build(),
    /// );
    ///
    /// assert_eq!(tree.find_node("/soc/serial").unwrap().name(), "serial@1000");
    /// assert_eq!(
    ///     tree.find_node("/soc/serial@1000").unwrap().name(),
    ///     "serial@1000"
    /// );
    /// assert!(tree.find_node("/soc/serial@2000").is_none());
    /// ```
    #[must_use]
    pub fn find_node(&self, path: &str) -> Option<DeviceTreeNodeRef<'_>> {
        Tree::find_node(self, path)
    }

    /// Finds a node by its path and returns a mutable reference to it.
    ///
    /// If a name in the given path contains a _unit-address_ (the part after
    /// the `@` sign) then both the _node-name_ and _unit-address_ must
    /// match. If it doesn't have a _unit-address_, then nodes with any
    /// _unit-address_ or none will be allowed.
    ///
    /// # Performance
    ///
    /// This method traverses the device tree, and since child lookup by full
    /// name is a constant-time operation, performance is linear in the number
    /// of path segments when unit addresses are included.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::model::{DeviceTree, DeviceTreeNode};
    ///
    /// let mut tree = DeviceTree::new();
    /// tree.root.add_child(DeviceTreeNode::new("child").unwrap());
    /// let child = tree.find_node_mut("/child").unwrap();
    /// assert_eq!(child.name(), "child");
    /// ```
    pub fn find_node_mut(&mut self, path: &str) -> Option<&mut DeviceTreeNode> {
        if !path.starts_with('/') {
            return None;
        }
        let mut current_node = &mut self.root;
        if path == "/" {
            return Some(current_node);
        }
        for component in path.split('/').filter(|s| !s.is_empty()) {
            current_node = current_node.child_mut(component)?;
        }
        Some(current_node)
    }
}

impl Default for DeviceTree {
    fn default() -> Self {
        Self::new()
    }
}

/// Formats the device tree as DTS source.
///
/// The exact output may change between minor versions of this library, but it
/// should always be valid DTS.
impl Display for DeviceTree {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        Fdt::with_options(&self.to_dtb(), FdtOptions::new().max_depth(usize::MAX))
            .expect("DeviceTree::to_dtb() should always generate a valid FDT")
            .fmt(f)
    }
}
