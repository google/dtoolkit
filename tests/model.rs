// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

#![cfg(feature = "write")]

use dtoolkit::fdt::Fdt;
use dtoolkit::model::{DeviceTree, DeviceTreeNode, DeviceTreeNodeBuilder, DeviceTreeProperty};
use dtoolkit::standard::{AddressSpaceProperties, NodeStandard};
use dtoolkit::{Node, Property};

#[test]
fn boot_cpuid_phys_round_trip() {
    let mut tree = DeviceTree::new();
    assert_eq!(tree.boot_cpuid_phys(), 0);
    assert_eq!(Fdt::new(&tree.to_dtb()).unwrap().boot_cpuid_phys(), 0);

    for cpuid in [0x1234_5678, u32::MAX, 0] {
        tree.set_boot_cpuid_phys(cpuid);
        assert_eq!(tree.boot_cpuid_phys(), cpuid);
        let dtb = tree.to_dtb();
        let fdt = Fdt::new(&dtb).unwrap();
        assert_eq!(fdt.boot_cpuid_phys(), cpuid);
        let restored = DeviceTree::from_fdt(&fdt);
        assert_eq!(restored, tree);
        assert_eq!(
            Fdt::new(&restored.to_dtb()).unwrap().boot_cpuid_phys(),
            cpuid
        );
    }
}

#[test]
fn tree_creation() {
    let mut tree = DeviceTree::new();
    tree.root
        .add_property(DeviceTreeProperty::new("compatible", "test").unwrap());
    tree.root
        .add_property(DeviceTreeProperty::new("prop-u32", 1u32.to_be_bytes()).unwrap());
    tree.root.add_child(
        DeviceTreeNode::builder("child-a")
            .unwrap()
            .property(DeviceTreeProperty::new("child-prop", "a").unwrap())
            .build(),
    );
    tree.root.add_child(
        DeviceTreeNode::builder("child-b")
            .unwrap()
            .property(DeviceTreeProperty::new("child-prop", "b").unwrap())
            .build(),
    );

    let root = &tree.root;
    assert_eq!(root.name(), "");
    assert_eq!(root.properties().count(), 2);
    assert_eq!(root.children().count(), 2);

    let child_a = root.children().find(|c| c.name() == "child-a").unwrap();
    assert_eq!(
        child_a.property("child-prop").unwrap().value_as::<&str>(),
        Ok("a")
    );

    let child_b = root.children().find(|c| c.name() == "child-b").unwrap();
    assert_eq!(
        child_b.property("child-prop").unwrap().value_as::<&str>(),
        Ok("b")
    );
}

#[test]
fn tree_modification() {
    let mut tree = DeviceTree::new();

    // Add a child
    let child = DeviceTreeNode::new("child").unwrap();
    tree.root.add_child(child);
    assert_eq!(tree.root.children().count(), 1);

    // Add a property to the child
    let child = tree.root.child_mut("child").unwrap();
    child.add_property(DeviceTreeProperty::new("prop", "value").unwrap());
    assert_eq!(child.properties().count(), 1);

    // Find and modify the property
    let prop = tree
        .root
        .child_mut("child")
        .unwrap()
        .property_mut("prop")
        .unwrap();
    prop.set_value("new-value");

    // Verify the modification
    let child = tree.root.children().find(|c| c.name() == "child").unwrap();
    assert_eq!(
        child.property("prop").unwrap().value_as::<&str>(),
        Ok("new-value")
    );

    // Remove the property
    let child = tree.root.child_mut("child").unwrap();
    let removed_prop = child.remove_property("prop");
    assert!(removed_prop.is_some());
    assert_eq!(child.properties().count(), 0);

    // Remove the child
    let removed_child = tree.root.remove_child("child");
    assert!(removed_child.is_some());
    assert_eq!(tree.root.children().count(), 0);
}

#[test]
fn find_node_mut() {
    let mut tree = DeviceTree::new();
    tree.root.add_child(
        DeviceTreeNode::builder("child-a")
            .unwrap()
            .child(DeviceTreeNode::builder("child-a-a").unwrap().build())
            .build(),
    );
    tree.root
        .add_child(DeviceTreeNode::builder("child-b").unwrap().build());

    // Find a nested child and modify it
    let child_a_a = tree.find_node_mut("/child-a/child-a-a").unwrap();
    child_a_a.add_property(DeviceTreeProperty::new("prop", "value").unwrap());

    // Verify the modification
    let child_a = tree
        .root
        .children()
        .find(|c| c.name() == "child-a")
        .unwrap();
    let child_a_a = child_a
        .children()
        .find(|c| c.name() == "child-a-a")
        .unwrap();
    assert_eq!(
        child_a_a.property("prop").unwrap().value_as::<&str>(),
        Ok("value")
    );

    // Find a non-existent node
    assert!(tree.find_node_mut("/child-a/child-c").is_none());
}

#[test]
fn find_node_mut_without_unit_address() {
    let mut tree = DeviceTree::new();
    tree.root.add_child(
        DeviceTreeNode::builder("soc")
            .unwrap()
            .child(DeviceTreeNode::builder("serial@1000").unwrap().build())
            .build(),
    );

    // `find_node_mut` should match nodes the same way as `find_node`: a path
    // component without a unit address matches a node with any unit address.
    assert_eq!(tree.find_node("/soc/serial").unwrap().name(), "serial@1000");
    assert_eq!(
        tree.find_node_mut("/soc/serial@1000").unwrap().name(),
        "serial@1000"
    );
    assert_eq!(
        tree.find_node_mut("/soc/serial").unwrap().name(),
        "serial@1000"
    );
    assert!(tree.find_node_mut("/soc/serial@2000").is_none());
    assert!(tree.find_node_mut("/soc/seria").is_none());
}

#[test]
fn find_node() {
    let mut tree = DeviceTree::new();
    tree.root.add_child(
        DeviceTreeNode::builder("foo")
            .unwrap()
            .child(DeviceTreeNode::builder("bar").unwrap().build())
            .build(),
    );

    // Normal paths
    assert_eq!(tree.find_node("/").unwrap().name(), "");
    assert_eq!(tree.find_node("/foo").unwrap().name(), "foo");
    assert_eq!(tree.find_node("/foo/bar").unwrap().name(), "bar");

    // Weird but valid paths (due to removing empty segments)
    assert_eq!(tree.find_node("//").unwrap().name(), "");
    assert_eq!(tree.find_node("/foo/").unwrap().name(), "foo");
    assert_eq!(tree.find_node("/foo//bar").unwrap().name(), "bar");

    // Invalid paths
    assert!(tree.find_node("").is_none());
    assert!(tree.find_node("foo/").is_none());
    assert!(tree.find_node("foo//bar").is_none());
    assert!(tree.find_node("foo").is_none());
}

#[test]
fn device_tree_format() {
    let mut tree = DeviceTree::new();
    tree.root.add_child(
        DeviceTreeNode::builder("child-a")
            .unwrap()
            .child(DeviceTreeNode::builder("child-a-a").unwrap().build())
            .build(),
    );
    tree.root
        .add_child(DeviceTreeNode::builder("child-b").unwrap().build());

    let fds = tree.to_string();

    assert_eq!(
        fds,
        r"/dts-v1/;

/ {
    child-a {
        child-a-a {
        };
    };

    child-b {
    };
};
"
    );
}

#[test]
fn device_tree_format_escapes_quotes_and_backslashes() {
    let mut tree = DeviceTree::new();
    tree.root
        .add_property(DeviceTreeProperty::new("quote", b"foo\"bar\0").unwrap());
    tree.root
        .add_property(DeviceTreeProperty::new("backslash", b"a\\b\0").unwrap());
    tree.root
        .add_property(DeviceTreeProperty::new("trailing-backslash", b"abc\\\0").unwrap());
    tree.root
        .add_property(DeviceTreeProperty::new("str-list", b"\"\0\\\0x\\\"y\0").unwrap());

    let fds = tree.to_string();

    assert_eq!(
        fds,
        r#"/dts-v1/;

/ {
    quote = "foo\"bar";
    backslash = "a\\b";
    trailing-backslash = "abc\\";
    str-list = "\"", "\\", "x\\\"y";
};
"#
    );
}

#[test]
fn parent_address_space() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);

    let standard_props_node = tree.find_node("/standard-props").unwrap();
    assert_eq!(
        standard_props_node.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 2,
            size_cells: 2,
        }
    );
}

#[test]
fn reg() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);

    let standard_props_node = tree.find_node("/standard-props").unwrap();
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
}

#[test]
fn ranges() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);

    let standard_props_node = tree.find_node("/standard-props").unwrap();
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
}

#[test]
fn dma_ranges() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);

    let standard_props_node = tree.find_node("/standard-props").unwrap();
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
fn node_builder_root_and_children() {
    let children = ["a", "b"].map(|n| DeviceTreeNode::builder(n).unwrap().build());
    let root = DeviceTreeNodeBuilder::root()
        .property(DeviceTreeProperty::new("flag", ()).unwrap())
        .property(DeviceTreeProperty::new("reg", [0x1000u64, 0x200]).unwrap())
        .children(children)
        .build();

    assert_eq!(root.name(), "");
    assert_eq!(root.property("flag").unwrap().value(), b"");
    assert_eq!(root.property("reg").unwrap().value().len(), 16);
    assert_eq!(root.children().count(), 2);
}

#[test]
fn display_formats_tree_deeper_than_default_max_depth() {
    const DEPTH: usize = 70;
    let mut leaf = DeviceTreeNode::new("n").unwrap();
    for _ in 1..DEPTH {
        let mut parent = DeviceTreeNode::new("n").unwrap();
        parent.add_child(leaf);
        leaf = parent;
    }
    let mut tree = DeviceTree::new();
    tree.root.add_child(leaf);
    let dts = format!("{tree}");
    assert!(dts.starts_with("/dts-v1/;\n"));
}

#[test]
fn empty_node_name_rejected() {
    assert_eq!(
        DeviceTreeNode::new(""),
        Err(dtoolkit::error::ModelError::InvalidNodeName(String::new()))
    );
}

#[test]
fn model_mut_lookup_matches_without_unit_address() {
    let mut tree =
        DeviceTree::from_fdt(&Fdt::new(include_bytes!("dtb/test_children.dtb")).unwrap());
    assert_eq!(tree.find_node_mut("/child2").unwrap().name(), "child2@42");
    assert_eq!(tree.root.child_mut("child2").unwrap().name(), "child2@42");
    assert!(tree.root.child_mut("child2@99").is_none());
    assert_eq!(
        tree.root.remove_child("child2").unwrap().name(),
        "child2@42"
    );
    assert!(tree.find_node("/child2").is_none());
}
