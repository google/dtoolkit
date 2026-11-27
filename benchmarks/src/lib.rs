// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Programmatic device tree fixtures for `dtoolkit` benchmarks.

use std::fmt::{self, Display, Formatter};
use std::sync::LazyLock;

use dtoolkit::fdt::{Fdt, FdtNode, FdtOptions};
use dtoolkit::fdt_mut::FdtMut;
use dtoolkit::memreserve::MemoryReservation;
use dtoolkit::model::{DeviceTree, DeviceTreeNode, DeviceTreeNodeBuilder, DeviceTreeProperty};
use dtoolkit::{Node, ToPropertyValue, Tree};

/// Synthetic device tree topologies used by the benchmark suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    /// SoC-like tree (~93 kB, multiple buses, controllers, and devices).
    Soc,
    /// Deeply nested tree (64 levels, ~125 kB).
    Deep,
}

impl FixtureKind {
    pub const ALL: [Self; 2] = [Self::Soc, Self::Deep];
}

impl Display for FixtureKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Soc => f.write_str("soc"),
            Self::Deep => f.write_str("deep"),
        }
    }
}

/// A prebuilt DTB fixture and target paths/offsets within it.
#[derive(Debug)]
pub struct Fixture {
    pub dtb: Vec<u8>,
    pub tree: DeviceTree,
    pub fragmented_dtb: Vec<u8>,
    pub deep_exact_path: &'static str,
    pub deep_no_addr_path: &'static str,
    pub tail_offset: usize,
}

static SOC_FIXTURE: LazyLock<Fixture> = LazyLock::new(|| {
    build_fixture(
        build_soc_dtb(),
        "/soc/tail-bus@28000000/tail-ctrl@1000/tail-dev@10/channel@3",
        "/soc/tail-bus/tail-ctrl/tail-dev/channel",
    )
});

static DEEP_FIXTURE: LazyLock<Fixture> = LazyLock::new(|| {
    // Root + 62 intermediate levels + leaf = 64 nesting levels
    // (DEFAULT_MAX_DEPTH).
    const DEPTH: u32 = 62;
    const SIBLINGS: u64 = 16;

    let deep_exact_path = (0..DEPTH)
        .map(|level| format!("level-{level}@10000"))
        .chain(["leaf@ff".to_owned()]);
    let deep_no_addr_path = (0..DEPTH)
        .map(|level| format!("level-{level}"))
        .chain(["leaf".to_owned()]);

    build_fixture(
        build_deep_dtb(DEPTH, SIBLINGS),
        parts_to_path(deep_exact_path),
        parts_to_path(deep_no_addr_path),
    )
});

fn parts_to_path(parts: impl IntoIterator<Item = String>) -> &'static str {
    let parts: Vec<_> = parts.into_iter().collect();
    format!("/{}", parts.join("/")).leak()
}

pub fn fixture(kind: FixtureKind) -> &'static Fixture {
    match kind {
        FixtureKind::Soc => &SOC_FIXTURE,
        FixtureKind::Deep => &DEEP_FIXTURE,
    }
}

fn build_fixture(
    dtb: Vec<u8>,
    deep_exact_path: &'static str,
    deep_no_addr_path: &'static str,
) -> Fixture {
    let fdt = Fdt::with_options(&dtb, FdtOptions::new().strict_name_length(true))
        .expect("benchmark fixture DTB should be strictly valid");
    let tree = DeviceTree::from_fdt(&fdt);
    let tail_offset = fdt
        .find_node(deep_exact_path)
        .expect("deep_exact_path should exist")
        .offset();
    assert!(
        fdt.find_node(deep_no_addr_path).is_some(),
        "deep_no_addr_path should exist"
    );
    let fragmented_dtb = build_fragmented_dtb(&dtb, fdt);
    Fixture {
        dtb,
        tree,
        fragmented_dtb,
        deep_exact_path,
        deep_no_addr_path,
        tail_offset,
    }
}

fn build_fragmented_dtb(dtb: &[u8], fdt: Fdt<'_>) -> Vec<u8> {
    fn collect_leaves(node: FdtNode<'_>, depth: usize, seen: &mut usize, out: &mut Vec<usize>) {
        let mut has_children = false;
        for child in node.children() {
            has_children = true;
            collect_leaves(child, depth + 1, seen, out);
        }
        if !has_children && depth >= 2 {
            if (*seen).is_multiple_of(3) {
                out.push(node.offset());
            }
            *seen += 1;
        }
    }

    let mut leaf_offsets = Vec::new();
    let mut seen = 0usize;
    collect_leaves(fdt.root(), 0, &mut seen, &mut leaf_offsets);

    let mut fragmented = dtb.to_vec();
    let mut fdt_mut = FdtMut::new(&mut fragmented).expect("valid fixture DTB");
    for offset in leaf_offsets {
        fdt_mut
            .node_at_offset_mut(offset)
            .expect("leaf offset should exist")
            .remove()
            .expect("leaf node should be removable");
    }
    fragmented
}

struct NodeBuilder(DeviceTreeNodeBuilder);

impl NodeBuilder {
    fn prop(self, name: &str, value: impl ToPropertyValue) -> Self {
        let p = DeviceTreeProperty::new(name, value).expect("valid property name");
        Self(self.0.property(p))
    }

    fn flag(self, name: &str) -> Self {
        self.prop(name, ())
    }

    fn flag_if(self, cond: bool, name: &str) -> Self {
        if cond { self.flag(name) } else { self }
    }

    fn cells(self, address: u32, size: u32) -> Self {
        self.prop("#address-cells", address)
            .prop("#size-cells", size)
    }

    fn reg64(self, entries: &[(u64, u64)]) -> Self {
        let cells: Vec<u64> = entries
            .iter()
            .flat_map(|&(addr, size)| [addr, size])
            .collect();
        self.prop("reg", cells)
    }

    fn ranges64(self, entries: &[(u64, u64, u64)]) -> Self {
        let cells: Vec<u64> = entries
            .iter()
            .flat_map(|&(child, parent, len)| [child, parent, len])
            .collect();
        self.prop("ranges", cells)
    }

    fn child(self, child: Self) -> Self {
        Self(self.0.child(child.0.build()))
    }

    fn children(self, children: impl IntoIterator<Item = Self>) -> Self {
        Self(self.0.children(children.into_iter().map(|c| c.0.build())))
    }
}

fn root() -> NodeBuilder {
    NodeBuilder(DeviceTreeNodeBuilder::root())
}

fn node(name: impl Into<String>) -> NodeBuilder {
    NodeBuilder(DeviceTreeNode::builder(name).expect("valid node name"))
}

fn build_tree(memreserves: &[(u64, u64)], root: NodeBuilder) -> Vec<u8> {
    let mut tree = DeviceTree::new();
    tree.memory_reservations
        .extend(memreserves.iter().map(|&(addr, size)| {
            MemoryReservation::new(addr, size).expect("memory reservation is not (0, 0)")
        }));
    tree.root = root.0.build();
    tree.to_dtb()
}

const GIC_PHANDLE: u32 = 1;
const CLK0_PHANDLE: u32 = 2;

fn build_soc_dtb() -> Vec<u8> {
    let reserved_regions = (0..8u64).map(|i| {
        let addr = 0xa000_0000 + i * 0x0040_0000;
        node(format!("region@{addr:x}"))
            .reg64(&[(addr, 0x0040_0000)])
            .flag("no-map")
            .flag_if(i % 2 == 0, "reusable")
    });

    let cpus = (0..8u32).map(|id| {
        node(format!("cpu@{id}"))
            .prop("device_type", "cpu")
            .prop("compatible", ["arm,cortex-a76", "arm,armv8"].as_slice())
            .prop("reg", id)
            .prop("enable-method", "psci")
    });

    build_tree(
        &[(0x8000_0000, 0x0010_0000), (0x9000_0000, 0x0020_0000)],
        root()
            .cells(2, 2)
            .prop("model", "Google Benchmark Reference SoC")
            .prop(
                "compatible",
                ["google,bench-board", "google,bench-soc", "arm,vexpress"].as_slice(),
            )
            .child(
                node("chosen")
                    .prop("status", "okay")
                    .prop(
                        "bootargs",
                        "console=ttyAMA0,115200 earlycon root=/dev/vda2 rw quiet",
                    )
                    .prop("stdout-path", "serial0:115200n8"),
            )
            .child(
                node("aliases")
                    .prop("serial0", "/soc/bus@10000000/serial@20000")
                    .prop("i2c0", "/soc/bus@10000000/i2c@0"),
            )
            .child(
                node("memory@80000000")
                    .prop("device_type", "memory")
                    .reg64(&[(0x8000_0000, 0x8000_0000), (0x1_0000_0000, 0x1_0000_0000)]),
            )
            .child(
                node("reserved-memory")
                    .cells(2, 2)
                    .flag("ranges")
                    .children(reserved_regions),
            )
            .child(node("cpus").cells(1, 0).children(cpus))
            .child(
                node("interrupt-controller@f9000000")
                    .prop("compatible", "arm,gic-v3")
                    .prop("#interrupt-cells", 3u32)
                    .flag("interrupt-controller")
                    .reg64(&[(0xf900_0000, 0x1_0000), (0xf904_0000, 0x10_0000)])
                    .prop("phandle", GIC_PHANDLE),
            )
            .child(
                node("clock-controller@f8000000")
                    .prop("compatible", "vendor,soc-clock")
                    .prop("#clock-cells", 1u32)
                    .reg64(&[(0xf800_0000, 0x1000)])
                    .prop("phandle", CLK0_PHANDLE),
            )
            .child(
                node("soc")
                    .prop("compatible", "simple-bus")
                    .cells(2, 2)
                    .flag("ranges")
                    .children((0..6u32).map(soc_bus))
                    .child(soc_tail_bus()),
            ),
    )
}

fn soc_bus(b: u32) -> NodeBuilder {
    const KINDS: [&str; 4] = ["i2c", "spi", "serial", "dma"];
    const COMPATS: [&[&str]; 4] = [
        &["vendor,i2c-v2", "snps,designware-i2c"],
        &["vendor,spi-v2", "arm,pl022", "arm,primecell"],
        &["arm,pl011", "arm,primecell"],
        &["vendor,dma-v1", "arm,pl330", "arm,primecell"],
    ];

    let base = 0x1000_0000u64 + u64::from(b) * 0x0400_0000;
    let controllers = (0..12u32).map(move |c| {
        let off = u64::from(c) * 0x10000;
        let idx = (c % 4) as usize;
        let devices = (0..6u32).map(move |d| {
            let addr = 0x10 + d;
            node(format!("device@{addr:x}"))
                .prop(
                    "compatible",
                    ["vendor,sensor-x1", "vendor,sensor-common"].as_slice(),
                )
                .prop("reg", addr)
                .prop("status", "okay")
                .prop("clocks", [CLK0_PHANDLE, d])
                .prop("vendor,calibration", [0x10 + d, 0x20 + c, 0x30 + b, 0x40])
        });

        node(format!("{}@{off:x}", KINDS[idx]))
            .prop("compatible", COMPATS[idx])
            .cells(1, 0)
            .reg64(&[
                (off, 0x1000),
                (off + 0x2000, 0x1000),
                (off + 0x4000, 0x2000),
                (off + 0x8000, 0x4000),
            ])
            .prop("interrupt-parent", GIC_PHANDLE)
            .prop("interrupts", [0u32, 40 + b * 16 + c, 4])
            .prop(
                "clocks",
                [CLK0_PHANDLE, b * 16 + c, CLK0_PHANDLE, b * 16 + c + 1],
            )
            .prop("clock-names", ["apb_pclk", "core_clk"].as_slice())
            .prop("status", if c % 5 == 0 { "disabled" } else { "okay" })
            .flag_if(c % 2 == 0, "dma-coherent")
            .children(devices)
    });

    node(format!("bus@{base:x}"))
        .prop("compatible", "simple-bus")
        .cells(2, 2)
        .ranges64(&[
            (0, base, 0x0100_0000),
            (0x0100_0000, base + 0x0100_0000, 0x0100_0000),
        ])
        .children(controllers)
}

fn soc_tail_bus() -> NodeBuilder {
    node("tail-bus@28000000")
        .prop("compatible", "simple-bus")
        .cells(2, 2)
        .ranges64(&[(0, 0x2800_0000, 0x0100_0000)])
        .child(
            node("tail-ctrl@1000")
                .prop("compatible", "vendor,tail-ctrl")
                .cells(1, 0)
                .reg64(&[(0x1000, 0x1000)])
                .child(
                    node("tail-dev@10")
                        .prop("compatible", "vendor,tail-dev")
                        .cells(1, 0)
                        .prop("reg", 0x10u32)
                        .child(
                            node("channel@3")
                                .prop("compatible", "vendor,adc-channel")
                                .prop("reg", 3u32)
                                .prop("status", "okay"),
                        ),
                ),
        )
}

fn build_deep_dtb(depth: u32, siblings: u64) -> Vec<u8> {
    let leaf = node("leaf@ff")
        .prop("compatible", "vendor,deep-leaf")
        .reg64(&[(0xff, 0x10)])
        .prop("status", "okay");

    let nested = (0..depth).rev().fold(leaf, |inner, level| {
        let siblings = (0..siblings).map(|s| {
            let addr = s * 0x100;
            let compat: &[&str] = if s % 4 == 0 {
                &["vendor,deep-match", "vendor,dev"]
            } else {
                &["vendor,dev"]
            };
            node(format!("dev@{addr:x}"))
                .prop("compatible", compat)
                .reg64(&[(addr, 0x100), (addr + 0x2000, 0x80)])
                .prop("status", "okay")
                .flag_if(s % 2 == 0, "dma-coherent")
        });

        node(format!("level-{level}@10000"))
            .prop("compatible", "simple-bus")
            .cells(2, 2)
            .ranges64(&[(0, 0x10000, 0x10000)])
            .children(siblings)
            .child(inner)
    });

    build_tree(
        &[(0x8000_0000, 0x0010_0000)],
        root()
            .cells(2, 2)
            .prop("model", "Google Benchmark Deep Tree")
            .prop("compatible", "google,bench-deep")
            .child(node("chosen").prop("status", "okay").prop(
                "bootargs",
                "console=ttyAMA0,115200 earlycon root=/dev/vda2 rw quiet",
            ))
            .child(
                node("memory@80000000")
                    .prop("device_type", "memory")
                    .reg64(&[(0x8000_0000, 0x8000_0000)]),
            )
            .child(nested),
    )
}

#[cfg(test)]
mod tests {
    use dtoolkit::fdt::{Fdt, FdtOptions};
    use dtoolkit::standard::NodeStandard;
    use dtoolkit::{Node, Tree};

    use super::{FixtureKind, fixture};

    #[test]
    fn fixtures_are_strictly_valid_and_resolve_targets() {
        for kind in FixtureKind::ALL {
            let fx = fixture(kind);
            let fdt = Fdt::with_options(&fx.dtb, FdtOptions::new().strict_name_length(true))
                .expect("fixture should pass strict validation");
            let exact = fdt
                .find_node(fx.deep_exact_path)
                .expect("deep_exact_path should resolve");
            let no_addr = fdt
                .find_node(fx.deep_no_addr_path)
                .expect("deep_no_addr_path should resolve");
            let by_offset = fdt
                .node_at_offset(fx.tail_offset)
                .expect("tail_offset should resolve");
            assert_eq!(exact.offset(), no_addr.offset());
            assert_eq!(exact.offset(), by_offset.offset());
            assert_eq!(exact.name(), by_offset.name());
        }
    }

    #[test]
    fn soc_fixture_has_standard_reg_and_ranges() {
        let fdt = Fdt::new(&fixture(FixtureKind::Soc).dtb).unwrap();
        let bus = fdt.find_node("/soc/bus@10000000").unwrap();
        assert_eq!(bus.ranges().unwrap().unwrap().count(), 2);
        let ctrl = fdt.find_node("/soc/bus@10000000/i2c@0").unwrap();
        assert_eq!(ctrl.reg().unwrap().unwrap().count(), 4);
    }

    #[test]
    fn fragmented_fixtures_shrink_on_compact() {
        for kind in FixtureKind::ALL {
            let fx = fixture(kind);
            let mut buf = fx.fragmented_dtb.clone();
            let before = buf.len();
            let mut fdt = dtoolkit::fdt_mut::FdtMut::new(&mut buf).unwrap();
            fdt.compact();
            assert!(buf.len() < before);
            assert!(Fdt::new(&buf).is_ok());
        }
    }
}
