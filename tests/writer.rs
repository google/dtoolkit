// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

use dtoolkit::error::{BufferError, FdtWriterError};
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::fdt_mut::EMPTY_FDT_SIZE;
use dtoolkit::memreserve::MemoryReservation;
use dtoolkit::writer::FdtWriter;
use dtoolkit::{FdtStringListIterator, Node, Property, Tree};

const TAGSIZE: usize = size_of::<u32>();
const PROP_HEADER_SIZE: usize = 3 * TAGSIZE;

#[test]
fn empty_tree_on_exact_slice_has_no_leading_nops() {
    let mut buf = [0xffu8; EMPTY_FDT_SIZE];
    let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    writer.begin_node("").unwrap();
    writer.end_node().unwrap();
    let fdt_mut = writer.finish().unwrap();

    let out = fdt_mut.as_read_only().data();
    assert_eq!(out.len(), EMPTY_FDT_SIZE);
    let fdt = Fdt::new(out).unwrap();
    assert_eq!(fdt.root().offset(), 0);
    assert_eq!(fdt.root().name(), "");
    assert_eq!(fdt.root().properties().count(), 0);
    assert_eq!(fdt.root().children().count(), 0);
    assert_eq!(fdt.memory_reservations().count(), 0);
    assert_eq!(fdt.boot_cpuid_phys(), 0);
}

#[test]
fn array_buffer_builds_nested_tree() {
    let mut writer = FdtWriter::new([0xffu8; 512]).unwrap();
    writer.begin_node("").unwrap();
    writer.property("#address-cells", 2u32).unwrap();
    writer.property("#size-cells", 2u32).unwrap();
    writer.property("model", "array-board").unwrap();
    writer.begin_node("soc").unwrap();
    writer
        .property("compatible", ["simple-bus", "vendor,bus"].as_slice())
        .unwrap();
    writer.property("ranges", b"").unwrap();
    writer.begin_node("uart@1000").unwrap();
    writer.property("reg", [0u32, 0x1000, 0, 0x100]).unwrap();
    writer.property("clock-frequency", 24_000_000u64).unwrap();
    writer.end_node().unwrap();
    writer.end_node().unwrap();
    writer.end_node().unwrap();

    let fdt_mut = writer.finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(fdt.root().offset(), 0);
    assert_eq!(
        fdt.root().property("model").unwrap().value_as::<&str>(),
        Ok("array-board")
    );
    let soc = fdt.find_node("/soc").unwrap();
    let compat: Vec<_> = soc
        .property("compatible")
        .unwrap()
        .value_as::<FdtStringListIterator>()
        .unwrap()
        .collect();
    assert_eq!(compat, vec!["simple-bus", "vendor,bus"]);
    assert_eq!(soc.property("ranges").unwrap().value(), b"");

    let uart = fdt.find_node("/soc/uart@1000").unwrap();
    assert_eq!(
        uart.property("reg").unwrap().value_as::<[u32; 4]>(),
        Ok([0, 0x1000, 0, 0x100])
    );
    assert_eq!(
        uart.property("clock-frequency").unwrap().value_as::<u64>(),
        Ok(24_000_000)
    );
}

#[test]
fn memory_reservations_and_boot_cpuid() {
    let r0 = MemoryReservation::new(0x8000_0000, 0x1000).unwrap();
    let r1 = MemoryReservation::new(0x9000_0000, 0x2000).unwrap();

    let mut writer = FdtWriter::new([0xffu8; 256]).unwrap();
    writer.set_boot_cpuid_phys(3);
    writer.add_memory_reservation(r0).unwrap();
    writer.add_memory_reservation(r1).unwrap();
    writer.begin_node("").unwrap();
    writer.end_node().unwrap();

    let fdt_mut = writer.finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(fdt.boot_cpuid_phys(), 3);
    assert_eq!(fdt.memory_reservations().collect::<Vec<_>>(), vec![r0, r1]);
}

#[test]
fn string_table_deduplicates_property_names() {
    let write_children = |children: &[(&str, &str, &str)]| {
        let mut buf = [0u8; 512];
        let mut w = FdtWriter::new(buf.as_mut_slice()).unwrap();
        w.begin_node("").unwrap();
        for &(name, compat, status) in children {
            w.begin_node(name).unwrap();
            w.property("compatible", compat).unwrap();
            w.property("status", status).unwrap();
            w.end_node().unwrap();
        }
        w.end_node().unwrap();
        w.finish().unwrap().as_read_only().data().to_vec()
    };

    let one_child = write_children(&[("a", "foo", "okay")]);
    let two_children = write_children(&[("a", "foo", "okay"), ("b", "bar", "disabled")]);

    let fdt = Fdt::new(&two_children).unwrap();
    assert_eq!(
        fdt.find_node("/a")
            .unwrap()
            .property("compatible")
            .unwrap()
            .value_as::<&str>(),
        Ok("foo")
    );
    assert_eq!(
        fdt.find_node("/b")
            .unwrap()
            .property("status")
            .unwrap()
            .value_as::<&str>(),
        Ok("disabled")
    );
    // node b reuses existing strings and adds only struct tokens
    let expected_node_b_bytes = TAGSIZE
        + "b\0".len().next_multiple_of(TAGSIZE)
        + PROP_HEADER_SIZE
        + "bar\0".len().next_multiple_of(TAGSIZE)
        + PROP_HEADER_SIZE
        + "disabled\0".len().next_multiple_of(TAGSIZE)
        + TAGSIZE;
    assert_eq!(two_children.len() - one_child.len(), expected_node_b_bytes);
}

#[cfg(feature = "alloc")]
#[test]
fn vec_grows_across_multiple_doublings() {
    let mut writer = FdtWriter::new(Vec::new()).unwrap();
    writer.begin_node("").unwrap();
    for i in 0..40u32 {
        let node_name = format!("dev@{i:x}");
        writer.begin_node(&node_name).unwrap();
        let unique_prop = format!("prop-{i}");
        writer.property(&unique_prop, i).unwrap();
        writer.property("shared-prop", "value").unwrap();
        writer.end_node().unwrap();
    }
    writer.end_node().unwrap();
    let dtb = writer.finish().unwrap().into_inner();

    let fdt = Fdt::new(&dtb).unwrap();
    assert_eq!(fdt.root().children().count(), 40);
    for i in 0..40u32 {
        let node = fdt.find_node(&format!("/dev@{i:x}")).unwrap();
        assert_eq!(
            node.property(&format!("prop-{i}"))
                .unwrap()
                .value_as::<u32>(),
            Ok(i)
        );
        assert_eq!(
            node.property("shared-prop").unwrap().value_as::<&str>(),
            Ok("value")
        );
    }
}

#[cfg(feature = "arrayvec07")]
#[test]
fn arrayvec_buffer() {
    let mut writer = FdtWriter::new(arrayvec::ArrayVec::<u8, 256>::new()).unwrap();
    writer.begin_node("").unwrap();
    writer.property("model", "arrayvec").unwrap();
    writer.end_node().unwrap();
    let dtb = writer.finish().unwrap().into_inner();
    let fdt = Fdt::new(&dtb).unwrap();
    assert_eq!(
        fdt.root().property("model").unwrap().value_as::<&str>(),
        Ok("arrayvec")
    );
}

#[cfg(feature = "heapless09")]
#[test]
fn heapless_buffer() {
    let mut writer = FdtWriter::new(heapless::Vec::<u8, 256>::new()).unwrap();
    writer.begin_node("").unwrap();
    writer.property("model", "heapless").unwrap();
    writer.end_node().unwrap();
    let dtb = writer.finish().unwrap().into_inner();
    let fdt = Fdt::new(&dtb).unwrap();
    assert_eq!(
        fdt.root().property("model").unwrap().value_as::<&str>(),
        Ok("heapless")
    );
}

#[test]
fn custom_max_depth_above_default_succeeds() {
    const DEPTH: usize = 70;
    let mut buf = [0u8; 2048];
    let mut writer =
        FdtWriter::with_options(buf.as_mut_slice(), FdtOptions::new().max_depth(DEPTH)).unwrap();
    writer.begin_node("").unwrap();
    for _ in 1..DEPTH {
        writer.begin_node("n").unwrap();
    }
    for _ in 0..DEPTH {
        writer.end_node().unwrap();
    }
    let fdt_mut = writer.finish().unwrap();
    let fdt = Fdt::with_options(
        fdt_mut.as_read_only().data(),
        FdtOptions::new().max_depth(DEPTH),
    )
    .unwrap();
    assert_eq!(fdt.root().name(), "");
}

#[test]
fn rejects_property_before_root_and_after_child() {
    let mut buf = [0u8; 256];
    let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    assert_eq!(writer.property("a", 1u32), Err(FdtWriterError::NoOpenNode));

    writer.begin_node("").unwrap();
    writer.begin_node("child").unwrap();
    writer.end_node().unwrap();
    assert_eq!(
        writer.property("late", 1u32),
        Err(FdtWriterError::PropertyAfterChild)
    );
}

#[test]
fn rejects_invalid_names_and_strict_length() {
    let long_prop = "snps,dis-u2-freeclk-exists-quirk";
    let long_node = "node-name-exceeding-thirty-one-chars@0";

    let mut strict_buf = [0u8; 256];
    let mut strict = FdtWriter::with_options(
        strict_buf.as_mut_slice(),
        FdtOptions::new().strict_name_length(true),
    )
    .unwrap();
    assert_eq!(
        strict.begin_node("not-empty"),
        Err(FdtWriterError::InvalidNodeName)
    );
    strict.begin_node("").unwrap();
    assert_eq!(strict.begin_node(""), Err(FdtWriterError::InvalidNodeName));
    assert_eq!(
        strict.begin_node("bad name"),
        Err(FdtWriterError::InvalidNodeName)
    );
    assert_eq!(
        strict.property("bad@prop", 1u32),
        Err(FdtWriterError::InvalidPropertyName)
    );
    assert_eq!(
        strict.property(long_prop, b""),
        Err(FdtWriterError::InvalidPropertyName)
    );
    assert_eq!(
        strict.begin_node(long_node),
        Err(FdtWriterError::InvalidNodeName)
    );

    let mut relaxed_buf = [0u8; 256];
    let mut relaxed = FdtWriter::new(relaxed_buf.as_mut_slice()).unwrap();
    relaxed.begin_node("").unwrap();
    relaxed.property(long_prop, b"").unwrap();
    relaxed.begin_node(long_node).unwrap();
    relaxed.end_node().unwrap();
    relaxed.end_node().unwrap();
    let fdt_mut = relaxed.finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert!(fdt.root().property(long_prop).is_some());
    assert!(fdt.root().child(long_node).is_some());
}

#[test]
fn rejects_state_and_depth_violations() {
    let mut buf = [0u8; 256];
    let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    assert_eq!(writer.end_node(), Err(FdtWriterError::NoOpenNode));
    assert_eq!(writer.finish().unwrap_err(), FdtWriterError::EmptyTree);

    let mut writer =
        FdtWriter::with_options(buf.as_mut_slice(), FdtOptions::new().max_depth(2)).unwrap();
    writer.begin_node("").unwrap();
    assert_eq!(
        writer.add_memory_reservation(MemoryReservation::new(0x1000, 0x100).unwrap()),
        Err(FdtWriterError::MemoryReservationAfterRoot)
    );
    writer.begin_node("child").unwrap();
    assert_eq!(
        writer.begin_node("grandchild"),
        Err(FdtWriterError::MaxDepthExceeded)
    );
    writer.end_node().unwrap();
    assert_eq!(writer.finish().unwrap_err(), FdtWriterError::UnclosedNode);

    let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    writer.begin_node("").unwrap();
    writer.end_node().unwrap();
    assert_eq!(
        writer.begin_node("second-root"),
        Err(FdtWriterError::RootAlreadyClosed)
    );
    assert_eq!(writer.end_node(), Err(FdtWriterError::NoOpenNode));
    let fdt_mut = writer.finish().unwrap();
    assert!(Fdt::new(fdt_mut.as_read_only().data()).is_ok());
}

#[test]
fn buffer_too_small_errors_and_keeps_writer_valid() {
    let mut tiny = [0u8; EMPTY_FDT_SIZE - 1];
    assert_eq!(
        FdtWriter::new(tiny.as_mut_slice()).unwrap_err(),
        BufferError::OutOfSpace {
            requested: EMPTY_FDT_SIZE,
            capacity: EMPTY_FDT_SIZE - 1,
        }
    );

    let mut buf = [0u8; EMPTY_FDT_SIZE + 8];
    let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    writer.begin_node("").unwrap();
    assert!(matches!(
        writer.property("too-big", [0u8; 64]),
        Err(FdtWriterError::Resize(BufferError::OutOfSpace { .. }))
    ));
    // writer stays usable after failed property write
    writer.end_node().unwrap();
    let fdt_mut = writer.finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(fdt.root().properties().count(), 0);
}

#[test]
fn try_finish_recovers_writer_on_error() {
    let mut buf = [0u8; 256];
    let writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
    let (mut writer, err) = writer.try_finish().unwrap_err();
    assert_eq!(err, FdtWriterError::EmptyTree);

    writer.begin_node("").unwrap();
    writer.property("model", "recovered").unwrap();
    let (mut writer, err) = writer.try_finish().unwrap_err();
    assert_eq!(err, FdtWriterError::UnclosedNode);

    writer.end_node().unwrap();
    let fdt_mut = writer.try_finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(
        fdt.root().property("model").unwrap().value_as::<&str>(),
        Ok("recovered")
    );
}

#[test]
fn copy_subtree_extracts_nested_node_into_new_tree() {
    let src_dtb = include_bytes!("dtb/test_standard.dtb");
    let src_fdt = Fdt::new(src_dtb).unwrap();
    let cpus = src_fdt.find_node("/cpus").unwrap();
    let chosen = src_fdt.find_node("/chosen").unwrap();

    let mut out_buf = [0u8; 4096];
    let mut writer = FdtWriter::new(out_buf.as_mut_slice()).unwrap();
    writer.begin_node("").unwrap();
    writer.property("model", "extracted").unwrap();
    writer.copy_subtree(cpus).unwrap();
    writer.copy_subtree(chosen).unwrap();
    writer.end_node().unwrap();

    let fdt_mut = writer.finish().unwrap();
    let dst_fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(
        dst_fdt.root().property("model").unwrap().value_as::<&str>(),
        Ok("extracted")
    );
    assert_eq!(
        dst_fdt.find_node("/cpus").unwrap().to_string(),
        cpus.to_string()
    );
    assert_eq!(
        dst_fdt.find_node("/chosen").unwrap().to_string(),
        chosen.to_string()
    );
}

#[test]
fn copy_subtree_full_tree_round_trips_dts() {
    for dtb in [
        include_bytes!("dtb/test.dtb").as_slice(),
        include_bytes!("dtb/test_children.dtb").as_slice(),
        include_bytes!("dtb/test_children_nested.dtb").as_slice(),
        include_bytes!("dtb/test_memreserve.dtb").as_slice(),
        include_bytes!("dtb/test_pretty_print.dtb").as_slice(),
        include_bytes!("dtb/test_props.dtb").as_slice(),
        include_bytes!("dtb/test_standard.dtb").as_slice(),
        include_bytes!("dtb/test_traversal.dtb").as_slice(),
    ] {
        let src = Fdt::new(dtb).unwrap();
        let mut buf = vec![0u8; dtb.len() + 64];
        let mut writer = FdtWriter::new(buf.as_mut_slice()).unwrap();
        writer.set_boot_cpuid_phys(src.boot_cpuid_phys());
        for rsv in src.memory_reservations() {
            writer.add_memory_reservation(rsv).unwrap();
        }
        writer.copy_subtree(src.root()).unwrap();
        let fdt_mut = writer.finish().unwrap();
        let dst = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
        assert_eq!(dst.to_string(), src.to_string());
    }
}

#[test]
fn copy_subtree_failure_leaves_writer_unchanged() {
    let src = Fdt::new(include_bytes!("dtb/test_traversal.dtb")).unwrap();
    let deep = src.find_node("/a").unwrap();

    let mut buf = [0u8; 256];
    let mut writer =
        FdtWriter::with_options(buf.as_mut_slice(), FdtOptions::new().max_depth(3)).unwrap();
    writer.begin_node("").unwrap();
    writer.property("kept", 1u32).unwrap();
    // root (depth 1) + a (2) + b (3) + c (4) exceeds max_depth 3
    assert_eq!(
        writer.copy_subtree(deep),
        Err(FdtWriterError::MaxDepthExceeded)
    );
    // writer state was rolled back, so adding a property still works
    writer.property("after-rollback", 2u32).unwrap();
    writer.end_node().unwrap();

    let fdt_mut = writer.finish().unwrap();
    let fdt = Fdt::new(fdt_mut.as_read_only().data()).unwrap();
    assert_eq!(
        fdt.root().property("kept").unwrap().value_as::<u32>(),
        Ok(1)
    );
    assert_eq!(
        fdt.root()
            .property("after-rollback")
            .unwrap()
            .value_as::<u32>(),
        Ok(2)
    );
    assert_eq!(fdt.root().children().count(), 0);
}
