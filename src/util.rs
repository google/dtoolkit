use core::fmt::{self, Write};

#[must_use]
pub(crate) fn name_without_address(name: &str) -> &str {
    if let Some((name, _)) = name.split_once('@') {
        name
    } else {
        name
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ChildNameQuery<'a> {
    Exact(&'a str),
    WithoutAddress(&'a str),
}

impl<'a> ChildNameQuery<'a> {
    #[must_use]
    pub(crate) fn new(name: &'a str) -> Self {
        if name.contains('@') {
            Self::Exact(name)
        } else {
            Self::WithoutAddress(name)
        }
    }

    #[inline]
    #[must_use]
    pub(crate) fn matches(self, child_name: &str) -> bool {
        match self {
            Self::Exact(name) => child_name == name,
            Self::WithoutAddress(name) => name_without_address(child_name) == name,
        }
    }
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
