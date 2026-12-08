// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::PropertyError;
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::fdt_mut::FdtMut;
#[cfg(feature = "write")]
use dtoolkit::model::DeviceTree;
use dtoolkit::standard::{AddressSpaceProperties, NodeStandard, TreeStandard};
use dtoolkit::{Node, Tree};

#[test]
fn cpus_fdt() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    cpus(fdt);
}

#[cfg(feature = "write")]
#[test]
fn cpus_model() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    cpus(&tree);
}

fn cpus<'a, T: Tree<'a>>(tree: T) {
    let all_cpus = tree.cpus().expect("/cpus should exist");
    assert_eq!(all_cpus.name(), "cpus");

    let cpu_list: Vec<_> = all_cpus.cpus().collect();
    assert_eq!(cpu_list.len(), 2);

    let first_cpu = &cpu_list[0];
    assert_eq!(first_cpu.name(), "cpu@0");
    assert_eq!(first_cpu.name_without_address(), "cpu");
    let enable_method: Vec<_> = first_cpu
        .enable_method()
        .expect("enable-method should exist")
        .collect();
    assert_eq!(enable_method, vec!["spin-table"]);
    assert_eq!(
        first_cpu
            .cpu_release_addr()
            .expect("cpu-release-addr should be valid"),
        Some(0x1234_5678_9abc_def0)
    );

    let ids: Vec<_> = first_cpu.ids().expect("ids should be valid").collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].to_int::<u32>().expect("id should fit in u32"), 0);

    let second_cpu = &cpu_list[1];
    assert_eq!(second_cpu.name(), "cpu@1");
    assert!(second_cpu.enable_method().is_none());
    assert_eq!(
        second_cpu
            .cpu_release_addr()
            .expect("cpu-release-addr should be valid"),
        None
    );
    assert!(matches!(
        second_cpu.ids(),
        Err(dtoolkit::error::StandardError::CpuMissingReg)
    ));
}

#[test]
fn cpus_missing_fdt() {
    let dtb_no_cpus = include_bytes!("dtb/test.dtb");
    let fdt_no_cpus = Fdt::new(dtb_no_cpus).unwrap();
    cpus_missing(fdt_no_cpus);
}

#[cfg(feature = "write")]
#[test]
fn cpus_missing_model() {
    let dtb_no_cpus = include_bytes!("dtb/test.dtb");
    let fdt_no_cpus = Fdt::new(dtb_no_cpus).unwrap();
    let tree_no_cpus = DeviceTree::from_fdt(&fdt_no_cpus);
    cpus_missing(&tree_no_cpus);
}

fn cpus_missing<'a, T: Tree<'a>>(tree: T) {
    assert!(matches!(
        tree.cpus(),
        Err(dtoolkit::error::StandardError::CpusMissing)
    ));
}

#[test]
fn chosen_fdt() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    chosen(fdt);
}

#[cfg(feature = "write")]
#[test]
fn chosen_model() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    chosen(&tree);
}

fn chosen<'a, T: Tree<'a>>(tree: T) {
    let chosen = tree.chosen().expect("/chosen should exist");
    assert_eq!(chosen.name(), "chosen");
    assert_eq!(
        chosen.bootargs().expect("bootargs should be valid"),
        Some("console=ttyS0 root=/dev/ram0")
    );
    assert_eq!(
        chosen.stdout_path().expect("stdout-path should be valid"),
        Some("/soc/serial@1000")
    );
    assert_eq!(
        chosen.stdin_path().expect("stdin-path should be valid"),
        Some("/soc/serial@1000")
    );
}

#[test]
fn chosen_missing_fdt() {
    let dtb_no_chosen = include_bytes!("dtb/test.dtb");
    let fdt_no_chosen = Fdt::new(dtb_no_chosen).unwrap();
    chosen_missing(fdt_no_chosen);
}

#[cfg(feature = "write")]
#[test]
fn chosen_missing_model() {
    let dtb_no_chosen = include_bytes!("dtb/test.dtb");
    let fdt_no_chosen = Fdt::new(dtb_no_chosen).unwrap();
    let tree_no_chosen = DeviceTree::from_fdt(&fdt_no_chosen);
    chosen_missing(&tree_no_chosen);
}

fn chosen_missing<'a, T: Tree<'a>>(tree: T) {
    assert!(tree.chosen().is_none());
}

#[test]
fn memory_fdt() {
    let dtb = include_bytes!("dtb/test_pretty_print.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    memory(fdt);

    let memory = fdt.memory().unwrap();
    assert!(format!("{memory}").starts_with("memory@80000000 {"));
    let shared = fdt.reserved_memory().unwrap().next().unwrap();
    assert!(format!("{shared}").starts_with("shared {"));
}

#[cfg(feature = "write")]
#[test]
fn memory_model() {
    let dtb = include_bytes!("dtb/test_pretty_print.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    memory(&tree);
}

fn memory<'a, T: Tree<'a>>(tree: T) {
    let memory = tree.memory().expect("/memory should exist");
    assert_eq!(memory.name(), "memory@80000000");
    assert!(memory.hotpluggable());

    let ima = memory
        .initial_mapped_area()
        .expect("initial-mapped-area should be valid")
        .expect("initial-mapped-area should exist")
        .next()
        .expect("initial-mapped-area should have an entry");
    assert_eq!(ima.effective_address, 0x1234);
    assert_eq!(ima.physical_address, 0x4321);
    assert_eq!(ima.size, 0x1000);

    let mut reserved = tree
        .reserved_memory()
        .expect("/reserved-memory should exist");
    let shared = reserved
        .next()
        .expect("/reserved-memory should have a child");
    assert!(shared.reusable());
    assert!(!shared.no_map());
    assert!(!shared.no_map_fixup());
    assert!(
        shared
            .alloc_ranges()
            .expect("alloc-ranges should be valid")
            .is_none()
    );
}

#[test]
fn memory_missing_fdt() {
    let dtb_no_mem = include_bytes!("dtb/test_standard.dtb");
    let fdt_no_mem = Fdt::new(dtb_no_mem).unwrap();
    memory_missing(fdt_no_mem);
}

#[cfg(feature = "write")]
#[test]
fn memory_missing_model() {
    let dtb_no_mem = include_bytes!("dtb/test_standard.dtb");
    let fdt_no_mem = Fdt::new(dtb_no_mem).unwrap();
    let tree_no_mem = DeviceTree::from_fdt(&fdt_no_mem);
    memory_missing(&tree_no_mem);
}

fn memory_missing<'a, T: Tree<'a>>(tree: T) {
    assert!(matches!(
        tree.memory(),
        Err(dtoolkit::error::StandardError::MemoryMissing)
    ));
    assert!(tree.reserved_memory().is_none());
}

#[test]
fn node_standard_fdt() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    node_standard(fdt);
}

#[cfg(feature = "write")]
#[test]
fn node_standard_model() {
    let dtb = include_bytes!("dtb/test_standard.dtb");
    let fdt = Fdt::new(dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    node_standard(&tree);
}

fn node_standard<'a, T: Tree<'a>>(tree: T) {
    let root = tree.root();
    let cpus_container = root.child("cpus").expect("cpus should exist");

    assert_eq!(cpus_container.find_compatible("arm,cortex-a9").count(), 2);
    assert_eq!(cpus_container.find_compatible("non-existent").count(), 0);

    let cpu0 = cpus_container.child("cpu@0").expect("cpu@0 should exist");
    assert!(cpu0.is_compatible("arm,cortex-a9"));
    assert!(!cpu0.is_compatible("non-existent"));

    let l2 = cpus_container
        .child("l2-cache")
        .expect("l2-cache should exist");
    assert!(!l2.is_compatible("arm,cortex-a9"));
    assert!(l2.compatible().is_none());
    assert_eq!(l2.model().expect("model should be valid"), None);
}

#[test]
fn phandle_prefers_standard_over_legacy_fdt() {
    with_phandle_fdt(|tree| check_phandle_prefers_standard_over_legacy(tree));
}

#[cfg(feature = "write")]
#[test]
fn phandle_prefers_standard_over_legacy_model() {
    with_phandle_model(|tree| check_phandle_prefers_standard_over_legacy(tree));
}

fn check_phandle_prefers_standard_over_legacy<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node("/both").unwrap().phandle(), Ok(Some(10)));
}

#[test]
fn phandle_prefers_standard_regardless_of_property_order_fdt() {
    with_phandle_fdt(|tree| check_phandle_prefers_standard_regardless_of_property_order(tree));
}

#[cfg(feature = "write")]
#[test]
fn phandle_prefers_standard_regardless_of_property_order_model() {
    with_phandle_model(|tree| check_phandle_prefers_standard_regardless_of_property_order(tree));
}

fn check_phandle_prefers_standard_regardless_of_property_order<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node("/rev-both").unwrap().phandle(), Ok(Some(12)));
}

#[test]
fn phandle_falls_back_to_legacy_fdt() {
    with_phandle_fdt(|tree| check_phandle_falls_back_to_legacy(tree));
}

#[cfg(feature = "write")]
#[test]
fn phandle_falls_back_to_legacy_model() {
    with_phandle_model(|tree| check_phandle_falls_back_to_legacy(tree));
}

fn check_phandle_falls_back_to_legacy<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node("/legacy").unwrap().phandle(), Ok(Some(20)));
}

#[test]
fn phandle_malformed_does_not_fall_back_fdt() {
    with_phandle_fdt(|tree| check_phandle_malformed_does_not_fall_back(tree));
}

#[cfg(feature = "write")]
#[test]
fn phandle_malformed_does_not_fall_back_model() {
    with_phandle_model(|tree| check_phandle_malformed_does_not_fall_back(tree));
}

fn check_phandle_malformed_does_not_fall_back<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(
        tree.find_node("/malformed").unwrap().phandle(),
        Err(PropertyError::InvalidLength)
    );
}

#[test]
fn find_node_by_phandle_matches_root_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_matches_root(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_matches_root_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_matches_root(tree));
}

fn check_find_node_by_phandle_matches_root<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node_by_phandle(1).unwrap().name(), "");
}

#[test]
fn find_node_by_phandle_matches_nested_node_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_matches_nested_node(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_matches_nested_node_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_matches_nested_node(tree));
}

fn check_find_node_by_phandle_matches_nested_node<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node_by_phandle(30).unwrap().name(), "serial@1000");
}

#[test]
fn find_node_by_phandle_matches_legacy_only_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_matches_legacy_only(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_matches_legacy_only_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_matches_legacy_only(tree));
}

fn check_find_node_by_phandle_matches_legacy_only<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node_by_phandle(20).unwrap().name(), "legacy");
}

#[test]
fn find_node_by_phandle_shadows_legacy_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_shadows_legacy(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_shadows_legacy_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_shadows_legacy(tree));
}

fn check_find_node_by_phandle_shadows_legacy<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.find_node_by_phandle(10).unwrap().name(), "both");
    assert!(tree.find_node_by_phandle(11).is_none());
    assert_eq!(tree.find_node_by_phandle(12).unwrap().name(), "rev-both");
    assert!(tree.find_node_by_phandle(13).is_none());
}

#[test]
fn find_node_by_phandle_malformed_blocks_fallback_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_malformed_blocks_fallback(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_malformed_blocks_fallback_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_malformed_blocks_fallback(tree));
}

fn check_find_node_by_phandle_malformed_blocks_fallback<'a, T: Tree<'a>>(tree: T) {
    assert!(tree.find_node_by_phandle(25).is_none());
}

#[test]
fn find_node_by_phandle_rejects_reserved_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_rejects_reserved(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_rejects_reserved_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_rejects_reserved(tree));
}

fn check_find_node_by_phandle_rejects_reserved<'a, T: Tree<'a>>(tree: T) {
    assert!(tree.find_node_by_phandle(0).is_none());
    assert!(tree.find_node_by_phandle(u32::MAX).is_none());
}

#[test]
fn find_node_by_phandle_returns_none_when_absent_fdt() {
    with_phandle_fdt(|tree| check_find_node_by_phandle_returns_none_when_absent(tree));
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_returns_none_when_absent_model() {
    with_phandle_model(|tree| check_find_node_by_phandle_returns_none_when_absent(tree));
}

fn check_find_node_by_phandle_returns_none_when_absent<'a, T: Tree<'a>>(tree: T) {
    assert!(tree.find_node_by_phandle(999).is_none());
}

/// Exceeds the 64-entry iterative stack (`DEFAULT_MAX_DEPTH`) so the generic
/// phandle traversal exercises its recursive fallback branch.
const DEEP_PHANDLE_TREE_DEPTH: usize = 68;
const DEEP_PHANDLE_VALUE: u32 = 0x4242;

#[test]
fn find_node_by_phandle_deep_tree_fdt() {
    let dtb = build_deep_phandle_dtb();
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(128)).unwrap();
    check_find_node_by_phandle_deep_tree(fdt);
}

#[cfg(feature = "write")]
#[test]
fn find_node_by_phandle_deep_tree_model() {
    let dtb = build_deep_phandle_dtb();
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(128)).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    check_find_node_by_phandle_deep_tree(&tree);
}

fn check_find_node_by_phandle_deep_tree<'a, T: Tree<'a>>(tree: T) {
    let leaf = tree.find_node_by_phandle(DEEP_PHANDLE_VALUE).unwrap();
    assert_eq!(leaf.name(), format!("n{}", DEEP_PHANDLE_TREE_DEPTH - 1));
}

#[test]
fn fdt_find_node_by_phandle_deep_node_parent_address_space() {
    let dtb = build_deep_phandle_dtb();
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().max_depth(128)).unwrap();
    let leaf = fdt.find_node_by_phandle(DEEP_PHANDLE_VALUE).unwrap();
    assert_eq!(leaf.name(), format!("n{}", DEEP_PHANDLE_TREE_DEPTH - 1));
    assert_eq!(
        leaf.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
}

fn with_phandle_fdt(check: impl FnOnce(Fdt<'_>)) {
    let dtb = build_phandle_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    check(fdt);
}

#[cfg(feature = "write")]
fn with_phandle_model(check: impl FnOnce(&DeviceTree)) {
    let dtb = build_phandle_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    check(&tree);
}

fn build_deep_phandle_dtb() -> Vec<u8> {
    let mut fdt_mut = FdtMut::create([0u8; 8192]).unwrap();
    let mut path = String::from("/");
    for level in 0..DEEP_PHANDLE_TREE_DEPTH {
        let mut parent = fdt_mut.find_node_mut(&path).unwrap();
        let name = format!("n{level}");
        let mut child = parent.add_child(&name).unwrap();
        if level == DEEP_PHANDLE_TREE_DEPTH - 2 {
            child.add_property("#address-cells", 1u32).unwrap();
            child.add_property("#size-cells", 0u32).unwrap();
        }
        if level == DEEP_PHANDLE_TREE_DEPTH - 1 {
            child.add_property("phandle", DEEP_PHANDLE_VALUE).unwrap();
        }
        if path != "/" {
            path.push('/');
        }
        path.push_str(&name);
    }
    fdt_mut.as_read_only().data().to_vec()
}

fn build_phandle_dtb() -> Vec<u8> {
    let mut fdt = FdtMut::create([0u8; 1024]).unwrap();
    {
        let mut root = fdt.root_mut();
        root.add_property("phandle", 1u32).unwrap();

        let mut both = root.add_child("both").unwrap();
        both.add_property("phandle", 10u32).unwrap();
        both.add_property("linux,phandle", 11u32).unwrap();

        let mut rev = root.add_child("rev-both").unwrap();
        rev.add_property("linux,phandle", 13u32).unwrap();
        rev.add_property("phandle", 12u32).unwrap();

        let mut legacy = root.add_child("legacy").unwrap();
        legacy.add_property("linux,phandle", 20u32).unwrap();

        let mut malformed = root.add_child("malformed").unwrap();
        malformed.add_property("phandle", [1u8, 2]).unwrap();
        malformed.add_property("linux,phandle", 25u32).unwrap();

        let mut reserved = root.add_child("reserved").unwrap();
        reserved.add_property("phandle", 0u32).unwrap();

        let mut reserved_max = root.add_child("reserved-max").unwrap();
        reserved_max.add_property("phandle", u32::MAX).unwrap();

        let mut soc = root.add_child("soc").unwrap();
        soc.add_child("serial@1000")
            .unwrap()
            .add_property("phandle", 30u32)
            .unwrap();
    }
    fdt.as_read_only().data().to_vec()
}
