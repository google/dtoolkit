// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Standard nodes and properties.

mod aliases;
mod chosen;
mod cpus;
mod memory;
mod ranges;
mod reg;
mod status;

pub use self::aliases::Aliases;
pub use self::chosen::Chosen;
pub use self::cpus::{Cpu, Cpus};
pub use self::memory::{InitialMappedArea, Memory, ReservedMemory};
pub use self::ranges::Range;
pub use self::reg::Reg;
pub use self::status::Status;
use crate::error::{PropertyError, StandardError};
use crate::fdt::DEFAULT_MAX_DEPTH;
use crate::values::PropEncodedArrayIterator;
use crate::{FromPropertyValue, Node, Property, Tree};

pub(crate) const DEFAULT_ADDRESS_CELLS: u32 = 2;
pub(crate) const DEFAULT_SIZE_CELLS: u32 = 1;

/// Returns `true` if `phandle` is a valid Devicetree phandle value (neither
/// `0` nor `u32::MAX`).
#[must_use]
pub(crate) const fn is_valid_phandle(phandle: u32) -> bool {
    phandle != 0 && phandle != u32::MAX
}

/// Methods to access standard nodes on a device tree.
pub trait TreeStandard<'a>: Tree<'a> {
    /// Returns the `/cpus` node.
    ///
    /// This should always be included in a valid device tree.
    ///
    /// # Errors
    ///
    /// Returns [`StandardError::CpusMissing`] if the CPUs node is missing.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::TreeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_standard.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let cpus = fdt.cpus().unwrap();
    /// assert_eq!(cpus.cpus().count(), 2);
    /// ```
    fn cpus(self) -> Result<Cpus<Self::Node>, StandardError> {
        let node = self.find_node("/cpus").ok_or(StandardError::CpusMissing)?;
        Ok(Cpus::new(node))
    }

    /// Returns the `/memory` node.
    ///
    /// This should always be included in a valid device tree.
    ///
    /// # Errors
    ///
    /// Returns [`StandardError::MemoryMissing`] if the memory node is missing.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::{NodeStandard, TreeStandard};
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_pretty_print.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let memory = fdt.memory().unwrap();
    /// let reg = memory.reg().unwrap().unwrap().next().unwrap();
    /// assert_eq!(reg.address::<u32>().unwrap(), 0x8000_0000);
    /// ```
    fn memory(self) -> Result<Memory<Self::Node>, StandardError> {
        let node = self
            .find_node("/memory")
            .ok_or(StandardError::MemoryMissing)?;
        Ok(Memory::new(node))
    }

    /// Returns an iterator over all memory nodes under `/`.
    ///
    /// Direct children of `/` with `device_type = "memory"` are included, as
    /// well as children without a `device_type` property whose node name
    /// (ignoring any unit address) is `"memory"`.
    fn memories(self) -> impl Iterator<Item = Memory<Self::Node>> + use<'a, Self> {
        self.root().children().filter_map(|child| {
            let is_memory = match child.property("device_type") {
                Some(prop) => prop.value_as::<&str>() == Ok("memory"),
                None => child.name_without_address() == "memory",
            };
            is_memory.then(|| Memory::new(child))
        })
    }

    /// Returns the `/reserved-memory/*` nodes, if any.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::TreeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_pretty_print.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let mut reserved = fdt.reserved_memory().unwrap();
    /// let first = reserved.next().unwrap();
    /// assert_eq!(first.name(), "shared");
    /// assert!(first.reusable());
    /// ```
    #[must_use]
    fn reserved_memory(
        self,
    ) -> Option<impl Iterator<Item = ReservedMemory<Self::Node>> + use<'a, Self>> {
        Some(
            self.find_node("/reserved-memory")?
                .children()
                .map(ReservedMemory::new),
        )
    }

    /// Returns the `/chosen` node, if it exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::TreeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_standard.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let chosen = fdt.chosen().unwrap();
    /// assert_eq!(
    ///     chosen.bootargs().unwrap(),
    ///     Some("console=ttyS0 root=/dev/ram0")
    /// );
    /// ```
    #[must_use]
    fn chosen(self) -> Option<Chosen<Self::Node>> {
        let node = self.find_node("/chosen")?;
        Some(Chosen::new(node))
    }

    /// Returns the `/aliases` node, if it exists.
    #[must_use]
    fn aliases(self) -> Option<Aliases<Self::Node>> {
        let node = self.find_node("/aliases")?;
        Some(Aliases::new(node))
    }

    /// Resolves `alias` in `/aliases` to its target path, if present and a
    /// valid string.
    #[must_use]
    fn resolve_alias(self, alias: &str) -> Option<&'a str> {
        self.aliases()?.get(alias).ok().flatten()
    }

    /// Resolves `alias` in `/aliases` and looks up the target node by path.
    ///
    /// Returns `None` if `/aliases` is missing, `alias` is not defined or
    /// malformed, or the target path does not match a node.
    #[must_use]
    fn find_node_by_alias(self, alias: &str) -> Option<Self::Node> {
        let path = self.resolve_alias(alias)?;
        self.find_node(path)
    }

    /// Finds the first node in the tree with the given `phandle` (or legacy
    /// `linux,phandle`) value.
    ///
    /// Reserved phandle values `0` and `u32::MAX` always return `None`.
    #[must_use]
    fn find_node_by_phandle(self, phandle: u32) -> Option<Self::Node> {
        if !is_valid_phandle(phandle) {
            return None;
        }
        self.find_node_by_phandle_impl(phandle)
    }

    /// Translates `bus_addr` (an address in the parent bus address space of the
    /// node at `path`, such as an entry from its `reg` property) through
    /// ancestor `ranges` properties up to the root `/` address space.
    ///
    /// Empty `ranges;` properties are treated as 1:1 identity mappings. Returns
    /// `Ok(None)` if `path` does not exist, an intermediate bus omits `ranges`,
    /// no range covers the address, or a translated address overflows `u64`.
    ///
    /// # Errors
    ///
    /// Returns [`StandardError`] if an ancestor `ranges` property is malformed
    /// or has a field exceeding 2 cells (`u64`).
    fn translate_address(self, path: &str, bus_addr: u64) -> Result<Option<u64>, StandardError> {
        translate_path_address(self, path, bus_addr, AddressRangeKind::Ranges)
    }

    /// Translates `bus_addr` from the parent bus address space of the node at
    /// `path` through ancestor `dma-ranges` properties up to the root `/`
    /// address space.
    ///
    /// Empty `dma-ranges;` properties are treated as 1:1 identity mappings.
    /// Returns `Ok(None)` if `path` does not exist, an intermediate bus omits
    /// `dma-ranges`, no range covers the address, or a translated address
    /// overflows `u64`.
    ///
    /// # Errors
    ///
    /// Returns [`StandardError`] if an ancestor `dma-ranges` property is
    /// malformed or has a field exceeding 2 cells (`u64`).
    fn translate_dma_address(
        self,
        path: &str,
        bus_addr: u64,
    ) -> Result<Option<u64>, StandardError> {
        translate_path_address(self, path, bus_addr, AddressRangeKind::DmaRanges)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AddressRangeKind {
    Ranges,
    DmaRanges,
}

impl AddressRangeKind {
    const fn prop_name(self) -> &'static str {
        match self {
            Self::Ranges => "ranges",
            Self::DmaRanges => "dma-ranges",
        }
    }
}

fn translate_path_address<'a, T: Tree<'a>>(
    tree: T,
    path: &str,
    bus_addr: u64,
    kind: AddressRangeKind,
) -> Result<Option<u64>, StandardError> {
    const STACK_BUSES: usize = 64;

    if !path.starts_with('/') {
        return Ok(None);
    }

    let mut buses = [None; STACK_BUSES];
    let mut current = tree.root();
    let mut depth = 0usize;
    for component in path.split('/').filter(|s| !s.is_empty()) {
        if depth > 0
            && let Some(slot) = buses.get_mut(depth - 1)
        {
            *slot = Some(current);
        }
        let Some(next) = current.child(component) else {
            return Ok(None);
        };
        current = next;
        depth += 1;
    }

    let total_buses = depth.saturating_sub(1);
    let bus_iter = (0..total_buses).rev().map(|bus_idx| {
        if let Some(cached) = buses.get(bus_idx).and_then(|&slot| slot) {
            return cached;
        }
        let mut bus = tree.root();
        for component in path.split('/').filter(|s| !s.is_empty()).take(bus_idx + 1) {
            bus = bus
                .child(component)
                .expect("validated path segment should exist");
        }
        bus
    });

    translate_bus_chain(bus_iter, bus_addr, kind)
}

pub(crate) fn translate_bus_chain<'a, N: Node<'a>>(
    buses: impl IntoIterator<Item = N>,
    mut addr: u64,
    kind: AddressRangeKind,
) -> Result<Option<u64>, StandardError> {
    let prop_name = kind.prop_name();
    for bus in buses {
        let Some(prop) = bus.property(prop_name) else {
            return Ok(None);
        };
        // empty ranges / dma-ranges specifies a 1:1 identity mapping
        if prop.value().is_empty() {
            continue;
        }
        let mut matched = None;
        if let Some(ranges) = node_ranges(bus, prop_name)? {
            for range in ranges {
                if let Some(translated) = range.translate_address(addr)? {
                    matched = Some(translated);
                    break;
                }
            }
        }
        let Some(next) = matched else {
            return Ok(None);
        };
        addr = next;
    }
    Ok(Some(addr))
}

pub(crate) fn find_phandle_default<'a, T: Tree<'a>>(tree: T, phandle: u32) -> Option<T::Node> {
    find_phandle_iterative(tree.root(), phandle)
}

fn find_phandle_iterative<'a, N: Node<'a>>(root: N, phandle: u32) -> Option<N> {
    if root.phandle() == Ok(Some(phandle)) {
        return Some(root);
    }
    let mut stack: [Option<N::Children>; DEFAULT_MAX_DEPTH] = core::array::from_fn(|_| None);
    stack[0] = Some(root.children());
    let mut depth = 1usize;
    while depth > 0 {
        let Some(child) = stack[depth - 1].as_mut().and_then(Iterator::next) else {
            depth -= 1;
            stack[depth] = None;
            continue;
        };
        if child.phandle() == Ok(Some(phandle)) {
            return Some(child);
        }
        if depth < DEFAULT_MAX_DEPTH {
            stack[depth] = Some(child.children());
            depth += 1;
        } else {
            // recurses in DEFAULT_MAX_DEPTH chunks past the inline stack cap
            // so deep generic trees never silently drop matching descendants
            let mut sub = child.children();
            if let Some(first) = sub.next() {
                if let Some(found) = find_phandle_iterative(first, phandle) {
                    return Some(found);
                }
                for sibling in sub {
                    if let Some(found) = find_phandle_iterative(sibling, phandle) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

impl<'a, T: Tree<'a>> TreeStandard<'a> for T {}

/// Methods to access standard properties on FDT nodes.
pub trait NodeStandard<'a>: Node<'a> {
    /// Returns the value of the standard `compatible` property.
    #[must_use]
    fn compatible(self) -> Option<impl Iterator<Item = &'a str> + 'a> {
        self.property("compatible").and_then(|property| {
            property
                .value_as::<crate::values::FdtStringListIterator<'a>>()
                .ok()
        })
    }

    /// Returns whether this node has a `compatible` property containing the
    /// given string.
    #[must_use]
    fn is_compatible(self, compatible_filter: &str) -> bool {
        if let Some(prop) = self.property("compatible") {
            return prop
                .value_as::<crate::values::FdtStringListIterator<'a>>()
                .is_ok_and(|mut it| it.any(|c| c == compatible_filter));
        }
        false
    }

    /// Finds all child nodes with a `compatible` property containing the given
    /// string.
    fn find_compatible<'f>(
        self,
        compatible_filter: &'f str,
    ) -> impl Iterator<Item = Self> + use<'a, 'f, Self> {
        self.children()
            .filter(move |child| child.is_compatible(compatible_filter))
    }

    /// Returns the value of the standard `model` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid UTF-8 string.
    fn model(self) -> Result<Option<&'a str>, PropertyError> {
        if let Some(model) = self.property("model") {
            Ok(Some(model.value_as::<&'a str>()?))
        } else {
            Ok(None)
        }
    }

    /// Returns the value of the standard `phandle` property, falling back to
    /// the legacy `linux,phandle` property if `phandle` is absent.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid u32.
    fn phandle(self) -> Result<Option<u32>, PropertyError> {
        let Some(property) = self
            .property("phandle")
            .or_else(|| self.property("linux,phandle"))
        else {
            return Ok(None);
        };
        Ok(Some(property.value_as::<u32>()?))
    }

    /// Returns the value of the standard `status` property.
    ///
    /// If there is no `status` property then `okay` is assumed.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid status.
    fn status(self) -> Result<Status<'a>, StandardError> {
        if let Some(status) = self.property("status") {
            Status::try_from(status.value_as::<&'a str>()?)
        } else {
            Ok(Status::Okay)
        }
    }

    /// Returns the value of the standard `#address-cells` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid u32.
    fn address_cells(self) -> Result<u32, PropertyError> {
        if let Some(property) = self.property("#address-cells") {
            Ok(property.value_as::<u32>()?)
        } else {
            Ok(DEFAULT_ADDRESS_CELLS)
        }
    }

    /// Returns the value of the standard `#size-cells` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid u32.
    fn size_cells(self) -> Result<u32, PropertyError> {
        if let Some(model) = self.property("#size-cells") {
            Ok(model.value_as::<u32>()?)
        } else {
            Ok(DEFAULT_SIZE_CELLS)
        }
    }

    /// Returns the values of the standard `#address-cells` and `#size_cells`
    /// properties.
    #[must_use]
    fn address_space(self) -> AddressSpaceProperties {
        let mut tracker = AddressSpaceTracker::default();
        for prop in self.properties() {
            tracker.observe(prop.name().as_bytes(), prop.value());
            if tracker.is_complete() {
                break;
            }
        }
        tracker.finish()
    }

    /// Returns the value of the standard `virtual-reg` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the value isn't a valid u32.
    fn virtual_reg(self) -> Result<Option<u32>, PropertyError> {
        if let Some(property) = self.property("virtual-reg") {
            Ok(Some(property.value_as::<u32>()?))
        } else {
            Ok(None)
        }
    }

    /// Returns whether the standard `dma-coherent` property is present.
    #[must_use]
    fn dma_coherent(self) -> bool {
        self.property("dma-coherent").is_some()
    }

    /// Returns the value of the standard `reg` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the size of the value isn't a multiple of the
    /// expected number of address and size cells.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Tree;
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::NodeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/standard-props").unwrap();
    /// let mut regs = node.reg().unwrap().unwrap();
    /// let first = regs.next().unwrap();
    /// assert_eq!(first.address::<u64>().unwrap(), 0x1234_5678_0000_3000);
    /// assert_eq!(first.size::<u64>().unwrap(), 32);
    /// ```
    fn reg(self) -> Result<Option<impl Iterator<Item = Reg<'a>> + use<'a, Self>>, PropertyError> {
        let parent_address_space = self.parent_address_space();
        let address_cells = parent_address_space.address_cells as usize;
        let size_cells = parent_address_space.size_cells as usize;
        if let Some(property) = self.property("reg") {
            Ok(Some(
                property
                    .as_prop_encoded_array([address_cells, size_cells])?
                    .map(Reg::from_cells),
            ))
        } else {
            Ok(None)
        }
    }

    /// Returns the value of the standard `ranges` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the size of the value isn't a multiple of the
    /// expected number of cells.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Tree;
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::NodeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/standard-props").unwrap();
    /// let range = node.ranges().unwrap().unwrap().next().unwrap();
    /// assert_eq!(range.child_bus_address::<u32>().unwrap(), 0x1111_0000);
    /// assert_eq!(
    ///     range.parent_bus_address::<u64>().unwrap(),
    ///     0x2222_0000_3333_0000
    /// );
    /// assert_eq!(range.length::<u32>().unwrap(), 0x4444_0000);
    /// ```
    fn ranges(
        self,
    ) -> Result<Option<impl Iterator<Item = Range<'a>> + use<'a, Self>>, PropertyError> {
        node_ranges(self, "ranges")
    }

    /// Returns the value of the standard `dma-ranges` property.
    ///
    /// # Errors
    ///
    /// Returns an error if the size of the value isn't a multiple of the
    /// expected number of cells.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Tree;
    /// use dtoolkit::fdt::Fdt;
    /// use dtoolkit::standard::NodeStandard;
    ///
    /// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
    /// let fdt = Fdt::new(dtb).unwrap();
    /// let node = fdt.find_node("/standard-props").unwrap();
    /// let dma_range = node.dma_ranges().unwrap().unwrap().next().unwrap();
    /// assert_eq!(dma_range.child_bus_address::<u32>().unwrap(), 0xaaaa);
    /// assert_eq!(
    ///     dma_range.parent_bus_address::<u64>().unwrap(),
    ///     0xbbbb_0000_cccc
    /// );
    /// assert_eq!(dma_range.length::<u32>().unwrap(), 0xdddd);
    /// ```
    fn dma_ranges(
        self,
    ) -> Result<Option<impl Iterator<Item = Range<'a>> + use<'a, Self>>, PropertyError> {
        node_ranges(self, "dma-ranges")
    }
}

fn node_ranges<'a, N: Node<'a>>(
    node: N,
    prop_name: &str,
) -> Result<Option<impl Iterator<Item = Range<'a>> + use<'a, N>>, PropertyError> {
    let Some(property) = node.property(prop_name) else {
        return Ok(None);
    };
    if property.value().is_empty() {
        return Ok(Some(
            PropEncodedArrayIterator::empty().map(Range::from_cells),
        ));
    }
    Ok(Some(
        property
            .as_prop_encoded_array([
                node.address_cells().unwrap_or(DEFAULT_ADDRESS_CELLS) as usize,
                node.parent_address_space().address_cells as usize,
                node.size_cells().unwrap_or(DEFAULT_SIZE_CELLS) as usize,
            ])?
            .map(Range::from_cells),
    ))
}

impl<'a, T: Node<'a>> NodeStandard<'a> for T {}

/// The `#address-cells` and `#size-cells` properties of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AddressSpaceProperties {
    /// The `#address-cells` property.
    pub address_cells: u32,
    /// The `#size-cells` property.
    pub size_cells: u32,
}

impl Default for AddressSpaceProperties {
    fn default() -> Self {
        Self {
            address_cells: DEFAULT_ADDRESS_CELLS,
            size_cells: DEFAULT_SIZE_CELLS,
        }
    }
}

/// Accumulates `#address-cells` and `#size-cells` from a single property pass.
#[derive(Default)]
pub(crate) struct AddressSpaceTracker {
    address_cells: Option<u32>,
    size_cells: Option<u32>,
}

impl AddressSpaceTracker {
    pub(crate) fn observe(&mut self, name: &[u8], value: &[u8]) {
        match name {
            b"#address-cells" if self.address_cells.is_none() => {
                self.address_cells =
                    Some(u32::from_property_value(value).unwrap_or(DEFAULT_ADDRESS_CELLS));
            }
            b"#size-cells" if self.size_cells.is_none() => {
                self.size_cells =
                    Some(u32::from_property_value(value).unwrap_or(DEFAULT_SIZE_CELLS));
            }
            _ => {}
        }
    }

    pub(crate) const fn is_complete(&self) -> bool {
        self.address_cells.is_some() && self.size_cells.is_some()
    }

    pub(crate) fn finish(self) -> AddressSpaceProperties {
        AddressSpaceProperties {
            address_cells: self.address_cells.unwrap_or(DEFAULT_ADDRESS_CELLS),
            size_cells: self.size_cells.unwrap_or(DEFAULT_SIZE_CELLS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    struct ChainProp<'a>(&'a [u8]);

    impl<'a> Property<'a> for ChainProp<'a> {
        fn name(self) -> &'a str {
            "phandle"
        }

        fn value(self) -> &'a [u8] {
            self.0
        }
    }

    #[derive(Clone, Copy)]
    struct ChainNode<'a> {
        depth: usize,
        max_depth: usize,
        leaf_phandle: &'a [u8],
    }

    impl<'a> Node<'a> for ChainNode<'a> {
        type Property = ChainProp<'a>;
        type Properties = core::option::IntoIter<ChainProp<'a>>;
        type Children = core::option::IntoIter<Self>;

        fn name(self) -> &'a str {
            if self.depth == 0 { "" } else { "n" }
        }

        fn properties(self) -> Self::Properties {
            if self.depth == self.max_depth {
                Some(ChainProp(self.leaf_phandle)).into_iter()
            } else {
                None.into_iter()
            }
        }

        fn children(self) -> Self::Children {
            if self.depth < self.max_depth {
                Some(Self {
                    depth: self.depth + 1,
                    ..self
                })
                .into_iter()
            } else {
                None.into_iter()
            }
        }

        fn parent_address_space(self) -> AddressSpaceProperties {
            AddressSpaceProperties::default()
        }
    }

    #[derive(Clone, Copy)]
    struct ChainTree<'a> {
        max_depth: usize,
        leaf_phandle: &'a [u8],
    }

    impl<'a> Tree<'a> for ChainTree<'a> {
        type Node = ChainNode<'a>;

        fn root(self) -> Self::Node {
            ChainNode {
                depth: 0,
                max_depth: self.max_depth,
                leaf_phandle: self.leaf_phandle,
            }
        }
    }

    #[test]
    fn find_node_by_phandle_default_finds_node_beyond_stack_cap() {
        const DEPTH: usize = DEFAULT_MAX_DEPTH + 6;
        let ph_bytes = 0x42u32.to_be_bytes();
        let tree = ChainTree {
            max_depth: DEPTH,
            leaf_phandle: &ph_bytes,
        };
        let found = tree.find_node_by_phandle(0x42).unwrap();
        assert_eq!(found.depth, DEPTH);
        assert!(tree.find_node_by_phandle(0x99).is_none());
    }
}
