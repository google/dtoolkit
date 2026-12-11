// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! A flat, single-pass view of the structure block of a device tree.

use super::raw::{RawSubtreeCursor, RawSubtreeEvent};
use super::{DEFAULT_MAX_DEPTH, Fdt, FdtNode, FdtProperty};
use crate::error::{FdtErrorKind, FdtParseError};
use crate::standard::{AddressSpaceProperties, NodeStandard};

/// An item of the structure block of a device tree, as returned by
/// [`FdtNode::events`] and [`Fdt::events`].
///
/// The events follow the order of the tokens in the structure block: each
/// node starts with [`FdtEvent::BeginNode`], followed by its properties, then
/// by its children (each with its own events), and ends with
/// [`FdtEvent::EndNode`]. `FDT_NOP` tokens are skipped.
#[derive(Debug, Clone, Copy, PartialEq)]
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

/// A depth-first iterator over the descendants of a device tree node.
/// See [`FdtNode::descendants`] for details.
#[derive(Debug, Clone)]
pub struct FdtDescendantIter<'a> {
    fdt: Fdt<'a>,
    cursor: Option<RawSubtreeCursor>,
    // The parser's default limit lets this hold any subtree accepted by Fdt::new.
    address_spaces: [AddressSpaceProperties; DEFAULT_MAX_DEPTH],
}

impl<'a> FdtDescendantIter<'a> {
    pub(crate) fn new(node: FdtNode<'a>) -> Self {
        let mut address_spaces = [AddressSpaceProperties::default(); DEFAULT_MAX_DEPTH];
        address_spaces[0] = node.address_space();
        Self {
            fdt: node.fdt,
            cursor: Some(RawSubtreeCursor::new(node.offset)),
            address_spaces,
        }
    }
}

impl<'a> Iterator for FdtDescendantIter<'a> {
    type Item = Result<FdtNode<'a>, FdtParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        let cursor = self.cursor.as_mut()?;
        while let Some((event, depth)) = cursor.next_event(self.fdt).expect("Fdt should be valid") {
            let (RawSubtreeEvent::BeginNode(raw), Some(parent_depth)) =
                (event, depth.checked_sub(1))
            else {
                continue;
            };
            if depth >= DEFAULT_MAX_DEPTH {
                self.cursor = None;
                return Some(Err(FdtParseError::new(
                    FdtErrorKind::MaxDepthExceeded,
                    raw.offset(),
                )));
            }

            let node = FdtNode {
                fdt: self.fdt,
                offset: raw.offset_u32(),
                parent_address_space: self.address_spaces[parent_depth],
            };
            // Deeper slots are overwritten when entering another branch.
            self.address_spaces[depth] = node.address_space();
            return Some(Ok(node));
        }
        None
    }
}

impl core::iter::FusedIterator for FdtDescendantIter<'_> {}
