// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

#![cfg(feature = "write")]

use dtoolkit::fdt::Fdt;
use dtoolkit::model::overlay::OverlayApplier;
use dtoolkit::model::{DeviceTree, DeviceTreeNode, DeviceTreeProperty};
use dtoolkit::{Node, Property, Tree};

macro_rules! apply_overlay {
    ($base_file:expr, $overlay_file:expr) => {{
        let base_dtb = include_bytes!(concat!("dtb/", $base_file));
        let base_fdt = Fdt::new(base_dtb).unwrap();
        let mut base = DeviceTree::from_fdt(&base_fdt);

        let overlay_dtb = include_bytes!(concat!("dtb/", $overlay_file));
        let overlay_fdt = Fdt::new(overlay_dtb).unwrap();

        let mut applier = OverlayApplier::new(&mut base);
        applier.apply_overlay(&overlay_fdt).unwrap();
        base
    }};
}

#[test]
fn apply_overlay_target_path() {
    let mut base = apply_overlay!(
        "overlay_target_path_base.dtb",
        "overlay_target_path_overlay.dtb"
    );

    let soc = base.find_node_mut("/soc").unwrap();
    assert_eq!(
        soc.property("status").unwrap().value_as::<&str>(),
        Ok("okay")
    );
    assert_eq!(
        soc.property("new-prop").unwrap().value_as::<&str>(),
        Ok("foo")
    );
    assert!(soc.child("serial@1000").is_some());

    // Verify round-trip through serialization
    let dtb = base.to_dtb();
    let fdt = Fdt::new(&dtb).unwrap();
    let fdt_soc = fdt.find_node("/soc").unwrap();
    assert_eq!(
        fdt_soc.property("status").unwrap().value_as::<&str>(),
        Ok("okay")
    );
}

#[test]
fn apply_overlay_with_local_fixups() {
    let mut base = apply_overlay!(
        "overlay_local_fixups_base.dtb",
        "overlay_local_fixups_overlay.dtb"
    );

    // Base had max phandle 1, so overlay phandle 1 should be relocated to 2.
    let dev = base.find_node_mut("/dev@200").unwrap();
    assert_eq!(
        dev.property("phandle").unwrap().value_as::<u32>().unwrap(),
        2
    );
    assert_eq!(dev.property("clocks").unwrap().value(), &[0, 0, 0, 2]);
}

#[test]
fn apply_overlay_with_external_fixups_and_symbols() {
    let mut base = apply_overlay!(
        "overlay_external_symbols_base.dtb",
        "overlay_external_symbols_overlay.dtb"
    );

    let uart = base.find_node_mut("/soc/uart@1000").unwrap();
    assert_eq!(
        uart.property("status").unwrap().value_as::<&str>(),
        Ok("okay")
    );

    let base_sym = base.root.child("__symbols__").unwrap();
    assert_eq!(
        base_sym.property("uart0").unwrap().value_as::<&str>(),
        Ok("/soc/uart@1000")
    );
}

#[test]
fn apply_overlay_dependent_fragments() {
    let base = apply_overlay!(
        "overlay_dependent_base.dtb",
        "overlay_dependent_overlay.dtb"
    );

    let new_node = base.find_node("/soc/new-node").unwrap();
    assert_eq!(
        new_node.property("status").unwrap().value_as::<&str>(),
        Ok("okay")
    );
    assert!(new_node.child("child").is_some());

    let symbols = base.find_node("/__symbols__").unwrap();
    assert_eq!(
        symbols.property("child_node").unwrap().value_as::<&str>(),
        Ok("/soc/new-node/child")
    );
}

#[test]
fn apply_overlay_target_path_without_unit_address() {
    let mut base = DeviceTree::new();
    base.root.add_child(
        DeviceTreeNode::builder("soc")
            .unwrap()
            .child(
                DeviceTreeNode::builder("serial@1000")
                    .unwrap()
                    .property(DeviceTreeProperty::new("status", "disabled").unwrap())
                    .build(),
            )
            .build(),
    );

    // Equivalent to `&{/soc/serial} { status = "okay"; };`
    let mut overlay = DeviceTree::new();
    overlay.root.add_child(
        DeviceTreeNode::builder("fragment@0")
            .unwrap()
            .property(DeviceTreeProperty::new("target-path", "/soc/serial").unwrap())
            .child(
                DeviceTreeNode::builder("__overlay__")
                    .unwrap()
                    .property(DeviceTreeProperty::new("status", "okay").unwrap())
                    .build(),
            )
            .build(),
    );

    let mut applier = OverlayApplier::new(&mut base);
    applier.apply_overlay_tree(overlay).unwrap();

    let serial = base.find_node("/soc/serial@1000").unwrap();
    assert_eq!(
        serial.property("status").unwrap().value_as::<&str>(),
        Ok("okay")
    );
}
