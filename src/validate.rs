// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Validation functions for Device Tree node and property names.

const MAX_NAME_LEN: usize = 31;

const VALID_NODE_BYTE: [bool; 256] = {
    let mut table = [false; 256];
    let mut b = 0u8;
    loop {
        table[b as usize] =
            b.is_ascii_alphanumeric() || matches!(b, b',' | b'.' | b'_' | b'+' | b'-');
        if b == u8::MAX {
            break;
        }
        b += 1;
    }
    table
};

const VALID_PROPERTY_BYTE: [bool; 256] = {
    let mut table = VALID_NODE_BYTE;
    // `*` is not allowed by the Devicetree Specification, but is allowed by
    // dtc.
    table[b'*' as usize] = true;
    table[b'?' as usize] = true;
    table[b'#' as usize] = true;
    table
};

/// Validates a node name byte slice according to the Devicetree Specification.
///
/// Every valid byte is ASCII, so a `true` return implies the slice is also
/// valid UTF-8. If `strict_length` is `true`, the node name (before `@`) must
/// not exceed 31 bytes.
pub(crate) fn is_valid_node_name_bytes(name: &[u8], strict_length: bool) -> bool {
    let (node_name, unit_address) = match name.iter().position(|&b| b == b'@') {
        Some(at) => (&name[..at], Some(&name[at + 1..])),
        None => (name, None),
    };

    if node_name.is_empty() || (strict_length && node_name.len() > MAX_NAME_LEN) {
        return false;
    }

    if !node_name.iter().all(|&b| VALID_NODE_BYTE[b as usize]) {
        return false;
    }

    // because `@` is not in VALID_NODE_BYTE, this also rejects multiple `@`
    if let Some(addr) = unit_address
        && (addr.is_empty() || !addr.iter().all(|&b| VALID_NODE_BYTE[b as usize]))
    {
        return false;
    }

    true
}

/// Validates a node name according to the Devicetree Specification.
///
/// If `strict_length` is `true`, the node name (before `@`) must not exceed 31
/// characters.
///
/// Returns `true` if valid, `false` otherwise.
pub(crate) fn is_valid_node_name(name: &str, strict_length: bool) -> bool {
    is_valid_node_name_bytes(name.as_bytes(), strict_length)
}

/// Validates a property name byte slice according to `dtc`'s non-strict rules
/// (`[a-zA-Z0-9,._+*#?-]+`).
///
/// Every valid byte is ASCII, so a `true` return implies the slice is also
/// valid UTF-8. If `strict_length` is `true`, the property name must not exceed
/// 31 bytes.
pub(crate) fn is_valid_property_name_bytes(name: &[u8], strict_length: bool) -> bool {
    if name.is_empty() || (strict_length && name.len() > MAX_NAME_LEN) {
        return false;
    }

    name.iter().all(|&b| VALID_PROPERTY_BYTE[b as usize])
}

/// Validates a property name according to `dtc`'s non-strict rules
/// (`[a-zA-Z0-9,._+*#?-]+`).
///
/// If `strict_length` is `true`, the property name must not exceed 31
/// characters.
///
/// Returns `true` if valid, `false` otherwise.
pub(crate) fn is_valid_property_name(name: &str, strict_length: bool) -> bool {
    is_valid_property_name_bytes(name.as_bytes(), strict_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_node_names() {
        assert!(is_valid_node_name("cpu", true));
        assert!(is_valid_node_name("cpu@0", true));
        assert!(is_valid_node_name("memory@10000000", true));
        assert!(is_valid_node_name("serial@3f201000", true));
        assert!(is_valid_node_name("a,b.c_d+e-f", true));
        assert!(is_valid_node_name(
            "this-is-a-very-long-node-name-that-exceeds-thirty-one-characters",
            false
        ));
    }

    #[test]
    fn invalid_node_names() {
        assert!(!is_valid_node_name("", false)); // empty
        assert!(!is_valid_node_name("cpu@0@1", false)); // Too many '@'
        assert!(!is_valid_node_name("cpu@", false)); // Empty unit address
        assert!(!is_valid_node_name("@0", false)); // Empty node name
        assert!(!is_valid_node_name("cpu name", false)); // Invalid space
        assert!(!is_valid_node_name("cpu#name", false)); // Invalid '#'
        assert!(!is_valid_node_name("cpu*name", false)); // Invalid '*'
        assert!(!is_valid_node_name("cpu?name", false)); // Invalid '?'
        assert!(!is_valid_node_name(
            "this-is-a-very-long-node-name-that-exceeds-thirty-one-characters",
            true
        )); // > 31 chars
    }

    #[test]
    fn valid_property_names() {
        assert!(is_valid_property_name("reg", true));
        assert!(is_valid_property_name("#address-cells", true));
        assert!(is_valid_property_name("device_type", true));
        assert!(is_valid_property_name("compatible", true));
        assert!(is_valid_property_name("a,b.c_d+e*f-g?#", true));
        assert!(is_valid_property_name(
            "snps,dis-u2-freeclk-exists-quirk",
            false
        ));
    }

    #[test]
    fn invalid_property_names() {
        assert!(!is_valid_property_name("", false)); // Empty
        assert!(!is_valid_property_name("my prop", false)); // Invalid space
        assert!(!is_valid_property_name("my@prop", false)); // Invalid '@'
        assert!(!is_valid_property_name(
            "this-is-a-very-long-property-name-that-exceeds-thirty-one-characters",
            true
        )); // > 31 chars
    }
}
