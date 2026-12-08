// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::{BufferError, FdtErrorKind, FdtMutError};
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtBuffer, FdtMut, PropertyEntry};
use dtoolkit::standard::AddressSpaceProperties;
use dtoolkit::{Node, Property, ToPropertyValue, Tree};
#[cfg(feature = "alloc")]
use zerocopy::FromBytes;

// The helpers are shared with `tests/fdt.rs`; this crate uses only some.
#[allow(dead_code)]
mod common;

use common::{FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, build_dtb, push_token};

fn dtb_in_array<const N: usize>(dtb: &[u8]) -> [u8; N] {
    let mut buf = [0u8; N];
    buf[..dtb.len()].copy_from_slice(dtb);
    buf
}

fn test_props_fdt() -> FdtMut<[u8; 1024]> {
    FdtMut::new(dtb_in_array::<1024>(include_bytes!("dtb/test_props.dtb"))).unwrap()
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
fn property_value_mut_updates_in_place() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("u32-prop").unwrap();
    prop.value_mut()
        .copy_from_slice(&0xdead_beefu32.to_be_bytes());

    let parsed = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        parsed
            .find_node("/test-props")
            .unwrap()
            .property("u32-prop")
            .unwrap()
            .value_as::<u32>(),
        Ok(0xdead_beef)
    );
}

#[test]
fn property_resize_grows_and_zeroes_new_bytes() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("u32-prop").unwrap();
    let orig = prop.as_read_only().value().to_vec();

    let grown = prop.resize(10).unwrap();
    assert_eq!(&grown[..orig.len()], orig.as_slice());
    assert_eq!(&grown[orig.len()..], &[0; 6]);
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_resize_into_nops_zeroes_reclaimed_bytes() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let initial_totalsize = fdt.as_read_only().data().len();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    assert!(node.remove_property("u64-prop"));

    let mut prop = node.property_mut("u32-prop").unwrap();
    let orig = prop.as_read_only().value().to_vec();
    let grown = prop.resize(12).unwrap();
    assert_eq!(&grown[..orig.len()], orig.as_slice());
    assert_eq!(&grown[orig.len()..], &[0; 8]);
    assert_eq!(fdt.as_read_only().data().len(), initial_totalsize);
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_resize_shrinks_and_preserves_prefix() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("u32-prop").unwrap();
    let orig = prop.as_read_only().value().to_vec();

    assert_eq!(prop.resize(2).unwrap(), &orig[..2]);
    assert_eq!(prop.as_read_only().value(), &orig[..2]);
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_resize_out_of_space_preserves_blob() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("u32-prop").unwrap();

    assert!(matches!(
        prop.resize(128),
        Err(FdtMutError::Resize(BufferError::OutOfSpace { .. }))
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn property_entry_occupied_reads_and_modifies() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let entry = node.property_entry("str-prop");
    assert_eq!(entry.name(), "str-prop");
    let PropertyEntry::Occupied(mut prop) = entry else {
        panic!("expected occupied entry");
    };
    prop.set_value("updated").unwrap();
    assert_eq!(prop.as_read_only().value_as::<&str>(), Ok("updated"));
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_vacant_inserts() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let entry = node.property_entry("new-prop");
    assert_eq!(entry.name(), "new-prop");
    let PropertyEntry::Vacant(vacant) = entry else {
        panic!("expected vacant entry");
    };
    assert_eq!(vacant.name(), "new-prop");
    let prop = vacant.insert(0x42u32).unwrap();
    assert_eq!(prop.as_read_only().value_as::<u32>(), Ok(0x42));
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_vacant_inserts_placeholder() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let PropertyEntry::Vacant(vacant) = node.property_entry("rng-seed") else {
        panic!("expected vacant entry");
    };
    let mut prop = vacant.insert_placeholder(6).unwrap();
    assert_eq!(prop.as_read_only().value(), &[0; 6]);
    prop.value_mut().copy_from_slice(b"abcdef");
    assert_eq!(prop.as_read_only().value(), b"abcdef");
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_or_insert_preserves_existing() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let prop = node
        .property_entry("str-prop")
        .or_insert("ignored")
        .unwrap();
    assert_eq!(prop.as_read_only().value_as::<&str>(), Ok("hello world"));
}

#[test]
fn property_entry_or_insert_inserts_when_vacant() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let prop = node.property_entry("added").or_insert("default").unwrap();
    assert_eq!(prop.as_read_only().value_as::<&str>(), Ok("default"));
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_or_insert_with_skips_closure_when_occupied() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let existing = node
        .property_entry("str-prop")
        .or_insert_with(|| -> &str { panic!("closure should not run for occupied entry") })
        .unwrap();
    assert_eq!(
        existing.as_read_only().value_as::<&str>(),
        Ok("hello world")
    );
}

#[test]
fn property_entry_or_insert_with_inserts_when_vacant() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let inserted = node
        .property_entry("lazy")
        .or_insert_with(|| 0x1234u32)
        .unwrap();
    assert_eq!(inserted.as_read_only().value_as::<u32>(), Ok(0x1234));
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_or_insert_placeholder_preserves_existing() {
    let mut fdt = FdtMut::new(*include_bytes!("dtb/test_props.dtb")).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let existing = node
        .property_entry("str-prop")
        .or_insert_placeholder(2)
        .unwrap();
    assert_eq!(
        existing.as_read_only().value_as::<&str>(),
        Ok("hello world")
    );
}

#[test]
fn property_entry_or_insert_placeholder_inserts_when_vacant() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let inserted = node
        .property_entry("slot")
        .or_insert_placeholder(5)
        .unwrap();
    assert_eq!(inserted.as_read_only().value(), &[0; 5]);
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_insert_entry_overwrites_existing() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let prop = node
        .property_entry("str-prop")
        .insert_entry("longer replacement value")
        .unwrap();
    assert_eq!(
        prop.as_read_only().value_as::<&str>(),
        Ok("longer replacement value")
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_insert_entry_inserts_when_vacant() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let prop = node
        .property_entry("new-prop")
        .insert_entry(0x5678u32)
        .unwrap();
    assert_eq!(prop.as_read_only().value_as::<u32>(), Ok(0x5678));
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn property_entry_rejects_invalid_name() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert_eq!(
        node.property_entry("bad name").or_insert(1u32).unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn property_entry_out_of_space_preserves_blob() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert!(matches!(
        node.property_entry("no-room").or_insert(1u32),
        Err(FdtMutError::Resize(BufferError::OutOfSpace { .. }))
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn set_property_updates_existing() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    node.set_property("str-prop", "updated-longer").unwrap();
    assert_eq!(
        node.property("str-prop").unwrap().value_as::<&str>(),
        Ok("updated-longer")
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_inserts_missing() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    node.set_property("added", 0x1234u32).unwrap();
    assert_eq!(
        node.property("added").unwrap().value_as::<u32>(),
        Ok(0x1234)
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_rejects_invalid_name() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert_eq!(
        node.set_property("bad name", 1u32).unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn set_property_out_of_space_preserves_blob() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert!(matches!(
        node.set_property("no-room", 1u32),
        Err(FdtMutError::Resize(BufferError::OutOfSpace { .. }))
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn set_property_placeholder_inserts_zeroed() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let slot = node.set_property_placeholder("rng-seed", 6).unwrap();
    assert_eq!(slot, &[0; 6]);
    slot.copy_from_slice(b"abcdef");
    assert_eq!(node.property("rng-seed").unwrap().value(), b"abcdef");
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_placeholder_resizes_existing() {
    let mut fdt = test_props_fdt();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    let resized = node.set_property_placeholder("u32-prop", 8).unwrap();
    assert_eq!(resized, &[0; 8]);
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_placeholder_rejects_invalid_name() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert_eq!(
        node.set_property_placeholder("bad name", 4).unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn set_property_placeholder_out_of_space_preserves_blob() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(*dtb).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert!(matches!(
        node.set_property_placeholder("no-room", 4),
        Err(FdtMutError::Resize(BufferError::OutOfSpace { .. }))
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}
