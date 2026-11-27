// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Implementation of applying the Device Tree Overlays (DTBO).

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::error::OverlayError;
use crate::fdt::Fdt;
use crate::model::{DeviceTree, DeviceTreeNode, DeviceTreeNodeRef, DeviceTreeProperty};
use crate::overlay::{
    FixupLocation, Fragment, FragmentTarget, NODE_FIXUPS, NODE_LOCAL_FIXUPS, NODE_SYMBOLS, Overlay,
    PHANDLE_PROPS, get_phandle,
};
use crate::{Node, Property};

/// A utility struct for applying device tree overlays efficiently.
///
/// It caches phandle mappings to avoid repeatedly traversing the entire base
/// tree.
#[derive(Debug)]
pub struct OverlayApplier<'a> {
    base: &'a mut DeviceTree,
    phandles: BTreeMap<u32, String>,
    max_phandle: u32,
}

impl<'a> OverlayApplier<'a> {
    /// Creates a new `OverlayApplier` for the given base device tree.
    pub fn new(base: &'a mut DeviceTree) -> Self {
        let mut phandles = BTreeMap::new();
        let mut max_ph = 0;
        let mut current_path = String::new();
        Self::build_cache(&base.root, &mut current_path, &mut phandles, &mut max_ph);
        Self {
            base,
            phandles,
            max_phandle: max_ph,
        }
    }

    fn build_cache(
        node: &DeviceTreeNode,
        current_path: &mut String,
        phandles: &mut BTreeMap<u32, String>,
        max_ph: &mut u32,
    ) {
        if let Some(p) = get_phandle(node.as_read_only()) {
            *max_ph = (*max_ph).max(p);
            let p_str = if current_path.is_empty() {
                "/".to_string()
            } else {
                current_path.clone()
            };
            phandles.insert(p, p_str);
        }
        for child in node.children.values() {
            let old_len = current_path.len();
            if !current_path.ends_with('/') {
                current_path.push('/');
            }
            current_path.push_str(child.name());
            Self::build_cache(child, current_path, phandles, max_ph);
            current_path.truncate(old_len);
        }
    }

    /// Applies a read-only Device Tree Overlay ([`Fdt`]) to the base
    /// [`DeviceTree`].
    ///
    /// # Errors
    ///
    /// Returns an error when applying the overlay fails because of a malformed
    /// overlay data.
    pub fn apply_overlay(&mut self, overlay: &Fdt<'_>) -> Result<(), OverlayError> {
        let overlay_tree = DeviceTree::from_fdt(overlay);
        self.apply_overlay_tree(overlay_tree)
    }

    /// Applies an in-memory Device Tree Overlay ([`DeviceTree`]) to the base
    /// [`DeviceTree`].
    ///
    /// # Errors
    ///
    /// Returns an error when applying the overlay fails because of a malformed
    /// overlay data.
    pub fn apply_overlay_tree(&mut self, mut overlay: DeviceTree) -> Result<(), OverlayError> {
        relocate_local_phandles(&mut overlay, &mut self.max_phandle)?;
        resolve_external_fixups(
            self.base,
            &mut overlay,
            &mut self.max_phandle,
            &mut self.phandles,
        )?;

        let overlay_view = Overlay {
            node: overlay.root(),
        };
        let mut fragment_targets = Vec::new();

        for frag in overlay_view.fragments() {
            let frag_name = frag.name().to_string();
            let target_path = self.resolve_fragment_target_path(frag)?;
            fragment_targets.push((frag_name, target_path));
        }

        if let Some(symbols_node) = overlay.root.remove_child(NODE_SYMBOLS) {
            let base_symbols = if let Some(base_symbols) = self.base.root.child_mut(NODE_SYMBOLS) {
                base_symbols
            } else {
                self.base
                    .root
                    .add_child_mut(DeviceTreeNode::new(NODE_SYMBOLS)?)
            };

            for sym_prop in symbols_node.properties() {
                Self::rewrite_symbol(&fragment_targets, base_symbols, sym_prop)?;
            }
        }

        for (frag_name, target_path) in &fragment_targets {
            self.merge_fragment(&mut overlay, frag_name, target_path)?;
        }

        Ok(())
    }

    /// Rewrites a symbol defined in the overlay to the base DT.
    fn rewrite_symbol(
        fragment_targets: &[(String, String)],
        base_symbols: &mut DeviceTreeNode,
        sym_prop: &DeviceTreeProperty,
    ) -> Result<(), OverlayError> {
        let sym_val = sym_prop.value();
        let sym_bytes = sym_val.strip_suffix(b"\0").unwrap_or(sym_val);
        let mut new_val_str: Vec<u8> = Vec::new();

        for (frag_name, target_path) in fragment_targets {
            // symbols referring to /fragment@.../__overlay__/<node> should be
            // rewritten to just /<node>
            if let Some(subpath) = sym_bytes
                .strip_prefix(b"/")
                .and_then(|s| s.strip_prefix(frag_name.as_bytes()))
                .and_then(|s| s.strip_prefix(b"/__overlay__"))
                .filter(|s| s.is_empty() || s.starts_with(b"/"))
            {
                if target_path == "/" {
                    if subpath.is_empty() {
                        new_val_str.push(b'/');
                    } else {
                        new_val_str.extend_from_slice(subpath);
                    }
                } else {
                    new_val_str.extend_from_slice(target_path.as_bytes());
                    new_val_str.extend_from_slice(subpath);
                }
                break;
            }
        }

        if new_val_str.is_empty() {
            // use the original symbol path if the overlay symbol didn't point
            // to a fragment inside the overlay
            new_val_str.extend_from_slice(sym_val);
        }

        if !new_val_str.ends_with(b"\0") {
            new_val_str.push(b'\0');
        }

        base_symbols.add_property(DeviceTreeProperty::new(sym_prop.name(), new_val_str)?);

        Ok(())
    }

    fn resolve_fragment_target_path(
        &self,
        fragment: Fragment<DeviceTreeNodeRef<'_>>,
    ) -> Result<String, OverlayError> {
        match fragment.target()? {
            FragmentTarget::Phandle(phandle) => {
                if let Some(path) = self.phandles.get(&phandle) {
                    Ok(path.clone())
                } else {
                    Err(OverlayError::TargetNotFound(format!(
                        "phandle 0x{phandle:x}"
                    )))
                }
            }
            FragmentTarget::Path(path) => {
                if path.starts_with('/') {
                    self.base
                        .find_node(path)
                        .map(|_| path.to_string())
                        .ok_or_else(|| OverlayError::TargetNotFound(path.to_string()))
                } else {
                    if let Some(sym_node) = self.base.root.child(NODE_SYMBOLS)
                        && let Some(sym_prop) = sym_node.property(path)
                    {
                        let abs_path = sym_prop.value_as::<&str>()?;
                        return Ok(abs_path.to_string());
                    }
                    if let Some(aliases_node) = self.base.root.child("aliases")
                        && let Some(alias_prop) = aliases_node.property(path)
                    {
                        let abs_path = alias_prop.value_as::<&str>()?;
                        return Ok(abs_path.to_string());
                    }
                    Err(OverlayError::TargetNotFound(path.to_string()))
                }
            }
        }
    }

    fn merge_fragment(
        &mut self,
        overlay: &mut DeviceTree,
        frag_name: &str,
        target_path: &str,
    ) -> Result<(), OverlayError> {
        if let Some(mut frag_node) = overlay.root.remove_child(frag_name)
            && let Some(overlay_subnode) = frag_node.remove_child("__overlay__")
        {
            let target_node = self
                .base
                .find_node_mut(target_path)
                .ok_or_else(|| OverlayError::TargetNotFound(target_path.to_owned()))?;
            merge_node(
                target_node,
                overlay_subnode,
                target_path,
                &mut self.phandles,
                &mut self.max_phandle,
            );
        }

        Ok(())
    }
}

fn merge_node(
    target: &mut DeviceTreeNode,
    overlay: DeviceTreeNode,
    current_path: &str,
    phandles: &mut BTreeMap<u32, String>,
    max_phandle: &mut u32,
) {
    let old_phandle = get_phandle(target.as_read_only());
    for (_, prop) in overlay.properties {
        target.add_property(prop);
    }
    let new_phandle = get_phandle(target.as_read_only());
    if new_phandle != old_phandle {
        if let Some(old) = old_phandle
            && phandles.get(&old).is_some_and(|p| p == current_path)
        {
            phandles.remove(&old);
        }
        if let Some(p) = new_phandle {
            *max_phandle = (*max_phandle).max(p);
            phandles.insert(p, current_path.to_owned());
        }
    }
    for (child_name, child) in overlay.children {
        let child_path = if current_path == "/" {
            format!("/{child_name}")
        } else {
            format!("{current_path}/{child_name}")
        };

        if let Some(target_child) = target.child_mut(&child_name) {
            merge_node(target_child, child, &child_path, phandles, max_phandle);
        } else {
            // update phandles cache for the new sub-tree being attached
            let mut tree_path = child_path.clone();
            update_phandles_recursive(&child, &mut tree_path, phandles, max_phandle);
            target.add_child(child);
        }
    }
}

fn update_phandles_recursive(
    node: &DeviceTreeNode,
    current_path: &mut String,
    phandles: &mut BTreeMap<u32, String>,
    max_ph: &mut u32,
) {
    if let Some(p) = get_phandle(node.as_read_only()) {
        *max_ph = (*max_ph).max(p);
        phandles.insert(p, current_path.clone());
    }
    for child in node.children.values() {
        let old_len = current_path.len();
        if !current_path.ends_with('/') {
            current_path.push('/');
        }
        current_path.push_str(child.name());
        update_phandles_recursive(child, current_path, phandles, max_ph);
        current_path.truncate(old_len);
    }
}

/// Adds `*max_phandle` to all phandle properties in `overlay` (excluding
/// metadata subtrees) and advances `*max_phandle` past every relocated phandle
/// so subsequently synthesized phandles cannot collide.
fn relocate_local_phandles(
    overlay: &mut DeviceTree,
    max_phandle: &mut u32,
) -> Result<(), OverlayError> {
    let phandle_offset = *max_phandle;

    offset_own_phandles(&mut overlay.root, phandle_offset, max_phandle)?;
    for child in overlay.root.children_mut() {
        if !matches!(child.name(), NODE_SYMBOLS | NODE_FIXUPS | NODE_LOCAL_FIXUPS) {
            offset_node_phandles(child, phandle_offset, max_phandle)?;
        }
    }

    if let Some(fixup_node) = overlay.root.remove_child(NODE_LOCAL_FIXUPS)
        && phandle_offset != 0
    {
        update_local_references(&mut overlay.root, &fixup_node, phandle_offset)?;
    }

    Ok(())
}

fn offset_own_phandles(
    node: &mut DeviceTreeNode,
    offset: u32,
    max_phandle: &mut u32,
) -> Result<(), OverlayError> {
    for prop_name in PHANDLE_PROPS {
        if let Some(prop) = node.property_mut(prop_name)
            && let Ok(val) = prop.value_as::<u32>()
        {
            if offset == 0 {
                if val != 0 && val != u32::MAX {
                    *max_phandle = (*max_phandle).max(val);
                }
            } else {
                let new_val = val
                    .checked_add(offset)
                    .filter(|x| *x != 0 && *x != u32::MAX)
                    .ok_or(OverlayError::PhandleOverflow)?;
                prop.set_value(new_val.to_be_bytes().to_vec());
                *max_phandle = (*max_phandle).max(new_val);
            }
        }
    }
    Ok(())
}

/// Adds `offset` to all phandle properties in `node` and its descendants,
/// tracking the maximum relocated value in `max_phandle`.
fn offset_node_phandles(
    node: &mut DeviceTreeNode,
    offset: u32,
    max_phandle: &mut u32,
) -> Result<(), OverlayError> {
    offset_own_phandles(node, offset, max_phandle)?;
    for child in node.children_mut() {
        offset_node_phandles(child, offset, max_phandle)?;
    }
    Ok(())
}

const OFFSET_LEN: usize = size_of::<u32>();

fn update_local_references(
    target_node: &mut DeviceTreeNode,
    fixup_node: &DeviceTreeNode,
    offset: u32,
) -> Result<(), OverlayError> {
    for fixup_prop in fixup_node.properties() {
        let prop_name = fixup_prop.name();
        let target_prop =
            target_node
                .property_mut(prop_name)
                .ok_or_else(|| OverlayError::InvalidLocalFixup {
                    prop: prop_name.to_string(),
                    offset: 0,
                })?;

        let fixup_val = fixup_prop.value();
        if fixup_val.len() % OFFSET_LEN != 0 {
            return Err(OverlayError::InvalidLocalFixup {
                prop: prop_name.to_string(),
                offset: 0,
            });
        }

        let mut new_value = target_prop.value().to_owned();
        for chunk in fixup_val.as_chunks::<OFFSET_LEN>().0 {
            let ref_offset = u32::from_be_bytes(*chunk) as usize;
            let end_offset = ref_offset.checked_add(OFFSET_LEN).ok_or_else(|| {
                OverlayError::InvalidLocalFixup {
                    prop: prop_name.to_string(),
                    offset: ref_offset,
                }
            })?;
            if end_offset > new_value.len() {
                return Err(OverlayError::InvalidLocalFixup {
                    prop: prop_name.to_string(),
                    offset: ref_offset,
                });
            }
            let phandle_bytes = &new_value[ref_offset..end_offset];
            let old_phandle = u32::from_be_bytes(phandle_bytes.try_into().map_err(|_| {
                OverlayError::MalformedData("overlay inner slice length mismatch".to_string())
            })?);
            let new_phandle = old_phandle
                .checked_add(offset)
                .filter(|&v| v != u32::MAX)
                .ok_or(OverlayError::PhandleOverflow)?;
            new_value[ref_offset..ref_offset + 4].copy_from_slice(&new_phandle.to_be_bytes());
        }
        target_prop.set_value(new_value);
    }

    for fixup_child in fixup_node.children.values() {
        let child_name = fixup_child.name();
        let target_child =
            target_node
                .child_mut(child_name)
                .ok_or_else(|| OverlayError::InvalidLocalFixup {
                    prop: child_name.to_string(),
                    offset: 0,
                })?;
        update_local_references(target_child, fixup_child, offset)?;
    }

    Ok(())
}

/// Resolves external symbol fixups (`/__fixups__`) in `overlay` against `base`
/// tree symbols, allocating new phandles in `base` if needed starting from
/// `max_phandle`.
fn resolve_external_fixups(
    base: &mut DeviceTree,
    overlay: &mut DeviceTree,
    max_phandle: &mut u32,
    phandles_cache: &mut BTreeMap<u32, String>,
) -> Result<(), OverlayError> {
    let Some(fixup_node) = overlay.root.remove_child(NODE_FIXUPS) else {
        return Ok(());
    };

    for fixup_prop in fixup_node.properties() {
        let symbol_name = fixup_prop.name();

        let target_path = base
            .root
            .child(NODE_SYMBOLS)
            .and_then(|sym| sym.property(symbol_name))
            .ok_or_else(|| OverlayError::UnresolvedSymbol(symbol_name.to_string()))?
            .value_as::<&str>()
            .map_err(|_| OverlayError::UnresolvedSymbol(symbol_name.to_string()))?
            .to_string();

        let target_node = base
            .find_node_mut(&target_path)
            .ok_or_else(|| OverlayError::TargetNotFound(target_path.clone()))?;

        let phandle = if let Some(p) = get_phandle(target_node.as_read_only()) {
            p
        } else {
            *max_phandle = max_phandle
                .checked_add(1)
                .filter(|&v| v != u32::MAX)
                .ok_or(OverlayError::PhandleOverflow)?;
            let new_p = *max_phandle;
            target_node.add_property(DeviceTreeProperty::new(
                "phandle",
                new_p.to_be_bytes().to_vec(),
            )?);
            phandles_cache.insert(new_p, target_path.clone());
            new_p
        };

        for loc_str in fixup_prop.value_as::<crate::values::FdtStringListIterator>()? {
            let loc = FixupLocation::parse(loc_str)?;
            let overlay_node = overlay
                .find_node_mut(loc.node_path)
                .ok_or(OverlayError::InvalidFixupLocation)?;
            let target_prop = overlay_node
                .property_mut(loc.property_name)
                .ok_or(OverlayError::InvalidFixupLocation)?;
            let end_offset = loc
                .offset
                .checked_add(4)
                .ok_or(OverlayError::InvalidFixupLocation)?;
            if end_offset > target_prop.value().len() {
                return Err(OverlayError::InvalidFixupLocation);
            }
            let mut new_value = target_prop.value().to_owned();
            new_value[loc.offset..end_offset].copy_from_slice(&phandle.to_be_bytes());
            target_prop.set_value(new_value);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::model::{DeviceTreeNode, DeviceTreeProperty};

    #[test]
    fn merge_node_works() {
        let mut target = DeviceTreeNode::builder("target")
            .unwrap()
            .property(DeviceTreeProperty::new("a", vec![1u8]).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(DeviceTreeProperty::new("c", vec![3u8]).unwrap())
                    .build(),
            )
            .build();

        let overlay = DeviceTreeNode::builder("overlay")
            .unwrap()
            .property(DeviceTreeProperty::new("b", vec![4u8]).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(DeviceTreeProperty::new("d", vec![5u8]).unwrap())
                    .build(),
            )
            .child(
                DeviceTreeNode::builder("new_child")
                    .unwrap()
                    .property(DeviceTreeProperty::new("e", vec![6u8]).unwrap())
                    .build(),
            )
            .build();

        let current_path = "/target".to_string();
        let mut phandles = BTreeMap::new();
        let mut max_phandle = 0;
        merge_node(
            &mut target,
            overlay,
            &current_path,
            &mut phandles,
            &mut max_phandle,
        );

        let expected = DeviceTreeNode::builder("target")
            .unwrap()
            .property(DeviceTreeProperty::new("a", vec![1u8]).unwrap())
            .property(DeviceTreeProperty::new("b", vec![4u8]).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(DeviceTreeProperty::new("c", vec![3u8]).unwrap())
                    .property(DeviceTreeProperty::new("d", vec![5u8]).unwrap())
                    .build(),
            )
            .child(
                DeviceTreeNode::builder("new_child")
                    .unwrap()
                    .property(DeviceTreeProperty::new("e", vec![6u8]).unwrap())
                    .build(),
            )
            .build();

        assert_eq!(target, expected);
    }

    #[test]
    fn update_phandles_recursive_works() {
        let node = DeviceTreeNode::builder("root")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 42u32.to_be_bytes().to_vec()).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(
                        DeviceTreeProperty::new("phandle", 43u32.to_be_bytes().to_vec()).unwrap(),
                    )
                    .child(
                        DeviceTreeNode::builder("grandchild")
                            .unwrap()
                            .property(
                                DeviceTreeProperty::new("phandle", 100u32.to_be_bytes().to_vec())
                                    .unwrap(),
                            )
                            .build(),
                    )
                    .build(),
            )
            .build();

        let mut current_path = "/root".to_string();
        let mut phandles = BTreeMap::new();
        let mut max_ph = 0;

        update_phandles_recursive(&node, &mut current_path, &mut phandles, &mut max_ph);

        assert_eq!(max_ph, 100);
        assert_eq!(phandles.len(), 3);
        assert_eq!(phandles.get(&42).unwrap(), "/root");
        assert_eq!(phandles.get(&43).unwrap(), "/root/child");
        assert_eq!(phandles.get(&100).unwrap(), "/root/child/grandchild");
    }

    #[test]
    fn offset_node_phandles_works() {
        let mut node = DeviceTreeNode::builder("root")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 42u32.to_be_bytes().to_vec()).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(
                        DeviceTreeProperty::new("linux,phandle", 43u32.to_be_bytes().to_vec())
                            .unwrap(),
                    )
                    .build(),
            )
            .build();

        let mut max_ph = 0;
        offset_node_phandles(&mut node, 100, &mut max_ph).unwrap();
        assert_eq!(max_ph, 143);

        let expected = DeviceTreeNode::builder("root")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 142u32.to_be_bytes().to_vec()).unwrap())
            .child(
                DeviceTreeNode::builder("child")
                    .unwrap()
                    .property(
                        DeviceTreeProperty::new("linux,phandle", 143u32.to_be_bytes().to_vec())
                            .unwrap(),
                    )
                    .build(),
            )
            .build();

        assert_eq!(node, expected);
    }

    #[test]
    fn offset_node_phandles_overflow() {
        let mut node = DeviceTreeNode::builder("root")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 42u32.to_be_bytes().to_vec()).unwrap())
            .build();

        let mut max_ph = 0;
        offset_node_phandles(&mut node, 100, &mut max_ph).unwrap();

        // Test overflow
        let result = offset_node_phandles(&mut node, u32::MAX - 100, &mut max_ph);
        assert!(matches!(result, Err(OverlayError::PhandleOverflow)));
    }

    #[test]
    fn relocate_local_phandles_skips_metadata_nodes() {
        let mut overlay = DeviceTree::new();
        overlay.root.add_child(
            DeviceTreeNode::builder(NODE_SYMBOLS)
                .unwrap()
                // a 4-byte string property ("/a\0\0") named "phandle" in
                // __symbols__ must not be treated as a u32 phandle
                .property(DeviceTreeProperty::new("phandle", b"/a\0\0".to_vec()).unwrap())
                .build(),
        );

        let mut max_ph = 10;
        relocate_local_phandles(&mut overlay, &mut max_ph).unwrap();
        assert_eq!(
            overlay
                .root
                .child(NODE_SYMBOLS)
                .unwrap()
                .property("phandle")
                .unwrap()
                .value(),
            b"/a\0\0"
        );
    }

    #[test]
    fn relocate_local_phandles_offsets_overlay_root_phandle() {
        let mut overlay = DeviceTree::new();
        overlay
            .root
            .add_property(DeviceTreeProperty::new("phandle", 1u32).unwrap());
        overlay
            .root
            .add_property(DeviceTreeProperty::new("self-ref", 1u32).unwrap());
        overlay.root.add_child(
            DeviceTreeNode::builder(NODE_LOCAL_FIXUPS)
                .unwrap()
                .property(DeviceTreeProperty::new("self-ref", 0u32).unwrap())
                .build(),
        );

        let mut max_ph = 10;
        relocate_local_phandles(&mut overlay, &mut max_ph).unwrap();
        assert_eq!(max_ph, 11);
        assert_eq!(
            overlay
                .root
                .property("phandle")
                .unwrap()
                .value_as::<u32>()
                .unwrap(),
            11
        );
        assert_eq!(
            overlay
                .root
                .property("self-ref")
                .unwrap()
                .value_as::<u32>()
                .unwrap(),
            11
        );
    }

    #[test]
    fn synthesized_phandle_does_not_collide_with_relocated_overlay_phandle() {
        let mut base = DeviceTree::new();
        base.root.add_child(
            DeviceTreeNode::builder("a")
                .unwrap()
                .property(DeviceTreeProperty::new("phandle", 5u32).unwrap())
                .build(),
        );
        base.root.add_child(DeviceTreeNode::new("bar").unwrap());
        base.root.add_child(
            DeviceTreeNode::builder(NODE_SYMBOLS)
                .unwrap()
                .property(DeviceTreeProperty::new("foo", "/bar").unwrap())
                .build(),
        );

        let mut overlay = DeviceTree::new();
        overlay.root.add_child(
            DeviceTreeNode::builder("fragment@0")
                .unwrap()
                .property(DeviceTreeProperty::new("target-path", "/").unwrap())
                .child(
                    DeviceTreeNode::builder("__overlay__")
                        .unwrap()
                        .child(
                            DeviceTreeNode::builder("node")
                                .unwrap()
                                .property(DeviceTreeProperty::new("phandle", 1u32).unwrap())
                                .property(DeviceTreeProperty::new("ref", 0u32).unwrap())
                                .build(),
                        )
                        .build(),
                )
                .build(),
        );
        overlay.root.add_child(
            DeviceTreeNode::builder(NODE_FIXUPS)
                .unwrap()
                .property(
                    DeviceTreeProperty::new("foo", "/fragment@0/__overlay__/node:ref:0").unwrap(),
                )
                .build(),
        );

        OverlayApplier::new(&mut base)
            .apply_overlay_tree(overlay)
            .unwrap();

        let bar_ph = base
            .find_node("/bar")
            .unwrap()
            .property("phandle")
            .unwrap()
            .value_as::<u32>()
            .unwrap();
        let node = base.find_node("/node").unwrap();
        let node_ph = node.property("phandle").unwrap().value_as::<u32>().unwrap();
        let node_ref = node.property("ref").unwrap().value_as::<u32>().unwrap();

        assert_eq!(node_ph, 6);
        assert_ne!(bar_ph, node_ph);
        assert_eq!(node_ref, bar_ph);
    }

    #[test]
    fn rewrite_symbol_handles_root_target_and_boundary() {
        let targets = vec![("fragment@0".to_string(), "/".to_string())];
        let mut base_symbols = DeviceTreeNode::new(NODE_SYMBOLS).unwrap();

        let root_sym =
            DeviceTreeProperty::new("root_sym", b"/fragment@0/__overlay__\0".to_vec()).unwrap();
        OverlayApplier::rewrite_symbol(&targets, &mut base_symbols, &root_sym).unwrap();
        assert_eq!(
            base_symbols
                .property("root_sym")
                .unwrap()
                .value_as::<&str>()
                .unwrap(),
            "/"
        );

        let child_sym =
            DeviceTreeProperty::new("child_sym", b"/fragment@0/__overlay__/dev\0".to_vec())
                .unwrap();
        OverlayApplier::rewrite_symbol(&targets, &mut base_symbols, &child_sym).unwrap();
        assert_eq!(
            base_symbols
                .property("child_sym")
                .unwrap()
                .value_as::<&str>()
                .unwrap(),
            "/dev"
        );

        let non_matching =
            DeviceTreeProperty::new("other", b"/fragment@0/__overlay__extra\0".to_vec()).unwrap();
        OverlayApplier::rewrite_symbol(&targets, &mut base_symbols, &non_matching).unwrap();
        assert_eq!(
            base_symbols
                .property("other")
                .unwrap()
                .value_as::<&str>()
                .unwrap(),
            "/fragment@0/__overlay__extra"
        );
    }

    #[test]
    fn merge_node_updates_phandle_cache_on_existing_node() {
        let mut target = DeviceTreeNode::builder("soc")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 5u32.to_be_bytes().to_vec()).unwrap())
            .build();
        let overlay = DeviceTreeNode::builder("__overlay__")
            .unwrap()
            .property(DeviceTreeProperty::new("phandle", 12u32.to_be_bytes().to_vec()).unwrap())
            .build();

        let mut phandles = BTreeMap::from([(5u32, "/soc".to_string())]);
        let mut max_phandle = 5;
        merge_node(
            &mut target,
            overlay,
            "/soc",
            &mut phandles,
            &mut max_phandle,
        );

        assert_eq!(max_phandle, 12);
        assert!(!phandles.contains_key(&5));
        assert_eq!(phandles.get(&12).map(String::as_str), Some("/soc"));
    }
}
