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

impl<'a, B: FdtBuffer> FdtNodeMut<'a, B> {
    pub(crate) const fn new(
        data: &'a mut FdtMut<B>,
        offset: u32,
        parent_address_space: AddressSpaceProperties,
    ) -> Self {
        Self {
            data,
            offset,
            parent_address_space,
        }
    }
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

    fn validate_and_find_property(&self, name: &str) -> Result<PropSearch, FdtMutError> {
        if !crate::validate::is_valid_property_name(name, false) {
            return Err(FdtMutError::InvalidPropertyName);
        }
        Ok(self.find_raw_property(name))
    }

    fn property_struct_space(val_len: usize) -> u64 {
        let padded_val_len_u64 = (val_len as u64)
            .checked_next_multiple_of(FDT_TAGSIZE as u64)
            .unwrap_or(u64::MAX);
        padded_val_len_u64.saturating_add(size_of::<FdtPropertyHeader>() as u64)
    }

    fn write_property_header_at(
        &mut self,
        offset: u32,
        nameoff: u32,
        val_len: usize,
    ) -> (RawProperty, usize) {
        let padded_val_len = Fdt::align_tag_offset(val_len);
        let val_len_u32 = u32::try_from(val_len).expect("len fits in u32");
        let raw = RawProperty::new(self.data.as_read_only(), offset, nameoff, val_len_u32)
            .expect("buffer was resized to fit property");
        let header = FdtPropertyHeader::new(val_len_u32, nameoff);
        self.data.data_mut()[raw.offset()..raw.value_offset()].copy_from_slice(header.as_bytes());
        (raw, padded_val_len)
    }

    fn write_property_at<T: ToPropertyValue + ?Sized>(
        &mut self,
        offset: u32,
        nameoff: u32,
        value: &T,
        val_len: usize,
    ) -> RawProperty {
        let (raw, padded_val_len) = self.write_property_header_at(offset, nameoff, val_len);
        self.data.write_property_value_with_padding(
            value,
            val_len,
            padded_val_len,
            raw.value_offset(),
        );
        raw
    }

    fn insert_property_raw(
        &mut self,
        insert_offset: u32,
        name: &str,
        val_len: usize,
    ) -> Result<(RawProperty, usize), FdtMutError> {
        let required_space = Self::property_struct_space(val_len);
        let nameoff =
            self.data
                .insert_dt_struct_and_string(insert_offset as usize, required_space, name)?;
        Ok(self.write_property_header_at(insert_offset, nameoff, val_len))
    }

    fn insert_property<T: ToPropertyValue>(
        &mut self,
        insert_offset: u32,
        name: &str,
        value: &T,
    ) -> Result<FdtPropertyMut<'_, B>, FdtMutError> {
        let val_len = value.property_value_len();
        let required_space = Self::property_struct_space(val_len);
        let nameoff =
            self.data
                .insert_dt_struct_and_string(insert_offset as usize, required_space, name)?;
        let raw = self.write_property_at(insert_offset, nameoff, value, val_len);
        Ok(FdtPropertyMut::new(self.data, raw))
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

    /// Returns a mutable child node by its name.
    ///
    /// If the given name contains a _unit-address_ (the part after the `@`
    /// sign) then both the _node-name_ and _unit-address_ must match. If it
    /// doesn't have a _unit-address_, then nodes with any _unit-address_ or
    /// none will be allowed.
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
        Some(FdtNodeMut::new(
            self.data,
            child.offset,
            child.parent_address_space,
        ))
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
        let PropSearch::End(cursor) = self.validate_and_find_property(name)? else {
            return Err(FdtMutError::DuplicateProperty);
        };
        self.insert_property(cursor.offset_u32(), name, &value)
    }

    /// Adds multiple properties to this node in a single buffer resize and
    /// structure shift.
    ///
    /// Leaves the device tree unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if any name is not a valid
    /// device tree property name.
    ///
    /// Returns [`FdtMutError::DuplicateProperty`] if any name already exists on
    /// this node or appears more than once in `properties`.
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
    /// use dtoolkit::fdt_mut::FdtMut;
    /// use dtoolkit::{Node, Property};
    ///
    /// # let dtb = include_bytes!("../../tests/dtb/test_props.dtb");
    /// # let mut buf = vec![0u8; dtb.len() + 128];
    /// # buf[..dtb.len()].copy_from_slice(dtb);
    /// let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
    /// let mut node = fdt.find_node_mut("/test-props").unwrap();
    /// node.add_properties(&[
    ///     ("compatible", &"vendor,device"),
    ///     ("reg", &[0x1000u32, 0x100]),
    ///     ("phandle", &42u32),
    ///     ("dma-coherent", b""),
    /// ])
    /// .unwrap();
    /// assert_eq!(
    ///     node.property("compatible")
    ///         .unwrap()
    ///         .value_as::<&str>()
    ///         .unwrap(),
    ///     "vendor,device"
    /// );
    /// assert_eq!(
    ///     node.property("phandle").unwrap().value_as::<u32>().unwrap(),
    ///     42
    /// );
    /// ```
    pub fn add_properties(
        &mut self,
        properties: &[(&str, &dyn ToPropertyValue)],
    ) -> Result<(), FdtMutError> {
        if properties.is_empty() {
            return Ok(());
        }

        let mut struct_growth = 0u64;
        let mut extra_strings = 0u64;
        let mut insert_offset = 0u32;
        for (i, &(name, value)) in properties.iter().enumerate() {
            let PropSearch::End(cursor) = self.validate_and_find_property(name)? else {
                return Err(FdtMutError::DuplicateProperty);
            };
            if properties[..i].iter().any(|&(prev, _)| prev == name) {
                return Err(FdtMutError::DuplicateProperty);
            }
            insert_offset = cursor.offset_u32();

            struct_growth = struct_growth
                .saturating_add(Self::property_struct_space(value.property_value_len()));
            if self.data.find_existing_string(name).is_none() {
                extra_strings = extra_strings
                    .saturating_add(name.len() as u64)
                    .saturating_add(1);
            }
        }

        self.data.shift_dt_struct_and_reserve_strings(
            insert_offset as usize,
            struct_growth,
            extra_strings,
        )?;

        let mut offset = insert_offset;
        for &(name, value) in properties {
            let nameoff = self
                .data
                .find_existing_string(name)
                .unwrap_or_else(|| self.data.append_raw_string(name));
            let val_len = value.property_value_len();
            offset = self
                .write_property_at(offset, nameoff, value, val_len)
                .next_offset_u32();
        }

        Ok(())
    }

    /// Sets the value of property `name`, adding it if it does not already
    /// exist on this node.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if `name` is not a valid
    /// device tree property name.
    ///
    /// Returns [`FdtMutError::Resize`] if resizing the buffer fails or if the
    /// property length or resulting FDT size exceeds `u32::MAX`.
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
    /// let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    /// let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    /// let mut root = fdt.root_mut();
    /// root.set_property("model", "v1").unwrap();
    /// root.set_property("model", "v2").unwrap();
    /// assert_eq!(
    ///     root.property("model").unwrap().value_as::<&str>().unwrap(),
    ///     "v2"
    /// );
    /// ```
    pub fn set_property<T: ToPropertyValue>(
        &mut self,
        name: &str,
        value: T,
    ) -> Result<FdtPropertyMut<'_, B>, FdtMutError> {
        match self.validate_and_find_property(name)? {
            PropSearch::Found(raw) => {
                let mut prop = FdtPropertyMut::new(self.data, raw);
                prop.set_value(value)?;
                Ok(prop)
            }
            PropSearch::End(cursor) => self.insert_property(cursor.offset_u32(), name, &value),
        }
    }

    /// Ensures property `name` exists with length `len` bytes and returns a
    /// mutable slice over its value bytes.
    ///
    /// If the property already exists, it is resized in place via
    /// [`FdtPropertyMut::resize`] (preserving existing prefix bytes and
    /// zero-initializing newly grown bytes). Otherwise, a new zero-initialized
    /// property of `len` bytes is added.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidPropertyName`] if `name` is not a valid
    /// device tree property name.
    ///
    /// Returns [`FdtMutError::Resize`] if resizing the buffer fails or if
    /// `len` or the resulting FDT size exceeds `u32::MAX`.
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
    /// let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    /// let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    /// let mut root = fdt.root_mut();
    /// let slot = root.set_property_placeholder("rng-seed", 8).unwrap();
    /// slot.copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    /// assert_eq!(
    ///     root.property("rng-seed").unwrap().value(),
    ///     &[1, 2, 3, 4, 5, 6, 7, 8]
    /// );
    /// ```
    pub fn set_property_placeholder(
        &mut self,
        name: &str,
        len: usize,
    ) -> Result<&mut [u8], FdtMutError> {
        match self.validate_and_find_property(name)? {
            PropSearch::Found(raw) => {
                let value_offset = FdtPropertyMut::new(self.data, raw).resize_zeroed(len)?;
                Ok(&mut self.data.data_mut()[value_offset..value_offset + len])
            }
            PropSearch::End(cursor) => {
                let (raw, padded_val_len) =
                    self.insert_property_raw(cursor.offset_u32(), name, len)?;
                let value_offset = raw.value_offset();
                let data = self.data.data_mut();
                data[value_offset..value_offset + padded_val_len].fill(0);
                Ok(&mut data[value_offset..value_offset + len])
            }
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
        Self::validate_node_name(name)?;
        if self.child(name).is_some() {
            return Err(FdtMutError::DuplicateNode);
        }
        self.insert_child(name)
    }

    /// Returns a mutable handle to an existing child matching `name` (using
    /// the same name-matching rules as [`Node::child`]), or adds a new empty
    /// child named `name` if none exists.
    ///
    /// Leaves the FDT unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if `name` is empty or not a
    /// valid device tree node name.
    ///
    /// Returns [`FdtMutError::Resize`] if adding a new child requires resizing
    /// the buffer and that fails, or if the resulting FDT size exceeds
    /// `u32::MAX`.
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
    /// let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    /// let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    /// let mut root = fdt.root_mut();
    /// let chosen = root.find_or_add_child("chosen").unwrap();
    /// assert_eq!(chosen.name(), "chosen");
    /// let same = root.find_or_add_child("chosen").unwrap();
    /// assert_eq!(same.name(), "chosen");
    /// assert_eq!(root.children().count(), 1);
    /// ```
    pub fn find_or_add_child(&mut self, name: &str) -> Result<FdtNodeMut<'_, B>, FdtMutError> {
        Self::validate_node_name(name)?;
        if let Some(child) = self.as_read_only().child(name) {
            return Ok(FdtNodeMut::new(
                self.data,
                child.offset,
                child.parent_address_space,
            ));
        }
        self.insert_child(name)
    }

    fn validate_node_name(name: &str) -> Result<(), FdtMutError> {
        if !crate::validate::is_valid_node_name(name, false) {
            return Err(FdtMutError::InvalidNodeName);
        }
        Ok(())
    }

    fn insert_child(&mut self, name: &str) -> Result<FdtNodeMut<'_, B>, FdtMutError> {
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

        Ok(FdtNodeMut::new(
            self.data,
            u32::try_from(insert_offset).expect("offset fits in u32"),
            parent_address_space,
        ))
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

    /// Renames this node in place to `new_name`.
    ///
    /// Leaves the device tree unchanged on error.
    ///
    /// # Errors
    ///
    /// Returns [`FdtMutError::RenameRootNode`] if called on the root node.
    ///
    /// Returns [`FdtMutError::InvalidNodeName`] if `new_name` is empty or not a
    /// valid device tree node name.
    ///
    /// Returns [`FdtMutError::DuplicateNode`] if a sibling node with the exact
    /// same name already exists.
    ///
    /// Returns [`FdtMutError::Resize`] if growing the buffer is required and
    /// fails, or if the resulting FDT size exceeds `u32::MAX`.
    ///
    /// # Panics
    ///
    /// Panics if the [`FdtMut`] structure was constructed using an
    /// `*_unchecked` constructor and the existing FDT is not valid.
    pub fn set_name(&mut self, new_name: &str) -> Result<(), FdtMutError> {
        let fdt = self.data.as_read_only();
        if self.offset == fdt.root().offset {
            return Err(FdtMutError::RenameRootNode);
        }
        Self::validate_node_name(new_name)?;

        let mut cursor = RawCursor::new(self.offset);
        let raw = cursor.enter_node(fdt).expect("Fdt should be valid");
        if raw.name(fdt) == new_name {
            return Ok(());
        }

        let parent_abs = fdt
            .parent_offset(self.offset)
            .expect("non-root node should have a parent");
        if FdtNode::new(fdt, parent_abs)
            .children()
            .any(|sibling| sibling.offset != self.offset && sibling.name() == new_name)
        {
            return Err(FdtMutError::DuplicateNode);
        }

        let name_start = raw.name_offset();
        let old_padded = Fdt::align_tag_offset(raw.name_bytes(fdt).len() + 1);
        let old_body_offset = cursor.offset_u32();
        let new_padded_u64 = (new_name.len() as u64)
            .saturating_add(1)
            .checked_next_multiple_of(FDT_TAGSIZE as u64)
            .unwrap_or(u64::MAX);

        if new_padded_u64 > old_padded as u64 {
            self.data
                .grow_slot_in_struct(old_body_offset, new_padded_u64 - old_padded as u64)?;
        }

        let new_padded = Fdt::align_tag_offset(new_name.len() + 1);
        let data = self.data.data_mut();
        data[name_start..name_start + new_name.len()].copy_from_slice(new_name.as_bytes());
        data[name_start + new_name.len()..name_start + new_padded].fill(0);

        if new_padded < old_padded {
            self.data
                .replace_with_nops(name_start + new_padded, name_start + old_padded);
        }

        Ok(())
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
        self.as_read_only().parent_address_space()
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
            Some(FdtNodeMut::new(
                self.data,
                offset,
                self.parent_address_space,
            ))
        }
    }
}
