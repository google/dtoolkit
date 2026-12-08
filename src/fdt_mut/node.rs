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
use crate::util::impl_read_only_node_methods;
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

    /// Returns a [`PropertyEntry`] for in-place inspection, modification, or
    /// insertion of property `name` in a single scan.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    /// use dtoolkit::{Node, Property};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// root.property_entry("model").or_insert("default").unwrap();
    /// root.property_entry("model").or_insert("ignored").unwrap();
    /// assert_eq!(
    ///     root.property("model").unwrap().value_as::<&str>(),
    ///     Ok("default")
    /// );
    /// ```
    pub fn property_entry<'n>(&mut self, name: &'n str) -> PropertyEntry<'_, 'n, B> {
        match self.find_raw_property(name) {
            PropSearch::Found(raw) => PropertyEntry::Occupied(FdtPropertyMut::new(self.data, raw)),
            PropSearch::End(cursor) => PropertyEntry::Vacant(VacantPropertyEntry {
                data: self.data,
                insert_offset: cursor.offset_u32(),
                name,
            }),
        }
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
        let child = self.as_read_only().child(name)?;
        Some(FdtNodeMut {
            offset: child.offset,
            parent_address_space: child.parent_address_space,
            data: self.data,
        })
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
        match self.property_entry(name) {
            PropertyEntry::Occupied(_) => Err(FdtMutError::DuplicateProperty),
            PropertyEntry::Vacant(entry) => entry.insert(value),
        }
    }

    /// Sets property `name` to `value`, updating it in place if present or
    /// inserting it otherwise.
    ///
    /// Convenience wrapper around
    /// [`self.property_entry(name).insert_entry(value)`](PropertyEntry::insert_entry).
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if `name` is not a valid
    /// device tree property name, or [`FdtMutError::Resize`] if resizing fails
    /// or exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    /// use dtoolkit::{Node, Property};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// root.set_property("model", "a").unwrap();
    /// root.set_property("model", "longer-model").unwrap();
    /// assert_eq!(
    ///     root.property("model").unwrap().value_as::<&str>(),
    ///     Ok("longer-model")
    /// );
    /// ```
    pub fn set_property<T: ToPropertyValue>(
        &mut self,
        name: &str,
        value: T,
    ) -> Result<FdtPropertyMut<'_, B>, FdtMutError> {
        self.property_entry(name).insert_entry(value)
    }

    /// Sets property `name` to `len` zero-initialized bytes and returns a
    /// mutable slice over its value bytes.
    ///
    /// Resizes and zeroes the property in place if present, or inserts a new
    /// zero-initialized property otherwise. Equivalent to
    /// [`set_property`](Self::set_property) with an all-zero slice of length
    /// `len`, without needing a temporary buffer. Leaves the FDT unchanged on
    /// error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if `name` is not a valid
    /// device tree property name, or [`FdtMutError::Resize`] if resizing fails
    /// or exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    ///
    /// # Examples
    ///
    /// ```
    /// use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtMut};
    /// use dtoolkit::{Node, Property};
    ///
    /// let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    /// let mut root = fdt.root_mut();
    /// let slot = root.set_property_placeholder("rng-seed", 4).unwrap();
    /// slot.copy_from_slice(&[1, 2, 3, 4]);
    /// assert_eq!(root.property("rng-seed").unwrap().value(), &[1, 2, 3, 4]);
    /// ```
    pub fn set_property_placeholder(
        &mut self,
        name: &str,
        len: usize,
    ) -> Result<&mut [u8], FdtMutError> {
        match self.property_entry(name) {
            PropertyEntry::Occupied(mut prop) => {
                prop.reset_zeroed(len)?;
                Ok(prop.into_value_mut())
            }
            PropertyEntry::Vacant(entry) => Ok(entry.insert_placeholder(len)?.into_value_mut()),
        }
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
        if name.is_empty() || !crate::validate::is_valid_node_name(name, false) {
            return Err(FdtMutError::InvalidNodeName);
        }
        if self.child(name).is_some() {
            return Err(FdtMutError::DuplicateNode);
        }

        let node = self.as_read_only();
        let parent_address_space = node.address_space();
        let end_offset = RawSubtreeCursor::new(self.offset)
            .end_offset(node.fdt)
            .expect("Fdt should be valid");
        let insert_offset = end_offset - FDT_TAGSIZE;

        let required_space = (name.len() + 1).next_multiple_of(FDT_TAGSIZE) + 2 * FDT_TAGSIZE;
        self.data
            .shift_dt_struct(insert_offset, required_space as u64)?;

        let slot = &mut self.data.data_mut()[insert_offset..insert_offset + required_space];
        slot.fill(0);
        FDT_BEGIN_NODE
            .to_be_bytes()
            .write_to_prefix(slot)
            .expect("slot is large enough");
        name.write_to_prefix(&mut slot[FDT_TAGSIZE..])
            .expect("slot is large enough");
        FDT_END_NODE
            .to_be_bytes()
            .write_to_suffix(slot)
            .expect("slot is large enough");

        Ok(FdtNodeMut {
            offset: u32::try_from(insert_offset).expect("offset fits in u32"),
            parent_address_space,
            data: self.data,
        })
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

/// A view into a single property in an [`FdtNodeMut`], which may either be
/// occupied or vacant.
///
/// Returned by [`FdtNodeMut::property_entry`].
#[derive(Debug)]
pub enum PropertyEntry<'a, 'n, B: FdtBuffer> {
    /// An existing property.
    Occupied(FdtPropertyMut<'a, B>),
    /// A vacant property slot.
    Vacant(VacantPropertyEntry<'a, 'n, B>),
}

impl<'a, B: FdtBuffer> PropertyEntry<'a, '_, B> {
    /// Returns the name of this property entry.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Occupied(prop) => prop.as_read_only().name,
            Self::Vacant(entry) => entry.name(),
        }
    }

    /// Ensures the property exists by inserting `default` if vacant, and
    /// returns a mutable handle to it.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] or [`FdtMutError::Resize`]
    /// if vacant and insertion fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn or_insert<T: ToPropertyValue>(
        self,
        default: T,
    ) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        match self {
            Self::Occupied(prop) => Ok(prop),
            Self::Vacant(entry) => entry.insert(default),
        }
    }

    /// Ensures the property exists by inserting the result of `default` if
    /// vacant, and returns a mutable handle to it.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] or [`FdtMutError::Resize`]
    /// if vacant and insertion fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn or_insert_with<T: ToPropertyValue, F: FnOnce() -> T>(
        self,
        default: F,
    ) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        match self {
            Self::Occupied(prop) => Ok(prop),
            Self::Vacant(entry) => entry.insert(default()),
        }
    }

    /// Ensures the property exists by inserting a zero-initialized `len`-byte
    /// property if vacant, and returns a mutable handle to it.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] or [`FdtMutError::Resize`]
    /// if vacant and insertion fails.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn or_insert_placeholder(self, len: usize) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        match self {
            Self::Occupied(prop) => Ok(prop),
            Self::Vacant(entry) => entry.insert_placeholder(len),
        }
    }

    /// Sets the value of the entry, updating an existing property or inserting
    /// a new one, and returns a mutable handle to it.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if vacant and the name is
    /// invalid, or [`FdtMutError::Resize`] if resizing fails or exceeds
    /// `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn insert_entry<T: ToPropertyValue>(
        self,
        value: T,
    ) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        match self {
            Self::Occupied(mut prop) => {
                prop.set_value(value)?;
                Ok(prop)
            }
            Self::Vacant(entry) => entry.insert(value),
        }
    }
}

/// A view into a vacant property slot in an [`FdtNodeMut`].
///
/// Part of [`PropertyEntry`].
#[derive(Debug)]
pub struct VacantPropertyEntry<'a, 'n, B: FdtBuffer> {
    data: &'a mut FdtMut<B>,
    insert_offset: u32,
    name: &'n str,
}

impl<'a, 'n, B: FdtBuffer> VacantPropertyEntry<'a, 'n, B> {
    /// Returns the name of the property to be inserted.
    #[must_use]
    pub const fn name(&self) -> &'n str {
        self.name
    }

    /// Inserts the property with `value` and returns a mutable handle to it.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if the name is invalid, or
    /// [`FdtMutError::Resize`] if resizing fails or exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn insert<T: ToPropertyValue>(
        mut self,
        value: T,
    ) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        let val_len = value.property_value_len();
        let (raw, padded_val_len) = self.insert_raw(val_len)?;
        self.data.write_property_value_with_padding(
            &value,
            val_len,
            padded_val_len,
            raw.value_offset(),
        );
        Ok(FdtPropertyMut::new(self.data, raw))
    }

    /// Inserts a zero-initialized property of `len` bytes and returns a mutable
    /// handle to it.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if the name is invalid, or
    /// [`FdtMutError::Resize`] if resizing fails or exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn insert_placeholder(mut self, len: usize) -> Result<FdtPropertyMut<'a, B>, FdtMutError> {
        let (raw, padded_val_len) = self.insert_raw(len)?;
        let value_offset = raw.value_offset();
        self.data.data_mut()[value_offset..value_offset + padded_val_len].fill(0);
        Ok(FdtPropertyMut::new(self.data, raw))
    }

    fn insert_raw(&mut self, val_len: usize) -> Result<(RawProperty, usize), FdtMutError> {
        if !crate::validate::is_valid_property_name(self.name, false) {
            return Err(FdtMutError::InvalidPropertyName);
        }
        let insert_offset = self.insert_offset as usize;
        let padded_val_len_u64 = (val_len as u64)
            .checked_next_multiple_of(FDT_TAGSIZE as u64)
            .unwrap_or(u64::MAX);
        let required_space =
            padded_val_len_u64.saturating_add(size_of::<FdtPropertyHeader>() as u64);

        let nameoff =
            self.data
                .insert_dt_struct_and_string(insert_offset, required_space, self.name)?;
        let padded_val_len = Fdt::align_tag_offset(val_len);
        let val_len_u32 = u32::try_from(val_len).expect("len fits in u32");
        let raw = RawProperty::new(
            self.data.as_read_only(),
            self.insert_offset,
            nameoff,
            val_len_u32,
        )
        .expect("buffer was resized to fit property");
        let header = FdtPropertyHeader::new(val_len_u32, nameoff);
        self.data.data_mut()[insert_offset..insert_offset + size_of::<FdtPropertyHeader>()]
            .copy_from_slice(header.as_bytes());
        Ok((raw, padded_val_len))
    }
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
