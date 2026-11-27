// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::BufferError;
use dtoolkit::fdt::Fdt;
use dtoolkit::index::FdtIndex;
use dtoolkit::standard::{AddressSpaceProperties, TreeStandard};
use dtoolkit::writer::FdtWriter;
use dtoolkit::{Node, Property, Tree};

#[test]
fn find_node_matches_fdt_across_fixtures() {
    let cases: &[(&[u8], &[&str])] = &[
        (
            include_bytes!("dtb/test_traversal.dtb"),
            &[
                "/", "//", "/a", "/a/", "/a//b/c", "/d", "/missing", "/a/c", "", "a",
            ],
        ),
        (
            include_bytes!("dtb/test_children.dtb"),
            &["/", "/child1", "/child2", "/child2@42", "/child2@99"],
        ),
        (
            include_bytes!("dtb/test_props.dtb"),
            &["/", "/test-props", "/standard-props"],
        ),
        (
            include_bytes!("dtb/test_standard.dtb"),
            &[
                "/",
                "/cpus",
                "/cpus/cpu",
                "/cpus/cpu@0",
                "/cpus/cpu@1",
                "/chosen",
            ],
        ),
    ];

    for &(dtb, paths) in cases {
        let fdt = Fdt::new(dtb).unwrap();
        let req = FdtIndex::required_scratch(fdt);
        let mut scratch = vec![0xaau8; req];
        let index = FdtIndex::new(fdt, &mut scratch).unwrap();

        for &path in paths {
            let expected = fdt.find_node(path);
            let actual = index.find_node(path);
            assert_eq!(
                actual.map(|n| (n.offset(), n.name(), n.parent_address_space())),
                expected.map(|n| (n.offset(), n.name(), n.parent_address_space())),
                "mismatch for path {path}"
            );
        }
    }
}

#[test]
fn find_node_by_phandle_precedence_and_reserved() {
    let mut buf = [0u8; 1024];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();

    w.begin_node("both").unwrap();
    w.property("linux,phandle", 10u32).unwrap();
    w.property("phandle", 20u32).unwrap();
    w.end_node().unwrap();

    w.begin_node("legacy").unwrap();
    w.property("linux,phandle", 30u32).unwrap();
    w.end_node().unwrap();

    w.begin_node("reserved").unwrap();
    w.property("phandle", 0u32).unwrap();
    w.end_node().unwrap();

    w.begin_node("max-reserved").unwrap();
    w.property("phandle", u32::MAX).unwrap();
    w.end_node().unwrap();

    // invalid standard phandle takes precedence over valid legacy linux,phandle
    w.begin_node("invalid-std").unwrap();
    w.property("phandle", 0u32).unwrap();
    w.property("linux,phandle", 50u32).unwrap();
    w.end_node().unwrap();

    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = [0x55u8; 512];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();

    assert_eq!(index.phandle_count(), 2);
    assert_eq!(index.find_node_by_phandle(20).unwrap().name(), "both");
    assert!(index.find_node_by_phandle(10).is_none());
    assert_eq!(index.find_node_by_phandle(30).unwrap().name(), "legacy");
    assert!(index.find_node_by_phandle(50).is_none());
    assert!(index.find_node_by_phandle(0).is_none());
    assert!(index.find_node_by_phandle(u32::MAX).is_none());
    assert!(index.find_node_by_phandle(999).is_none());
}

#[test]
fn indexed_nodes_preserve_parent_address_space() {
    let mut buf = [0u8; 1024];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();
    w.property("#address-cells", 1u32).unwrap();
    w.property("#size-cells", 1u32).unwrap();

    w.begin_node("parent").unwrap();
    w.property("#address-cells", 2u32).unwrap();
    w.property("#size-cells", 2u32).unwrap();
    w.property("phandle", 40u32).unwrap();
    w.begin_node("child@0").unwrap();
    w.property("phandle", 41u32).unwrap();
    w.end_node().unwrap();
    w.begin_node("child@1").unwrap();
    w.property("phandle", 42u32).unwrap();
    w.end_node().unwrap();
    w.end_node().unwrap();

    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = [0x55u8; 512];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();

    for (ph, expected_name) in [(41, "child@0"), (42, "child@1")] {
        let node = index.find_node_by_phandle(ph).unwrap();
        assert_eq!(node.name(), expected_name);
        assert_eq!(
            node.parent_address_space(),
            AddressSpaceProperties {
                address_cells: 2,
                size_cells: 2,
            }
        );
    }
    assert_eq!(index.find_node("/parent/child").unwrap().name(), "child@0");
    assert_eq!(
        index.find_node("/parent/child@1").unwrap().name(),
        "child@1"
    );
}

#[test]
fn works_with_all_scratch_alignments_and_rejects_too_small() {
    let fdt = Fdt::new(include_bytes!("dtb/test_props.dtb")).unwrap();
    let req = FdtIndex::required_scratch(fdt);

    let mut backing = vec![0xffu8; req + 8];
    for misalign in 0..8 {
        let slice = &mut backing[misalign..misalign + req];
        let index = FdtIndex::new(fdt, slice).unwrap();
        assert_eq!(
            index.find_node_by_phandle(0x1234).unwrap().name(),
            "standard-props@1"
        );
        assert_eq!(index.find_node("/test-props").unwrap().name(), "test-props");
    }

    let mut tiny = [0u8; 8];
    assert_eq!(
        FdtIndex::new(fdt, &mut tiny).unwrap_err(),
        BufferError::OutOfSpace {
            requested: req,
            capacity: tiny.len(),
        }
    );
}

#[test]
fn empty_root_tree_and_tree_standard_trait() {
    let fdt_empty = Fdt::new(include_bytes!("dtb/test.dtb")).unwrap();
    let mut scratch = [0u8; 64];
    let index = FdtIndex::new(fdt_empty, &mut scratch).unwrap();
    assert_eq!(index.node_count(), 1);
    assert_eq!(index.phandle_count(), 0);
    assert_eq!(index.root().name(), "");
    assert_eq!(index.find_node("/").unwrap().name(), "");
    assert!(index.find_node("/missing").is_none());
    assert!(index.find_node_by_phandle(1).is_none());

    let fdt_std = Fdt::new(include_bytes!("dtb/test_standard.dtb")).unwrap();
    let mut std_scratch = [0u8; 1024];
    let std_index = FdtIndex::new(fdt_std, &mut std_scratch).unwrap();
    assert_eq!(std_index.cpus().unwrap().cpus().count(), 2);
    assert_eq!(
        std_index.chosen().unwrap().bootargs().unwrap(),
        Some("console=ttyS0 root=/dev/ram0")
    );
}

#[test]
fn returned_node_outlives_index_and_scratch_can_be_reused() {
    let dtb = include_bytes!("dtb/test_props.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let mut scratch = [0u8; 256];
    let node = {
        let index = FdtIndex::new(fdt, &mut scratch).unwrap();
        index.find_node_by_phandle(0x1234).unwrap()
    };
    scratch.fill(0);
    assert_eq!(node.name(), "standard-props@1");
    assert_eq!(
        node.property("model").unwrap().value_as::<&str>(),
        Ok("Some Model")
    );
}

#[test]
fn large_cell_counts_preserved_losslessly() {
    let mut buf = [0u8; 512];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();
    w.property("#address-cells", 0x0001_0005u32).unwrap();
    w.property("#size-cells", 0x0002_0007u32).unwrap();
    w.begin_node("child").unwrap();
    w.property("phandle", 7u32).unwrap();
    w.end_node().unwrap();
    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = [0u8; 256];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();
    let child = index.find_node_by_phandle(7).unwrap();
    assert_eq!(
        child.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 0x0001_0005,
            size_cells: 0x0002_0007,
        }
    );
}

#[test]
fn nested_siblings_inherit_own_parent_address_space() {
    let mut buf = [0u8; 1024];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();
    w.property("#address-cells", 3u32).unwrap();
    w.property("#size-cells", 2u32).unwrap();

    w.begin_node("first").unwrap();
    w.property("#address-cells", 1u32).unwrap();
    w.property("#size-cells", 0u32).unwrap();
    w.begin_node("grandchild").unwrap();
    w.property("phandle", 3u32).unwrap();
    w.end_node().unwrap();
    w.end_node().unwrap();

    // second sibling must inherit root's (3, 2), not first's (1, 0)
    w.begin_node("second").unwrap();
    w.property("phandle", 4u32).unwrap();
    w.end_node().unwrap();
    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = [0u8; 1024];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();

    assert_eq!(
        index
            .find_node_by_phandle(3)
            .unwrap()
            .parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
    assert_eq!(
        index
            .find_node_by_phandle(4)
            .unwrap()
            .parent_address_space(),
        AddressSpaceProperties {
            address_cells: 3,
            size_cells: 2,
        }
    );
}

#[test]
fn root_and_duplicate_phandles_keep_first_occurrence() {
    let mut buf = [0u8; 512];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();
    w.property("phandle", 1u32).unwrap();
    w.begin_node("first").unwrap();
    w.property("phandle", 2u32).unwrap();
    w.end_node().unwrap();
    w.begin_node("dup").unwrap();
    w.property("phandle", 2u32).unwrap();
    w.end_node().unwrap();
    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = [0u8; 512];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();

    assert_eq!(index.phandle_count(), 2);
    assert_eq!(index.find_node_by_phandle(1).unwrap().name(), "");
    assert_eq!(index.find_node_by_phandle(2).unwrap().name(), "first");
}

#[test]
fn many_same_prefix_siblings_and_strided_phandles() {
    const COUNT: usize = if cfg!(miri) { 64 } else { 2000 };
    const BYTES_PER_NODE: usize = 64;
    const HEADER_OVERHEAD: usize = 256;

    let mut buf = vec![0u8; HEADER_OVERHEAD + COUNT * BYTES_PER_NODE];
    let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
    w.begin_node("").unwrap();
    for i in 0..COUNT {
        let name = format!("cpu@{i:x}");
        w.begin_node(&name).unwrap();
        let ph = u32::try_from(i + 1).unwrap() << 16;
        w.property("phandle", ph).unwrap();
        w.end_node().unwrap();
    }
    w.end_node().unwrap();

    let fdt_mut = w.finish().unwrap();
    let fdt = fdt_mut.as_read_only();
    let mut scratch = vec![0u8; FdtIndex::required_scratch(fdt)];
    let index = FdtIndex::new(fdt, &mut scratch).unwrap();

    assert_eq!(index.node_count(), COUNT + 1);
    assert_eq!(index.phandle_count(), COUNT);
    assert_eq!(index.find_node("/cpu").unwrap().name(), "cpu@0");
    assert_eq!(
        index
            .find_node(&format!("/cpu@{:x}", COUNT - 1))
            .unwrap()
            .name(),
        format!("cpu@{:x}", COUNT - 1)
    );
    assert_eq!(
        index
            .find_node_by_phandle(u32::try_from(COUNT).unwrap() << 16)
            .unwrap()
            .name(),
        format!("cpu@{:x}", COUNT - 1)
    );
}
