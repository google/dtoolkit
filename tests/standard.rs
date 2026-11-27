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
fn phandle_lookup_fdt() {
    let dtb = build_phandle_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    check_phandle_lookup(fdt);

    // exercise inherent iterative Fdt::find_node_by_phandle directly,
    // including root phandle, linux,phandle before phandle, and malformed
    // shadowing
    assert_eq!(fdt.find_node_by_phandle(1).unwrap().name(), "");
    assert_eq!(fdt.find_node_by_phandle(10).unwrap().name(), "both");
    assert!(fdt.find_node_by_phandle(11).is_none());
    assert_eq!(fdt.find_node_by_phandle(12).unwrap().name(), "rev-both");
    assert!(fdt.find_node_by_phandle(13).is_none());
    assert_eq!(fdt.find_node_by_phandle(20).unwrap().name(), "legacy");
    assert!(fdt.find_node_by_phandle(25).is_none());
    assert_eq!(fdt.find_node_by_phandle(30).unwrap().name(), "serial@1000");
    assert!(fdt.find_node_by_phandle(0).is_none());
    assert!(fdt.find_node_by_phandle(u32::MAX).is_none());
}

#[test]
fn fdt_find_node_by_phandle_deep_tree_iterative() {
    // depth 68 exceeds the 64-entry ancestor stack and exercises fallback
    // parent_address_space resolution without recursion
    const DEPTH: usize = 68;
    let mut buf = [0u8; 8192];
    let mut fdt_mut = FdtMut::create(buf.as_mut_slice()).unwrap();
    let mut path = String::from("/");
    for level in 0..DEPTH {
        let mut parent = fdt_mut.find_node_mut(&path).unwrap();
        let name = format!("n{level}");
        let mut child = parent.add_child(&name).unwrap();
        if level == DEPTH - 2 {
            child.add_property("#address-cells", 1u32).unwrap();
            child.add_property("#size-cells", 0u32).unwrap();
        }
        if level == DEPTH - 1 {
            child.add_property("phandle", 0x4242u32).unwrap();
        }
        if path != "/" {
            path.push('/');
        }
        path.push_str(&name);
    }

    let fdt = Fdt::with_options(
        fdt_mut.as_read_only().data(),
        FdtOptions::new().max_depth(128),
    )
    .unwrap();
    let leaf = fdt.find_node_by_phandle(0x4242).unwrap();
    assert_eq!(leaf.name(), format!("n{}", DEPTH - 1));
    assert_eq!(
        leaf.parent_address_space(),
        AddressSpaceProperties {
            address_cells: 1,
            size_cells: 0,
        }
    );
}

#[cfg(feature = "write")]
#[test]
fn phandle_lookup_model() {
    let dtb = build_phandle_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    check_phandle_lookup(&tree);
}

fn check_phandle_lookup<'a, T: Tree<'a>>(tree: T) {
    // phandle takes precedence over linux,phandle
    let both = tree.find_node("/both").expect("/both should exist");
    assert_eq!(both.phandle(), Ok(Some(10)));

    // linux,phandle fallback when phandle is absent
    let legacy = tree.find_node("/legacy").expect("/legacy should exist");
    assert_eq!(legacy.phandle(), Ok(Some(20)));

    // malformed phandle returns error instead of silently falling back
    let bad = tree.find_node("/bad").expect("/bad should exist");
    assert_eq!(bad.phandle(), Err(PropertyError::InvalidLength));

    assert_eq!(tree.find_node_by_phandle(10).unwrap().name(), "both");
    assert_eq!(tree.find_node_by_phandle(20).unwrap().name(), "legacy");
    assert_eq!(tree.find_node_by_phandle(30).unwrap().name(), "serial@1000");
    assert!(tree.find_node_by_phandle(99).is_none());
    assert!(tree.find_node_by_phandle(0).is_none());
    assert!(tree.find_node_by_phandle(u32::MAX).is_none());
}

fn build_phandle_dtb() -> Vec<u8> {
    let mut buf = [0u8; 1024];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).expect("create should succeed");
    {
        let mut root = fdt.root_mut();
        root.add_property("phandle", 1u32)
            .expect("add root phandle");

        let mut both = root.add_child("both").expect("add /both");
        both.add_property("phandle", 10u32).expect("add phandle");
        both.add_property("linux,phandle", 11u32)
            .expect("add linux,phandle");

        // linux,phandle placed before phandle: phandle must still win
        let mut rev_both = root.add_child("rev-both").expect("add /rev-both");
        rev_both
            .add_property("linux,phandle", 13u32)
            .expect("add linux,phandle");
        rev_both
            .add_property("phandle", 12u32)
            .expect("add phandle");

        let mut legacy = root.add_child("legacy").expect("add /legacy");
        legacy
            .add_property("linux,phandle", 20u32)
            .expect("add linux,phandle");

        let mut bad = root.add_child("bad").expect("add /bad");
        bad.add_property("phandle", [1u8, 2]).expect("add bad");
        bad.add_property("linux,phandle", 25u32)
            .expect("add fallback");

        let mut reserved = root.add_child("reserved").expect("add /reserved");
        reserved.add_property("phandle", 0u32).expect("add 0");

        let mut max_ph = root.add_child("max-phandle").expect("add /max-phandle");
        max_ph
            .add_property("phandle", u32::MAX)
            .expect("add u32::MAX");

        let mut soc = root.add_child("soc").expect("add /soc");
        let mut serial = soc.add_child("serial@1000").expect("add /soc/serial@1000");
        serial.add_property("phandle", 30u32).expect("add phandle");
    }
    fdt.as_read_only().data().to_vec()
}

#[test]
fn aliases_lookup_fdt() {
    let dtb = build_aliases_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    check_aliases(fdt);

    let aliases = fdt.aliases().unwrap();
    assert!(format!("{aliases}").starts_with("aliases {"));
}

#[cfg(feature = "write")]
#[test]
fn aliases_lookup_model() {
    let dtb = build_aliases_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    check_aliases(&tree);
}

fn check_aliases<'a, T: Tree<'a>>(tree: T) {
    let aliases = tree.aliases().expect("/aliases should exist");
    assert_eq!(aliases.name(), "aliases");
    assert_eq!(aliases.get("serial0"), Ok(Some("/soc/serial@1000")));
    assert_eq!(aliases.get("dangling"), Ok(Some("/does/not/exist")));
    assert_eq!(aliases.get("invalid"), Err(PropertyError::InvalidString));
    assert_eq!(aliases.get("missing"), Ok(None));

    let entries: Vec<_> = aliases.iter().collect();
    assert_eq!(
        entries,
        vec![
            ("serial0", Ok("/soc/serial@1000")),
            ("dangling", Ok("/does/not/exist")),
            ("invalid", Err(PropertyError::InvalidString)),
        ]
    );

    assert_eq!(tree.resolve_alias("serial0"), Some("/soc/serial@1000"));
    assert_eq!(tree.resolve_alias("invalid"), None);
    assert_eq!(tree.resolve_alias("missing"), None);

    assert_eq!(
        tree.find_node_by_alias("serial0").unwrap().name(),
        "serial@1000"
    );
    assert!(tree.find_node_by_alias("dangling").is_none());
    assert!(tree.find_node_by_alias("invalid").is_none());
    assert!(tree.find_node_by_alias("missing").is_none());

    // Tree::find_node remains strictly /-prefixed without alias fallback
    assert!(tree.find_node("serial0").is_none());
}

fn build_aliases_dtb() -> Vec<u8> {
    let mut buf = [0u8; 1024];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).expect("create should succeed");
    {
        let mut root = fdt.root_mut();

        let mut aliases = root.add_child("aliases").expect("add /aliases");
        aliases
            .add_property("serial0", "/soc/serial@1000")
            .expect("add serial0");
        aliases
            .add_property("dangling", "/does/not/exist")
            .expect("add dangling");
        aliases
            .add_property("invalid", b"no-nul".as_slice())
            .expect("add invalid");

        let mut soc = root.add_child("soc").expect("add /soc");
        soc.add_child("serial@1000").expect("add /soc/serial@1000");
    }
    fdt.as_read_only().data().to_vec()
}

#[test]
fn memories_and_chosen_extra_fdt() {
    let dtb = build_memories_and_chosen_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    memories_and_chosen_extra(fdt);
}

#[cfg(feature = "write")]
#[test]
fn memories_and_chosen_extra_model() {
    let dtb = build_memories_and_chosen_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    memories_and_chosen_extra(&tree);
}

fn memories_and_chosen_extra<'a, T: Tree<'a>>(tree: T) {
    let names: Vec<_> = tree.memories().map(|m| m.name()).collect();
    assert_eq!(
        names,
        vec!["memory@80000000", "memory@100000000", "dram@200000000"]
    );

    let chosen = tree.chosen().expect("/chosen should exist");
    assert_eq!(chosen.initrd_start(), Ok(Some(0x4000_0000)));
    assert_eq!(chosen.initrd_end(), Ok(Some(0x1_4000_0000)));
    assert_eq!(chosen.kaslr_seed(), Ok(Some(0x0123_4567_89ab_cdef)));
    assert_eq!(chosen.rng_seed(), Some(b"\xde\xad\xbe\xef".as_slice()));
}

#[test]
fn chosen_invalid_initrd_and_kaslr_lengths() {
    let mut buf = [0u8; 512];
    let mut fdt_mut = FdtMut::create(buf.as_mut_slice()).unwrap();
    {
        let mut root = fdt_mut.root_mut();
        let mut chosen = root.add_child("chosen").unwrap();
        chosen.add_property("linux,initrd-start", [1u8, 2]).unwrap();
        chosen
            .add_property("linux,initrd-end", [1u8, 2, 3, 4, 5, 6])
            .unwrap();
        chosen.add_property("kaslr-seed", 0x1234u32).unwrap();
    }
    let fdt = fdt_mut.as_read_only();
    let chosen = fdt.chosen().unwrap();
    assert_eq!(chosen.initrd_start(), Err(PropertyError::InvalidLength));
    assert_eq!(chosen.initrd_end(), Err(PropertyError::InvalidLength));
    assert_eq!(chosen.kaslr_seed(), Err(PropertyError::InvalidLength));
    assert_eq!(chosen.rng_seed(), None);
}

fn build_memories_and_chosen_dtb() -> Vec<u8> {
    let mut buf = [0u8; 1024];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).expect("create should succeed");
    {
        let mut root = fdt.root_mut();

        let mut mem0 = root.add_child("memory@80000000").expect("add mem0");
        mem0.add_property("device_type", "memory")
            .expect("add device_type");

        let mut mem1 = root.add_child("memory@100000000").expect("add mem1");
        mem1.add_property("device_type", "memory")
            .expect("add device_type");

        let mut dram = root.add_child("dram@200000000").expect("add dram");
        dram.add_property("device_type", "memory")
            .expect("add device_type");

        // non-memory device_type must be excluded even if named memory@*
        let mut other = root.add_child("memory@dead").expect("add other");
        other
            .add_property("device_type", "other")
            .expect("add device_type");

        let mut chosen = root.add_child("chosen").expect("add /chosen");
        // mix 32-bit start and 64-bit end to test both widths
        chosen
            .add_property("linux,initrd-start", 0x4000_0000u32)
            .expect("add initrd-start");
        chosen
            .add_property("linux,initrd-end", 0x1_4000_0000u64)
            .expect("add initrd-end");
        chosen
            .add_property("kaslr-seed", 0x0123_4567_89ab_cdef_u64)
            .expect("add kaslr-seed");
        chosen
            .add_property("rng-seed", [0xdeu8, 0xad, 0xbe, 0xef])
            .expect("add rng-seed");
    }
    fdt.as_read_only().data().to_vec()
}

#[test]
fn empty_ranges_with_zero_cells() {
    let mut buf = [0u8; 512];
    let mut fdt_mut = FdtMut::create(buf.as_mut_slice()).unwrap();
    {
        let mut root = fdt_mut.root_mut();
        let mut zero_parent = root.add_child("zero-parent").unwrap();
        zero_parent.add_property("#address-cells", 0u32).unwrap();
        zero_parent.add_property("#size-cells", 0u32).unwrap();
        let mut zero_child = zero_parent.add_child("zero-cells-empty-ranges").unwrap();
        zero_child.add_property("#address-cells", 0u32).unwrap();
        zero_child.add_property("#size-cells", 0u32).unwrap();
        zero_child.add_property("ranges", b"".as_slice()).unwrap();
        zero_child
            .add_property("dma-ranges", b"".as_slice())
            .unwrap();
    }
    let fdt = fdt_mut.as_read_only();
    let zero_bus = fdt
        .find_node("/zero-parent/zero-cells-empty-ranges")
        .unwrap();
    assert_eq!(zero_bus.ranges().unwrap().unwrap().count(), 0);
    assert_eq!(zero_bus.dma_ranges().unwrap().unwrap().count(), 0);
}

#[test]
fn ranges_translation_fdt() {
    let dtb = build_ranges_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    assert_multi_hop_translation(fdt);

    // node-based FdtNode translation matches path-based translation
    let uart = fdt.find_node("/soc/bus@10000000/uart@200").unwrap();
    assert_eq!(uart.translate_address(0x200), Ok(Some(0x1_1000_0200)));
    assert_eq!(uart.translate_dma_address(0x1000), Ok(Some(0x2_0000_1000)));
    let direct = fdt.find_node("/direct@4000").unwrap();
    assert_eq!(direct.translate_address(0x4000), Ok(Some(0x4000)));
    let unmapped = fdt.find_node("/unmapped/dev@0").unwrap();
    assert_eq!(unmapped.translate_address(0), Ok(None));
}

#[cfg(feature = "write")]
#[test]
fn ranges_translation_model() {
    let dtb = build_ranges_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let tree = DeviceTree::from_fdt(&fdt);
    assert_multi_hop_translation(&tree);
    assert_translation_edge_cases(&tree);
}

#[test]
fn ranges_translation_edge_cases_fdt() {
    let dtb = build_ranges_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    assert_translation_edge_cases(fdt);
}

fn assert_multi_hop_translation<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(
        tree.translate_address("/soc/bus@10000000/uart@200", 0x200),
        Ok(Some(0x1_1000_0200))
    );
    assert_eq!(
        tree.translate_address("/soc/bus@10000000/uart@200", 0x2000),
        Ok(None)
    );
    assert_eq!(
        tree.translate_dma_address("/soc/bus@10000000/uart@200", 0x1000),
        Ok(Some(0x2_0000_1000))
    );
    assert_eq!(
        tree.translate_dma_address("/soc/bus@10000000/uart@200", 0x8000),
        Ok(None)
    );
    assert_eq!(
        tree.translate_address("/direct@4000", 0x4000),
        Ok(Some(0x4000))
    );
    assert_eq!(tree.translate_address("/", 0x1234), Ok(Some(0x1234)));
}

fn assert_translation_edge_cases<'a, T: Tree<'a>>(tree: T) {
    assert_eq!(tree.translate_address("/no/such/node", 0), Ok(None));
    assert_eq!(tree.translate_address("soc/bus@10000000", 0), Ok(None));
    assert_eq!(tree.translate_address("/unmapped/dev@0", 0), Ok(None));
    // near u64::MAX without wrapping: child = u64::MAX - 0xf, len = 0x10
    assert_eq!(
        tree.translate_address("/high-bus/dev@0", u64::MAX),
        Ok(Some(0x200f))
    );
    // translated parent address overflowing u64 returns Ok(None)
    assert_eq!(
        tree.translate_address("/overflow-bus/dev@0", 0x10),
        Ok(None)
    );
    assert!(tree.translate_address("/bad-ranges/dev@0", 0).is_err());
}

fn build_ranges_dtb() -> Vec<u8> {
    let mut buf = [0u8; 2048];
    let mut fdt = FdtMut::create(buf.as_mut_slice()).expect("create should succeed");
    {
        let mut root = fdt.root_mut();
        root.add_property("#address-cells", 2u32).unwrap();
        root.add_property("#size-cells", 2u32).unwrap();

        root.add_child("direct@4000").unwrap();

        let mut soc = root.add_child("soc").unwrap();
        soc.add_property("#address-cells", 2u32).unwrap();
        soc.add_property("#size-cells", 2u32).unwrap();
        soc.add_property("ranges", b"".as_slice()).unwrap();
        soc.add_property("dma-ranges", b"".as_slice()).unwrap();

        let mut bus = soc.add_child("bus@10000000").unwrap();
        bus.add_property("#address-cells", 1u32).unwrap();
        bus.add_property("#size-cells", 1u32).unwrap();
        bus.add_property("ranges", [0x0u32, 0x1, 0x1000_0000, 0x1000])
            .unwrap();
        bus.add_property("dma-ranges", [0x0u32, 0x2, 0x0000_0000, 0x4000])
            .unwrap();
        bus.add_child("uart@200").unwrap();

        let mut unmapped = root.add_child("unmapped").unwrap();
        unmapped.add_child("dev@0").unwrap();

        let mut high = root.add_child("high-bus").unwrap();
        high.add_property("#address-cells", 2u32).unwrap();
        high.add_property("#size-cells", 1u32).unwrap();
        high.add_property("ranges", [u32::MAX, u32::MAX - 0xf, 0u32, 0x2000, 0x10])
            .unwrap();
        high.add_child("dev@0").unwrap();

        let mut ovf = root.add_child("overflow-bus").unwrap();
        ovf.add_property("#address-cells", 1u32).unwrap();
        ovf.add_property("#size-cells", 1u32).unwrap();
        ovf.add_property("ranges", [0u32, u32::MAX, u32::MAX - 4, 0x100])
            .unwrap();
        ovf.add_child("dev@0").unwrap();

        let mut bad = root.add_child("bad-ranges").unwrap();
        bad.add_property("#address-cells", 1u32).unwrap();
        bad.add_property("#size-cells", 1u32).unwrap();
        bad.add_property("ranges", [1u8, 2, 3]).unwrap();
        bad.add_child("dev@0").unwrap();
    }
    fdt.as_read_only().data().to_vec()
}
