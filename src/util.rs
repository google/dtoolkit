use core::fmt::{self, Write};

/// Golden-ratio 32-bit multiplicative hash constant (`floor(2^32 / phi)`).
pub(crate) const HASH_MULT: u32 = 0x9e37_79b1;

pub(crate) const fn const_u32(val: usize) -> u32 {
    assert!(val <= u32::MAX as usize);
    #[expect(clippy::cast_possible_truncation, reason = "asserted above")]
    {
        val as u32
    }
}

#[must_use]
pub(crate) fn name_without_address(name: &str) -> &str {
    name.split_once('@').map_or(name, |(base, _)| base)
}

#[must_use]
pub(crate) fn name_without_address_bytes(name: &[u8]) -> &[u8] {
    match name.iter().position(|&b| b == b'@') {
        Some(at) => &name[..at],
        None => name,
    }
}

#[must_use]
pub(crate) fn node_name_bytes_matches(node_name: &[u8], query: &[u8]) -> bool {
    if query.contains(&b'@') {
        node_name == query
    } else {
        name_without_address_bytes(node_name) == query
    }
}

#[must_use]
pub(crate) fn node_name_matches(node_name: &str, query: &str) -> bool {
    node_name_bytes_matches(node_name.as_bytes(), query.as_bytes())
}

/// Iterates `(offset, bytes)` for every NUL-terminated entry in `str_block`.
pub(crate) fn iter_string_block(str_block: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut offset = 0usize;
    str_block
        .split_inclusive(|&b| b == b'\0')
        .filter_map(move |entry| {
            let start = offset;
            offset += entry.len();
            entry.strip_suffix(b"\0").map(|bytes| (start, bytes))
        })
}

/// Finds the byte offset of a NUL-terminated `name` in `str_block`.
#[must_use]
pub(crate) fn find_string_in_block(str_block: &[u8], name: &str) -> Option<usize> {
    // compare raw bytes to avoid decoding UTF-8; unreferenced strings may not
    // be valid UTF-8
    iter_string_block(str_block)
        .find(|&(_, bytes)| bytes == name.as_bytes())
        .map(|(offset, _)| offset)
}

macro_rules! impl_read_only_node_methods {
    (
        node = $node:ty,
        property = $prop:ty,
        properties = $props:ty,
        children = $children:ty $(,)?
    ) => {
        /// Returns the name of this node.
        #[must_use]
        pub fn name(&self) -> &str {
            self.as_read_only().name()
        }

        /// Returns the name of this node without the unit address, if any.
        #[must_use]
        pub fn name_without_address(&self) -> &str {
            self.as_read_only().name_without_address()
        }

        /// Returns the property with the given name, if any.
        #[must_use]
        pub fn property(&self, name: &str) -> Option<$prop> {
            self.as_read_only().property(name)
        }

        /// Returns an iterator over the properties of this node.
        #[must_use]
        pub fn properties(&self) -> $props {
            self.as_read_only().properties()
        }

        /// Returns a child node by its name.
        #[must_use]
        pub fn child(&self, name: &str) -> Option<$node> {
            self.as_read_only().child(name)
        }

        /// Returns an iterator over the children of this node.
        #[must_use]
        pub fn children(&self) -> $children {
            self.as_read_only().children()
        }
    };
}

pub(crate) use impl_read_only_node_methods;

pub(crate) fn write_indent(f: &mut impl Write, indent: usize) -> fmt::Result {
    for _ in 0..indent {
        f.write_char(' ')?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::write_indent;

    #[test]
    fn large_indentation_does_not_panic() {
        let mut output = String::new();
        write_indent(&mut output, usize::from(u16::MAX) + 1).unwrap();
        assert_eq!(output.len(), usize::from(u16::MAX) + 1);
    }
}
