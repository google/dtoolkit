# dtoolkit

[![Rust CI](https://github.com/google/dtoolkit/actions/workflows/rust.yml/badge.svg)](https://github.com/google/dtoolkit/actions/workflows/rust.yml)
[![crates.io](https://img.shields.io/crates/v/dtoolkit.svg)](https://crates.io/crates/dtoolkit)
[![Documentation](https://docs.rs/dtoolkit/badge.svg)](https://docs.rs/dtoolkit)
[![codecov](https://codecov.io/gh/google/dtoolkit/graph/badge.svg)](https://codecov.io/gh/google/dtoolkit)
[![License](https://img.shields.io/crates/l/dtoolkit.svg)](#license)
[![MSRV](https://img.shields.io/crates/msrv/dtoolkit.svg)](Cargo.toml)

A pure-Rust, `#![no_std]` library for parsing, editing in place, and applying
overlays to Flattened Device Tree (FDT/DTB) blobs. Useful in bootloaders,
firmware, OS kernels, VMMs, or anywhere you'd rather not link `libfdt`.

What's included:

- Parsing, editing, and creating DTBs in place without memory allocation.
- A sequential writer (`FdtWriter`) for building DTBs from scratch without
  memory allocation.
- Full up-front validation with configurable limits for untrusted inputs.
- Typed helpers for standard device tree nodes and properties.
- An optional in-memory tree representation for heavier edits and DTB
  serialization.
- Inspecting and applying device tree overlays.
- Outputting device trees in DTS source format.
- Support for 32-bit and 64-bit targets.
- `#![deny(unsafe_code)]` across the crate, with documented `unsafe` only in
  the raw pointer constructors (see the
  [unsafe code policy](CONTRIBUTING.md#unsafe-code-policy)).
- Tested with Miri on 32-bit and 64-bit targets, and fuzzed daily in CI.

`dtoolkit` aims to comply with the
[Devicetree specification](https://www.devicetree.org/specifications/). In
practice `libfdt` sometimes diverges from the specification. Unintended
differences from either are treated as bugs, and where the two disagree, the
goal is to offer options to choose the desired behavior.

## APIs

| Type | Feature | `alloc` | Purpose |
| --- | --- | --- | --- |
| `Fdt` | default | No | Zero-copy read-only parsing and traversal |
| `FdtMut` | default | No | In-place editing and creating DTBs in a buffer |
| `FdtWriter` | default | No | Sequential single-pass DTB builder |
| `DeviceTree` | `write` | Yes | Owned in-memory tree for heavy edits and overlays |

## Getting Started

```sh
cargo add dtoolkit
cargo add dtoolkit --features write,overlay  # for DeviceTree and overlays
```

### Read-only parsing

```rust
use dtoolkit::error::{FdtParseError, PropertyError};
use dtoolkit::fdt::{Fdt, FdtOptions};
use dtoolkit::standard::TreeStandard;
use dtoolkit::{Node, Property, Tree};

fn parse_untrusted(dtb: &[u8]) -> Result<Fdt<'_>, FdtParseError> {
    let options = FdtOptions::new().max_size(1024 * 1024).max_depth(32);
    Fdt::with_options(dtb, options)
    // or use Fdt::new(dtb) for default validation options
}

fn read_bootargs(fdt: Fdt<'_>) -> Result<Option<&str>, PropertyError> {
    match fdt.chosen() {
        Some(chosen) => chosen.bootargs(),
        None => Ok(None),
    }
}

fn ethernet_mac(fdt: Fdt<'_>) -> Result<Option<[u8; 6]>, PropertyError> {
    if let Some(eth) = fdt.find_node("/soc/ethernet")
        && let Some(prop) = eth.property("local-mac-address")
    {
        return Ok(Some(prop.value_as()?));
    }
    Ok(None)
}
```

If firmware passes you a raw `*const u8`, use `Fdt::from_raw` or
`Fdt::from_raw_with_options`.

### In-place editing

```rust
use dtoolkit::error::FdtMutError;
use dtoolkit::fdt_mut::{FdtBuffer, FdtMut};

fn patch_chosen(
    fdt: &mut FdtMut<impl FdtBuffer>,
    bootargs: &str,
) -> Result<(), FdtMutError> {
    if let Some(mut chosen) = fdt.find_node_mut("/chosen") {
        if let Some(mut prop) = chosen.property_mut("bootargs") {
            prop.set_value(bootargs)?;
        }
        chosen.remove_property("linux,initrd-start");
        chosen.remove_property("linux,initrd-end");
    }
    fdt.compact();
    Ok(())
}
```

### Applying overlays (requires `write` and `overlay`)

```rust
use dtoolkit::error::OverlayError;
use dtoolkit::fdt::Fdt;
use dtoolkit::model::DeviceTree;
use dtoolkit::model::overlay::OverlayApplier;

fn apply_overlay(base_dtb: &[u8], overlay_dtb: &[u8]) -> Result<Vec<u8>, OverlayError> {
    let mut base = DeviceTree::from_fdt(&Fdt::new(base_dtb)?);
    let overlay = Fdt::new(overlay_dtb)?;

    let mut applier = OverlayApplier::new(&mut base);
    applier.apply_overlay(&overlay)?;
    Ok(base.to_dtb())
}
```

### Formatting as DTS

```rust
use dtoolkit::error::FdtParseError;
use dtoolkit::fdt::Fdt;

fn dump_dts(dtb: &[u8]) -> Result<(), FdtParseError> {
    println!("{}", Fdt::new(dtb)?);
    Ok(())
}
```

`FdtMut` and `DeviceTree` also implement `Display`.

More examples can be found in the [API documentation](https://docs.rs/dtoolkit).

## Comparison

| Crate | License | `no_std` / no⁠-⁠alloc | Pure Rust | Read-only | In-place RW | Seq. writer | In-mem. DOM | Overlays |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `dtoolkit` | Apache⁠-⁠2.0 / MIT | ✅ / ✅<sup>[1]</sup> | ✅ | ✅ | ✅ | ❌ | ✅<sup>[1]</sup> | ✅<sup>[1]</sup> |
| [`fdt`] / [`flat_device_tree`] | MPL⁠-⁠2.0 | ✅ / ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ |
| [`fdt-parser`]<sup>[2]</sup> | MPL⁠-⁠2.0 | ✅ / ❌ | ✅ | ✅ | ❌ | ❌ | ⚠️<sup>[2]</sup> | ❌ |
| [`fdt-edit`] | MIT / Apache⁠-⁠2.0 | ✅ / ❌ | ✅ | ⚠️<sup>[3]</sup> | ❌ | ❌ | ✅ | ❌ |
| [`vm-fdt`] | Apache⁠-⁠2.0 / BSD⁠-⁠3 | ✅ / ❌ | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ |
| [`libfdt`] (C) | GPL⁠-⁠2.0+ / BSD⁠-⁠2 | n/a / ✅ | ❌ | ✅ | ✅ | ✅ | ❌ | ✅ |
| [`libufdt`] (C) | Apache⁠-⁠2.0 | n/a / ❌ | ❌ | ⚠️<sup>[4]</sup> | ❌ | ❌ | ⚠️<sup>[4]</sup> | ✅ |

[`fdt`]: https://crates.io/crates/fdt
[`flat_device_tree`]: https://crates.io/crates/flat_device_tree
[`fdt-parser`]: https://crates.io/crates/fdt-parser
[`fdt-edit`]: https://crates.io/crates/fdt-edit
[`vm-fdt`]: https://crates.io/crates/vm-fdt
[`libfdt`]: https://git.kernel.org/pub/scm/utils/dtc/dtc.git
[`libufdt`]: https://android.googlesource.com/platform/system/libufdt

- [1] In-memory DOM and overlays require `alloc`.
- [2] `fdt-parser` has a read-only owned cache (`cache::Fdt`), not a mutable
  DOM, links `alloc` unconditionally, and appears to be superseded upstream by
  `fdt-raw` and `fdt-edit`.
- [3] `fdt-edit` parses into its mutable DOM; zero-copy reading is in the
  companion `fdt-raw` crate.
- [4] `libufdt` parses via `libfdt` and builds an allocated index over the
  original blob(s) rather than copying into a full DOM.

Compared in December 2026 against `fdt` 0.1.5, `flat_device_tree` 3.1.1,
`fdt-parser` 0.5.1, `fdt-edit` 0.2.3, `vm-fdt` 0.3.0, `libfdt` 1.8.1, and
`libufdt` `657f54c72d9e`. PRs with corrections are welcome.

## License

This software is distributed under the terms of both the MIT license and the
Apache License (Version 2.0), at your option.

See [LICENSE](LICENSE) for details.

## Contributing

If you want to contribute to the project, see details of
[how we accept contributions](CONTRIBUTING.md).

## Disclaimer

This is not an officially supported Google product. This project is not
eligible for the [Google Open Source Software Vulnerability Rewards
Program](https://bughunters.google.com/open-source-security).
