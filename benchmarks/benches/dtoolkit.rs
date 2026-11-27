// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

#[global_allocator]
static ALLOC: divan::AllocProfiler = divan::AllocProfiler::system();

mod parse {
    use divan::counter::BytesCount;
    use divan::{Bencher, black_box};
    use dtoolkit::fdt::Fdt;
    use dtoolkit::model::DeviceTree;
    use dtoolkit_benchmarks::{FixtureKind, fixture};

    #[divan::bench(args = FixtureKind::ALL)]
    fn fdt_new(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| Fdt::new(black_box(&fx.dtb)).unwrap());
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn from_fdt(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| DeviceTree::from_fdt(black_box(&fdt)));
    }
}

mod traverse {
    use divan::counter::BytesCount;
    use divan::{Bencher, black_box};
    use dtoolkit::fdt::{Fdt, FdtEvent, FdtNode};
    use dtoolkit::standard::NodeStandard;
    use dtoolkit::{Node, Property, Tree};
    use dtoolkit_benchmarks::{FixtureKind, fixture};

    fn walk_recursive(node: FdtNode<'_>) -> (usize, usize) {
        let mut nodes = 1usize;
        let mut bytes = 0usize;
        for prop in node.properties() {
            bytes += prop.name().len() + prop.value().len();
        }
        for child in node.children() {
            let (cn, cb) = walk_recursive(child);
            nodes += cn;
            bytes += cb;
        }
        (nodes, bytes)
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn events_walk(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| {
                let mut nodes = 0usize;
                let mut bytes = 0usize;
                for event in black_box(fdt).events() {
                    match event {
                        FdtEvent::BeginNode { name, .. } => {
                            nodes += 1;
                            bytes += name.len();
                        }
                        FdtEvent::Property(prop) => {
                            bytes += prop.name().len() + prop.value().len();
                        }
                        FdtEvent::EndNode { .. } => {}
                    }
                }
                (nodes, bytes)
            });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn children_recursive_walk(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| walk_recursive(black_box(fdt).root()));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn find_node_exact(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher.bench_local(|| black_box(fdt).find_node(black_box(fx.deep_exact_path)));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn find_node_no_addr(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher.bench_local(|| black_box(fdt).find_node(black_box(fx.deep_no_addr_path)));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn find_node_model_exact(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher.bench_local(|| black_box(&fx.tree).find_node(black_box(fx.deep_exact_path)));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn find_node_model_no_addr(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher.bench_local(|| black_box(&fx.tree).find_node(black_box(fx.deep_no_addr_path)));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn node_at_offset_tail(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        bencher.bench_local(|| black_box(fdt).node_at_offset(black_box(fx.tail_offset)));
    }

    #[divan::bench]
    fn standard_reg_ranges(bencher: Bencher) {
        let fx = fixture(FixtureKind::Soc);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        let bus = fdt.find_node("/soc/bus@10000000").unwrap();
        let ctrl = fdt.find_node("/soc/bus@10000000/i2c@0").unwrap();
        bencher.bench_local(|| {
            let mut total = 0u64;
            for range in black_box(bus).ranges().unwrap().unwrap() {
                total = total
                    .wrapping_add(range.child_bus_address::<u64>().unwrap())
                    .wrapping_add(range.parent_bus_address::<u64>().unwrap())
                    .wrapping_add(range.length::<u64>().unwrap());
            }
            for reg in black_box(ctrl).reg().unwrap().unwrap() {
                total = total
                    .wrapping_add(reg.address::<u64>().unwrap())
                    .wrapping_add(reg.size::<u64>().unwrap());
            }
            total
        });
    }
}

mod mutate {
    use std::sync::LazyLock;

    use divan::counter::BytesCount;
    use divan::{Bencher, black_box};
    use dtoolkit::fdt_mut::FdtMut;
    use dtoolkit_benchmarks::{FixtureKind, fixture};

    static MANY_STRINGS_DTB: LazyLock<Vec<u8>> = LazyLock::new(|| {
        const DISTINCT_NAMES: u32 = 2_000;
        let mut fdt = FdtMut::create(Vec::new()).expect("empty FDT creation should succeed");
        {
            let mut root = fdt.root_mut();
            for i in 0..DISTINCT_NAMES {
                let name = format!("vendor,prop-{i:04}");
                root.add_property(&name, i).expect("add property");
            }
            for i in (0..DISTINCT_NAMES).step_by(2) {
                let name = format!("vendor,prop-{i:04}");
                root.remove_property(&name);
            }
        }
        fdt.into_inner()
    });

    #[divan::bench(args = FixtureKind::ALL)]
    fn set_value_same_size(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let mut buf = fx.dtb.clone();
        let mut fdt = FdtMut::new(buf.as_mut_slice()).unwrap();
        let mut node = fdt.find_node_mut("/chosen").unwrap();
        let mut prop = node.property_mut("status").unwrap();
        bencher.bench_local(|| {
            prop.set_value(black_box("fail")).unwrap();
        });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn set_value_grow_slice(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let payload = [b'a'; 128];
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .with_inputs(|| {
                let mut buf = Vec::with_capacity(fx.dtb.len() + 256);
                buf.extend_from_slice(&fx.dtb);
                buf.resize(fx.dtb.len() + 256, 0);
                buf
            })
            .bench_local_values(|mut buf| {
                let mut fdt = FdtMut::new_unchecked(buf.as_mut_slice());
                let mut node = fdt.find_node_mut("/chosen").unwrap();
                let mut prop = node.property_mut("bootargs").unwrap();
                prop.set_value(black_box(payload)).unwrap();
                buf
            });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn add_property_existing_name(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .with_inputs(|| fx.dtb.clone())
            .bench_local_values(|buf| {
                let mut fdt = FdtMut::new_unchecked(buf);
                let mut node = fdt.find_node_mut("/chosen").unwrap();
                node.add_property(black_box("dma-coherent"), black_box(b"".as_slice()))
                    .unwrap();
                fdt
            });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn add_property_new_name(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .with_inputs(|| fx.dtb.clone())
            .bench_local_values(|buf| {
                let mut fdt = FdtMut::new_unchecked(buf);
                let mut node = fdt.find_node_mut("/chosen").unwrap();
                node.add_property(black_box("vendor,bench-prop"), black_box(0xdead_beef_u32))
                    .unwrap();
                fdt
            });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn compact_fragmented(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher
            .counter(BytesCount::of_slice(&fx.fragmented_dtb))
            .with_inputs(|| fx.fragmented_dtb.clone())
            .bench_local_values(|buf| {
                let mut fdt = FdtMut::new_unchecked(buf);
                fdt.compact();
                fdt
            });
    }

    #[divan::bench]
    fn compact_many_strings(bencher: Bencher) {
        let dtb = &*MANY_STRINGS_DTB;
        bencher
            .counter(BytesCount::of_slice(dtb))
            .with_inputs(|| dtb.clone())
            .bench_local_values(|buf| {
                let mut fdt = FdtMut::new_unchecked(buf);
                fdt.compact();
                fdt
            });
    }
}

mod model {
    use std::fmt::Write as _;

    use divan::counter::BytesCount;
    use divan::{Bencher, black_box};
    use dtoolkit::fdt::Fdt;
    use dtoolkit_benchmarks::{FixtureKind, fixture};

    #[divan::bench(args = FixtureKind::ALL)]
    fn to_dtb(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| black_box(&fx.tree).to_dtb());
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn display_fdt(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        let mut out = String::new();
        write!(&mut out, "{fdt}").unwrap();
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| {
                out.clear();
                write!(&mut out, "{}", black_box(fdt)).unwrap();
                out.len()
            });
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn display_device_tree(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let mut out = String::new();
        write!(&mut out, "{}", fx.tree).unwrap();
        bencher
            .counter(BytesCount::of_slice(&fx.dtb))
            .bench_local(|| {
                out.clear();
                write!(&mut out, "{}", black_box(&fx.tree)).unwrap();
                out.len()
            });
    }
}

fn main() {
    divan::main();
}
