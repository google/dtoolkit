// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::{BufferError, FdtErrorKind, FdtMutError};
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::fdt_mut::{ChildEntry, EMPTY_FDT_SIZE, FdtBuffer, FdtMut};
use dtoolkit::memreserve::MemoryReservation;
use dtoolkit::standard::AddressSpaceProperties;
use dtoolkit::{Node, Property, ToPropertyValue, Tree};
#[cfg(feature = "alloc")]
use zerocopy::FromBytes;

// The helpers are shared with `tests/fdt.rs`; this crate uses only some.
#[allow(dead_code)]
mod common;

use common::{FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, build_dtb, push_token};

const MEMRSV_ENTRY_SIZE: usize = 16;

fn dtb_in_array<const N: usize>(dtb: &[u8]) -> [u8; N] {
    let mut buf = [0u8; N];
    buf[..dtb.len()].copy_from_slice(dtb);
    buf
}

fn assert_valid<B: FdtBuffer>(fdt: &FdtMut<B>) {
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_boot_cpuid_phys() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = *dtb;
    for cpuid in [0x1234_5678, u32::MAX, 0] {
        let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
        fdt.set_boot_cpuid_phys(cpuid);
        assert_eq!(fdt.as_read_only().boot_cpuid_phys(), cpuid);
        assert_eq!(Fdt::new(&data).unwrap().boot_cpuid_phys(), cpuid);
        assert_eq!(&data[28..32], &cpuid.to_be_bytes());
        assert_eq!(&data[..28], &dtb[..28]);
        assert_eq!(&data[32..], &dtb[32..]);
    }
}

#[test]
fn modify_property_in_place() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    // change "hello world" to "hello there" which has the same length
    let new_val = b"hello there\0";
    assert_eq!(prop_mut.value().len(), 12);
    assert_eq!(new_val.len(), 12);

    prop_mut.set_value(new_val).unwrap();

    let fdt = Fdt::new(&data).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello there");
}

#[test]
fn modify_property_shrink_and_grow() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let orig_val = b"hello world\0";
    assert_eq!(prop_mut.value(), orig_val);

    // Shrink the value
    let short_val = b"hi\0";
    prop_mut.set_value(short_val).unwrap();
    assert_eq!(prop_mut.value(), short_val);

    // Check it correctly parses back
    let fdt = Fdt::new(&data).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hi");

    // Now grow it back, since the space is now NOPs
    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let medium_val = b"hello\0";
    prop_mut.set_value(medium_val).unwrap();
    assert_eq!(prop_mut.value(), medium_val);

    let fdt = Fdt::new(&data).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello");

    // Growing beyond the original space should fail because there are no NOPs
    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let long_val = b"this is too long\0";
    let err = prop_mut.set_value(long_val).unwrap_err();
    assert!(matches!(err, FdtMutError::Resize(_)));
}

#[test]
fn remove_property_via_handle() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let prop_mut = node_mut.property_mut("str-prop").unwrap();
    prop_mut.remove();

    let fdt = Fdt::new(&data).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    assert!(node.property("str-prop").is_none());
    // Verify other properties remain
    assert!(node.property("u32-prop").is_some());
}

#[test]
fn remove_property_via_node() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();

    assert!(node_mut.remove_property("str-prop"));
    assert!(!node_mut.remove_property("str-prop")); // Idempotent check

    let fdt = Fdt::new(&data).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    assert!(node.property("str-prop").is_none());
    assert!(node.property("u32-prop").is_some());
}

#[cfg(feature = "alloc")]
#[test]
fn modify_property_vec_owned() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let new_val = b"hello there\0";
    prop_mut.set_value(new_val).unwrap();

    let fdt = fdt_mut.as_read_only();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello there");
}

#[cfg(feature = "arrayvec07")]
#[test]
fn modify_property_arrayvec_owned() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = arrayvec::ArrayVec::<u8, 2048>::new();
    data.try_extend_from_slice(dtb).unwrap();

    let mut fdt_mut = FdtMut::new(data).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let new_val = b"hello there\0";
    prop_mut.set_value(new_val).unwrap();

    let fdt = fdt_mut.as_read_only();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello there");
}

#[cfg(feature = "heapless09")]
#[test]
fn modify_property_heapless_owned() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = heapless::Vec::<u8, 2048>::from_slice(dtb).unwrap();

    let mut fdt_mut = FdtMut::new(data).unwrap();
    let mut node_mut = fdt_mut.find_node_mut("/test-props").unwrap();
    let mut prop_mut = node_mut.property_mut("str-prop").unwrap();

    let new_val = b"hello there\0";
    prop_mut.set_value(new_val).unwrap();

    let fdt = fdt_mut.as_read_only();
    let node = fdt.find_node("/test-props").unwrap();
    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello there");
}

#[test]
fn modify_property_grow_slice() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let (_fdt_mut, result) = modify_property_grow(data.as_mut_slice());
    let err = result.unwrap_err();

    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
}

#[test]
fn modify_property_grow_slice_with_capacity() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb_in_array::<2048>(dtb);

    let (fdt_mut, result) = modify_property_grow(data.as_mut_slice());
    result.unwrap();

    let prop = fdt_mut
        .as_read_only()
        .find_node("/test-props")
        .unwrap()
        .property("str-prop")
        .unwrap();
    assert_eq!(prop.value(), TEST_GROW_VAL);
}

#[test]
fn modify_property_grow_array_owned() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let (fdt_mut, result) = modify_property_grow(dtb_in_array::<2048>(dtb));
    result.unwrap();

    let prop = fdt_mut
        .as_read_only()
        .find_node("/test-props")
        .unwrap()
        .property("str-prop")
        .unwrap();
    assert_eq!(prop.value(), TEST_GROW_VAL);
}

#[test]
fn modify_property_grow_array_failure() {
    let (_fdt_mut, result) = modify_property_grow(*include_bytes!("dtb/test_props.dtb"));
    assert!(matches!(
        result.unwrap_err(),
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
}

#[cfg(feature = "alloc")]
#[test]
fn modify_property_grow_vec() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = dtb.to_vec();

    let (fdt_mut, result) = modify_property_grow(data);
    result.unwrap();

    let prop = fdt_mut
        .as_read_only()
        .find_node("/test-props")
        .unwrap()
        .property("str-prop")
        .unwrap();
    assert_eq!(prop.value(), TEST_GROW_VAL);
}

#[cfg(feature = "arrayvec07")]
#[test]
fn modify_property_grow_arrayvec_success() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = arrayvec::ArrayVec::<u8, 2048>::new();
    data.try_extend_from_slice(dtb).unwrap();

    let (fdt_mut, result) = modify_property_grow(data);
    result.unwrap();

    let prop = fdt_mut
        .as_read_only()
        .find_node("/test-props")
        .unwrap()
        .property("str-prop")
        .unwrap();
    assert_eq!(prop.value(), TEST_GROW_VAL);
}

#[cfg(feature = "arrayvec07")]
#[test]
fn modify_property_grow_arrayvec_failure() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = arrayvec::ArrayVec::<u8, 650>::new();
    data.try_extend_from_slice(dtb).unwrap();

    let (_fdt_mut, result) = modify_property_grow(data);
    let err = result.unwrap_err();

    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace {
            requested: 683,
            capacity: 650
        })
    ));
}

#[cfg(feature = "heapless09")]
#[test]
fn modify_property_grow_heapless_success() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = heapless::Vec::<u8, 2048>::from_slice(dtb).unwrap();

    let (fdt_mut, result) = modify_property_grow(data);
    result.unwrap();

    let prop = fdt_mut
        .as_read_only()
        .find_node("/test-props")
        .unwrap()
        .property("str-prop")
        .unwrap();
    assert_eq!(prop.value(), TEST_GROW_VAL);
}

#[cfg(feature = "heapless09")]
#[test]
fn modify_property_grow_heapless_failure() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = heapless::Vec::<u8, 650>::from_slice(dtb).unwrap();

    let (_fdt_mut, result) = modify_property_grow(data);
    let err = result.unwrap_err();

    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace {
            requested: 683,
            capacity: 650
        })
    ));
}

const TEST_GROW_VAL: &[u8] = b"this is a much longer string than the original one\0";

fn modify_property_grow<B: FdtBuffer>(data: B) -> (FdtMut<B>, Result<(), FdtMutError>) {
    let mut fdt_mut = FdtMut::new(data).expect("FDT should be valid");
    let mut node_mut = fdt_mut
        .find_node_mut("/test-props")
        .expect("/test-props should exist");
    let mut prop_mut = node_mut
        .property_mut("str-prop")
        .expect("str-prop should exist");

    let result = prop_mut.set_value(TEST_GROW_VAL);
    (fdt_mut, result)
}

#[cfg(feature = "alloc")]
#[test]
fn compact_vec() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = dtb.to_vec();

    let fdt_mut = FdtMut::new(data).unwrap();

    test_compact(fdt_mut);
}

#[test]
fn compact_slice() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let fdt_mut = FdtMut::new(&mut data[..]).unwrap();

    test_compact(fdt_mut);
}

#[test]
fn compact_array() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    test_compact(FdtMut::new(dtb_in_array::<2048>(dtb)).unwrap());
}

#[cfg(feature = "arrayvec07")]
#[test]
fn compact_arrayvec() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = arrayvec::ArrayVec::<u8, 2048>::new();
    data.try_extend_from_slice(dtb).unwrap();

    let fdt_mut = FdtMut::new(data).unwrap();

    test_compact(fdt_mut);
}

#[cfg(feature = "heapless09")]
#[test]
fn compact_heapless() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let data = heapless::Vec::<u8, 2048>::from_slice(dtb).unwrap();

    let fdt_mut = FdtMut::new(data).unwrap();

    test_compact(fdt_mut);
}

fn test_compact<B: FdtBuffer>(mut fdt_mut: FdtMut<B>) {
    // Remove some properties to create NOPs
    let mut node = fdt_mut
        .find_node_mut("/test-props")
        .expect("the node should exist in the test data");
    assert!(node.remove_property("str-prop"));
    assert!(node.remove_property("u64-prop"));

    let size_before = fdt_mut.as_read_only().data().len();

    // Compact
    fdt_mut.compact();

    let size_after = fdt_mut.as_read_only().data().len();
    assert!(size_after < size_before);

    // Verify it still parses and remaining properties are there
    let fdt = fdt_mut.as_read_only();
    let node = fdt
        .find_node("/test-props")
        .expect("the node should exist in the test data");
    assert!(node.property("str-prop").is_none());
    assert!(node.property("u64-prop").is_none());
    assert!(node.property("u32-prop").is_some());
}

#[cfg(feature = "alloc")]
#[test]
fn compact_strips_trailing_padding() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    // Manually append 50 padding bytes to the end of the blob and update
    // totalsize
    data.extend(core::iter::repeat_n(0xff, 50));

    let (totalsize, _) = zerocopy::big_endian::U32::mut_from_prefix(&mut data[4..8]).unwrap();
    *totalsize += 50;

    let mut fdt_mut = FdtMut::new(data).unwrap();
    let size_before_compact = fdt_mut.as_read_only().data().len();

    // Remove a property to ensure the struct shrinks
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    assert!(node.remove_property("str-prop"));

    fdt_mut.compact();

    let fdt = fdt_mut.as_read_only();
    let size_after_compact = fdt.data().len();

    // Compact should strip the 50 byte padding AND the NOPs left by
    // remove_property
    assert!(size_after_compact <= size_before_compact - 50);

    let node = fdt.find_node("/test-props").unwrap();
    assert!(node.property("str-prop").is_none());
    assert!(node.property("u64-prop").is_some());
}

#[test]
fn compact_slice_noop() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(&mut data[..]).unwrap();

    let size_before = fdt_mut.as_read_only().data().len();

    // Compact should succeed because there are no NOPs to remove, so no resize
    // is needed
    fdt_mut.compact();

    let size_after = fdt_mut.as_read_only().data().len();
    assert_eq!(size_after, size_before);
}

#[test]
fn iter_invalidation() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut fdt = FdtMut::new(dtb.to_vec()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let mut props = node.properties_mut();
    let mut found = false;
    while let Some(mut prop) = props.next() {
        if prop.name() == "str-prop" {
            prop.set_value(b"this value is much longer than original\0")
                .unwrap();
            found = true;
            break;
        }
    }
    assert!(found);

    // ensure this doesn't panic after mutating the property
    let prop = props.next().unwrap();
    let _ = prop.name();
}

#[test]
fn remove_node_via_handle() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();

    assert!(fdt_mut.as_read_only().find_node("/a/b").is_some());
    assert!(fdt_mut.as_read_only().find_node("/a/b/c").is_some());

    let mut parent = fdt_mut.find_node_mut("/a/b").unwrap();
    let child = parent.child_mut("c").unwrap();
    child.remove().unwrap();

    let fdt = Fdt::new(&data).unwrap();

    let node_b = fdt.find_node("/a/b").unwrap();
    assert_eq!(node_b.name(), "b");

    assert!(fdt.find_node("/a/b/c").is_none());
    assert!(node_b.child("c").is_none());
}

#[test]
fn remove_root_node_fails() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    assert_eq!(
        fdt_mut.root_mut().remove(),
        Err(FdtMutError::RemoveRootNode)
    );
    assert_eq!(
        fdt_mut.find_node_mut("/").unwrap().remove(),
        Err(FdtMutError::RemoveRootNode)
    );

    // ensure the tree remains valid
    let fdt = Fdt::new(&data).unwrap();
    assert_eq!(fdt.root().name(), "");
    assert!(fdt.find_node("/a/b/c").is_some());
}

#[test]
fn remove_child_by_name() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let mut data = dtb.to_vec();

    let mut fdt_mut = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut parent = fdt_mut.find_node_mut("/a/b").unwrap();

    assert!(parent.remove_child("c"));
    assert!(!parent.remove_child("c")); // Already removed

    let fdt = Fdt::new(&data).unwrap();
    let node_b = fdt.find_node("/a/b").unwrap();
    assert!(node_b.child("c").is_none());
}

#[cfg(feature = "alloc")]
#[test]
fn add_property() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb.to_vec()).unwrap();
    let initial_size = fdt_mut.as_read_only().data().len();

    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    let prop = node.property("str-prop").unwrap();
    let val = prop.value().to_vec();

    node.remove_property("str-prop");
    fdt_mut.compact(); // Remove NOPs to actually shrink DTB

    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    node.add_property("str-prop", &val).unwrap();

    let final_size = fdt_mut.as_read_only().data().len();
    assert_eq!(
        initial_size, final_size,
        "size should be exactly identical after removing and adding the same property"
    );

    let node = fdt_mut.as_read_only().find_node("/test-props").unwrap();
    let str_prop = node.property("str-prop").unwrap();
    assert_eq!(str_prop.value(), val.as_slice());
}

#[cfg(feature = "alloc")]
#[test]
fn add_string_deduplication() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb.to_vec()).unwrap();
    let initial_size = fdt_mut.as_read_only().data().len();

    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    // adding property with a name already in dt_strings should not grow the
    // dt_strings block
    node.add_property("model", [1u8, 2, 3, 4]).unwrap();

    // DTB should grow exactly by the property block size (FDT_TAGSIZE * 3 +
    // value length)
    let mid_size = fdt_mut.as_read_only().data().len();
    assert_eq!(
        initial_size + 16,
        mid_size,
        "string block should not grow when reusing existing name, only structural block shifts"
    );

    // adding property with a new string name should grow the dt_strings block
    let new_name = "brand-new-property-name";
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    node.add_property(new_name, [1u8, 2, 3, 4]).unwrap();

    let final_size = fdt_mut.as_read_only().data().len();
    assert_eq!(
        mid_size + 16 + new_name.len() + 1,
        final_size,
        "total size must grow to align with dtb block + string length"
    );
}

/// Adds a property to the root node of a tree whose strings block is
/// `strings`, and returns how many bytes the tree grew by.
fn add_property_with_strings(strings: &[u8]) -> usize {
    // A root node with an empty name and no properties.
    let mut structure = Vec::new();
    for word in [FDT_BEGIN_NODE, 0, FDT_END_NODE, FDT_END] {
        push_token(&mut structure, word);
    }
    let mut dtb = build_dtb(&structure, strings);
    dtb.resize(dtb.len() + 64, 0);
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).expect("the DTB should be valid");
    let initial_size = fdt_mut.as_read_only().data().len();

    fdt_mut
        .root_mut()
        .add_property("x", 0x1234_5678u32)
        .expect("the buffer should have enough spare capacity");

    let fdt = fdt_mut.as_read_only();
    let prop = fdt
        .root()
        .property("x")
        .expect("the added property should be present");
    assert_eq!(
        prop.value_as::<u32>().expect("the value should be a u32"),
        0x1234_5678
    );
    fdt.data().len() - initial_size
}

#[test]
fn add_property_with_unreferenced_bytes_in_strings_block() {
    // Validation does not check strings that no property references, so the
    // lookup for an existing string must not fail on them. A new property adds
    // 16 bytes to the structure block (FDT_TAGSIZE * 3 + value length) and, if
    // its name is not found, 2 bytes ("x\0") to the strings block.

    // not null-terminated
    assert_eq!(add_property_with_strings(&[0xff]), 16 + 2);
    // null-terminated, but not valid UTF-8
    assert_eq!(add_property_with_strings(&[0xff, 0x00]), 16 + 2);
    // the name already exists before the invalid bytes and should be reused
    assert_eq!(add_property_with_strings(b"x\0\xff"), 16);
}

#[test]
fn property_mut_methods() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(dtb.to_vec()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut props = node.properties_mut();
    let prop = props.next().unwrap();

    assert_eq!(prop.name(), "u32-prop");
    assert_eq!(prop.value(), &[0x12, 0x34, 0x56, 0x78]);
    assert_eq!(prop.value_as::<u32>().unwrap(), 0x1234_5678);
    assert_eq!(format!("{prop}"), "u32-prop = <0x12345678>;\n");

    let array: Vec<_> = prop.as_prop_encoded_array([1]).unwrap().collect();
    assert_eq!(array.len(), 1);
}

#[test]
fn node_at_offset_mut_and_nop_rejection() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let mut data = dtb.to_vec();

    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
    let root_off = fdt.root_mut().offset();
    assert_eq!(root_off, 0);

    let c_off = fdt.find_node_mut("/a/b/c").unwrap().offset();
    let mut c_node = fdt.node_at_offset_mut(c_off).unwrap();
    assert_eq!(c_node.name(), "c");
    c_node
        .property_mut("prop")
        .unwrap()
        .set_value(0x5678u32)
        .unwrap();

    assert_eq!(
        fdt.as_read_only()
            .node_at_offset(c_off)
            .unwrap()
            .property("prop")
            .unwrap()
            .value_as::<u32>()
            .unwrap(),
        0x5678
    );

    // Removing the node replaces it with NOPs, so c_off is no longer a valid
    // node offset.
    fdt.node_at_offset_mut(c_off).unwrap().remove().unwrap();
    assert!(fdt.node_at_offset_mut(c_off).is_none());
    assert!(fdt.as_read_only().node_at_offset(c_off).is_none());
}

#[test]
fn from_raw_with_options_mut_rejects_invalid_headers() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");

    // max_size smaller than header does not dereference pointer.
    // SAFETY: `max_size < 40`, so `from_raw_with_options` returns before
    // dereferencing `data`.
    let err = unsafe {
        FdtMut::from_raw_with_options(core::ptr::null_mut(), FdtOptions::new().max_size(39))
    }
    .unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidLength);

    // 8-byte buffer with bad magic or out-of-range totalsize is rejected
    // without reading 40 bytes.
    let mut bad_magic = [0u8; 8];
    // SAFETY: `bad_magic` is 8 readable bytes and has invalid magic.
    let err = unsafe {
        FdtMut::from_raw_with_options(bad_magic.as_mut_ptr(), FdtOptions::new().max_size(1024))
    }
    .unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidMagic);

    let mut huge_size = [0xd0, 0x0d, 0xfe, 0xed, 0xff, 0xff, 0xff, 0xff];
    // SAFETY: `huge_size` is 8 readable bytes and `totalsize > max_size`.
    let err = unsafe {
        FdtMut::from_raw_with_options(
            huge_size.as_mut_ptr(),
            FdtOptions::new().max_size(dtb.len()),
        )
    }
    .unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidLength);
}

#[test]
fn slice_buffer_into_fdt_uses_totalsize() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut buf = dtb_in_array::<256>(dtb);

    let fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let fdt = Fdt::from(fdt_mut);
    assert_eq!(fdt.data().len(), dtb.len());

    let fdt_mut = FdtMut::new(&mut buf).unwrap();
    let fdt = Fdt::from(fdt_mut);
    assert_eq!(fdt.data().len(), dtb.len());
}

#[test]
fn new_rejects_invalid_slice_and_array() {
    let mut short = [0u8; 16];
    assert_eq!(
        FdtMut::new(short.as_mut_slice()).unwrap_err().kind,
        FdtErrorKind::InvalidLength
    );
    assert_eq!(
        FdtMut::new(short).unwrap_err().kind,
        FdtErrorKind::InvalidLength
    );

    for (mut buf, expected) in [
        ([0u8; 64], FdtErrorKind::InvalidLength),
        ([0xffu8; 64], FdtErrorKind::InvalidMagic),
    ] {
        assert_eq!(FdtMut::new(buf.as_mut_slice()).unwrap_err().kind, expected);
        assert_eq!(FdtMut::new(buf).unwrap_err().kind, expected);
    }

    let dtb = include_bytes!("dtb/test.dtb");
    for bad_size in [16u32, 512] {
        let mut buf = dtb_in_array::<256>(dtb);
        buf[size_of::<u32>()..2 * size_of::<u32>()].copy_from_slice(&bad_size.to_be_bytes());
        assert_eq!(
            FdtMut::new(buf.as_mut_slice()).unwrap_err().kind,
            FdtErrorKind::InvalidLength
        );
        assert_eq!(
            FdtMut::new(buf).unwrap_err().kind,
            FdtErrorKind::InvalidLength
        );
    }
}

struct OversizedValue(usize);

impl ToPropertyValue for OversizedValue {
    fn property_value_len(&self) -> usize {
        self.0
    }

    fn write_property_value(&self, buffer: &mut [u8]) {
        buffer.fill(0);
    }
}

#[test]
fn oversized_property_rejected_without_corrupting_fdt() {
    const TEST_BUF_CAPACITY: usize = 1024;
    const FDT_TAG_SIZE: usize = size_of::<u32>();
    // Each FDT property header consists of `(FDT_PROP, len, nameoff)`.
    const FDT_PROP_HEADER_SIZE: usize = size_of::<[u32; 3]>();

    let dtb = include_bytes!("dtb/test_props.dtb");
    let max_u32_len = usize::try_from(u32::MAX).unwrap();
    let max_aligned_u32_len = max_u32_len & !(FDT_TAG_SIZE - 1);

    for bad_len in [
        // `old_size + shift_amount` wraps below `old_size` on 32-bit `usize`.
        max_aligned_u32_len - FDT_PROP_HEADER_SIZE,
        // `FDT_PROP_HEADER_SIZE + padded_val_len` wraps to `0` on 32-bit
        // `usize`.
        (max_u32_len - FDT_PROP_HEADER_SIZE) + 1,
        // Unaligned length `<= u32::MAX` whose tag alignment exceeds
        // `u32::MAX`.
        max_aligned_u32_len + 1,
        max_u32_len,
        usize::MAX,
    ] {
        let mut fdt_mut = FdtMut::new(dtb_in_array::<TEST_BUF_CAPACITY>(dtb)).unwrap();
        let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
        let err = node
            .add_property("brand-new-prop", OversizedValue(bad_len))
            .unwrap_err();
        assert!(
            matches!(
                err,
                FdtMutError::Resize(BufferError::FdtLimitExceeded { requested })
                    if requested > u64::from(u32::MAX)
            ),
            "bad_len={bad_len:#x} got {err:?}"
        );

        let mut prop = node.property_mut("str-prop").unwrap();
        let err = prop.set_value(OversizedValue(bad_len)).unwrap_err();
        assert!(
            matches!(
                err,
                FdtMutError::Resize(BufferError::FdtLimitExceeded { requested })
                    if requested > u64::from(u32::MAX)
            ),
            "bad_len={bad_len:#x} got {err:?}"
        );

        let fdt_bytes = fdt_mut.as_read_only().data();
        assert_eq!(fdt_bytes, dtb);
        assert!(Fdt::new(fdt_bytes).is_ok());
    }

    // Verify a valid small `OversizedValue` writes cleanly too.
    let mut fdt_mut = FdtMut::new(dtb_in_array::<TEST_BUF_CAPACITY>(dtb)).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    let added = node
        .add_property("zero-prop", OversizedValue(FDT_TAG_SIZE))
        .unwrap();
    assert_eq!(added.as_read_only().value(), &[0; FDT_TAG_SIZE]);
}

#[test]
fn slice_rejects_struct_block_shorter_than_contents() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut data = dtb.to_vec();

    // Shrink `size_dt_struct` to cover the root node's FDT_BEGIN_NODE and
    // name only; the rest of the structure block is still walked by the
    // parser, but editing the tree would use the shrunken size.
    data[36..40].copy_from_slice(&8u32.to_be_bytes());

    let err = FdtMut::new(data.as_mut_slice()).unwrap_err();
    assert!(matches!(err.kind, FdtErrorKind::InvalidHeader(_)));
}

#[test]
fn add_property_rejects_invalid_names() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb_in_array::<2048>(dtb)).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    for bad_name in [
        "",
        "\0",
        "foo\0bar",
        "foo\0",
        "my prop",
        "my@prop",
        "pröp",
        "prop/slash",
    ] {
        let err = node.add_property(bad_name, 1u32).unwrap_err();
        assert_eq!(err, FdtMutError::InvalidPropertyName);
    }

    assert_eq!(fdt_mut.as_read_only().data(), dtb);
}

#[test]
fn add_property_accepts_dtc_valid_names() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb_in_array::<2048>(dtb)).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    for name in [
        "a,b.c_d+e*f#g?h-0Z",
        "0leading-digit",
        "snps,dis-u2-freeclk-exists-quirk",
    ] {
        node.add_property(name, 1u32).unwrap();
    }

    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    let node = fdt.find_node("/test-props").unwrap();
    for name in [
        "a,b.c_d+e*f#g?h-0Z",
        "0leading-digit",
        "snps,dis-u2-freeclk-exists-quirk",
    ] {
        assert_eq!(node.property(name).unwrap().value_as::<u32>().unwrap(), 1);
    }
}

#[test]
fn add_property_rejects_duplicate() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb_in_array::<2048>(dtb)).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    let err = node.add_property("str-prop", "duplicate").unwrap_err();
    assert_eq!(err, FdtMutError::DuplicateProperty);
    assert_eq!(fdt_mut.as_read_only().data(), dtb);

    // re-adding after removing should succeed
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    assert!(node.remove_property("str-prop"));
    node.add_property("str-prop", "replacement").unwrap();
    assert_eq!(
        node.property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "replacement"
    );
}

#[test]
fn add_property_out_of_space_leaves_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    // enough space for the name alone, not for the full property
    let mut buf = vec![0xaau8; dtb.len() + 20];
    buf[..dtb.len()].copy_from_slice(dtb);
    let original_buf = buf.clone();

    {
        let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
        let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
        let err = node.add_property("brand-new-prop", 0x1234u32).unwrap_err();
        assert!(matches!(
            err,
            FdtMutError::Resize(BufferError::OutOfSpace { .. })
        ));
        assert_eq!(fdt_mut.as_read_only().data(), dtb);
    }

    assert_eq!(buf, original_buf);
}

#[test]
fn add_property_resizes_once() {
    struct CountingBuffer<B> {
        inner: B,
        resize_calls: usize,
    }
    impl<B: FdtBuffer> FdtBuffer for CountingBuffer<B> {
        fn data(&self) -> &[u8] {
            self.inner.data()
        }

        fn data_mut(&mut self) -> &mut [u8] {
            self.inner.data_mut()
        }

        fn try_resize(&mut self, new_len: usize) -> Result<(), BufferError> {
            self.resize_calls += 1;
            self.inner.try_resize(new_len)
        }
    }

    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut buf = CountingBuffer {
        inner: dtb_in_array::<2048>(dtb),
        resize_calls: 0,
    };
    let mut fdt_mut = FdtMut::new(&mut buf).unwrap();
    fdt_mut
        .find_node_mut("/test-props")
        .unwrap()
        .add_property("brand-new-prop", 0x1234u32)
        .unwrap();
    assert!(Fdt::new(fdt_mut.as_read_only().data()).is_ok());
    assert_eq!(buf.resize_calls, 1);
}

#[test]
fn properties_mut_remove_empty_before_property() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut props = root.properties_mut();
    let mut visited = Vec::new();
    while let Some(prop) = props.next() {
        let name = prop.name().to_owned();
        visited.push(name.clone());
        if name == "empty1" {
            prop.remove();
        }
    }
    assert_eq!(visited, ["empty1", "prop1", "empty2"]);

    let fdt = Fdt::new(&dtb).unwrap();
    assert!(fdt.root().property("empty1").is_none());
    assert!(fdt.root().property("prop1").is_some());
    assert!(fdt.root().property("empty2").is_some());
}

#[test]
fn properties_mut_remove_all_before_child() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut props = root.properties_mut();
    let mut visited = Vec::new();
    while let Some(prop) = props.next() {
        visited.push(prop.name().to_owned());
        prop.remove();
    }
    assert_eq!(visited, ["empty1", "prop1", "empty2"]);

    let fdt = Fdt::new(&dtb).unwrap();
    assert!(fdt.root().properties().next().is_none());
    assert!(fdt.root().child("child1").is_some());
}

#[test]
fn properties_mut_remove_empty_before_end_node() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut child2 = fdt_mut.find_node_mut("/child2").unwrap();
    let mut props = child2.properties_mut();
    let mut visited = Vec::new();
    while let Some(prop) = props.next() {
        visited.push(prop.name().to_owned());
        prop.remove();
    }
    assert_eq!(visited, ["empty-leaf"]);

    let fdt = Fdt::new(&dtb).unwrap();
    let child2 = fdt.find_node("/child2").unwrap();
    assert!(child2.properties().next().is_none());
}

#[test]
fn children_mut_remove_before_sibling() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut children = root.children_mut();
    let mut visited = Vec::new();
    while let Some(child) = children.next() {
        let name = child.name().to_owned();
        visited.push(name.clone());
        if name == "child1" {
            child.remove().unwrap();
        }
    }
    assert_eq!(visited, ["child1", "child2"]);

    let fdt = Fdt::new(&dtb).unwrap();
    assert!(fdt.root().child("child1").is_none());
    assert!(fdt.root().child("child2").is_some());
}

#[test]
fn children_mut_remove_all() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut children = root.children_mut();
    let mut visited = Vec::new();
    while let Some(child) = children.next() {
        visited.push(child.name().to_owned());
        child.remove().unwrap();
    }
    assert_eq!(visited, ["child1", "child2"]);

    let fdt = Fdt::new(&dtb).unwrap();
    assert!(fdt.root().children().next().is_none());
    assert!(fdt.root().property("empty1").is_some());
    assert!(fdt.root().property("prop1").is_some());
    assert!(fdt.root().property("empty2").is_some());
}

#[test]
fn prop_mut_iter_is_fused() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut props = root.properties_mut();
    while props.next().is_some() {}
    assert!(props.next().is_none());
    assert!(props.next().is_none());

    let mut child1 = fdt_mut.find_node_mut("/child1").unwrap();
    let mut empty_props = child1.properties_mut();
    assert!(empty_props.next().is_none());
    assert!(empty_props.next().is_none());
}

#[test]
fn child_mut_iter_is_fused() {
    let mut dtb = include_bytes!("dtb/test_mut_iter.dtb").to_vec();
    let mut fdt_mut = FdtMut::new(dtb.as_mut_slice()).unwrap();

    let mut root = fdt_mut.root_mut();
    let mut children = root.children_mut();
    while children.next().is_some() {}
    assert!(children.next().is_none());
    assert!(children.next().is_none());

    let mut child2 = fdt_mut.find_node_mut("/child2").unwrap();
    let mut empty_children = child2.children_mut();
    assert!(empty_children.next().is_none());
    assert!(empty_children.next().is_none());
}

#[test]
fn add_child() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut buf = dtb.to_vec();
    buf.resize(dtb.len() + 256, 0);

    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut root = fdt_mut.root_mut();
    for name in ["a", "abc", "abcd"] {
        assert_eq!(root.add_child(name).unwrap().name(), name);
    }

    let mut dev = root.add_child("dev@1000").unwrap();
    assert_eq!(
        dev.as_read_only().parent_address_space(),
        AddressSpaceProperties {
            address_cells: 2,
            size_cells: 1,
        }
    );
    dev.add_property("#address-cells", 1u32).unwrap();
    dev.add_property("#size-cells", 0u32).unwrap();

    let mut sub = dev.add_child("sub@0").unwrap();
    assert_eq!(
        sub.as_read_only().parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
    sub.add_property("status", "okay").unwrap();

    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    let root_children: Vec<_> = fdt.root().children().map(Node::name).collect();
    assert_eq!(root_children, ["a", "abc", "abcd", "dev@1000"]);
    let status = fdt.find_node("/dev@1000/sub@0").unwrap().property("status");
    assert_eq!(status.unwrap().value_as::<&str>().unwrap(), "okay");
}

#[test]
fn add_child_rejects_invalid_names() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut buf = dtb.to_vec();
    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut root = fdt_mut.root_mut();

    for invalid in ["", "bad name", "cpu@"] {
        assert_eq!(
            root.add_child(invalid).unwrap_err(),
            FdtMutError::InvalidNodeName
        );
    }
    assert_eq!(fdt_mut.as_read_only().data(), dtb);
}

#[test]
fn add_child_rejects_duplicate() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut buf = dtb.to_vec();
    buf.resize(dtb.len() + 128, 0);
    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut root = fdt_mut.root_mut();

    for dup in ["child1", "child2@42", "child2"] {
        assert_eq!(root.add_child(dup).unwrap_err(), FdtMutError::DuplicateNode);
    }
    assert_eq!(fdt_mut.as_read_only().data(), dtb);

    let mut root = fdt_mut.root_mut();
    assert!(root.remove_child("child1"));
    assert_eq!(root.add_child("child1").unwrap().name(), "child1");
    assert_eq!(root.add_child("child2@43").unwrap().name(), "child2@43");
    assert_eq!(root.add_child("child1@0").unwrap().name(), "child1@0");
    assert!(Fdt::new(fdt_mut.as_read_only().data()).is_ok());
}

#[test]
fn add_child_out_of_space_leaves_blob_unchanged() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut buf = dtb.to_vec();
    let err = FdtMut::new(buf.as_mut_slice())
        .unwrap()
        .root_mut()
        .add_child("new-child")
        .unwrap_err();
    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(buf, dtb);
}

#[test]
fn create_empty_fdt() {
    #[cfg(any(feature = "alloc", feature = "arrayvec07", feature = "heapless09"))]
    fn assert_empty<B: FdtBuffer>(buf: B, expected: &[u8]) {
        assert_eq!(FdtMut::create(buf).unwrap().as_read_only().data(), expected);
    }

    let exact = FdtMut::create([0u8; EMPTY_FDT_SIZE]).unwrap();
    let empty_bytes = exact.as_read_only().data().to_vec();
    assert_eq!(empty_bytes.len(), EMPTY_FDT_SIZE);

    let fdt = Fdt::new(&empty_bytes).unwrap();
    assert_eq!(fdt.root().name(), "");
    assert_eq!(fdt.root().properties().count(), 0);
    assert_eq!(fdt.root().children().count(), 0);
    assert_eq!(fdt.memory_reservations().count(), 0);

    let mut raw = [0xffu8; EMPTY_FDT_SIZE + 64];
    let from_slice = FdtMut::create(raw.as_mut_slice()).unwrap();
    assert_eq!(from_slice.as_read_only().data(), empty_bytes);

    #[cfg(feature = "write")]
    assert_eq!(
        dtoolkit::model::DeviceTree::new().to_dtb(),
        &empty_bytes[..]
    );

    #[cfg(feature = "alloc")]
    {
        assert_empty(Vec::new(), &empty_bytes);
        assert_empty(vec![0xaau8; 128], &empty_bytes);
    }
    #[cfg(feature = "arrayvec07")]
    assert_empty(arrayvec::ArrayVec::<u8, 256>::new(), &empty_bytes);
    #[cfg(feature = "heapless09")]
    assert_empty(heapless::Vec::<u8, 256>::new(), &empty_bytes);
}

#[test]
fn created_fdt_is_editable() {
    let mut from_slice = FdtMut::create([0u8; EMPTY_FDT_SIZE + 64]).unwrap();

    from_slice
        .root_mut()
        .add_property("model", "from-scratch")
        .unwrap();
    let parsed = Fdt::new(from_slice.as_read_only().data()).unwrap();

    let model = parsed.root().property("model").unwrap();
    assert_eq!(model.value_as::<&str>().unwrap(), "from-scratch");
}

#[test]
fn create_out_of_space_leaves_buffer_unchanged() {
    let assert_oos = |err, capacity| {
        assert_eq!(
            err,
            BufferError::OutOfSpace {
                requested: EMPTY_FDT_SIZE,
                capacity,
            }
        );
    };

    let mut almost = [0xaau8; EMPTY_FDT_SIZE - 1];
    assert_oos(
        FdtMut::create(almost.as_mut_slice()).unwrap_err(),
        EMPTY_FDT_SIZE - 1,
    );
    assert_eq!(almost, [0xaau8; EMPTY_FDT_SIZE - 1]);

    let mut short = [0xaau8; 16];
    assert_oos(FdtMut::create(short.as_mut_slice()).unwrap_err(), 0);
    assert_eq!(short, [0xaau8; 16]);

    #[cfg(feature = "arrayvec07")]
    assert_oos(
        FdtMut::create(arrayvec::ArrayVec::<u8, { EMPTY_FDT_SIZE - 1 }>::new()).unwrap_err(),
        EMPTY_FDT_SIZE - 1,
    );

    #[cfg(feature = "heapless09")]
    assert_oos(
        FdtMut::create(heapless::Vec::<u8, { EMPTY_FDT_SIZE - 1 }>::new()).unwrap_err(),
        EMPTY_FDT_SIZE - 1,
    );
}

#[test]
fn node_mut_parent_address_space() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let node = fdt.find_node_mut("/standard-props").unwrap();
    assert_eq!(
        node.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 2,
            size_cells: 2,
        }
    );
}

#[test]
fn child_mut_matches_without_unit_address() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();
    assert_eq!(root.child_mut("child2").unwrap().name(), "child2@42");
}

#[test]
fn child_mut_matches_with_unit_address() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();
    assert_eq!(root.child_mut("child2@42").unwrap().name(), "child2@42");
}

#[test]
fn child_mut_rejects_mismatched_unit_address() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();
    assert!(root.child_mut("child2@99").is_none());
}

#[test]
fn remove_child_matches_without_unit_address() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();
    assert!(root.remove_child("child2"));
    assert!(root.child("child2").is_none());
}

#[test]
fn add_memory_reservation_appends_entries() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    fdt.root_mut().add_property("kept", "ok").unwrap();
    let base_len = fdt.as_read_only().data().len();

    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let r1 = MemoryReservation::new(0x4000, 0x1000).unwrap();
    fdt.add_memory_reservation(r0).unwrap();
    fdt.add_memory_reservation(r1).unwrap();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(ro.data().len(), base_len + 2 * MEMRSV_ENTRY_SIZE);
    assert_eq!(ro.memory_reservations().collect::<Vec<_>>(), vec![r0, r1]);
    assert_eq!(
        ro.root().property("kept").unwrap().value_as::<&str>(),
        Ok("ok")
    );
}

#[test]
fn add_memory_reservation_out_of_space_preserves_blob() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE]).unwrap();
    let snapshot = fdt.as_read_only().data().to_vec();

    assert!(matches!(
        fdt.add_memory_reservation(MemoryReservation::new(0x1000, 0x2000).unwrap()),
        Err(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), snapshot.as_slice());
}

#[test]
fn remove_memory_reservation_out_of_bounds_returns_none() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();

    fdt.add_memory_reservation(r0).unwrap();
    let snapshot = fdt.as_read_only().data().to_vec();

    assert_eq!(fdt.remove_memory_reservation(1), None);
    assert_eq!(fdt.as_read_only().data(), snapshot.as_slice());
    assert_eq!(
        fdt.as_read_only().memory_reservations().collect::<Vec<_>>(),
        vec![r0]
    );
}

#[test]
fn remove_memory_reservation_shifts_following_entries() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let r1 = MemoryReservation::new(0x4000, 0x1000).unwrap();
    let r2 = MemoryReservation::new(0x8000, 0x3000).unwrap();

    fdt.add_memory_reservation(r0).unwrap();
    fdt.add_memory_reservation(r1).unwrap();
    fdt.add_memory_reservation(r2).unwrap();
    let len_with_three = fdt.as_read_only().data().len();

    assert_eq!(fdt.remove_memory_reservation(1), Some(r1));
    assert_eq!(fdt.as_read_only().data().len(), len_with_three);
    assert_eq!(
        fdt.as_read_only().memory_reservations().collect::<Vec<_>>(),
        vec![r0, r2]
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn add_memory_reservation_reuses_freed_slot() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let r1 = MemoryReservation::new(0x4000, 0x1000).unwrap();
    let r2 = MemoryReservation::new(0x8000, 0x3000).unwrap();

    fdt.add_memory_reservation(r0).unwrap();
    fdt.add_memory_reservation(r1).unwrap();
    let len_with_two = fdt.as_read_only().data().len();
    assert_eq!(fdt.remove_memory_reservation(0), Some(r0));
    fdt.add_memory_reservation(r2).unwrap();

    assert_eq!(fdt.as_read_only().data().len(), len_with_two);
    assert_eq!(
        fdt.as_read_only().memory_reservations().collect::<Vec<_>>(),
        vec![r1, r2]
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn compact_reclaims_memreserve_gap() {
    let mut fdt = FdtMut::create([0u8; EMPTY_FDT_SIZE + 128]).unwrap();
    fdt.root_mut().add_property("kept", "ok").unwrap();
    let base_len = fdt.as_read_only().data().len();

    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    fdt.add_memory_reservation(r0).unwrap();
    assert_eq!(fdt.remove_memory_reservation(0), Some(r0));
    fdt.compact();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(ro.data().len(), base_len);
    assert_eq!(ro.memory_reservations().count(), 0);
    assert_eq!(
        ro.root().property("kept").unwrap().value_as::<&str>(),
        Ok("ok")
    );
}

#[test]
fn child_entry_occupied_matches_exact_name() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();

    let entry = root.child_entry("child2@42");

    assert_eq!(entry.name(), "child2@42");
    let ChildEntry::Occupied(node) = entry else {
        panic!("expected occupied entry");
    };
    assert_eq!(node.name(), "child2@42");
}

#[test]
fn child_entry_occupied_matches_without_unit_address() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();

    let entry = root.child_entry("child2");

    assert_eq!(entry.name(), "child2@42");
    let ChildEntry::Occupied(node) = entry else {
        panic!("expected occupied entry");
    };
    assert_eq!(node.name(), "child2@42");
}

#[test]
fn child_entry_vacant_inserts() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children.dtb"
    )))
    .unwrap();
    let mut root = fdt.root_mut();

    let entry = root.child_entry("chosen");
    assert_eq!(entry.name(), "chosen");
    let ChildEntry::Vacant(vacant) = entry else {
        panic!("expected vacant entry");
    };
    assert_eq!(vacant.name(), "chosen");

    let chosen = vacant.insert().unwrap();

    assert_eq!(chosen.name(), "chosen");
    assert!(root.child("chosen").is_some());
    assert_valid(&fdt);
}

#[test]
fn child_entry_inserts_after_nested_children_and_nops() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children_nested.dtb"
    )))
    .unwrap();
    let mut root = fdt.root_mut();
    assert!(root.remove_child("child3"));

    let child4 = root.child_entry("child4").or_insert().unwrap();

    assert_eq!(child4.name(), "child4");
    let children: Vec<_> = root.children().map(Node::name).collect();
    assert_eq!(children, ["child1", "child4"]);
    assert!(fdt.as_read_only().find_node("/child1/child2").is_some());
    assert_valid(&fdt);
}

#[test]
fn child_entry_nested_insert_lands_under_parent() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children.dtb"
    )))
    .unwrap();
    let mut child1 = fdt.find_node_mut("/child1").unwrap();

    child1.child_entry("nested").or_insert().unwrap();

    let ro = fdt.as_read_only();
    assert!(ro.find_node("/child1/nested").is_some());
    assert!(ro.find_node("/nested").is_none());
    assert!(ro.find_node("/child2@42/nested").is_none());
    assert_valid(&fdt);
}

#[test]
fn child_entry_ambiguous_match_returns_first_without_inserting() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut cpus = fdt.find_node_mut("/cpus").unwrap();

    let entry = cpus.child_entry("cpu");

    let ChildEntry::Occupied(cpu) = entry else {
        panic!("expected occupied entry");
    };
    assert_eq!(cpu.name(), "cpu@0");

    let inserted = cpus.child_entry("cpu").or_insert().unwrap();

    assert_eq!(inserted.name(), "cpu@0");
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn child_entry_occupied_preserves_parent_address_space() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_children.dtb")).unwrap();
    let mut root = fdt.root_mut();

    let entry = root.child_entry("child2");

    let ChildEntry::Occupied(child) = entry else {
        panic!("expected occupied entry");
    };
    assert_eq!(
        child.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
}

#[test]
fn child_entry_vacant_insert_sets_parent_address_space() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children.dtb"
    )))
    .unwrap();
    let mut root = fdt.root_mut();

    let ChildEntry::Vacant(vacant) = root.child_entry("chosen") else {
        panic!("expected vacant entry");
    };
    let chosen = vacant.insert().unwrap();

    assert_eq!(
        chosen.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
    assert_valid(&fdt);
}

#[test]
fn child_entry_or_insert_returns_existing() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut root = fdt.root_mut();

    let child = root.child_entry("child2").or_insert().unwrap();

    assert_eq!(child.name(), "child2@42");
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn child_entry_or_insert_creates_when_vacant() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children.dtb"
    )))
    .unwrap();
    let mut root = fdt.root_mut();

    let chosen = root.child_entry("chosen").or_insert().unwrap();

    assert_eq!(chosen.name(), "chosen");
    assert!(root.child("chosen").is_some());
    assert_valid(&fdt);
}

#[test]
fn child_entry_rejects_invalid_names() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();

    for invalid in ["", "bad name", "cpu@"] {
        let err = fdt.root_mut().child_entry(invalid).or_insert().unwrap_err();
        assert_eq!(err, FdtMutError::InvalidNodeName);
    }

    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn child_entry_out_of_space_preserves_blob() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();

    let err = fdt
        .root_mut()
        .child_entry("brand-new")
        .or_insert()
        .unwrap_err();

    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn find_or_add_child_finds_existing() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut root = fdt.root_mut();

    let child = root.find_or_add_child("child2").unwrap();

    assert_eq!(child.name(), "child2@42");
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn find_or_add_child_creates_missing() {
    let mut fdt = FdtMut::new(dtb_in_array::<1024>(include_bytes!(
        "dtb/test_children.dtb"
    )))
    .unwrap();
    let mut root = fdt.root_mut();

    root.find_or_add_child("chosen")
        .unwrap()
        .add_property("bootargs", "ok")
        .unwrap();

    let chosen = root.find_or_add_child("chosen").unwrap();
    assert_eq!(
        chosen.property("bootargs").unwrap().value_as::<&str>(),
        Ok("ok")
    );
    assert_valid(&fdt);
}
