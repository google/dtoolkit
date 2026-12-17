## [0.6.0] - 2026-12-17

### Features

- *(fdt)* Add `FdtNode::events` and `Fdt::events` for single-pass traversal ([#108](https://github.com/google/dtoolkit/pull/108))
- *(model)* [**breaking**] Introduce `DeviceTreeNodeRef` ([#96](https://github.com/google/dtoolkit/pull/96))
  - `&DeviceTreeNode` no longer implements `Node` (read-only traversal now yields `DeviceTreeNodeRef`); call `node.as_read_only()` where `Node` or `NodeStandard` is expected.
- *(standard)* [**breaking**] Add `Node::parent_address_space()` ([#97](https://github.com/google/dtoolkit/pull/97))
  - Import `NodeStandard` to call `reg`/`ranges`/`dma_ranges` on `FdtNode`, and implement `parent_address_space` on custom `Node` types.
  - *(fdt_mut)* Add `FdtNodeMut::parent_address_space` ([#189](https://github.com/google/dtoolkit/pull/189))
- *(standard)* [**breaking**] Add `Tree` and `TreeStandard` traits ([#99](https://github.com/google/dtoolkit/pull/99))
  - Import `Tree` for `Fdt::{root, find_node}` and `TreeStandard` for `Fdt::{cpus, memory, reserved_memory, chosen}`.
- *(fdt)* [**breaking**] Export `MemoryReservationIter` ([#139](https://github.com/google/dtoolkit/pull/139))
  - Removes the unreachable `FdtErrorKind::MemReserveInvalid` variant; remove any match arms handling it.
- *(values)* Extend `ToPropertyValue` and `FromPropertyValue` support:
  - Support unsized types in `ToPropertyValue` ([#149](https://github.com/google/dtoolkit/pull/149))
  - Implement `ToPropertyValue`/`FromPropertyValue` for `CStr` ([#150](https://github.com/google/dtoolkit/pull/150))
  - Implement `ToPropertyValue`/`FromPropertyValue` for `()` and `[u64]` ([#169](https://github.com/google/dtoolkit/pull/169))
- *(fdt)* Implement `FusedIterator` for `FdtPropIter` and `FdtChildIter` ([#158](https://github.com/google/dtoolkit/pull/158))
- *(fdt_mut)* Add `FdtNodeMut::add_child` ([#159](https://github.com/google/dtoolkit/pull/159))
  - Add `FdtNodeMut::child_entry` API ([#202](https://github.com/google/dtoolkit/pull/202))
  - Add `FdtNodeMut::find_or_add_child` ([#204](https://github.com/google/dtoolkit/pull/204))
- *(fdt)* Add `FdtOptions::max_depth` validation limit ([#165](https://github.com/google/dtoolkit/pull/165))
- *(fdt_mut)* Implement `FdtBuffer` for `[u8; N]` ([#161](https://github.com/google/dtoolkit/pull/161))
- *(fdt_mut)* Add `FdtMut::create` and `EMPTY_FDT_SIZE` ([#163](https://github.com/google/dtoolkit/pull/163))
- *(model)* Add `new`, `root`, and `children` to `DeviceTreeNodeBuilder` ([#170](https://github.com/google/dtoolkit/pull/170))
- Support boot CPU IDs in read-write device trees ([#179](https://github.com/google/dtoolkit/pull/179))
- *(standard)* Add `Aliases` wrapper and `TreeStandard::aliases` ([#193](https://github.com/google/dtoolkit/pull/193))
  - Add `TreeStandard::resolve_alias` and `find_node_by_alias` ([#194](https://github.com/google/dtoolkit/pull/194))
- *(fdt_mut)* Add support for editing memory reservations:
  - Add `FdtMut::add_memory_reservation` ([#196](https://github.com/google/dtoolkit/pull/196))
  - Add `FdtMut::remove_memory_reservation` ([#197](https://github.com/google/dtoolkit/pull/197))
  - Reclaim memreserve gaps in `FdtMut::compact` ([#199](https://github.com/google/dtoolkit/pull/199))

### Bug Fixes

- [**breaking**] Use checked arithmetic for offset and length calculations ([#107](https://github.com/google/dtoolkit/pull/107))
  - `BufferError::FdtLimitExceeded::requested` is now `u64` instead of `usize`.
- *(fdt)* Escape quotes and backslashes in property string `Display` ([#129](https://github.com/google/dtoolkit/pull/129))
- *(fdt_mut)* Do not panic on unreferenced bytes in the strings block ([#111](https://github.com/google/dtoolkit/pull/111))
- *(fdt)* Check that the structure block contains `FDT_END` ([#112](https://github.com/google/dtoolkit/pull/112))
- *(standard)* [**breaking**] Preserve device-specific status failure codes ([#123](https://github.com/google/dtoolkit/pull/123))
  - `Status` is now `Status<'a>` with `Status::Fail(Option<&'a str>)` instead of `Fail`/`FailSss`; use `Status::try_from(s)` instead of `FromStr`.
- [**breaking**] Stop leaking `zerocopy` through the public API ([#135](https://github.com/google/dtoolkit/pull/135))
  - Removes `AsRef<[zerocopy::big_endian::U32]>` from `Cells` (use `Cells::to_int`) and `zerocopy` trait impls from `MemoryReservation` (use `address()`/`size()`).
- *(fdt)* Check that memreserve entries end before `dt_struct` ([#130](https://github.com/google/dtoolkit/pull/130))
- *(fdt)* Stop advancing `memory_reservations` iterator past terminator ([#138](https://github.com/google/dtoolkit/pull/138))
- *(fdt_mut)* Fix `FdtNodeMut::add_property` validation and error handling:
  - Validate property names in `add_property` ([#142](https://github.com/google/dtoolkit/pull/142))
  - Reject duplicate properties in `add_property` ([#143](https://github.com/google/dtoolkit/pull/143))
  - Keep blob unchanged when `add_property` fails ([#145](https://github.com/google/dtoolkit/pull/145))
- *(values)* Reject interior NUL bytes in `&str` and `String` ([#151](https://github.com/google/dtoolkit/pull/151))
- *(fdt_mut)* Handle removing properties during `properties_mut()` ([#155](https://github.com/google/dtoolkit/pull/155))
- *(fdt_mut)* Handle removing children during `children_mut()` ([#156](https://github.com/google/dtoolkit/pull/156))
- *(memreserve)* [**breaking**] Reject `(0, 0)` in `MemoryReservation::new` ([#164](https://github.com/google/dtoolkit/pull/164))
  - `MemoryReservation::new` now returns `Option<Self>`; handle or unwrap the `Option`.
- Fix panic when formatting deeply nested trees ([#132](https://github.com/google/dtoolkit/pull/132))
- [**breaking**] Unify unit-address-less node lookup across mutable APIs:
  - `child_mut` and `remove_child` now match nodes with any unit address when `@` is omitted; pass the full name with unit address (or filter `children_mut()`) if exact matching is needed.
  - *(model)* Match nodes without unit address in `DeviceTree::find_node_mut` ([#124](https://github.com/google/dtoolkit/pull/124))
  - *(fdt_mut)* [**breaking**] Match unit-address-less names in `FdtNodeMut::child_mut` ([#190](https://github.com/google/dtoolkit/pull/190))
  - *(model)* [**breaking**] Unify unit-address-less lookup behavior in `DeviceTree` ([#191](https://github.com/google/dtoolkit/pull/191))

### Refactor

- *(fdt_mut)* [**breaking**] Move slice access into `FdtBuffer` ([#160](https://github.com/google/dtoolkit/pull/160))
  - Removes `SliceBuffer` and `FdtMut::from_slice*` (pass `&mut [u8]` directly to `FdtMut::new` / `with_options` / `new_unchecked`); custom `FdtBuffer` types must implement `data`/`data_mut` instead of `AsRef`/`AsMut`.

### Documentation

- *(fdt_mut)* Warn that `data_mut` can corrupt FDT state ([#140](https://github.com/google/dtoolkit/pull/140))
- *(values)* Document `ToPropertyValue` length invariant ([#146](https://github.com/google/dtoolkit/pull/146))

### Miscellaneous

- [**breaking**] Add `#[non_exhaustive]` to `StandardError` ([#177](https://github.com/google/dtoolkit/pull/177))
  - Add a wildcard (`_`) arm to exhaustive `match` expressions on `StandardError`.

## [0.5.0] - 2026-11-03

### Features

- Validate header in `Fdt::from_raw` before constructing the slice ([#90](https://github.com/google/dtoolkit/pull/90))
- Add node structure offset accessors and lookup ([#90](https://github.com/google/dtoolkit/pull/90))
- Add `Fdt::with_options` (and variants) ([#104](https://github.com/google/dtoolkit/pull/104))
  - This disables the strict node/property name validation by default, meaning DTBs with node/property names exceeding 31 characters are now allowed. Validation can be re-enabled if needed (by using `Fdt::with_options`).
  - Allow specifying maximum FDT length for `from_raw` before constructing the slice ([#90](https://github.com/google/dtoolkit/pull/90))

### Bug Fixes

- *(fdt_mut)* [**breaking**] Disallow removing root node ([#91](https://github.com/google/dtoolkit/pull/91))
  - This is breaking because it changes `FdtNodeMut::remove` to return `Result<(), FdtMutError>` instead of `()`.
- *(fdt_mut)* Use correct slice length on `FdtMut` => `Fdt` conversion ([#100](https://github.com/google/dtoolkit/pull/100))

### Refactor

- [**breaking**] Remove GATs on Node and Property traits ([#85](https://github.com/google/dtoolkit/pull/85))
  - GATs in these traits were introduced in 0.3 to ensure correct lifetimes returned from the `model` API, but they made the library more painful to use, especially within the `standard` module. They provided too little gain compared to the downsides, so they were removed. There is a refactor planned in the `model` module that unifies the API with `fdt`, meaning GATs would be even less useful. \
    `Node<'a>` and `Property<'a>` are now parameterized over the underlying data lifetime `'a` and require `Copy` receivers.
  - *(fdt_mut)* [**breaking**] Replace `FdtNodeMut`'s `Node` impl with inherent methods ([#84](https://github.com/google/dtoolkit/pull/84)). To call `NodeStandard` methods on `FdtNodeMut`, use `node.as_read_only()`.
  - [**breaking**] Remove `ToCellInt` trait and move `to_int` directly onto `Cells` ([#87](https://github.com/google/dtoolkit/pull/87))
- *(standard,overlay)* [**breaking**] Remove inherent `FdtNode::{compatible, model}` methods (import `NodeStandard` instead) and change `FragmentTarget<S>` to `FragmentTarget<'a>` ([#88](https://github.com/google/dtoolkit/pull/88))
- *(standard)* Use `self` instead of `&self` on `Chosen`, `Cpus`, `Cpu`, `Memory`, and `ReservedMemory` methods ([#92](https://github.com/google/dtoolkit/pull/92))

### Documentation

- Remove "Safety" section in `fdt{,_mut}::new_unchecked` ([#83](https://github.com/google/dtoolkit/pull/83))

### Miscellaneous

- Enable codecov.io reports, visible as a badge in README.md and crates.io ([#93](https://github.com/google/dtoolkit/pull/93))

## [0.4.1] - 2026-09-25

### Bug Fixes

- Use glob imports for `zerocopy_derive` to avoid duplicate import errors. ([#77](https://github.com/google/dtoolkit/pull/77))

### Documentation

- Add links to structs mentioned in the `overlay` rustdoc ([#79](https://github.com/google/dtoolkit/pull/79))

## [0.4.0] - 2026-09-25

### Features

- [**breaking**] Allow using FdtMut with other buffer types ([#47](https://github.com/google/dtoolkit/pull/47)). This is a breaking change, as now FdtMut has a new required generic parameter `B: FdtBuffer`.
  - *(fdt_mut)* Support the `heapless` library ([#67](https://github.com/google/dtoolkit/pull/67))
- *(fdt_mut)* [**breaking**] Support shifting data when growing properties ([#48](https://github.com/google/dtoolkit/pull/48)). This removes `FdtMutError::ShiftingRequired` variant which is no longer needed.
- *(fdt_mut)* Add `FdtMut::compact` for removing NOPs ([#53](https://github.com/google/dtoolkit/pull/53))
- *(fdt_mut)* Support for removing nodes ([#66](https://github.com/google/dtoolkit/pull/66))
- *(fdt_mut)* Add `add_property` method ([#68](https://github.com/google/dtoolkit/pull/68))
- *(model)* Add `DeviceTree::find_node` read-only lookup ([#55](https://github.com/google/dtoolkit/pull/55))
- *(model)* Add `DeviceTreeNode::add_child_mut` ([#56](https://github.com/google/dtoolkit/pull/56))
- Added support for DT overlays:
  - *(overlay)* Add read-only DT overlay inspection capabilities ([#57](https://github.com/google/dtoolkit/pull/57))
  - *(overlay)* Implement base node merging and phandle traversal ([#58](https://github.com/google/dtoolkit/pull/58))
  - *(overlay)* Implement phandle offsetting ([#59](https://github.com/google/dtoolkit/pull/59))
  - *(overlay)* Add `OverlayApplier` and target resolution ([#60](https://github.com/google/dtoolkit/pull/60))
  - *(overlay)* Support resolving local fixups ([#61](https://github.com/google/dtoolkit/pull/61))
  - *(overlay)* Support external fixups and symbols ([#62](https://github.com/google/dtoolkit/pull/62))
- Add `ToPropertyValue` trait ([#70](https://github.com/google/dtoolkit/pull/70))
- Add `FromPropertyValue` trait ([#72](https://github.com/google/dtoolkit/pull/72))
- Derive PartialEq, Eq, and Hash for core data structures and errors ([#50](https://github.com/google/dtoolkit/pull/50))

### Bug Fixes

- *(standard)* Typos in docs and `Status::Disabled` string repr ([#51](https://github.com/google/dtoolkit/pull/51))
- *(fdt_mut)* Panic on mutating properties during iteration ([#63](https://github.com/google/dtoolkit/pull/63))

### Other

- Depend on zerocopy-derive directly instead of zerocopy/derive to fix double import issues ([#73](https://github.com/google/dtoolkit/pull/73))

### Documentation

- Add more examples to crate-level docs ([#64](https://github.com/google/dtoolkit/pull/64))

## [0.3.0] - 2026-06-26

### Features

- Introduced in-place FDT editing functionality. This is incomplete and currently supports: 
  - Modifying values without reallocation ([#31](https://github.com/google/dtoolkit/pull/31)) 
  - Shrinking and growing properties ([#32](https://github.com/google/dtoolkit/pull/32))
  - Removing properties directly by replacing with NOPs ([#42](https://github.com/google/dtoolkit/pull/42))

### Bug Fixes

- *(standard nodes)* Use proper name of the `alloc-ranges` property ([#43](https://github.com/google/dtoolkit/pull/43))
- *(standard nodes)* Return error instead of panic when size-cells and address-cells are both 0 ([#44](https://github.com/google/dtoolkit/pull/44))

### Refactor

- [**breaking**] Use GATs (Generic Associated Types) in `Node` and `Property` traits ([#29](https://github.com/google/dtoolkit/pull/29))
  - This allows to specify more precise lifetimes, and allows to implement the `Node` trait for the owned API (the `model` module) directly rather than via reference only
  - This shouldn't be breaking for typical use cases, unless you implement the `Node` or `Propery` traits in your code

## [0.2.1] - 2026-06-16

### Bug Fixes

- Validate `off_mem_rsvmap` and `off_dt_struct` in the FDT parser ([#38](https://github.com/google/dtoolkit/pull/38))
- Return error when accessing data at invalid offsets in the FDT parser instead of panicking ([#40](https://github.com/google/dtoolkit/pull/40))

## [0.2.0] - 2026-06-01

### Features

- [**breaking**] Validate node and property names ([#35](https://github.com/google/dtoolkit/pull/35))

### Refactor

- [**breaking**] Implement generic `From<T>` for `DeviceTreeNode` ([#28](https://github.com/google/dtoolkit/pull/28))

## [0.1.1] - 2026-01-12

### Miscellaneous

- Add docs.rs metadata to Cargo.toml and use `doc_cfg` ([#26](https://github.com/google/dtoolkit/pull/26))

## [0.1.0] - 2026-01-09

### Features

- First version published on crates.io
