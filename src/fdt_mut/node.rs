// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use core::fmt;
use core::fmt::{Display, Formatter};

use zerocopy::IntoBytes;

use crate::error::FdtMutError;
use crate::fdt::node::private::FdtChildIter;
use crate::fdt::property::FdtPropIter;
use crate::fdt::raw::{RawCursor, RawProperty, RawSubtreeCursor};
use crate::fdt::{
    FDT_BEGIN_NODE, FDT_END_NODE, FDT_TAGSIZE, Fdt, FdtNode, FdtProperty, FdtPropertyHeader,
};
use crate::fdt_mut::buffer::FdtBuffer;
use crate::fdt_mut::property::FdtPropMutIter;
use crate::fdt_mut::{FdtMut, FdtPropertyMut};
use crate::standard::{AddressSpaceProperties, NodeStandard};
use crate::util::{child_name_matches, impl_read_only_node_methods};
use crate::{Node, ToPropertyValue, Tree};

/// A mutable device tree node.
#[derive(Debug)]
pub struct FdtNodeMut<'a, B: FdtBuffer> {
    pub(crate) data: &'a mut FdtMut<B>,
    pub(crate) offset: u32,
    pub(crate) parent_address_space: AddressSpaceProperties,
}

#[derive(Debug)]
enum PropSearch {
    Found(RawProperty),
    End(RawCursor),
}

#[derive(Debug)]
enum ChildSearch {
    Found(u32),
    End(u32),
}

impl<B: FdtBuffer> FdtNodeMut<'_, B> {
    /// Finds property `name`, or returns the cursor at the end of the property
    /// section.
    fn find_raw_property(&self, name: &str) -> PropSearch {
        let fdt = self.data.as_read_only();
        let mut cursor = RawCursor::node_body(fdt, self.offset).expect("Fdt should be valid");
        while let Some(prop) = cursor.next_property(fdt).expect("Fdt should be valid") {
            if prop.name(fdt) == name {
                return PropSearch::Found(prop);
            }
        }
        PropSearch::End(cursor)
    }

    /// Returns a mutable property by its name.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    pub fn property_mut(&mut self, name: &str) -> Option<FdtPropertyMut<'_, B>> {
        match self.find_raw_property(name) {
            PropSearch::Found(raw) => Some(FdtPropertyMut::new(self.data, raw)),
            PropSearch::End(_) => None,
        }
    }

    /// Finds child `name` (using [`Node::child`] matching rules), or returns
    /// the offset of this node's `FDT_END_NODE` tag.
    fn find_raw_child(&self, name: &str) -> ChildSearch {
        let fdt = self.data.as_read_only();
        let mut cursor = RawCursor::node_children(fdt, self.offset).expect("Fdt should be valid");
        while let Some(child_offset) = cursor.peek_child(fdt).expect("Fdt should be valid") {
            let child_name = RawCursor::new(child_offset)
                .enter_node(fdt)
                .expect("Fdt should be valid")
                .name(fdt);
            if child_name_matches(child_name, name) {
                return ChildSearch::Found(child_offset);
            }
            cursor.skip_node(fdt).expect("Fdt should be valid");
        }
        ChildSearch::End(cursor.offset_u32())
    }

    /// Returns a mutable child node by its name (matching the rules of
    /// [`Node::child`]).
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut parent = fdt.find_node_mut("/a/b").unwrap();
    /// let child = parent.child_mut("c").unwrap();
    ///
    /// assert_eq!(child.name(), "c");
    /// ```
    pub fn child_mut(&mut self, name: &str) -> Option<FdtNodeMut<'_, B>> {
        match self.find_raw_child(name) {
            ChildSearch::Found(offset) => Some(FdtNodeMut {
                offset,
                parent_address_space: self.as_read_only().address_space(),
                data: self.data,
            }),
            ChildSearch::End(_) => None,
        }
    }

    /// Returns a [`ChildEntry`] for in-place lookup or insertion of child
    /// `name`.
    ///
    /// Lookup follows [`Node::child`] matching rules: a `name` without a unit
    /// address matches the first child with that base name (e.g. `"cpu"`
    /// matches `"cpu@0"` even if `"cpu@1"` also exists, so a plain `"cpu"`
    /// cannot be inserted while any `"cpu@*"` exists).
    ///
    /// # Performance
    ///
    /// Performs a linear scan over this node's properties and child subtrees to
    /// locate `name` or the end of the node.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::{ChildEntry, EMPTY_FDT_SIZE, FdtMut};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// match root.child_entry("chosen") {
    ///     ChildEntry::Occupied(_) => unreachable!(),
    ///     ChildEntry::Vacant(entry) => {
    ///         let mut chosen = entry.insert().unwrap();
    ///         chosen.add_property("bootargs", "ok").unwrap();
    ///     }
    /// }
    /// assert!(root.child("chosen").is_some());
    /// ```
    #[must_use]
    pub fn child_entry<'n>(&mut self, name: &'n str) -> ChildEntry<'_, 'n, B> {
        // Computed up front because both `Occupied` and `Vacant` need the
        // parent's `#address-cells`/`#size-cells`.
        let parent_address_space = self.as_read_only().address_space();
        match self.find_raw_child(name) {
            ChildSearch::Found(offset) => ChildEntry::Occupied(FdtNodeMut {
                data: self.data,
                offset,
                parent_address_space,
            }),
            ChildSearch::End(insert_offset) => ChildEntry::Vacant(VacantChildEntry {
                data: self.data,
                insert_offset,
                parent_address_space,
                name,
            }),
        }
    }

    /// Adds a new property to this node.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if `name` is not a valid
    /// device tree property name.
    ///
    /// Returns [`FdtMutError::DuplicateProperty`] if a property with the same
    /// name already exists on this node.
    ///
    /// Returns [`FdtMutError::Resize`] if resizing the buffer fails or if the
    /// property length or resulting FDT size exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn add_property<T: ToPropertyValue>(
        &mut self,
        name: &str,
        value: T,
    ) -> Result<FdtPropertyMut<'_, B>, FdtMutError> {
        if !crate::validate::is_valid_property_name(name, false) {
            return Err(FdtMutError::InvalidPropertyName);
        }
        let PropSearch::End(cursor) = self.find_raw_property(name) else {
            return Err(FdtMutError::DuplicateProperty);
        };
        let insert_offset = cursor.offset();

        let val_len = value.property_value_len();
        let padded_val_len_u64 = (val_len as u64)
            .checked_next_multiple_of(FDT_TAGSIZE as u64)
            .unwrap_or(u64::MAX);
        let required_space =
            padded_val_len_u64.saturating_add(size_of::<FdtPropertyHeader>() as u64);

        let nameoff = self
            .data
            .insert_dt_struct_and_string(insert_offset, required_space, name)?;
        let padded_val_len = Fdt::align_tag_offset(val_len);

        let val_len_u32 = u32::try_from(val_len).expect("len fits in u32");
        let raw = RawProperty::new(
            self.data.as_read_only(),
            cursor.offset_u32(),
            nameoff,
            val_len_u32,
        )
        .expect("buffer was resized to fit property");
        let data = self.data.data_mut();
        let header = FdtPropertyHeader::new(val_len_u32, nameoff);
        data[insert_offset..insert_offset + size_of::<FdtPropertyHeader>()]
            .copy_from_slice(header.as_bytes());

        self.data.write_property_value_with_padding(
            &value,
            val_len,
            padded_val_len,
            raw.value_offset(),
        );

        Ok(FdtPropertyMut::new(self.data, raw))
    }

    /// Removes a property from this node by its name.
    ///
    /// This is a convenience method that finds a property by name and calls
    /// [`FdtPropertyMut::remove`] on it.
    ///
    /// Returns `true` if the property was present and successfully removed,
    /// `false` otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b/c").unwrap();
    /// assert!(node.property("prop").is_some());
    /// assert!(node.remove_property("prop"));
    /// assert!(node.property("prop").is_none());
    /// assert!(!node.remove_property("prop"));
    /// ```
    pub fn remove_property(&mut self, name: &str) -> bool {
        if let Some(prop) = self.property_mut(name) {
            prop.remove();
            true
        } else {
            false
        }
    }

    /// Adds a new empty child node to this node and returns a mutable handle to
    /// it.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if `name` is empty or not a
    /// valid device tree node name.
    ///
    /// Returns [`FdtMutError::DuplicateNode`] if a matching child already
    /// exists on this node (using the same name-matching rules as
    /// [`Node::child`]).
    ///
    /// Returns [`FdtMutError::Resize`] if resizing the buffer fails or if the
    /// resulting FDT size exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let raw = include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// # let mut dtb = [0u8; 512];
    /// # dtb[..raw.len()].copy_from_slice(raw);
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut parent = fdt.find_node_mut("/a/b").unwrap();
    /// let child = parent.add_child("new-child").unwrap();
    /// assert_eq!(child.name(), "new-child");
    /// assert!(parent.child("new-child").is_some());
    /// ```
    pub fn add_child(&mut self, name: &str) -> Result<FdtNodeMut<'_, B>, FdtMutError> {
        validate_node_name(name)?;
        match self.child_entry(name) {
            ChildEntry::Occupied(_) => Err(FdtMutError::DuplicateNode),
            ChildEntry::Vacant(entry) => entry.insert_prevalidated(),
        }
    }

    /// Returns a mutable handle to an existing child matching `name`, or adds
    /// a new empty child named `name`.
    ///
    /// Equivalent to
    /// [`self.child_entry(name).or_insert()`](ChildEntry::or_insert), except
    /// that invalid names are rejected before scanning children. See
    /// [`Self::child_entry`] for unit-address matching rules.
    ///
    /// # Performance
    ///
    /// Performs a linear scan over this node's properties and child subtrees to
    /// locate `name` or the end of the node. If no matching child exists,
    /// inserting the new child shifts the data placed after the insertion point
    /// in time linear in the buffer size.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if `name` is empty or invalid,
    /// or [`FdtMutError::Resize`] if resizing the buffer fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// assert_eq!(root.find_or_add_child("chosen").unwrap().name(), "chosen");
    /// assert_eq!(root.find_or_add_child("chosen").unwrap().name(), "chosen");
    /// assert_eq!(root.children().count(), 1);
    /// ```
    pub fn find_or_add_child(&mut self, name: &str) -> Result<FdtNodeMut<'_, B>, FdtMutError> {
        validate_node_name(name)?;
        match self.child_entry(name) {
            ChildEntry::Occupied(node) => Ok(node),
            ChildEntry::Vacant(entry) => entry.insert_prevalidated(),
        }
    }

    /// Removes a child node by its name.
    ///
    /// This is a convenience method that searches for a child node by name and
    /// calls [`FdtNodeMut::remove`] on it if found.
    ///
    /// Returns `true` if the child was present and successfully removed,
    /// `false` otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut node = fdt.find_node_mut("/a/b").unwrap();
    /// assert!(node.child("c").is_some());
    /// assert!(node.remove_child("c"));
    /// assert!(node.child("c").is_none());
    /// assert!(!node.remove_child("c"));
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using
    /// [`FdtMut::new_unchecked`] or [`FdtMut::from_raw_unchecked`] and the FDT
    /// is not valid.
    pub fn remove_child(&mut self, name: &str) -> bool {
        if let Some(child) = self.child_mut(name) {
            child.remove().expect("child node is never the root node");
            true
        } else {
            false
        }
    }

    /// Removes the node by overwriting its structure with `NOP` tags.
    ///
    /// The memory previously occupied by this node, including its name,
    /// properties, and all nested child nodes, will be replaced with `NOP`
    /// tags, rendering it invisible to Device Tree iterators without
    /// requiring data to be shifted.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::RemoveRootNode`] if called on the root node.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::Node;
    /// use dtoolkit::fdt_mut::FdtMut;
    ///
    /// # let dtb = *include_bytes!("../../tests/dtb/test_traversal.dtb");
    /// let mut fdt = FdtMut::new(dtb).unwrap();
    /// let mut parent = fdt.find_node_mut("/a/b").unwrap();
    /// let child = parent.child_mut("c").unwrap();
    /// child.remove().unwrap();
    ///
    /// assert!(parent.child("c").is_none());
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using
    /// [`FdtMut::new_unchecked`] or [`FdtMut::from_raw_unchecked`] and the FDT
    /// is not valid.
    pub fn remove(self) -> Result<(), FdtMutError> {
        let fdt = self.data.as_read_only();
        if self.offset == fdt.root().offset {
            return Err(FdtMutError::RemoveRootNode);
        }
        let end_offset = RawSubtreeCursor::new(self.offset)
            .end_offset(fdt)
            .expect("Fdt should be valid");

        self.data
            .replace_with_nops(self.offset as usize, end_offset);
        Ok(())
    }

    /// Returns a mutable iterator over the properties of this node.
    pub fn properties_mut(&mut self) -> FdtPropMutIter<'_, B> {
        FdtPropMutIter::new(self.data, self.offset)
    }

    /// Returns a mutable iterator over the children of this node.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    pub fn children_mut(&mut self) -> private::FdtChildMutIter<'_, B> {
        let address_space = self.as_read_only().address_space();
        private::FdtChildMutIter::new(self.data, self.offset, address_space)
    }

    /// Returns a read only view of this node.
    #[must_use]
    pub fn as_read_only(&self) -> FdtNode<'_> {
        let fdt = self.data.as_read_only();
        FdtNode {
            fdt,
            offset: self.offset,
            parent_address_space: self.parent_address_space,
        }
    }

    /// Returns the byte offset of this node's `FDT_BEGIN_NODE` tag relative to
    /// the start of the `dt_struct` block.
    ///
    /// Note that mutating the FDT in a way that removes this node or shifts,
    /// grows, or compacts the `dt_struct` block may invalidate this offset.
    ///
    /// For more details, refer to [`FdtNode::offset`].
    #[must_use]
    pub fn offset(&self) -> usize {
        self.as_read_only().offset()
    }

    /// Returns the `#address-cells` and `#size-cells` properties of this
    /// node's parent node.
    #[must_use]
    pub fn parent_address_space(&self) -> AddressSpaceProperties {
        self.parent_address_space
    }

    impl_read_only_node_methods!(
        node = FdtNode<'_>,
        property = FdtProperty<'_>,
        properties = FdtPropIter<'_>,
        children = FdtChildIter<'_>,
    );
}

impl<B: FdtBuffer> Display for FdtNodeMut<'_, B> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(f, "{}", self.as_read_only())
    }
}

/// A view into a single child node in an [`FdtNodeMut`], which may either be
/// occupied or vacant.
///
/// Returned by [`FdtNodeMut::child_entry`].
#[derive(Debug)]
pub enum ChildEntry<'a, 'n, B: FdtBuffer> {
    /// An existing child node.
    Occupied(FdtNodeMut<'a, B>),
    /// A vacant child node slot.
    Vacant(VacantChildEntry<'a, 'n, B>),
}

impl<'a, B: FdtBuffer> ChildEntry<'a, '_, B> {
    /// Returns the name of this child entry (the matched child's full name if
    /// occupied, or the requested name if vacant).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Occupied(node) => node.name(),
            Self::Vacant(entry) => entry.name(),
        }
    }

    /// Ensures the child node exists by inserting an empty child if vacant,
    /// and returns a mutable handle to it.
    ///
    /// # Performance
    ///
    /// If the entry is vacant, inserting the child shifts the data placed after
    /// the insertion point in time linear in the buffer size.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if vacant and the name is empty
    /// or invalid, or [`FdtMutError::Resize`] if resizing the buffer fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn or_insert(self) -> Result<FdtNodeMut<'a, B>, FdtMutError> {
        match self {
            Self::Occupied(node) => Ok(node),
            Self::Vacant(entry) => entry.insert(),
        }
    }
}

/// A view into a vacant child node slot in an [`FdtNodeMut`].
///
/// Part of [`ChildEntry`].
#[derive(Debug)]
pub struct VacantChildEntry<'a, 'n, B: FdtBuffer> {
    data: &'a mut FdtMut<B>,
    insert_offset: u32,
    parent_address_space: AddressSpaceProperties,
    name: &'n str,
}

impl<'a, 'n, B: FdtBuffer> VacantChildEntry<'a, 'n, B> {
    /// Returns the name of the child node to be inserted.
    #[must_use]
    pub const fn name(&self) -> &'n str {
        self.name
    }

    /// Inserts an empty child node and returns a mutable handle to it.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Performance
    ///
    /// Inserting a child node shifts the data placed after the insertion point
    /// in time linear in the buffer size.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if the name is empty or
    /// invalid, or [`FdtMutError::Resize`] if resizing the buffer fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn insert(self) -> Result<FdtNodeMut<'a, B>, FdtMutError> {
        validate_node_name(self.name)?;
        self.insert_prevalidated()
    }

    /// Inserts an empty child node assuming `self.name` has already been
    /// validated.
    fn insert_prevalidated(self) -> Result<FdtNodeMut<'a, B>, FdtMutError> {
        let insert_offset = self.insert_offset as usize;
        let required_space = Fdt::align_tag_offset(self.name.len() + 1) + 2 * FDT_TAGSIZE;
        self.data
            .shift_dt_struct(insert_offset, required_space as u64)?;

        let slot = &mut self.data.data_mut()[insert_offset..insert_offset + required_space];
        slot.fill(0);
        FDT_BEGIN_NODE
            .to_be_bytes()
            .write_to_prefix(slot)
            .expect("slot is large enough");
        self.name
            .write_to_prefix(&mut slot[FDT_TAGSIZE..])
            .expect("slot is large enough");
        FDT_END_NODE
            .to_be_bytes()
            .write_to_suffix(slot)
            .expect("slot is large enough");

        Ok(FdtNodeMut {
            offset: self.insert_offset,
            parent_address_space: self.parent_address_space,
            data: self.data,
        })
    }
}

fn validate_node_name(name: &str) -> Result<(), FdtMutError> {
    if name.is_empty() || !crate::validate::is_valid_node_name(name, false) {
        return Err(FdtMutError::InvalidNodeName);
    }
    Ok(())
}

pub(crate) mod private {
    use crate::fdt::raw::CursorState;
    use crate::fdt_mut::buffer::FdtBuffer;
    use crate::fdt_mut::{FdtMut, FdtNodeMut};
    use crate::standard::AddressSpaceProperties;

    /// A mutable iterator over the children of a device tree node.
    #[derive(Debug)]
    pub struct FdtChildMutIter<'a, B: FdtBuffer> {
        data: &'a mut FdtMut<B>,
        parent_address_space: AddressSpaceProperties,
        state: CursorState,
    }

    impl<'a, B: FdtBuffer> FdtChildMutIter<'a, B> {
        pub(super) const fn new(
            data: &'a mut FdtMut<B>,
            parent_offset: u32,
            parent_address_space: AddressSpaceProperties,
        ) -> Self {
            Self {
                data,
                parent_address_space,
                state: CursorState::Start(parent_offset),
            }
        }

        /// Returns the next mutable child.
        ///
        /// # Panics
        ///
        /// Panics if the underlying device tree data is invalid.
        pub fn next(&mut self) -> Option<FdtNodeMut<'_, B>> {
            let offset = self.state.next_child(self.data.as_read_only())?;
            Some(FdtNodeMut {
                offset,
                parent_address_space: self.parent_address_space,
                data: self.data,
            })
        }
    }
}
