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
    use dtoolkit::model::DeviceTree;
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
    fn model_find_node_exact(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        let tree = DeviceTree::from_fdt(&fdt);
        bencher.bench_local(|| black_box(&tree).find_node(black_box(fx.deep_exact_path)));
    }

    #[divan::bench(args = FixtureKind::ALL)]
    fn model_find_node_no_addr(bencher: Bencher, kind: FixtureKind) {
        let fx = fixture(kind);
        let fdt = Fdt::new(&fx.dtb).unwrap();
        let tree = DeviceTree::from_fdt(&fdt);
        bencher.bench_local(|| black_box(&tree).find_node(black_box(fx.deep_no_addr_path)));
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

fn main() {
    divan::main();
}
