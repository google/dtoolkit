// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A flat, single-pass view of the structure block of a device tree.

use super::raw::{RawSubtreeCursor, RawSubtreeEvent};
use super::{Fdt, FdtNode, FdtProperty};

/// An item of the structure block of a device tree, as returned by
/// [`FdtNode::events`] and [`Fdt::events`].
///
/// The events follow the order of the tokens in the structure block: each
/// node starts with [`FdtEvent::BeginNode`], followed by its properties, then
/// by its children (each with its own events), and ends with
/// [`FdtEvent::EndNode`]. `FDT_NOP` tokens are skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FdtEvent<'a> {
    /// The start of a node (an `FDT_BEGIN_NODE` token).
    BeginNode {
        /// The name of the node, including the unit address, if any. The name
        /// of the root node is empty.
        name: &'a str,
        /// The byte offset of the node's `FDT_BEGIN_NODE` tag relative to the
        /// start of the `dt_struct` block, as returned by
        /// [`FdtNode::offset`].
        ///
        /// It can be passed to [`Fdt::node_at_offset`] to get the
        /// corresponding [`FdtNode`].
        offset: usize,
        /// The depth of the node below the node the iterator started at: 0 for
        /// that node, 1 for its children, and so on. For [`Fdt::events`], it is
        /// the depth below the root node.
        depth: usize,
    },
    /// A property of the node that was most recently started (an `FDT_PROP`
    /// token).
    Property(FdtProperty<'a>),
    /// The end of the node that was most recently started and not yet ended
    /// (an `FDT_END_NODE` token).
    EndNode {
        /// The depth of the node that ends, the same as in its
        /// [`FdtEvent::BeginNode`].
        depth: usize,
    },
}

/// An iterator over the events of a device tree node and its descendants.
///
/// See [`FdtNode::events`] for details.
#[derive(Debug, Clone)]
pub struct FdtEventIter<'a> {
    fdt: Fdt<'a>,
    cursor: RawSubtreeCursor,
}

impl<'a> FdtEventIter<'a> {
    pub(crate) fn new(node: FdtNode<'a>) -> Self {
        Self {
            fdt: node.fdt,
            cursor: RawSubtreeCursor::new(node.offset),
        }
    }

    /// Skips the remainder of the currently open node, including its remaining
    /// properties, all descendant nodes, and its closing [`FdtEvent::EndNode`].
    ///
    /// If called before the first event or after iteration has finished, this
    /// is a no-op.
    ///
    /// # Panics
    ///
    /// Panics if the underlying [`Fdt`] was constructed using an `*_unchecked`
    /// constructor and is not valid.
    pub fn skip_current_node(&mut self) {
        self.cursor
            .skip_current_node(self.fdt)
            .expect("Fdt should be valid");
    }
}

impl<'a> Iterator for FdtEventIter<'a> {
    type Item = FdtEvent<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let (event, depth) = self
            .cursor
            .next_event(self.fdt)
            .expect("Fdt should be valid")?;
        Some(match event {
            RawSubtreeEvent::BeginNode(node) => FdtEvent::BeginNode {
                name: node.name(self.fdt),
                offset: node.offset() - self.fdt.header().off_dt_struct() as usize,
                depth,
            },
            RawSubtreeEvent::Property(prop) => FdtEvent::Property(prop.to_property(self.fdt)),
            RawSubtreeEvent::EndNode => FdtEvent::EndNode { depth },
        })
    }
}

impl core::iter::FusedIterator for FdtEventIter<'_> {}
