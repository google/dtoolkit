// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Zero-allocation caller-scratch lookup index for [`Fdt`].
//!
//! This module provides [`FdtIndex`], which builds compact hash tables over an
//! [`Fdt`] inside a caller-provided `&mut [u8]` scratch buffer for fast
//! repeated phandle and path lookups without heap allocation.

use core::fmt::{self, Debug, Formatter};

// Glob import to avoid duplicate import errors if the `derive` feature is
// enabled on `zerocopy`. See https://github.com/google/zerocopy/issues/1587.
#[allow(
    clippy::wildcard_imports,
    reason = "avoid duplicate import errors if the derive feature is enabled on zerocopy"
)]
use zerocopy_derive::*;

use crate::Tree;
use crate::error::BufferError;
use crate::fdt::raw::{RawSubtreeCursor, RawSubtreeEvent};
use crate::fdt::{Fdt, FdtNode, PhandleTracker};
use crate::scratch::{
    ArenaError, BumpArena, ChildIndex, ChildIndexRef, FixedVec, IdTable, IdTableRef, NONE, hash_u32,
};
use crate::standard::{AddressSpaceProperties, AddressSpaceTracker, is_valid_phandle};

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C)]
struct NodeRecord {
    offset: u32,
    parent: u32,
    addr_cells: u32,
    size_cells: u32,
}

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C)]
struct PhandleEntry {
    phandle: u32,
    node_idx: u32,
}

struct IndexCaps {
    nodes: usize,
    phandles: usize,
}

impl IndexCaps {
    fn required_scratch(&self) -> Result<usize, ArenaError> {
        let mut sizing = BumpArena::sizing();
        let _ = IndexPools::alloc_in(&mut sizing, self)?;
        sizing.total_required()
    }
}

struct IndexPools<'s> {
    nodes: &'s mut [NodeRecord],
    phandle_entries: FixedVec<'s, PhandleEntry>,
    phandle_table: IdTable<'s>,
    children: ChildIndex<'s>,
}

impl<'s> IndexPools<'s> {
    fn alloc_in(arena: &mut BumpArena<'s>, caps: &IndexCaps) -> Result<Self, ArenaError> {
        Ok(Self {
            nodes: arena.alloc_slice(caps.nodes)?,
            phandle_entries: arena.alloc_vec(caps.phandles)?,
            phandle_table: IdTable::new_in(arena, caps.phandles)?,
            children: ChildIndex::new_in(arena, caps.nodes.saturating_sub(1))?,
        })
    }
}

/// A zero-allocation lookup index over an [`Fdt`], backed by a caller-supplied
/// scratch buffer.
///
/// Building an `FdtIndex` performs a linear scan over `dt_struct` to index all
/// nodes and phandles, after which [`find_node`](Self::find_node) runs in time
/// proportional to path depth and
/// [`find_node_by_phandle`](Self::find_node_by_phandle) runs in constant time.
///
/// `FdtIndex` implements [`Tree`], so
/// [`TreeStandard`](crate::standard::TreeStandard) helpers (`cpus`, `memory`,
/// `chosen`, `aliases`, `find_node_by_alias`, `find_node_by_phandle`) use the
/// indexed lookups automatically.
///
/// # Performance
///
/// Internal open-addressed hash tables use fast non-cryptographic hashes
/// (two-round multiplicative integer mixing for phandles and 32-bit FNV-1a for
/// child names). Typical DTBs build in `O(n)` time, while adversarially crafted
/// colliding keys can degrade build and lookup time toward `O(n^2)`.
///
/// # Examples
///
/// ```
/// use dtoolkit::fdt::Fdt;
/// use dtoolkit::index::FdtIndex;
/// use dtoolkit::{Node, Tree};
///
/// # let dtb = include_bytes!("../tests/dtb/test_props.dtb");
/// let fdt = Fdt::new(dtb).unwrap();
/// let mut scratch = [0u8; 256];
/// assert!(FdtIndex::required_scratch(fdt) <= scratch.len());
///
/// let index = FdtIndex::new(fdt, &mut scratch).unwrap();
/// let node = index.find_node_by_phandle(0x1234).unwrap();
/// assert_eq!(node.name(), "standard-props@1");
/// assert_eq!(
///     index.find_node("/standard-props").unwrap().offset(),
///     node.offset()
/// );
/// ```
#[derive(Clone, Copy)]
pub struct FdtIndex<'a, 's> {
    fdt: Fdt<'a>,
    nodes: &'s [NodeRecord],
    phandle_entries: &'s [PhandleEntry],
    phandle_table: IdTableRef<'s>,
    children: ChildIndexRef<'s>,
}

impl<'a, 's> FdtIndex<'a, 's> {
    /// Returns the number of scratch bytes guaranteed to be sufficient to
    /// build an [`FdtIndex`] for `fdt`, regardless of slice alignment.
    ///
    /// # Panics
    ///
    /// Panics if `fdt` was constructed using an `*_unchecked` constructor and
    /// is not valid.
    #[must_use]
    pub fn required_scratch(fdt: Fdt<'_>) -> usize {
        count_fdt(fdt).required_scratch().unwrap_or(usize::MAX)
    }

    /// Builds an [`FdtIndex`] over `fdt` using `scratch` as backing storage.
    ///
    /// Any existing contents of `scratch` are overwritten. Call
    /// [`required_scratch`](Self::required_scratch) to determine the required
    /// buffer size ahead of time.
    ///
    /// # Errors
    ///
    /// Returns [`BufferError::OutOfSpace`] if `scratch` is too small to hold
    /// the index tables for `fdt`.
    ///
    /// # Panics
    ///
    /// Panics if `fdt` was constructed using an `*_unchecked` constructor and
    /// is not valid.
    pub fn new(fdt: Fdt<'a>, scratch: &'s mut [u8]) -> Result<Self, BufferError> {
        let capacity = scratch.len();
        let caps = count_fdt(fdt);
        let requested = caps.required_scratch().unwrap_or(usize::MAX);
        let oos = || BufferError::OutOfSpace {
            requested,
            capacity,
        };

        let mut arena = BumpArena::new(scratch);
        let mut pools = IndexPools::alloc_in(&mut arena, &caps).map_err(|_| oos())?;
        populate(fdt, &mut pools);

        Ok(Self {
            fdt,
            nodes: pools.nodes,
            phandle_entries: pools.phandle_entries.into_slice(),
            phandle_table: pools.phandle_table.into_ref(),
            children: pools.children.into_ref(),
        })
    }

    /// Returns the underlying [`Fdt`].
    #[must_use]
    pub const fn fdt(self) -> Fdt<'a> {
        self.fdt
    }

    /// Returns the number of indexed nodes (including the root node).
    #[must_use]
    pub const fn node_count(self) -> usize {
        self.nodes.len()
    }

    /// Returns the number of unique valid phandles indexed.
    #[must_use]
    pub const fn phandle_count(self) -> usize {
        self.phandle_entries.len()
    }

    /// Returns the root node of the indexed device tree.
    #[must_use]
    pub fn root(self) -> FdtNode<'a> {
        self.node_from_record(self.nodes[0])
    }

    /// Finds a node by its phandle (`phandle` or `linux,phandle`).
    ///
    /// Returns `None` for reserved phandle values (`0` and `u32::MAX`) or if no
    /// node in the tree has the given phandle.
    #[must_use]
    pub fn find_node_by_phandle(self, phandle: u32) -> Option<FdtNode<'a>> {
        if !is_valid_phandle(phandle) {
            return None;
        }
        let id = self.phandle_table.find(hash_u32(phandle), |id| {
            self.phandle_entries[id as usize].phandle == phandle
        })?;
        let node_idx = self.phandle_entries[id as usize].node_idx;
        Some(self.node_from_record(self.nodes[node_idx as usize]))
    }

    /// Finds a node by its path using the index.
    ///
    /// Matches [`Tree::find_node`] path and unit-address semantics.
    #[must_use]
    pub fn find_node(self, path: &str) -> Option<FdtNode<'a>> {
        if !path.starts_with('/') {
            return None;
        }
        let mut cur_idx = 0u32;
        if path == "/" {
            return Some(self.node_from_record(self.nodes[0]));
        }
        for component in path.split('/').filter(|s| !s.is_empty()) {
            cur_idx = self.find_child_idx(cur_idx, component)?;
        }
        Some(self.node_from_record(self.nodes[cur_idx as usize]))
    }

    fn find_child_idx(self, parent_idx: u32, query: &str) -> Option<u32> {
        self.children.find_dt(parent_idx, query.as_bytes(), |id| {
            let rec = self.nodes[id as usize];
            (rec.parent == parent_idx).then(|| self.fdt.node_name_bytes_at(rec.offset))
        })
    }

    fn node_from_record(self, rec: NodeRecord) -> FdtNode<'a> {
        let parent_address_space = if rec.parent == NONE {
            AddressSpaceProperties::default()
        } else {
            let parent = self.nodes[rec.parent as usize];
            AddressSpaceProperties {
                address_cells: parent.addr_cells,
                size_cells: parent.size_cells,
            }
        };
        FdtNode {
            fdt: self.fdt,
            offset: rec.offset,
            parent_address_space,
        }
    }
}

impl<'a> Tree<'a> for FdtIndex<'a, '_> {
    type Node = FdtNode<'a>;

    fn root(self) -> FdtNode<'a> {
        FdtIndex::root(self)
    }

    fn find_node(self, path: &str) -> Option<FdtNode<'a>> {
        FdtIndex::find_node(self, path)
    }

    fn find_node_by_phandle_impl(self, phandle: u32) -> Option<FdtNode<'a>> {
        FdtIndex::find_node_by_phandle(self, phandle)
    }
}

impl Debug for FdtIndex<'_, '_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("FdtIndex")
            .field("fdt", &self.fdt)
            .field("node_count", &self.nodes.len())
            .field("phandle_count", &self.phandle_entries.len())
            .finish_non_exhaustive()
    }
}

fn count_fdt(fdt: Fdt<'_>) -> IndexCaps {
    let mut cursor = RawSubtreeCursor::new(fdt.root().offset);
    let mut nodes = 0usize;
    let mut phandles = 0usize;
    let mut phandle = PhandleTracker::default();

    while let Some((event, _)) = cursor.next_event(fdt).expect("Fdt should be valid") {
        match event {
            RawSubtreeEvent::BeginNode(_) => {
                if core::mem::take(&mut phandle).finish().is_some() {
                    phandles += 1;
                }
                nodes += 1;
            }
            RawSubtreeEvent::Property(prop) => phandle.observe(fdt, prop),
            RawSubtreeEvent::EndNode => {
                if core::mem::take(&mut phandle).finish().is_some() {
                    phandles += 1;
                }
            }
        }
    }

    IndexCaps { nodes, phandles }
}

fn flush_node_props(
    pools: &mut IndexPools<'_>,
    node_idx: u32,
    phandle: PhandleTracker,
    addr_space: AddressSpaceTracker,
) {
    if node_idx == NONE {
        return;
    }
    let resolved = addr_space.finish();
    pools.nodes[node_idx as usize].addr_cells = resolved.address_cells;
    pools.nodes[node_idx as usize].size_cells = resolved.size_cells;

    let Some(ph) = phandle.finish() else {
        return;
    };
    pools
        .phandle_table
        .upsert_entry(
            &mut pools.phandle_entries,
            hash_u32(ph),
            PhandleEntry {
                phandle: ph,
                node_idx,
            },
            false,
            |entry| entry.phandle == ph,
        )
        .expect("phandle entry capacity matches phandle count");
}

fn populate(fdt: Fdt<'_>, pools: &mut IndexPools<'_>) {
    let mut cursor = RawSubtreeCursor::new(fdt.root().offset);
    let mut next_idx = 0u32;
    let mut current = NONE;
    let mut in_props = false;
    let mut phandle = PhandleTracker::default();
    let mut addr_space = AddressSpaceTracker::default();

    while let Some((event, _)) = cursor.next_event(fdt).expect("Fdt should be valid") {
        match event {
            RawSubtreeEvent::BeginNode(raw_node) => {
                if in_props {
                    flush_node_props(
                        pools,
                        current,
                        core::mem::take(&mut phandle),
                        core::mem::take(&mut addr_space),
                    );
                }

                let node_idx = next_idx;
                next_idx += 1;
                pools.nodes[node_idx as usize] = NodeRecord {
                    offset: raw_node.offset_u32(),
                    parent: current,
                    addr_cells: 0,
                    size_cells: 0,
                };

                if current != NONE {
                    let name = raw_node.name_bytes(fdt);
                    let nodes = &*pools.nodes;
                    pools.children.insert(current, name, node_idx, |id| {
                        let rec = nodes[id as usize];
                        (rec.parent == current).then(|| fdt.node_name_bytes_at(rec.offset))
                    });
                }

                current = node_idx;
                in_props = true;
            }
            RawSubtreeEvent::Property(prop) => {
                phandle.observe(fdt, prop);
                if !addr_space.is_complete() {
                    let name = fdt
                        .string_bytes(prop.nameoff() as usize)
                        .expect("Fdt should be valid");
                    addr_space.observe(name, prop.value(fdt));
                }
            }
            RawSubtreeEvent::EndNode => {
                if in_props {
                    in_props = false;
                    flush_node_props(
                        pools,
                        current,
                        core::mem::take(&mut phandle),
                        core::mem::take(&mut addr_space),
                    );
                }
                current = pools.nodes[current as usize].parent;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizing_matches_bump_arena_consumption_exactly() {
        for dtb in [
            include_bytes!("../tests/dtb/test.dtb").as_slice(),
            include_bytes!("../tests/dtb/test_props.dtb").as_slice(),
            include_bytes!("../tests/dtb/test_standard.dtb").as_slice(),
            include_bytes!("../tests/dtb/test_traversal.dtb").as_slice(),
        ] {
            let fdt = Fdt::new(dtb).unwrap();
            let caps = count_fdt(fdt);
            let mut sizing = BumpArena::sizing();
            let _ = IndexPools::alloc_in(&mut sizing, &caps).unwrap();

            let mut backing = vec![0u8; sizing.total_required().unwrap()];
            let mut arena = BumpArena::new(&mut backing);
            let _pools = IndexPools::alloc_in(&mut arena, &caps).unwrap();
            assert_eq!(arena.consumed(), sizing.peak());
        }
    }
}
