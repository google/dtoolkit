// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::FdtErrorKind;
use dtoolkit::fdt::{Fdt, FdtEvent, FdtNode, FdtOptions};
#[cfg(feature = "write")]
use dtoolkit::fdt_mut::FdtMut;
#[cfg(feature = "write")]
use dtoolkit::model::{DeviceTree, DeviceTreeNode, DeviceTreeProperty};
use dtoolkit::standard::{InitialMappedArea, NodeStandard, Status, TreeStandard};
use dtoolkit::{Node, Property, Tree};

mod common;

use common::{
    FDT_BEGIN_NODE, FDT_END, FDT_END_NODE, FDT_NOP, FDT_PROP, build_chain_dtb, build_dtb,
    build_flat_dtb, push_begin_node, push_prop, push_token,
};

#[test]
fn read_child_nodes() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();
    let mut children = root.children();

    let child1 = children.next().unwrap();
    assert_eq!(child1.name(), "child1");
    assert_eq!(child1.name_without_address(), "child1");

    let child3 = children.next().unwrap();
    assert_eq!(child3.name(), "child2@42");
    assert_eq!(child3.name_without_address(), "child2");

    assert!(children.next().is_none());
}

#[test]
fn name_outlives_fdt_and_node() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let name = {
        let fdt = Fdt::new(dtb).unwrap();
        let child1 = fdt.find_node("/child1").unwrap();
        child1.name()
    };

    assert_eq!(name, "child1");
}

#[test]
fn read_prop_values() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();
    let mut children = root.children();
    let node = children.next().unwrap();
    assert_eq!(node.name(), "test-props");

    let mut props = node.properties();

    let prop = props.next().unwrap();
    assert_eq!(prop.name(), "u32-prop");
    assert_eq!(prop.value_as::<u32>().unwrap(), 0x1234_5678);

    let prop = props.next().unwrap();
    assert_eq!(prop.name(), "u64-prop");
    assert_eq!(prop.value_as::<u64>().unwrap(), 0x1122_3344_5566_7788);

    let prop = props.next().unwrap();
    assert_eq!(prop.name(), "str-prop");
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello world");

    let prop = props.next().unwrap();
    assert_eq!(prop.name(), "str-list-prop");
    let mut str_list = prop.value_as::<dtoolkit::FdtStringListIterator>().unwrap();
    assert_eq!(str_list.next(), Some("first"));
    assert_eq!(str_list.next(), Some("second"));
    assert_eq!(str_list.next(), Some("third"));
    assert_eq!(str_list.next(), None);

    assert!(props.next().is_none());
}

#[test]
fn get_property_by_name() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();
    let node = root.child("test-props").unwrap();

    let prop = node.property("u32-prop").unwrap();
    assert_eq!(prop.name(), "u32-prop");
    assert_eq!(prop.value_as::<u32>().unwrap(), 0x1234_5678);

    let prop = node.property("str-prop").unwrap();
    assert_eq!(prop.name(), "str-prop");
    assert_eq!(prop.value_as::<&str>().unwrap(), "hello world");

    assert!(node.property("non-existent-prop").is_none());
}

#[test]
fn standard_properties() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();
    let test_props_node = root.child("test-props").unwrap();
    let standard_props_node = root.child("standard-props").unwrap();

    // Default values.
    assert_eq!(test_props_node.address_cells().unwrap(), 2);
    assert_eq!(test_props_node.size_cells().unwrap(), 1);
    assert_eq!(test_props_node.status().unwrap(), Status::Okay);
    assert_eq!(test_props_node.model().unwrap(), None);
    assert!(!test_props_node.dma_coherent());
    assert_eq!(test_props_node.phandle().unwrap(), None);
    assert_eq!(test_props_node.virtual_reg().unwrap(), None);
    assert!(test_props_node.ranges().unwrap().is_none());
    assert!(test_props_node.dma_ranges().unwrap().is_none());
    assert!(test_props_node.compatible().is_none());

    // Explicit values.
    assert_eq!(standard_props_node.address_cells().unwrap(), 1);
    assert_eq!(standard_props_node.size_cells().unwrap(), 1);
    assert_eq!(standard_props_node.status().unwrap(), Status::Fail(None));
    assert_eq!(standard_props_node.model().unwrap(), Some("Some Model"));
    assert!(standard_props_node.dma_coherent());
    assert_eq!(standard_props_node.phandle().unwrap(), Some(0x1234));
    assert_eq!(standard_props_node.virtual_reg().unwrap(), Some(0xabcd));
    assert_eq!(
        standard_props_node
            .compatible()
            .unwrap()
            .collect::<Vec<_>>(),
        vec!["abc,def", "some,other"]
    );

    let reg = standard_props_node
        .reg()
        .unwrap()
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(reg.len(), 2);
    assert_eq!(reg[0].address::<u64>().unwrap(), 0x1234_5678_0000_3000);
    assert_eq!(reg[0].size::<u64>().unwrap(), 32);
    assert_eq!(reg[1].address::<u64>().unwrap(), 0xfe00);
    assert_eq!(reg[1].size::<u64>().unwrap(), 256);

    let ranges = standard_props_node
        .ranges()
        .unwrap()
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].child_bus_address::<u32>().unwrap(), 0x1111_0000);
    assert_eq!(
        ranges[0].parent_bus_address::<u64>().unwrap(),
        0x2222_0000_3333_0000
    );
    assert_eq!(ranges[0].length::<u32>().unwrap(), 0x4444_0000);

    let dma_ranges = standard_props_node
        .dma_ranges()
        .unwrap()
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(dma_ranges.len(), 1);
    assert_eq!(dma_ranges[0].child_bus_address::<u32>().unwrap(), 0xaaaa);
    assert_eq!(
        dma_ranges[0].parent_bus_address::<u64>().unwrap(),
        0xbbbb_0000_cccc
    );
    assert_eq!(dma_ranges[0].length::<u32>().unwrap(), 0xdddd);
}

#[test]
fn status_device_specific_failure() {
    let mut structure = Vec::new();
    push_begin_node(&mut structure, "");
    push_prop(&mut structure, 0, b"fail-cache\0");
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END);
    let dtb = build_dtb(&structure, b"status\0");

    let status = {
        let fdt = Fdt::new(&dtb).unwrap();
        fdt.root().status().unwrap()
    };
    assert_eq!(status, Status::Fail(Some("cache")));
    assert_eq!(status.to_string(), "fail-cache");
}

#[test]
fn get_child_by_name() {
    let dtb = include_bytes!("dtb/test_children.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();

    let child1 = root.child("child1").unwrap();
    assert_eq!(child1.name(), "child1");

    let child2 = root.child("child2").unwrap();
    assert_eq!(child2.name(), "child2@42");

    let child2_with_address = root.child("child2@42").unwrap();
    assert_eq!(child2_with_address.name(), "child2@42");

    assert!(root.child("non-existent-child").is_none());
}

#[test]
fn children_nested() {
    let dtb = include_bytes!("dtb/test_children_nested.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();

    for child in root.children() {
        println!("{}", child.name());
    }

    let children_names: Vec<_> = root.children().map(Node::name).collect();
    assert_eq!(children_names, vec!["child1", "child3"]);

    let child1 = root.child("child1").unwrap();
    let child2 = child1.child("child2").unwrap();
    let nested_properties: Vec<_> = child2
        .properties()
        .map(|prop| prop.name().to_owned())
        .collect();
    assert_eq!(nested_properties, vec!["prop2"]);
}

#[test]
fn find_node_by_path() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    let root = fdt.find_node("/").unwrap();
    assert_eq!(root.name(), "");

    let a = fdt.find_node("/a").unwrap();
    assert_eq!(a.name(), "a");

    let b = fdt.find_node("/a/b").unwrap();
    assert_eq!(b.name(), "b");

    let c = fdt.find_node("/a/b/c").unwrap();
    assert_eq!(c.name(), "c");

    let d = fdt.find_node("/d").unwrap();
    assert_eq!(d.name(), "d");

    assert!(fdt.find_node("/a/c").is_none());
    assert!(fdt.find_node("/x").is_none());
    assert!(fdt.find_node("").is_none());
}

#[test]
fn memory() {
    let dtb = include_bytes!("dtb/test_pretty_print.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    let memory = fdt.memory().next().unwrap();
    let reg = memory.reg().unwrap().unwrap().collect::<Vec<_>>();
    assert_eq!(reg.len(), 1);
    assert_eq!(reg[0].address::<u32>().unwrap(), 0x8000_0000);
    assert_eq!(reg[0].size::<u32>().unwrap(), 0x2000_0000);
    assert!(memory.hotpluggable());
    assert_eq!(
        memory
            .initial_mapped_area()
            .unwrap()
            .unwrap()
            .collect::<Vec<_>>(),
        vec![InitialMappedArea {
            effective_address: 0x1234,
            physical_address: 0x4321,
            size: 0x1000,
        }]
    );
}

#[test]
fn reserved_memory() {
    let dtb = include_bytes!("dtb/test_pretty_print.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    let reserved = fdt.reserved_memory().unwrap().collect::<Vec<_>>();

    assert!(reserved[0].reg().unwrap().is_none());
    assert_eq!(
        reserved[0]
            .size()
            .unwrap()
            .unwrap()
            .to_int::<u32>()
            .unwrap(),
        0x400_0000
    );
    assert_eq!(
        reserved[0]
            .alignment()
            .unwrap()
            .unwrap()
            .to_int::<u32>()
            .unwrap(),
        0x2000
    );
    assert!(reserved[0].reusable());

    assert!(reserved[1].size().unwrap().is_none());
    assert!(reserved[1].alignment().unwrap().is_none());
    assert!(!reserved[1].reusable());
    let reg = reserved[1].reg().unwrap().unwrap().collect::<Vec<_>>();
    assert_eq!(reg.len(), 1);
    assert_eq!(reg[0].address::<u32>().unwrap(), 0x7800_0000);
    assert_eq!(reg[0].size::<u32>().unwrap(), 0x80_0000);
}

#[macro_export]
macro_rules! load_dtb_dts_pair {
    ($name:expr) => {
        (
            include_bytes!(concat!("dtb/", $name, ".dtb")).as_slice(),
            include_str!(concat!("dts/", $name, ".dts")),
            $name,
        )
    };
}

const ALL_DT_FILES: &[(&[u8], &str, &str)] = &[
    load_dtb_dts_pair!("test_children_nested"),
    load_dtb_dts_pair!("test_children"),
    load_dtb_dts_pair!("test_escapes"),
    load_dtb_dts_pair!("test_memreserve"),
    load_dtb_dts_pair!("test_pretty_print"),
    load_dtb_dts_pair!("test_props"),
    load_dtb_dts_pair!("test_standard"),
    load_dtb_dts_pair!("test_traversal"),
    load_dtb_dts_pair!("test_zero_cells"),
    load_dtb_dts_pair!("test"),
];

#[test]
fn pretty_print() {
    for (dtb, expected_dts, name) in ALL_DT_FILES {
        let fdt = Fdt::new(dtb).unwrap();
        let s = fdt.to_string();
        let expected = expected_dts
            // account for Windows newlines, if needed
            .replace("\r\n", "\n");
        assert_eq!(s, expected, "Mismatch for {name}");
    }
}

#[test]
fn property_display_escapes_quotes_and_backslashes() {
    let dtb = include_bytes!("dtb/test_escapes.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let root = fdt.root();

    let prop = root.property("quote").unwrap();
    assert_eq!(prop.value(), b"foo\"bar\0");
    assert_eq!(prop.to_string(), concat!(r#"quote = "foo\"bar";"#, "\n"));

    let prop = root.property("backslash").unwrap();
    assert_eq!(prop.value(), b"a\\b\0");
    assert_eq!(prop.to_string(), concat!(r#"backslash = "a\\b";"#, "\n"));

    let prop = root.property("trailing-backslash").unwrap();
    assert_eq!(prop.value(), b"abc\\\0");
    assert_eq!(
        prop.to_string(),
        concat!(r#"trailing-backslash = "abc\\";"#, "\n")
    );

    let prop = root.property("str-list").unwrap();
    assert_eq!(prop.value(), b"\"\0\\\0x\\\"y\0");
    assert_eq!(
        prop.to_string(),
        concat!(r#"str-list = "\"", "\\", "x\\\"y";"#, "\n")
    );
}

#[test]
#[cfg(feature = "write")]
fn round_trip() {
    round_trip_impl(|dtb| Fdt::new(dtb).unwrap());
}

#[test]
#[cfg(feature = "write")]
fn round_trip_unchecked() {
    round_trip_impl(|dtb| Fdt::new_unchecked(dtb));
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe { Fdt::from_raw(dtb.as_ptr()).unwrap() });
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw_with_options() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe {
        Fdt::from_raw_with_options(dtb.as_ptr(), FdtOptions::new().max_size(dtb.len())).unwrap()
    });
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw_unchecked() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe { Fdt::from_raw_unchecked(dtb.as_ptr()) });
}

#[test]
#[cfg(feature = "write")]
fn round_trip_mut() {
    round_trip_impl(|dtb| FdtMut::new(dtb).unwrap().into());
}

#[test]
#[cfg(feature = "write")]
fn round_trip_unchecked_mut() {
    round_trip_impl(|dtb| FdtMut::new_unchecked(dtb).into());
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw_mut() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe { FdtMut::from_raw(dtb.as_mut_ptr()).unwrap().into() });
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw_with_options_mut() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe {
        let len = dtb.len();
        FdtMut::from_raw_with_options(dtb.as_mut_ptr(), FdtOptions::new().max_size(len))
            .unwrap()
            .into()
    });
}

#[test]
#[cfg(feature = "write")]
fn round_trip_raw_unchecked_mut() {
    // SAFETY: dtb is a valid FDT blob
    round_trip_impl(|dtb| unsafe { FdtMut::from_raw_unchecked(dtb.as_mut_ptr()).into() });
}

#[cfg(feature = "write")]
fn round_trip_impl(construct_fdt: impl Fn(&mut [u8]) -> Fdt) {
    for (dtb, _dts, name) in ALL_DT_FILES {
        let mut dtb_vec = dtb.to_vec();
        let fdt = construct_fdt(&mut dtb_vec);
        let ir = DeviceTree::from_fdt(&fdt);
        let new_dtb = ir.to_dtb();
        assert_eq!(dtb, &new_dtb, "Mismatch for {name}");
    }
}

#[test]
fn reserved_memory_alloc_ranges_zero_cells() {
    let dtb = include_bytes!("dtb/test_zero_cells.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let mut reserved_memory = fdt.reserved_memory().unwrap();

    let range = reserved_memory.next().unwrap();

    // address-cells and size-cells are both 0; expecting prop encoded array
    // error

    // not using assert_matches! since alloc_ranges() return value doesn't
    // implement Debug
    assert!(matches!(
        range.alloc_ranges(),
        Err(dtoolkit::error::StandardError::PropertyConversion(
            dtoolkit::error::PropertyError::PropEncodedArraySizeMismatch { size: 0, chunk: 0 },
        ))
    ));
}

#[test]
fn child_of_child_string_lifetime() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let val: &str = {
        let root = fdt.root();
        let child1 = root.child("test-props").unwrap();
        let prop = child1.property("str-prop").unwrap();
        prop.value_as::<&str>().unwrap()
    };
    assert_eq!(val, "hello world");
}

#[test]
fn standard_node_outlives_wrapper() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    let model_str: &str = {
        let root = fdt.root();
        let standard_props = root.child("standard-props").unwrap();
        standard_props.model().unwrap().unwrap()
    };
    assert_eq!(model_str, "Some Model");

    let compatible: Vec<&str> = {
        let root = fdt.root();
        let standard_props = root.child("standard-props").unwrap();
        standard_props.compatible().unwrap().collect()
    };
    assert_eq!(compatible, vec!["abc,def", "some,other"]);

    let dtb_mem = include_bytes!("dtb/test_pretty_print.dtb");
    let fdt_mem = Fdt::new(dtb_mem).unwrap();
    let area = {
        let memory = fdt_mem.memory().next().unwrap();
        memory
            .initial_mapped_area()
            .unwrap()
            .unwrap()
            .next()
            .unwrap()
    };
    assert_eq!(area.size, 0x1000);
}

#[test]
fn property_name_and_value_outlive_node_and_property() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let (name, value): (&str, &[u8]) = {
        let fdt = Fdt::new(dtb).unwrap();
        let node = fdt.find_node("/test-props").unwrap();
        let prop = node.property("str-prop").unwrap();
        (prop.name(), prop.value())
    };
    assert_eq!(name, "str-prop");
    assert_eq!(value, b"hello world\0");
}

fn collect_all_nodes<'a>(node: FdtNode<'a>, out: &mut Vec<FdtNode<'a>>) {
    out.push(node);
    for child in node.children() {
        collect_all_nodes(child, out);
    }
}

#[test]
fn node_offsets_round_trip_and_preserve_parent_address_space() {
    for (dtb, _dts, name) in ALL_DT_FILES {
        let fdt = Fdt::new(dtb).unwrap();
        assert_eq!(fdt.root().offset(), 0, "{name}");

        let mut nodes = Vec::new();
        collect_all_nodes(fdt.root(), &mut nodes);
        let valid_offsets: Vec<usize> = nodes.iter().map(|n| n.offset()).collect();

        for node in &nodes {
            let resolved = fdt.node_at_offset(node.offset()).unwrap();
            assert_eq!(resolved.offset(), node.offset(), "{name}");
            assert_eq!(resolved.name(), node.name(), "{name}");

            let orig_reg = node.reg().map(|r| r.map(Iterator::collect::<Vec<_>>));
            let resolved_reg = resolved.reg().map(|r| r.map(Iterator::collect::<Vec<_>>));
            assert_eq!(resolved_reg, orig_reg, "{name}: {}", node.name());

            let orig_ranges = node.ranges().map(|r| r.map(Iterator::collect::<Vec<_>>));
            let resolved_ranges = resolved
                .ranges()
                .map(|r| r.map(Iterator::collect::<Vec<_>>));
            assert_eq!(resolved_ranges, orig_ranges, "{name}: {}", node.name());
        }

        // Every non-node offset up to dtb.len() + 8 must return None.
        for offset in 0..=dtb.len() + 8 {
            if !valid_offsets.contains(&offset) {
                assert!(
                    fdt.node_at_offset(offset).is_none(),
                    "{name}: unexpected node at offset {offset}"
                );
            }
        }
        assert!(fdt.node_at_offset(usize::MAX).is_none());
    }
}

#[test]
#[cfg(feature = "write")]
fn node_at_offset_deep_nesting_preserves_parent_address_space() {
    // Build a deeply nested chain where an inner parent sets custom
    // #address-cells = <1> and #size-cells = <1>.
    let mut current = DeviceTreeNode::builder("leaf")
        .unwrap()
        .property(DeviceTreeProperty::new("reg", [0x1234_5678u32, 0x100u32]).unwrap())
        .build();

    for depth in (1..=24).rev() {
        let mut builder = DeviceTreeNode::builder("n").unwrap();
        if depth == 24 {
            builder = builder
                .property(DeviceTreeProperty::new("#address-cells", 1u32).unwrap())
                .property(DeviceTreeProperty::new("#size-cells", 1u32).unwrap());
        }
        let mut parent = builder.build();
        parent.add_child(current);
        current = parent;
    }

    let mut tree = DeviceTree::new();
    tree.root.add_child(current);
    let dtb = tree.to_dtb();

    let fdt = Fdt::new(&dtb).unwrap();
    let mut nodes = Vec::new();
    collect_all_nodes(fdt.root(), &mut nodes);
    assert_eq!(nodes.len(), 26);

    let leaf = *nodes.last().unwrap();
    assert_eq!(leaf.name(), "leaf");

    let by_offset = fdt.node_at_offset(leaf.offset()).unwrap();
    assert_eq!(by_offset.name(), "leaf");
    let regs: Vec<_> = by_offset.reg().unwrap().unwrap().collect();
    assert_eq!(regs.len(), 1);
    assert_eq!(regs[0].address::<u32>().unwrap(), 0x1234_5678);
    assert_eq!(regs[0].size::<u32>().unwrap(), 0x100);
}

#[test]
#[cfg(feature = "write")]
fn long_property_and_node_names_accepted_by_default() {
    let long_prop = "snps,dis-u2-freeclk-exists-quirk";
    let long_node = "node-name-exceeding-thirty-one-chars@0";
    let mut tree = DeviceTree::new();
    let child = DeviceTreeNode::builder(long_node)
        .unwrap()
        .property(DeviceTreeProperty::new(long_prop, [0u8; 0]).unwrap())
        .build();
    tree.root.add_child(child);
    let dtb = tree.to_dtb();

    let fdt = Fdt::new(&dtb).unwrap();
    let node = fdt
        .find_node("/node-name-exceeding-thirty-one-chars")
        .unwrap();
    assert_eq!(node.name(), long_node);
    assert!(node.property(long_prop).is_some());
}

#[test]
#[cfg(feature = "write")]
fn strict_name_length_rejects_long_property_and_node_names() {
    let strict = FdtOptions::new().strict_name_length(true);

    let mut prop_tree = DeviceTree::new();
    prop_tree.root.add_property(
        DeviceTreeProperty::new("snps,dis-u2-freeclk-exists-quirk", [0u8; 0]).unwrap(),
    );
    let prop_dtb = prop_tree.to_dtb();
    let err = Fdt::with_options(&prop_dtb, strict.clone()).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidPropertyName);

    let mut node_tree = DeviceTree::new();
    node_tree
        .root
        .add_child(DeviceTreeNode::new("node-name-exceeding-thirty-one-chars@0").unwrap());
    let node_dtb = node_tree.to_dtb();
    let err = Fdt::with_options(&node_dtb, strict).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidNodeName);
}

#[test]
fn with_options_max_size_rejects_oversized_slice() {
    let dtb = include_bytes!("dtb/test.dtb");
    let options = FdtOptions::new().max_size(dtb.len() - 1);
    let err = Fdt::with_options(dtb, options).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::InvalidLength);
}

/// Returns the events of `node` and its descendants, found by a recursive
/// traversal through `properties()` and `children()`, where `node` is at
/// `depth`.
fn collect_events_recursive<'a>(node: FdtNode<'a>, depth: usize, out: &mut Vec<FdtEvent<'a>>) {
    out.push(FdtEvent::BeginNode {
        name: node.name(),
        offset: node.offset(),
        depth,
    });
    out.extend(node.properties().map(FdtEvent::Property));
    for child in node.children() {
        collect_events_recursive(child, depth + 1, out);
    }
    out.push(FdtEvent::EndNode { depth });
}

#[test]
fn events_match_recursive_traversal() {
    for (dtb, _dts, name) in ALL_DT_FILES {
        let fdt = Fdt::new(dtb).unwrap();
        let mut expected = Vec::new();
        collect_events_recursive(fdt.root(), 0, &mut expected);

        let events: Vec<_> = fdt.events().collect();
        assert_eq!(events, expected, "{name}");

        for event in events {
            if let FdtEvent::BeginNode {
                name: node_name,
                offset,
                ..
            } = event
            {
                let node = fdt.node_at_offset(offset).unwrap();
                assert_eq!(node.name(), node_name, "{name}");

                let mut expected = Vec::new();
                collect_events_recursive(node, 0, &mut expected);
                assert_eq!(node.events().collect::<Vec<_>>(), expected, "{name}");
            }
        }
    }
}

#[test]
fn node_events_stop_at_the_end_of_the_node() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let a = fdt.find_node("/a").unwrap();
    let mut events = a.events();

    for (expected_depth, expected_name) in [(0, "a"), (1, "b"), (2, "c")] {
        assert!(matches!(
            events.next(),
            Some(FdtEvent::BeginNode { name, depth, .. })
                if name == expected_name && depth == expected_depth
        ));
    }
    assert!(matches!(events.next(), Some(FdtEvent::Property(_))));
    for depth in [2, 1, 0] {
        assert_eq!(events.next(), Some(FdtEvent::EndNode { depth }));
    }
    // The sibling `/d` belongs to the root, not to `/a`.
    assert_eq!(events.next(), None);
    assert_eq!(events.next(), None);
}

/// Builds a DTB whose structure block has an `FDT_END` token inside a child
/// of the root node.
fn build_dtb_with_end_inside_node() -> Vec<u8> {
    let mut structure = Vec::new();
    push_begin_node(&mut structure, "");
    push_begin_node(&mut structure, "child");
    push_token(&mut structure, FDT_END);
    build_dtb(&structure, &[])
}

#[test]
fn end_inside_node_is_rejected() {
    let dtb = build_dtb_with_end_inside_node();
    let err = Fdt::new(&dtb).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::BadToken(FDT_END));
}

#[test]
#[should_panic(expected = "Fdt should be valid")]
fn events_panic_on_end_inside_node() {
    let dtb = build_dtb_with_end_inside_node();
    let fdt = Fdt::new_unchecked(&dtb);
    for _ in fdt.events() {}
}

/// Builds a DTB whose structure block starts with an `FDT_END_NODE` token.
fn build_dtb_with_end_node_first() -> Vec<u8> {
    let mut structure = Vec::new();
    push_token(&mut structure, FDT_END_NODE);
    push_begin_node(&mut structure, "");
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END);
    build_dtb(&structure, &[])
}

#[test]
fn end_node_first_is_rejected() {
    let dtb = build_dtb_with_end_node_first();
    let err = Fdt::new(&dtb).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::BadToken(FDT_END_NODE));
}

#[test]
#[should_panic(expected = "Fdt should be valid")]
fn events_panic_on_end_node_first() {
    let dtb = build_dtb_with_end_node_first();
    let fdt = Fdt::new_unchecked(&dtb);
    for _ in fdt.events() {}
}

/// Builds a DTB whose structure block has an `FDT_PROP` token before the root
/// node.
fn build_dtb_with_property_before_root() -> Vec<u8> {
    let mut structure = Vec::new();
    push_token(&mut structure, FDT_PROP);
    push_token(&mut structure, 4); // len
    push_token(&mut structure, 0); // nameoff
    structure.extend_from_slice(&1u32.to_be_bytes());
    push_begin_node(&mut structure, "");
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END);
    build_dtb(&structure, b"prop\0")
}

#[test]
fn property_before_root_is_rejected() {
    let dtb = build_dtb_with_property_before_root();
    let err = Fdt::new(&dtb).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::BadToken(FDT_PROP));
}

#[test]
fn trailing_token_after_root_reports_actual_bad_token() {
    let mut structure = Vec::new();
    push_begin_node(&mut structure, "");
    push_token(&mut structure, FDT_END_NODE);
    push_begin_node(&mut structure, "extra");
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END);
    let dtb = build_dtb(&structure, &[]);

    let err = Fdt::new(&dtb).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::BadToken(FDT_BEGIN_NODE));
}

#[test]
#[should_panic(expected = "Fdt should be valid")]
fn events_panic_on_property_before_root() {
    let dtb = build_dtb_with_property_before_root();
    let fdt = Fdt::new_unchecked(&dtb);
    for _ in fdt.events() {}
}

#[test]
fn property_after_child_node_is_rejected() {
    let dtb = build_dtb_with_property_after_child_node();

    assert_eq!(
        Fdt::new(&dtb).unwrap_err().kind,
        FdtErrorKind::BadToken(FDT_PROP)
    );
}

#[test]
fn property_after_child_node_with_invalid_length_returns_bad_token() {
    let mut s = Vec::new();
    push_begin_node(&mut s, "");
    push_begin_node(&mut s, "child");
    for tok in [FDT_END_NODE, FDT_PROP, u32::MAX, 0, FDT_END_NODE, FDT_END] {
        push_token(&mut s, tok);
    }
    let dtb = build_dtb(&s, b"prop\0");

    assert_eq!(
        Fdt::new(&dtb).unwrap_err().kind,
        FdtErrorKind::BadToken(FDT_PROP)
    );
}

#[test]
#[should_panic(expected = "Fdt should be valid")]
fn events_panic_on_property_after_child_node() {
    let dtb = build_dtb_with_property_after_child_node();
    for _ in Fdt::new_unchecked(&dtb).events() {}
}

fn build_dtb_with_property_after_child_node() -> Vec<u8> {
    let mut s = Vec::new();
    push_begin_node(&mut s, "");
    push_begin_node(&mut s, "child");
    push_token(&mut s, FDT_END_NODE);
    push_prop(&mut s, 0, &1u32.to_be_bytes());
    push_token(&mut s, FDT_END_NODE);
    push_token(&mut s, FDT_END);
    build_dtb(&s, b"prop\0")
}

#[test]
fn events_on_traversal_dtb() {
    let dtb = include_bytes!("dtb/test_traversal.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let mut events = fdt.events();

    let mut expect_begin = |expected: &str, expected_depth: usize| match events.next() {
        Some(FdtEvent::BeginNode {
            name,
            offset,
            depth,
        }) => {
            assert_eq!(name, expected);
            assert_eq!(depth, expected_depth);
            offset
        }
        other => panic!("expected the start of {expected:?}, got {other:?}"),
    };
    assert_eq!(expect_begin("", 0), 0);
    let a = expect_begin("a", 1);
    let b = expect_begin("b", 2);
    let c = expect_begin("c", 3);
    assert_eq!(a, fdt.find_node("/a").unwrap().offset());
    assert_eq!(b, fdt.find_node("/a/b").unwrap().offset());
    assert_eq!(c, fdt.find_node("/a/b/c").unwrap().offset());

    let Some(FdtEvent::Property(prop)) = events.next() else {
        panic!("expected a property");
    };
    assert_eq!(prop.name(), "prop");
    assert_eq!(prop.value_as::<u32>().unwrap(), 1234);

    for depth in [3, 2, 1] {
        assert_eq!(events.next(), Some(FdtEvent::EndNode { depth }));
    }
    assert!(matches!(
        events.next(),
        Some(FdtEvent::BeginNode {
            name: "d",
            depth: 1,
            ..
        })
    ));
    assert_eq!(events.next(), Some(FdtEvent::EndNode { depth: 1 }));
    assert_eq!(events.next(), Some(FdtEvent::EndNode { depth: 0 }));
    assert_eq!(events.next(), None);
    assert_eq!(events.next(), None);
}

#[test]
fn descendants_stay_within_the_starting_subtree() {
    fn names(node: FdtNode<'_>) -> Vec<&str> {
        node.descendants()
            .map(|child| child.unwrap().name())
            .collect()
    }

    let fdt = Fdt::new(include_bytes!("dtb/test_traversal.dtb")).unwrap();
    assert_eq!(names(fdt.root()), ["a", "b", "c", "d"]);
    assert_eq!(names(fdt.find_node("/a").unwrap()), ["b", "c"]);
    assert_eq!(names(fdt.find_node("/a/b/c").unwrap()), Vec::<&str>::new());
}

#[test]
fn descendants_decode_registers_in_the_parents_address_space() {
    const ADDRESS_CELLS: &[u8] = b"#address-cells\0";
    const SIZE_CELLS: &[u8] = b"#size-cells\0";
    let size_offset = u32::try_from(ADDRESS_CELLS.len()).unwrap();
    let reg_offset = size_offset + u32::try_from(SIZE_CELLS.len()).unwrap();
    let strings = [ADDRESS_CELLS, SIZE_CELLS, b"reg\0"].concat();

    let mut structure = Vec::new();
    push_begin_node(&mut structure, "");
    push_prop(&mut structure, 0, &1u32.to_be_bytes());
    push_prop(&mut structure, size_offset, &1u32.to_be_bytes());
    push_begin_node(&mut structure, "bus");
    push_prop(&mut structure, 0, &2u32.to_be_bytes());
    push_prop(&mut structure, size_offset, &0u32.to_be_bytes());
    push_begin_node(&mut structure, "device@100000020");
    push_prop(
        &mut structure,
        reg_offset,
        &[1u32.to_be_bytes(), 0x20u32.to_be_bytes()].concat(),
    );
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END_NODE);
    push_begin_node(&mut structure, "device@30");
    push_prop(
        &mut structure,
        reg_offset,
        &[0x30u32.to_be_bytes(), 0x40u32.to_be_bytes()].concat(),
    );
    push_token(&mut structure, FDT_END_NODE);
    push_begin_node(&mut structure, "default-bus");
    push_begin_node(&mut structure, "device@200000050");
    push_prop(
        &mut structure,
        reg_offset,
        &[
            2u32.to_be_bytes(),
            0x50u32.to_be_bytes(),
            0x60u32.to_be_bytes(),
        ]
        .concat(),
    );
    for token in [FDT_END_NODE, FDT_END_NODE, FDT_END_NODE, FDT_END] {
        push_token(&mut structure, token);
    }

    let dtb = build_dtb(&structure, &strings);
    let fdt = Fdt::new(&dtb).unwrap();
    let registers: Vec<_> = fdt
        .root()
        .descendants()
        .map(Result::unwrap)
        .filter_map(|node| {
            let mut ranges = node.reg().unwrap()?;
            let range = ranges.next().unwrap();
            assert!(ranges.next().is_none());
            Some((
                node.name(),
                range.address::<u64>().unwrap(),
                range.size::<u32>().unwrap(),
            ))
        })
        .collect();
    assert_eq!(
        registers,
        [
            ("device@100000020", 0x1_0000_0020, 0),
            ("device@30", 0x30, 0x40),
            ("device@200000050", 0x2_0000_0050, 0x60),
        ]
    );
}

#[test]
fn descendants_report_the_depth_limit_once() {
    let dtb = build_chain_dtb(65);
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(66)).unwrap();
    let mut descendants = fdt.root().descendants();

    for _ in 0..63 {
        assert!(descendants.next().unwrap().is_ok());
    }
    let error = descendants.next().unwrap().unwrap_err();
    assert_eq!(error.kind, FdtErrorKind::MaxDepthExceeded);
    assert!(descendants.next().is_none());
    assert!(descendants.next().is_none());

    // The limit counts from the starting node, even when it is below the root.
    let subtree = fdt.find_node("/a/a").unwrap();
    let count = subtree
        .descendants()
        .try_fold(0, |count, node| node.map(|_| count + 1))
        .unwrap();
    assert_eq!(count, 63);
}

/// Number of nodes in the generated DTBs used by the large `events_*` tests.
///
/// Visiting a 100,000-deep chain through `children()` takes minutes, while
/// `events()` takes milliseconds.
///
/// Miri is much slower, and what it looks for (undefined behaviour) does not
/// depend on the number of nodes: every node goes through the same code. It
/// uses a few hundred nodes, which is still far deeper and wider than real
/// device trees.
const LARGE_TREE_NODES: usize = if cfg!(miri) { 256 } else { 100_000 };

/// Walks `fdt.events()`, checks the depth that each event carries against a
/// count of the nodes that have started and not yet ended, and returns the
/// number of nodes and the maximum of that count (1 for the root alone).
fn count_nodes_and_depth(fdt: Fdt<'_>) -> (usize, usize) {
    let mut nodes = 0;
    let mut depth = 0;
    let mut max_depth = 0;
    let mut last_offset = None;
    for event in fdt.events() {
        match event {
            FdtEvent::BeginNode {
                name,
                offset,
                depth: event_depth,
            } => {
                assert!(last_offset < Some(offset));
                last_offset = Some(offset);
                assert_eq!(name, if nodes == 0 { "" } else { "a" });
                assert_eq!(event_depth, depth);
                nodes += 1;
                depth += 1;
                max_depth = max_depth.max(depth);
            }
            FdtEvent::Property(_) => panic!("unexpected property"),
            FdtEvent::EndNode { depth: event_depth } => {
                depth -= 1;
                assert_eq!(event_depth, depth);
            }
        }
    }
    assert_eq!(depth, 0);
    (nodes, max_depth)
}

#[test]
fn events_deep_chain() {
    let dtb = build_chain_dtb(LARGE_TREE_NODES);
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(usize::MAX)).unwrap();
    assert_eq!(
        count_nodes_and_depth(fdt),
        (LARGE_TREE_NODES + 1, LARGE_TREE_NODES + 1)
    );
}

#[test]
fn events_flat_tree() {
    let dtb = build_flat_dtb(LARGE_TREE_NODES);
    let fdt = Fdt::new(&dtb).unwrap();
    assert_eq!(count_nodes_and_depth(fdt), (LARGE_TREE_NODES + 1, 2));
    assert_eq!(fdt.root().children().count(), LARGE_TREE_NODES);
}

#[test]
fn events_match_recursive_traversal_on_generated_trees() {
    // The recursive traversal takes time quadratic in the depth of the chain,
    // so Miri uses smaller trees.
    let nodes = if cfg!(miri) { 32 } else { 100 };
    for dtb in [build_chain_dtb(nodes), build_flat_dtb(nodes)] {
        let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(usize::MAX)).unwrap();
        let mut expected = Vec::new();
        collect_events_recursive(fdt.root(), 0, &mut expected);
        assert_eq!(fdt.events().collect::<Vec<_>>(), expected);
    }
}

#[test]
fn default_max_depth_rejects_overly_deep_tree() {
    // root + 63 children = 64 nested nodes (allowed by default max_depth = 64)
    assert!(Fdt::new(&build_chain_dtb(63)).is_ok());

    let err = Fdt::new(&build_chain_dtb(64)).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::MaxDepthExceeded);
}

#[test]
fn custom_max_depth_option() {
    let err = Fdt::with_options(&build_chain_dtb(0), FdtOptions::new().max_depth(0)).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::MaxDepthExceeded);

    assert!(Fdt::with_options(&build_chain_dtb(0), FdtOptions::new().max_depth(1)).is_ok());
    let err = Fdt::with_options(&build_chain_dtb(1), FdtOptions::new().max_depth(1)).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::MaxDepthExceeded);

    assert!(Fdt::with_options(&build_chain_dtb(1), FdtOptions::new().max_depth(2)).is_ok());
    let err = Fdt::with_options(&build_chain_dtb(2), FdtOptions::new().max_depth(2)).unwrap_err();
    assert_eq!(err.kind, FdtErrorKind::MaxDepthExceeded);
}

#[test]
fn events_skip_nops() {
    let mut structure = Vec::new();
    push_begin_node(&mut structure, "");
    push_token(&mut structure, FDT_NOP);
    push_token(&mut structure, FDT_PROP);
    push_token(&mut structure, 4); // len
    push_token(&mut structure, 0); // nameoff
    structure.extend_from_slice(&42u32.to_be_bytes());
    push_token(&mut structure, FDT_NOP);
    push_begin_node(&mut structure, "child");
    push_token(&mut structure, FDT_NOP);
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_NOP);
    push_token(&mut structure, FDT_END_NODE);
    push_token(&mut structure, FDT_END);
    let dtb = build_dtb(&structure, b"prop\0");
    let fdt = Fdt::new(&dtb).unwrap();

    let events: Vec<_> = fdt.events().collect();
    let [
        FdtEvent::BeginNode {
            name: "",
            offset: 0,
            depth: 0,
        },
        FdtEvent::Property(prop),
        FdtEvent::BeginNode {
            name: "child",
            offset: 32,
            depth: 1,
        },
        FdtEvent::EndNode { depth: 1 },
        FdtEvent::EndNode { depth: 0 },
    ] = events[..]
    else {
        panic!("unexpected events: {events:?}");
    };
    assert_eq!(prop.name(), "prop");
    assert_eq!(prop.value_as::<u32>().unwrap(), 42);
}

#[test]
fn struct_block_shorter_than_contents_is_rejected() {
    // A root node with one child, `a`. The structure block is 28 bytes and
    // the header fields below declare exactly that.
    assert!(Fdt::new(&build_chain_dtb(1)).is_ok());

    // `size_dt_struct` covers only part of the structure block that the walk
    // to FDT_END covers. In the last case the strings block begins inside the
    // structure block, which the header checks allow because
    // `off_dt_struct + size_dt_struct <= off_dt_strings` still holds.
    for (size_dt_struct, off_dt_strings) in [(8, 84), (4, 84), (8, 64)] {
        let mut dtb = build_chain_dtb(1);
        dtb[12..16].copy_from_slice(&u32::to_be_bytes(off_dt_strings));
        dtb[36..40].copy_from_slice(&u32::to_be_bytes(size_dt_struct));
        let err = Fdt::new(&dtb).unwrap_err();
        assert_eq!(
            err.kind,
            FdtErrorKind::InvalidHeader("struct block does not contain FDT_END")
        );
    }
}

#[test]
fn struct_block_may_extend_past_fdt_end() {
    // Both NOPs and padding after FDT_END are accepted as long as they lie
    // within `size_dt_struct`, which `build_dtb` sets to the structure's
    // length.
    for trailer in [[FDT_NOP, FDT_NOP], [0, 0]] {
        let mut structure = Vec::new();
        push_begin_node(&mut structure, "");
        push_token(&mut structure, FDT_END_NODE);
        push_token(&mut structure, FDT_END);
        for token in trailer {
            push_token(&mut structure, token);
        }
        let dtb = build_dtb(&structure, &[]);
        assert!(Fdt::new(&dtb).is_ok());
    }
}

fn assert_fused<I: core::iter::FusedIterator>(mut iter: I, expected_len: usize) {
    assert_eq!(iter.by_ref().count(), expected_len);
    assert!(iter.next().is_none());
    assert!(iter.next().is_none());
}

#[test]
fn prop_iter_is_fused() {
    let dtb = include_bytes!("dtb/test_mut_iter.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    assert_fused(fdt.root().properties(), 3);
    assert_fused(fdt.find_node("/child1").unwrap().properties(), 0);
}

#[test]
fn child_iter_is_fused() {
    let dtb = include_bytes!("dtb/test_mut_iter.dtb");
    let fdt = Fdt::new(dtb).unwrap();

    assert_fused(fdt.root().children(), 2);
    assert_fused(fdt.find_node("/child2").unwrap().children(), 0);
}
