// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::{BufferError, FdtErrorKind, FdtMutError};
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::fdt_mut::{EMPTY_FDT_SIZE, FdtBuffer, FdtMut};
use dtoolkit::standard::AddressSpaceProperties;
use dtoolkit::{Node, Property, ToPropertyValue, Tree};
#[cfg(feature = "alloc")]
use zerocopy::FromBytes;

// The helpers are shared with `tests/fdt.rs`; this crate uses only some.
#[allow(dead_code, reason = "helpers are shared with tests/fdt.rs")]
mod common;

use common::{
    FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, build_dtb, push_begin_node, push_prop, push_token,
};
#[cfg(feature = "alloc")]
use common::{FDT_NOP, FDT_TAGSIZE};

fn dtb_in_array<const N: usize>(dtb: &[u8]) -> [u8; N] {
    let mut buf = [0u8; N];
    buf[..dtb.len()].copy_from_slice(dtb);
    buf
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

#[cfg(feature = "heapless09")]
#[test]
fn modify_property_heapless_view_and_custom_len_type() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = heapless::Vec::<u8, 2048, u16>::from_slice(dtb).unwrap();
    let view: &mut heapless::VecView<u8, u16> = &mut data;

    let (fdt_mut, result) = modify_property_grow(view);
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

const TEST_BUF_LEN: usize = 2048;

#[test]
fn iter_invalidation() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = [0u8; TEST_BUF_LEN];
    data[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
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
fn properties_mut_shrink_and_grow_into_nops() {
    // exact-sized slice: shrinking then growing back into trailing NOPs must
    // succeed without shifting
    let mut buf = include_bytes!("dtb/test_props.dtb").to_vec();
    let mut seen = Vec::new();
    {
        let mut fdt = FdtMut::new(&mut buf[..]).unwrap();
        let mut node = fdt.find_node_mut("/test-props").unwrap();
        let mut props = node.properties_mut();
        while let Some(mut prop) = props.next() {
            seen.push(prop.name().to_owned());
            if prop.name() == "str-prop" {
                prop.set_value("a").unwrap();
                prop.set_value("hello").unwrap();
            }
        }
    }
    let ro = Fdt::new(&buf).unwrap();
    let node = ro.find_node("/test-props").unwrap();
    assert_eq!(
        seen,
        node.properties().map(Property::name).collect::<Vec<_>>()
    );
    assert_eq!(
        node.property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "hello"
    );
}

#[cfg(feature = "alloc")]
#[test]
fn properties_mut_grow_shifts_buffer() {
    let orig = include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(orig.to_vec()).unwrap();
    let mut seen = Vec::new();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut props = node.properties_mut();
    while let Some(mut prop) = props.next() {
        seen.push(prop.name().to_owned());
        if prop.name() == "u32-prop" {
            prop.set_value([1u32, 2, 3, 4, 5, 6]).unwrap();
        } else if prop.name() == "str-prop" {
            prop.set_value("a").unwrap();
        }
    }

    assert!(fdt.as_read_only().data().len() > orig.len());
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    let node = ro.find_node("/test-props").unwrap();
    assert_eq!(
        seen,
        node.properties().map(Property::name).collect::<Vec<_>>()
    );
    assert_eq!(
        node.property("u32-prop")
            .unwrap()
            .value_as::<Vec<u32>>()
            .unwrap(),
        [1, 2, 3, 4, 5, 6]
    );
    assert_eq!(
        node.property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "a"
    );
}

#[cfg(feature = "alloc")]
#[test]
fn children_mut_grandchild_removal() {
    let mut fdt = FdtMut::new(include_bytes!("dtb/test_traversal.dtb").to_vec()).unwrap();
    let mut seen = Vec::new();
    let mut root = fdt.root_mut();
    let mut children = root.children_mut();
    while let Some(mut child) = children.next() {
        seen.push(child.name().to_owned());
        if child.name() == "a" {
            assert!(child.remove_child("b"));
            child.add_property("added", 42u32).unwrap();
        }
    }
    assert_eq!(seen, ["a", "d"]);
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert!(ro.find_node("/a/b").is_none());
    assert_eq!(
        ro.find_node("/a")
            .unwrap()
            .property("added")
            .unwrap()
            .value_as::<u32>()
            .unwrap(),
        42
    );
    assert!(ro.find_node("/d").is_some());
}

#[cfg(feature = "alloc")]
#[test]
fn compact_strips_interior_nops() {
    let mut s = Vec::new();
    push_begin_node(&mut s, "");
    push_token(&mut s, FDT_NOP);
    push_prop(&mut s, 0, &42u32.to_be_bytes());
    push_token(&mut s, FDT_NOP);
    push_begin_node(&mut s, "c");
    for tok in [FDT_END_NODE, FDT_NOP, FDT_END_NODE, FDT_END] {
        push_token(&mut s, tok);
    }
    let dtb = build_dtb(&s, b"p\0");
    let orig = dtb.len();
    let mut fdt = FdtMut::new(dtb).unwrap();
    fdt.compact();
    assert_eq!(fdt.as_read_only().data().len(), orig - 3 * FDT_TAGSIZE);
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        ro.root().property("p").unwrap().value_as::<u32>().unwrap(),
        42
    );
    assert!(ro.find_node("/c").is_some());
}

#[cfg(feature = "alloc")]
#[test]
fn compact_strips_leading_and_trailing_nops() {
    let mut s = Vec::new();
    for tok in [FDT_NOP, FDT_NOP] {
        push_token(&mut s, tok);
    }
    push_begin_node(&mut s, "");
    push_token(&mut s, FDT_NOP);
    push_begin_node(&mut s, "c");
    for tok in [FDT_END_NODE, FDT_END_NODE, FDT_NOP, FDT_NOP, FDT_END] {
        push_token(&mut s, tok);
    }
    let dtb = build_dtb(&s, &[]);
    let orig = dtb.len();
    let mut fdt = FdtMut::new_unchecked(dtb);
    fdt.compact();
    assert_eq!(fdt.as_read_only().data().len(), orig - 5 * FDT_TAGSIZE);
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(ro.root().offset(), 0);
    assert!(ro.find_node("/c").is_some());
}

#[cfg(feature = "alloc")]
#[test]
fn compact_unchecked_without_fdt_end() {
    // must stop at size_dt_struct and not read into the following strings block
    for (tail, nops) in [
        (&[FDT_END_NODE][..], 0),
        (&[FDT_NOP, FDT_END_NODE, FDT_NOP][..], 2),
    ] {
        let mut s = Vec::new();
        push_begin_node(&mut s, "");
        for &tok in tail {
            push_token(&mut s, tok);
        }
        let dtb = build_dtb(&s, b"trailing\0");
        let orig = dtb.len();
        let mut fdt = FdtMut::new_unchecked(dtb);
        fdt.compact();
        assert_eq!(
            fdt.as_read_only().data().len(),
            orig - nops * FDT_TAGSIZE - b"trailing\0".len()
        );
    }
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
    let mut data = *include_bytes!("dtb/test_props.dtb");
    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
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

    // SAFETY: null pointers are rejected before any dereference.
    let err = unsafe { FdtMut::from_raw(core::ptr::null_mut()) }.unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::NullPointer);

    // SAFETY: null pointers are rejected before any dereference.
    let err = unsafe { FdtMut::from_raw_with_options(core::ptr::null_mut(), FdtOptions::new()) }
        .unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::NullPointer);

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
    assert_oos(FdtMut::create(short.as_mut_slice()).unwrap_err(), 16);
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
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut data = dtb.to_vec();

    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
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
    let mut data = include_bytes!("dtb/test_children.dtb").to_vec();
    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
    let mut root = fdt.root_mut();

    assert_eq!(root.child_mut("child2").unwrap().name(), "child2@42");
    assert_eq!(root.child_mut("child2@42").unwrap().name(), "child2@42");
    assert!(root.child_mut("child2@99").is_none());
    assert!(root.remove_child("child2"));
    assert!(root.child("child2").is_none());
}

#[test]
fn compact_strips_trailing_padding_without_nops() {
    let dtb = include_bytes!("dtb/test.dtb");
    let mut data = dtb.to_vec();
    data.extend_from_slice(&[0u8; 32]);
    let new_totalsize = u32::try_from(data.len()).unwrap();
    write_header_field(&mut data, HeaderField::Totalsize, new_totalsize);

    let mut fdt = FdtMut::new(data.as_mut_slice()).unwrap();
    fdt.compact();
    assert_eq!(fdt.as_read_only().data().len(), dtb.len());
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn mutations_consume_trailing_slack() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut trailing = dtb.to_vec();
    let trailing_len = dtb.len() + 256;
    trailing.resize(trailing_len, 0);
    write_header_field(
        &mut trailing,
        HeaderField::Totalsize,
        u32::try_from(trailing_len).unwrap(),
    );

    let mut fdt = FdtMut::new(trailing.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    node.add_property("added-in-slack", "hello-slack").unwrap();
    node.property_mut("str-prop")
        .unwrap()
        .set_value("much-longer-value-fitting-in-slack")
        .unwrap();
    assert_eq!(fdt.as_read_only().data().len(), trailing_len);

    fdt.compact();
    assert!(fdt.as_read_only().data().len() < trailing_len);
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        ro.find_node("/test-props")
            .unwrap()
            .property("added-in-slack")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "hello-slack"
    );
}

#[test]
fn mutations_consume_inter_block_gap() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let opened_len = dtb.len() + 256;
    let mut opened = make_dtb_with_gap(dtb, 256, opened_len);

    let mut fdt = FdtMut::new(opened.as_mut_slice()).unwrap();
    fdt.root_mut().add_child("in-gap").unwrap();
    fdt.find_node_mut("/in-gap")
        .unwrap()
        .add_property("new-gap-prop", 0xdead_beef_u32)
        .unwrap();
    fdt.compact();
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert!(ro.data().len() < opened_len);
    assert_eq!(
        ro.find_node("/in-gap")
            .unwrap()
            .property("new-gap-prop")
            .unwrap()
            .value_as::<u32>()
            .unwrap(),
        0xdead_beef
    );
}

#[test]
fn mutations_grow_past_small_inter_block_gap() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut small_gap = make_dtb_with_gap(dtb, 16, dtb.len() + 256);

    let mut fdt = FdtMut::new(small_gap.as_mut_slice()).unwrap();
    let big_val = [0x5au8; 64];
    fdt.find_node_mut("/test-props")
        .unwrap()
        .add_property("exceeds-gap", big_val.as_slice())
        .unwrap();
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        ro.find_node("/test-props")
            .unwrap()
            .property("exceeds-gap")
            .unwrap()
            .value(),
        &big_val
    );
    assert_eq!(
        ro.find_node("/test-props")
            .unwrap()
            .property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "hello world"
    );
}

fn make_dtb_with_gap(dtb: &[u8], gap: usize, buf_len: usize) -> Vec<u8> {
    let old_off_strings = read_header_field(dtb, HeaderField::OffDtStrings) as usize;
    let size_strings = read_header_field(dtb, HeaderField::SizeDtStrings) as usize;
    let new_off_strings = old_off_strings + gap;
    let totalsize = dtb.len() + gap;

    let mut out = vec![0u8; buf_len];
    out[..old_off_strings].copy_from_slice(&dtb[..old_off_strings]);
    out[new_off_strings..new_off_strings + size_strings]
        .copy_from_slice(&dtb[old_off_strings..old_off_strings + size_strings]);
    write_header_field(
        &mut out,
        HeaderField::Totalsize,
        u32::try_from(totalsize).unwrap(),
    );
    write_header_field(
        &mut out,
        HeaderField::OffDtStrings,
        u32::try_from(new_off_strings).unwrap(),
    );
    out
}

#[test]
fn expand_to_capacity_zeroes_trailing_slack() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut raw = [0xaau8; TEST_BUF_LEN];
    raw[..dtb.len()].copy_from_slice(dtb);
    let mut fdt = FdtMut::new(raw.as_mut_slice()).unwrap();
    assert_eq!(fdt.as_read_only().data().len(), dtb.len());

    fdt.expand_to_capacity();
    assert_eq!(fdt.as_read_only().data().len(), TEST_BUF_LEN);
    assert!(
        fdt.as_read_only().data()[dtb.len()..]
            .iter()
            .all(|&b| b == 0)
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn expand_to_capacity_allows_mutation_then_compact() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut raw = [0u8; TEST_BUF_LEN];
    raw[..dtb.len()].copy_from_slice(dtb);
    let mut fdt = FdtMut::new(raw.as_mut_slice()).unwrap();
    fdt.expand_to_capacity();

    // subsequent mutations consume the expanded slack without error
    fdt.find_node_mut("/test-props")
        .unwrap()
        .add_property("expanded-prop", "fits-in-capacity")
        .unwrap();
    assert_eq!(fdt.as_read_only().data().len(), TEST_BUF_LEN);

    fdt.compact();
    assert!(fdt.as_read_only().data().len() < TEST_BUF_LEN);
    assert_eq!(
        fdt.as_read_only()
            .find_node("/test-props")
            .unwrap()
            .property("expanded-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "fits-in-capacity"
    );
}

#[test]
fn expand_to_capacity_containers() {
    const CAP: usize = 1024;
    #[cfg(feature = "alloc")]
    const VEC_CAP: usize = 2048;

    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut arr = [0u8; CAP];
    arr[..dtb.len()].copy_from_slice(dtb);
    let mut fdt = FdtMut::new(arr).unwrap();
    fdt.expand_to_capacity();
    assert_eq!(fdt.as_read_only().data().len(), CAP);
    fdt.compact();
    assert_eq!(fdt.as_read_only().data().len(), dtb.len());

    #[cfg(feature = "alloc")]
    {
        let mut vec = Vec::with_capacity(VEC_CAP);
        vec.extend_from_slice(dtb);
        let orig_ptr = vec.as_ptr();
        let orig_cap = vec.capacity();
        let mut fdt = FdtMut::new(vec).unwrap();
        fdt.expand_to_capacity();
        assert_eq!(fdt.as_read_only().data().len(), orig_cap);
        assert_eq!(fdt.as_read_only().data().as_ptr(), orig_ptr);
        fdt.compact();
        assert_eq!(fdt.as_read_only().data().len(), dtb.len());
    }

    #[cfg(feature = "arrayvec07")]
    {
        let mut av = arrayvec::ArrayVec::<u8, CAP>::new();
        av.try_extend_from_slice(dtb).unwrap();
        let mut fdt = FdtMut::new(av).unwrap();
        fdt.expand_to_capacity();
        assert_eq!(fdt.as_read_only().data().len(), CAP);
        fdt.compact();
        assert_eq!(fdt.as_read_only().data().len(), dtb.len());
    }

    #[cfg(feature = "heapless09")]
    {
        let hv = heapless::Vec::<u8, CAP>::from_slice(dtb).unwrap();
        let mut fdt = FdtMut::new(hv).unwrap();
        fdt.expand_to_capacity();
        assert_eq!(fdt.as_read_only().data().len(), CAP);
        fdt.compact();
        assert_eq!(fdt.as_read_only().data().len(), dtb.len());
    }
}

#[test]
fn property_resize_preserves_prefix_and_zeroes_tail() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut raw = [0u8; TEST_BUF_LEN];
    raw[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(raw.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("str-prop").unwrap();
    assert_eq!(prop.value(), b"hello world\0");

    // shrink preserves prefix and replaces freed slots with NOPs
    let shrunk = prop.resize(5).unwrap();
    assert_eq!(shrunk, b"hello");

    // grow back into freed NOPs preserves prefix and zero-initializes tail
    let regrown = prop.resize(10).unwrap();
    assert_eq!(regrown, b"hello\0\0\0\0\0");
    regrown[5..].copy_from_slice(b"1234\0");

    // grow beyond NOPs shifts buffer while preserving prefix and zeroing tail
    let expanded = prop.resize(20).unwrap();
    assert_eq!(&expanded[..10], b"hello1234\0");
    assert_eq!(&expanded[10..], &[0u8; 10]);

    // shrink to zero length
    let empty = prop.resize(0).unwrap();
    assert_eq!(empty, []);

    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
    assert_eq!(
        fdt.as_read_only()
            .find_node("/test-props")
            .unwrap()
            .property("str-prop")
            .unwrap()
            .value(),
        &[]
    );
}

#[test]
fn property_resize_out_of_space_leaves_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut tight = dtb.to_vec();
    let mut fdt = FdtMut::new(tight.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();
    let mut prop = node.property_mut("str-prop").unwrap();
    assert!(matches!(
        prop.resize(256).unwrap_err(),
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn set_property_placeholder_creates_zeroed_property() {
    let mut buf = [0u8; EMPTY_FDT_SIZE + 256];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    let mut root = fdt.root_mut();

    let slot = root.set_property_placeholder("bootargs", 14).unwrap();
    assert_eq!(slot, &[0u8; 14]);
    slot.copy_from_slice(b"console=ttyS0\0");

    assert_eq!(
        root.property("bootargs")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "console=ttyS0"
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_placeholder_resizes_existing_property() {
    let mut buf = [0u8; EMPTY_FDT_SIZE + 256];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    let mut root = fdt.root_mut();
    root.add_property("bootargs", "console=ttyS0").unwrap();

    let ext = b" quiet\0";
    let grown = root
        .set_property_placeholder("bootargs", 13 + ext.len())
        .unwrap();
    assert_eq!(&grown[..14], b"console=ttyS0\0");
    assert_eq!(&grown[14..], &[0u8; 6]);
    grown[13..].copy_from_slice(ext);
    assert_eq!(
        root.property("bootargs")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "console=ttyS0 quiet"
    );

    let shrunk = root.set_property_placeholder("bootargs", 7).unwrap();
    assert_eq!(shrunk, b"console");
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_placeholder_errors_leave_blob_unchanged() {
    let mut tight = [0u8; EMPTY_FDT_SIZE];
    let mut fdt = FdtMut::create(tight.as_mut_slice()).unwrap();
    let snapshot = fdt.as_read_only().data().to_vec();

    assert_eq!(
        fdt.root_mut()
            .set_property_placeholder("bad/name", 4)
            .unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert!(matches!(
        fdt.root_mut()
            .set_property_placeholder("too-big", 64)
            .unwrap_err(),
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), snapshot.as_slice());
}

#[test]
fn set_property_updates_existing_property() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut raw = [0u8; TEST_BUF_LEN];
    raw[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(raw.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    node.set_property("str-prop", "updated-longer-string")
        .unwrap();
    assert_eq!(
        node.property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "updated-longer-string"
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_inserts_missing_property() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut raw = [0u8; TEST_BUF_LEN];
    raw[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(raw.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    node.set_property("brand-new", 0x1234_5678_u32).unwrap();
    assert_eq!(
        node.property("brand-new")
            .unwrap()
            .value_as::<u32>()
            .unwrap(),
        0x1234_5678
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn set_property_errors_leave_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut tight = dtb.to_vec();
    let mut fdt = FdtMut::new(tight.as_mut_slice()).unwrap();
    let mut node = fdt.find_node_mut("/test-props").unwrap();

    assert_eq!(
        node.set_property("bad name", 1u32).unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert!(matches!(
        node.set_property("no-room", 1u32).unwrap_err(),
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn find_or_add_child_finds_existing_child() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut root = fdt.root_mut();

    assert_eq!(root.find_or_add_child("child1").unwrap().name(), "child1");
    assert_eq!(
        root.find_or_add_child("child2").unwrap().name(),
        "child2@42"
    );
    assert_eq!(
        root.find_or_add_child("child2@42").unwrap().name(),
        "child2@42"
    );
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[test]
fn find_or_add_child_creates_missing_child() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut root = fdt.root_mut();

    let mut chosen = root.find_or_add_child("chosen").unwrap();
    assert_eq!(chosen.name(), "chosen");
    chosen.set_property("bootargs", "ok").unwrap();
    assert_eq!(
        root.find_or_add_child("chosen")
            .unwrap()
            .property("bootargs")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "ok"
    );
    assert!(Fdt::new(fdt.as_read_only().data()).is_ok());
}

#[test]
fn find_or_add_child_errors_leave_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut tight = dtb.to_vec();
    let mut fdt = FdtMut::new(tight.as_mut_slice()).unwrap();

    for invalid in ["", "bad name", "cpu@"] {
        assert_eq!(
            fdt.root_mut().find_or_add_child(invalid).unwrap_err(),
            FdtMutError::InvalidNodeName
        );
    }
    assert!(matches!(
        fdt.root_mut().find_or_add_child("brand-new").unwrap_err(),
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt.as_read_only().data(), dtb);
}

#[repr(C)]
struct RawHeaderLayout {
    magic: u32,
    totalsize: u32,
    off_dt_struct: u32,
    off_dt_strings: u32,
    off_mem_rsvmap: u32,
    version: u32,
    last_comp_version: u32,
    boot_cpuid_phys: u32,
    size_dt_strings: u32,
    size_dt_struct: u32,
}

#[test]
fn into_inner_returns_full_slice() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    fdt_mut
        .find_node_mut("/test-props")
        .unwrap()
        .property_mut("str-prop")
        .unwrap()
        .set_value("updated")
        .unwrap();

    let active_len = fdt_mut.as_read_only().data().len();
    let full_slice = fdt_mut.into_inner();
    assert_eq!(full_slice.len(), TEST_BUF_LEN);

    let fdt = Fdt::new(&full_slice[..active_len]).unwrap();
    assert_eq!(
        fdt.find_node("/test-props")
            .unwrap()
            .property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "updated"
    );
}

#[test]
fn into_inner_returns_full_array() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let owned = FdtMut::new(buf).unwrap().into_inner();
    assert_eq!(owned.len(), TEST_BUF_LEN);
    assert_eq!(&owned[..dtb.len()], dtb);
}

#[cfg(feature = "alloc")]
#[test]
fn into_inner_vec() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut fdt_mut = FdtMut::new(dtb.to_vec()).unwrap();
    fdt_mut
        .find_node_mut("/test-props")
        .unwrap()
        .property_mut("str-prop")
        .unwrap()
        .set_value("updated")
        .unwrap();

    let vec = fdt_mut.into_inner();
    let fdt = Fdt::new(&vec).unwrap();
    assert_eq!(
        fdt.find_node("/test-props")
            .unwrap()
            .property("str-prop")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "updated"
    );
}

#[test]
fn add_properties_resizes_once() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let mut raw = vec![0u8; dtb.len() * 2];
    raw[..dtb.len()].copy_from_slice(dtb);
    let mut buf = CountingBuffer {
        inner: raw.as_mut_slice(),
        resize_calls: 0,
    };

    let mut fdt_mut = FdtMut::new(&mut buf).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    node.add_properties(&[]).unwrap();
    assert_eq!(fdt_mut.as_read_only().data(), dtb);
    assert_eq!(buf.resize_calls, 0);

    let mut fdt_mut = FdtMut::new(&mut buf).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
    // "model" already exists in dt_strings (on /standard-props@1)
    node.add_properties(&[
        ("model", &"deduped"),
        ("new-u32", &0x1234u32),
        ("new-arr", &[1u32, 2u32]),
        ("new-cstr", &c"hello"),
        ("new-empty", b""),
    ])
    .unwrap();

    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    let ro = fdt.find_node("/test-props").unwrap();
    assert_eq!(
        ro.property("model").unwrap().value_as::<&str>().unwrap(),
        "deduped"
    );
    assert_eq!(
        ro.property("new-u32").unwrap().value_as::<u32>().unwrap(),
        0x1234
    );
    assert_eq!(
        ro.property("new-arr")
            .unwrap()
            .value_as::<[u32; 2]>()
            .unwrap(),
        [1, 2]
    );
    assert_eq!(
        ro.property("new-cstr")
            .unwrap()
            .value_as::<&core::ffi::CStr>()
            .unwrap(),
        c"hello"
    );
    assert_eq!(ro.property("new-empty").unwrap().value(), b"");
    assert_eq!(buf.resize_calls, 1);
}

#[test]
fn add_properties_rejects_invalid_and_duplicate_names() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut buf = vec![0u8; dtb.len() * 2];
    buf[..dtb.len()].copy_from_slice(dtb);
    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    assert_eq!(
        node.add_properties(&[("valid-first", &1u32), ("bad name", &2u32)])
            .unwrap_err(),
        FdtMutError::InvalidPropertyName
    );
    assert_eq!(
        node.add_properties(&[("valid-first", &1u32), ("str-prop", &"dup")])
            .unwrap_err(),
        FdtMutError::DuplicateProperty
    );
    assert_eq!(
        node.add_properties(&[("dup-in-batch", &1u32), ("dup-in-batch", &2u32)])
            .unwrap_err(),
        FdtMutError::DuplicateProperty
    );
    assert_eq!(fdt_mut.as_read_only().data(), dtb);
}

#[test]
fn add_properties_rejects_overflowing_batch_size() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    let mut buf = vec![0u8; dtb.len() * 2];
    buf[..dtb.len()].copy_from_slice(dtb);
    let mut fdt_mut = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut node = fdt_mut.find_node_mut("/test-props").unwrap();

    let half_u32 = usize::try_from(u32::MAX / 2).unwrap() + 1;
    let oversized_err = node
        .add_properties(&[
            ("big-a", &OversizedValue(half_u32)),
            ("big-b", &OversizedValue(half_u32)),
        ])
        .unwrap_err();
    assert!(matches!(
        oversized_err,
        FdtMutError::Resize(BufferError::FdtLimitExceeded { .. })
    ));
    assert_eq!(fdt_mut.as_read_only().data(), dtb);
}

#[test]
fn add_properties_out_of_space_leaves_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_props.dtb");

    // enough room for one property and the new names, not the whole batch
    let mut small = vec![0xaau8; dtb.len() + 32];
    small[..dtb.len()].copy_from_slice(dtb);
    let original_small = small.clone();
    {
        let mut fdt_mut = FdtMut::new(small.as_mut_slice()).unwrap();
        let mut node = fdt_mut.find_node_mut("/test-props").unwrap();
        let err = node
            .add_properties(&[("prop-one", &1u32), ("prop-two", &2u32)])
            .unwrap_err();
        assert!(matches!(
            err,
            FdtMutError::Resize(BufferError::OutOfSpace { .. })
        ));
        assert_eq!(fdt_mut.as_read_only().data(), dtb);
    }
    assert_eq!(small, original_small);
}

#[test]
fn set_name_grow_and_shrink() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
    let mut child1 = fdt.find_node_mut("/child1").unwrap();

    // same-name rename is a no-op
    child1.set_name("child1").unwrap();
    // grow name beyond 8-byte padded slot, shifting dt_struct
    child1.set_name("renamed-long-child@1000").unwrap();
    assert_eq!(child1.name(), "renamed-long-child@1000");
    // shrink name (pads freed words with NOPs)
    child1.set_name("c").unwrap();
    assert_eq!(child1.name(), "c");
    // grow back into freed NOPs without growing totalsize
    let len_after_shrink = fdt.as_read_only().data().len();
    fdt.find_node_mut("/c")
        .unwrap()
        .set_name("medium-name@1")
        .unwrap();
    assert_eq!(fdt.as_read_only().data().len(), len_after_shrink);

    // verify full tree remains valid and siblings intact
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert!(ro.find_node("/medium-name@1").is_some());
    assert!(ro.find_node("/child2@42").is_some());
}

#[test]
fn set_name_errors_leave_blob_unchanged() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let mut buf = [0u8; TEST_BUF_LEN];
    buf[..dtb.len()].copy_from_slice(dtb);

    let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
    assert_eq!(
        fdt.root_mut().set_name("root").unwrap_err(),
        FdtMutError::RenameRootNode
    );

    let mut child1 = fdt.find_node_mut("/child1").unwrap();
    for invalid in ["", "bad name", "cpu@"] {
        assert_eq!(
            child1.set_name(invalid).unwrap_err(),
            FdtMutError::InvalidNodeName
        );
    }
    assert_eq!(
        child1.set_name("child2@42").unwrap_err(),
        FdtMutError::DuplicateNode
    );

    let mut tight = dtb.to_vec();
    let mut fdt_tight = FdtMut::new(tight.as_mut_slice()).unwrap();
    let err = fdt_tight
        .find_node_mut("/child1")
        .unwrap()
        .set_name("much-longer-node-name-that-cannot-fit@deadbeef")
        .unwrap_err();
    assert!(matches!(
        err,
        FdtMutError::Resize(BufferError::OutOfSpace { .. })
    ));
    assert_eq!(fdt_tight.as_read_only().data(), dtb);
}

#[test]
fn add_memory_reservation_appends_entries_and_preserves_tree() {
    use dtoolkit::memreserve::MemoryReservation;

    let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    fdt.root_mut().add_property("model", "rsv-test").unwrap();

    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let r1 = MemoryReservation::new(0x8000, 0x1000).unwrap();
    let r2 = MemoryReservation::new(0x9000, 0x4000).unwrap();

    fdt.add_memory_reservation(r0).unwrap();
    fdt.add_memory_reservation(r1).unwrap();
    fdt.add_memory_reservation(r2).unwrap();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        ro.memory_reservations().collect::<Vec<_>>(),
        vec![r0, r1, r2]
    );
    assert_eq!(
        ro.root()
            .property("model")
            .unwrap()
            .value_as::<&str>()
            .unwrap(),
        "rsv-test"
    );
}

#[test]
fn remove_memory_reservation_shifts_entries_and_reuses_padding() {
    use dtoolkit::memreserve::MemoryReservation;

    let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();

    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let r1 = MemoryReservation::new(0x8000, 0x1000).unwrap();
    let r2 = MemoryReservation::new(0x9000, 0x4000).unwrap();

    assert_eq!(fdt.remove_memory_reservation(0), None);
    fdt.add_memory_reservation(r0).unwrap();
    fdt.add_memory_reservation(r1).unwrap();
    fdt.add_memory_reservation(r2).unwrap();

    // removing a middle entry preserves node offsets and allows O(1) slot reuse
    let len_before_remove = fdt.as_read_only().data().len();
    assert_eq!(fdt.remove_memory_reservation(1), Some(r1));
    assert_eq!(fdt.remove_memory_reservation(2), None);
    assert_eq!(
        fdt.as_read_only().memory_reservations().collect::<Vec<_>>(),
        vec![r0, r2]
    );

    let r3 = MemoryReservation::new(0xa000, 0x500).unwrap();
    fdt.add_memory_reservation(r3).unwrap();
    assert_eq!(fdt.as_read_only().data().len(), len_before_remove);
    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(
        ro.memory_reservations().collect::<Vec<_>>(),
        vec![r0, r2, r3]
    );
}

#[test]
fn add_memory_reservation_out_of_space_leaves_blob_unchanged() {
    use dtoolkit::memreserve::MemoryReservation;

    let r0 = MemoryReservation::new(0x1000, 0x2000).unwrap();
    let mut tight = [0u8; EMPTY_FDT_SIZE];
    let mut fdt_tight = FdtMut::create(tight.as_mut_slice()).unwrap();
    let snapshot = fdt_tight.as_read_only().data().to_vec();
    assert!(matches!(
        fdt_tight.add_memory_reservation(r0).unwrap_err(),
        BufferError::OutOfSpace { .. }
    ));
    assert_eq!(fdt_tight.as_read_only().data(), snapshot.as_slice());
}

#[test]
fn compact_reclaims_memreserve_gap() {
    use dtoolkit::memreserve::MemoryReservation;

    let mut buf = [0u8; EMPTY_FDT_SIZE + 128];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    let r0 = MemoryReservation::new(0x1000, 0x1000).unwrap();
    fdt.add_memory_reservation(r0).unwrap();
    fdt.root_mut().add_property("kept", "ok").unwrap();
    let size_with_rsv = fdt.as_read_only().data().len();

    assert_eq!(fdt.remove_memory_reservation(0), Some(r0));
    assert_eq!(fdt.as_read_only().data().len(), size_with_rsv);
    fdt.compact();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert_eq!(ro.data().len(), size_with_rsv - 2 * size_of::<u64>());
    assert_eq!(ro.memory_reservations().count(), 0);
    assert_eq!(
        ro.root().property("kept").unwrap().value_as::<&str>(),
        Ok("ok")
    );
}

#[test]
fn compact_gc_dead_strings() {
    let mut buf = [0u8; EMPTY_FDT_SIZE + 256];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).unwrap();
    {
        let mut root = fdt.root_mut();
        root.add_property("dead-only-name", 1u32).unwrap();
        root.add_property("shared-name", 2u32).unwrap();
        let mut child = root.add_child("child").unwrap();
        child.add_property("shared-name", 3u32).unwrap();
        child.add_property("kept-after-dead", "ok").unwrap();
    }
    let strings_before = read_header_field(fdt.as_read_only().data(), HeaderField::SizeDtStrings);

    fdt.root_mut().remove_property("dead-only-name");
    fdt.root_mut().remove_property("shared-name");
    fdt.compact();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    let strings_after = read_header_field(ro.data(), HeaderField::SizeDtStrings);
    assert_eq!(
        strings_before - strings_after,
        u32::try_from(b"dead-only-name\0".len()).unwrap()
    );
    let child = ro.find_node("/child").unwrap();
    assert_eq!(
        child.property("shared-name").unwrap().value_as::<u32>(),
        Ok(3)
    );
    assert_eq!(
        child
            .property("kept-after-dead")
            .unwrap()
            .value_as::<&str>(),
        Ok("ok")
    );
}

#[test]
fn compact_gc_preserves_suffix_shared_strings() {
    // dtc pattern: "cells" pointing inside "#address-cells\0" survives when
    // "#address-cells" is removed
    let strings = b"dead-first\0#address-cells\0tail-prop\0";
    let addr_cells_off = u32::try_from(b"dead-first\0".len()).unwrap();
    let cells_suffix_off = addr_cells_off + u32::try_from(b"#address-".len()).unwrap();
    let tail_off = addr_cells_off + u32::try_from(b"#address-cells\0".len()).unwrap();

    let mut s = Vec::new();
    push_begin_node(&mut s, "");
    push_prop(&mut s, addr_cells_off, &2u32.to_be_bytes());
    push_prop(&mut s, cells_suffix_off, &99u32.to_be_bytes());
    push_prop(&mut s, tail_off, &7u32.to_be_bytes());
    push_token(&mut s, FDT_END_NODE);
    push_token(&mut s, FDT_END);

    let mut dtb = build_dtb(&s, strings);
    let mut fdt = FdtMut::new(dtb.as_mut_slice()).unwrap();
    assert!(fdt.root_mut().remove_property("#address-cells"));
    fdt.compact();

    let ro = Fdt::new(fdt.as_read_only().data()).unwrap();
    assert!(ro.root().property("#address-cells").is_none());
    assert_eq!(
        ro.root().property("cells").unwrap().value_as::<u32>(),
        Ok(99)
    );
    assert_eq!(
        ro.root().property("tail-prop").unwrap().value_as::<u32>(),
        Ok(7)
    );
    assert_eq!(
        read_header_field(ro.data(), HeaderField::SizeDtStrings),
        u32::try_from(b"cells\0tail-prop\0".len()).unwrap()
    );
}

#[test]
fn compact_gc_dead_strings_spans_multiple_4k_windows_and_oversized_entries() {
    let mut big_strings = Vec::new();
    let mut big_struct = Vec::new();
    push_begin_node(&mut big_struct, "");
    let mut live_names = Vec::new();

    // include >4 KiB dead and live entries (wider than one marking window)
    big_strings.extend(core::iter::repeat_n(b'x', 4100));
    big_strings.push(0);
    let long_live = "y".repeat(4100);
    let long_live_off = u32::try_from(big_strings.len()).unwrap();
    big_strings.extend_from_slice(long_live.as_bytes());
    big_strings.push(0);
    push_prop(&mut big_struct, long_live_off, &999u32.to_be_bytes());
    live_names.push((long_live, 999));

    // add ~5.3 KiB of dead + live + suffix-shared entries so normal windowed
    // compaction spans two 4 KiB windows with entries crossing the boundary
    let dead_pad = "d".repeat(500);
    for i in 0..10u32 {
        let dead = format!("dead-{i:02}-{dead_pad}\0");
        big_strings.extend_from_slice(dead.as_bytes());
        let live_off = u32::try_from(big_strings.len()).unwrap();
        let live = format!("prefix-live-prop-{i:02}");
        big_strings.extend_from_slice(live.as_bytes());
        big_strings.push(0);
        push_prop(&mut big_struct, live_off, &i.to_be_bytes());
        live_names.push((live, i));
        if i % 3 == 0 {
            let suffix_off = live_off + u32::try_from("prefix-".len()).unwrap();
            let suffix_val = 10_000 + i;
            push_prop(&mut big_struct, suffix_off, &suffix_val.to_be_bytes());
            live_names.push((format!("live-prop-{i:02}"), suffix_val));
        }
    }
    push_token(&mut big_struct, FDT_END_NODE);
    push_token(&mut big_struct, FDT_END);

    let mut big_dtb = build_dtb(&big_struct, &big_strings);
    let mut big_fdt = FdtMut::new(big_dtb.as_mut_slice()).unwrap();
    big_fdt.compact();

    let ro = Fdt::new(big_fdt.as_read_only().data()).unwrap();
    // suffix-shared entries do not add extra bytes to dt_strings
    let expected_str_size: usize = live_names
        .iter()
        .filter(|(n, _)| !n.starts_with("live-prop-"))
        .map(|(n, _)| n.len() + 1)
        .sum();
    assert_eq!(
        read_header_field(ro.data(), HeaderField::SizeDtStrings) as usize,
        expected_str_size
    );
    let actual: Vec<_> = ro
        .root()
        .properties()
        .map(|p| (p.name().to_owned(), p.value_as::<u32>().unwrap()))
        .collect();
    assert_eq!(actual, live_names);
}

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

    fn capacity(&self) -> usize {
        self.inner.capacity()
    }

    fn try_resize(&mut self, new_len: usize) -> Result<(), BufferError> {
        self.resize_calls += 1;
        self.inner.try_resize(new_len)
    }
}

#[derive(Clone, Copy)]
enum HeaderField {
    Totalsize,
    OffDtStrings,
    SizeDtStrings,
}

impl HeaderField {
    const fn offset(self) -> usize {
        match self {
            Self::Totalsize => core::mem::offset_of!(RawHeaderLayout, totalsize),
            Self::OffDtStrings => core::mem::offset_of!(RawHeaderLayout, off_dt_strings),
            Self::SizeDtStrings => core::mem::offset_of!(RawHeaderLayout, size_dt_strings),
        }
    }
}

fn read_header_field(dtb: &[u8], field: HeaderField) -> u32 {
    let off = field.offset();
    u32::from_be_bytes(
        dtb[off..off + size_of::<u32>()]
            .try_into()
            .expect("header field slice should be 4 bytes"),
    )
}

fn write_header_field(dtb: &mut [u8], field: HeaderField, value: u32) {
    let off = field.offset();
    dtb[off..off + size_of::<u32>()].copy_from_slice(&value.to_be_bytes());
}
