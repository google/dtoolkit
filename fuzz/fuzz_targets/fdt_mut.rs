// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Fuzzer for testing whether arbitrary sequences of `FdtMut` operations panic,
//! leave the buffer as an invalid FDT, or fail to have their expected
//! observable effect.

#![no_main]

use arbitrary::Arbitrary;
use dtoolkit::fdt::{Fdt, FdtNode, FdtOptions};
use dtoolkit::fdt_mut::FdtMut;
use dtoolkit::{Node, Property, Tree};
use libfuzzer_sys::fuzz_target;

static BASE_DTB: &[u8] = include_bytes!("../corpus/parse/all.dtb");
const SPARE_BYTES: usize = 4096;
const PROPERTY_NAMES: [&str; 5] = ["a", "b", "reg", "compatible", "status"];
const NODE_NAMES: [&str; 5] = ["a", "b", "cpus", "memory@0", "soc"];

/// Either one of a small set of common names (so that operations frequently
/// collide with existing items) or an arbitrary string.
#[derive(Arbitrary, Debug)]
enum Name {
    Common(u8),
    Raw(String),
}

impl Name {
    fn as_str<'a>(&'a self, common: &'a [&'static str]) -> &'a str {
        match self {
            Name::Common(i) => common[usize::from(*i) % common.len()],
            Name::Raw(s) => s,
        }
    }
}

/// An operation to apply. Existing nodes, properties and children are always
/// picked by index into the corresponding list, so that operations on existing
/// items are common.
#[derive(Arbitrary, Debug)]
enum Op {
    AddProperty {
        node: u8,
        name: Name,
        value: Vec<u8>,
    },
    SetValue {
        node: u8,
        property: u8,
        value: Vec<u8>,
    },
    RemoveProperty {
        node: u8,
        property: u8,
    },
    AddNode {
        node: u8,
        name: Name,
    },
    RemoveChild {
        node: u8,
        child: u8,
    },
    RemoveNode {
        node: u8,
    },
    Compact,
}

impl Op {
    /// Applies the operation to `fdt` and checks that it had the expected
    /// effect.
    ///
    /// `paths` is the list of the paths of all nodes in `fdt`, and is updated
    /// whenever a node is added or removed.
    fn apply(&self, fdt: &mut FdtMut<&mut [u8]>, paths: &mut Vec<String>) {
        match self {
            Op::AddProperty { node, name, value } => {
                let path = pick_path(paths, *node);
                let name = name.as_str(&PROPERTY_NAMES);
                let Some(mut n) = fdt.find_node_mut(path) else {
                    return;
                };
                let existed = n.property(name).is_some();
                let result = n.add_property(name, value.as_slice()).is_ok();
                if existed {
                    assert!(!result, "adding a duplicate property must fail");
                }
                if result {
                    let p = n.property(name).expect("added property must exist");
                    assert_eq!(p.value(), value.as_slice());
                }
            }
            Op::SetValue {
                node,
                property,
                value,
            } => {
                let path = pick_path(paths, *node);
                let Some(mut n) = fdt.find_node_mut(path) else {
                    return;
                };
                let Some(name) = nth_property_name(&n.as_read_only(), *property) else {
                    return;
                };
                let mut p = n.property_mut(&name).expect("property must exist");
                if p.set_value(value.as_slice()).is_ok() {
                    let p = n.property(&name).expect("property must still exist");
                    assert_eq!(p.value(), value.as_slice());
                }
            }
            Op::RemoveProperty { node, property } => {
                let path = pick_path(paths, *node);
                let Some(mut n) = fdt.find_node_mut(path) else {
                    return;
                };
                let Some(name) = nth_property_name(&n.as_read_only(), *property) else {
                    return;
                };
                assert!(
                    n.remove_property(&name),
                    "existing property must be removed"
                );
                assert!(n.property(&name).is_none());
            }
            Op::AddNode { node, name } => {
                let path = pick_path(paths, *node).to_owned();
                let name = name.as_str(&NODE_NAMES);
                let Some(mut n) = fdt.find_node_mut(&path) else {
                    return;
                };
                let existed = n.child(name).is_some();
                let result = n.add_child(name).is_ok();
                if existed {
                    assert!(!result, "adding a duplicate node must fail");
                }
                if result {
                    assert!(n.child(name).is_some(), "added node must exist");
                    paths.push(join_path(&path, name));
                }
            }
            Op::RemoveChild { node, child } => {
                let path = pick_path(paths, *node).to_owned();
                let Some(mut n) = fdt.find_node_mut(&path) else {
                    return;
                };
                let Some(name) = nth_child_name(&n.as_read_only(), *child) else {
                    return;
                };
                assert!(n.remove_child(&name), "existing child must be removed");
                assert!(!n.children().any(|c| c.name() == name));
                forget_subtree(paths, &join_path(&path, &name));
            }
            Op::RemoveNode { node } => {
                let path = pick_path(paths, *node).to_owned();
                if path == "/" {
                    return; // the root cannot be removed
                }
                let Some(n) = fdt.find_node_mut(&path) else {
                    return;
                };
                n.remove().expect("non-root node must be removable");
                forget_subtree(paths, &path);
            }
            Op::Compact => {
                let old_size = fdt.as_read_only().data().len();
                fdt.compact();
                let new_size = fdt.as_read_only().data().len();
                assert!(
                    new_size <= old_size,
                    "compacting must not increase the FDT size"
                );
                let compacted = fdt.as_read_only().data().to_vec();
                fdt.compact();
                assert_eq!(fdt.as_read_only().data(), compacted);
            }
        }
    }
}

/// Collects the paths of `node` and all of its descendants into `out`.
fn collect_paths(node: &FdtNode, path: &str, out: &mut Vec<String>) {
    out.push(if path.is_empty() {
        "/".to_owned()
    } else {
        path.to_owned()
    });
    for child in node.children() {
        collect_paths(&child, &join_path(path, child.name()), out);
    }
}

/// Returns the path of the child called `name` of the node at `parent`.
fn join_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

/// Forgets `path` and the paths of all of its descendants.
fn forget_subtree(paths: &mut Vec<String>, path: &str) {
    let prefix = format!("{path}/");
    paths.retain(|p| p != path && !p.starts_with(&prefix));
}

/// Picks one of the known node paths by index.
fn pick_path(paths: &[String], index: u8) -> &str {
    &paths[usize::from(index) % paths.len()]
}

/// Returns the name of the property of `node` with the given index (modulo the
/// number of properties), or `None` if it has no properties.
fn nth_property_name(node: &FdtNode, index: u8) -> Option<String> {
    let count = node.properties().count();
    let index = usize::from(index).checked_rem(count)?;
    node.properties().nth(index).map(|p| p.name().to_owned())
}

/// Returns the name of the child of `node` with the given index (modulo the
/// number of children), or `None` if it has no children.
fn nth_child_name(node: &FdtNode, index: u8) -> Option<String> {
    let count = node.children().count();
    let index = usize::from(index).checked_rem(count)?;
    node.children().nth(index).map(|c| c.name().to_owned())
}

fn assert_valid(fdt: &FdtMut<&mut [u8]>) {
    Fdt::with_options(
        fdt.as_read_only().data(),
        FdtOptions::new().max_depth(usize::MAX),
    )
    .expect("FDT must stay valid after every operation");
}

fuzz_target!(|ops: Vec<Op>| {
    let mut buf = BASE_DTB.to_vec();
    buf.resize(BASE_DTB.len() + SPARE_BYTES, 0);
    let mut fdt = FdtMut::new(buf.as_mut_slice()).expect("base DTB is valid");

    // Only computed once; updated by the operations that add or remove nodes.
    let mut paths = Vec::new();
    collect_paths(&fdt.as_read_only().root(), "", &mut paths);

    for op in ops {
        op.apply(&mut fdt, &mut paths);
        assert_valid(&fdt);
    }
});
