// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.

//! Zero-allocation scratch bump arena, fixed-capacity vectors, and generic
//! open-addressed ID hash tables.

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

use crate::util::HASH_MULT;

/// Worst-case alignment supported by [`BumpArena`].
pub(crate) const ARENA_ALIGN: usize = align_of::<u64>();

/// Empty-slot sentinel used by [`IdTable`] and intrusive indices.
pub(crate) const NONE: u32 = u32::MAX;

const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;
const MIN_HASH_SLOTS: usize = 4;

/// Error returned when carving or sizing scratch allocations fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArenaError {
    OutOfSpace { required: usize },
    Overflow,
}

/// Safe, `no_std` bump allocator carving aligned POD slices out of a
/// caller-provided `&mut [u8]` scratch buffer, or measuring exact peak scratch
/// bytes in dry-run mode ([`BumpArena::sizing`]).
pub(crate) struct BumpArena<'s> {
    buf: &'s mut [u8],
    dry_run: bool,
    cur: usize,
    peak: usize,
}

impl<'s> BumpArena<'s> {
    pub(crate) fn new(buf: &'s mut [u8]) -> Self {
        let pad = buf.as_ptr().align_offset(ARENA_ALIGN).min(buf.len());
        Self {
            buf: &mut buf[pad..],
            dry_run: false,
            cur: 0,
            peak: 0,
        }
    }

    /// Creates a dry-run arena that tracks alignment and peak byte usage
    /// without touching a backing buffer.
    pub(crate) fn sizing() -> BumpArena<'static> {
        BumpArena {
            buf: &mut [],
            dry_run: true,
            cur: 0,
            peak: 0,
        }
    }

    /// Total scratch bytes guaranteed sufficient regardless of caller slice
    /// alignment.
    pub(crate) fn total_required(&self) -> Result<usize, ArenaError> {
        self.peak
            .checked_add(ARENA_ALIGN - 1)
            .ok_or(ArenaError::Overflow)
    }

    #[cfg(test)]
    pub(crate) const fn consumed(&self) -> usize {
        self.cur
    }

    #[cfg(test)]
    pub(crate) const fn peak(&self) -> usize {
        self.peak
    }

    pub(crate) fn alloc_slice<T>(&mut self, count: usize) -> Result<&'s mut [T], ArenaError>
    where
        T: FromBytes + IntoBytes + KnownLayout + Immutable,
    {
        const {
            assert!(align_of::<T>() <= ARENA_ALIGN);
        }
        let bytes = count
            .checked_mul(size_of::<T>())
            .ok_or(ArenaError::Overflow)?;
        if self.dry_run {
            let aligned = self
                .cur
                .checked_next_multiple_of(align_of::<T>())
                .ok_or(ArenaError::Overflow)?;
            let next = aligned.checked_add(bytes).ok_or(ArenaError::Overflow)?;
            self.cur = next;
            self.peak = self.peak.max(next);
            return Ok(&mut []);
        }

        let pad = self.buf.as_ptr().align_offset(align_of::<T>());
        let need = pad.checked_add(bytes).ok_or(ArenaError::Overflow)?;
        if need > self.buf.len() {
            return Err(ArenaError::OutOfSpace { required: need });
        }

        // temporarily swap out self.buf so the returned slice carries 's
        let buf = core::mem::take(&mut self.buf);
        let (_, aligned) = buf.split_at_mut(pad);
        let (slice, rest) = <[T]>::mut_from_prefix_with_elems(aligned, count)
            .map_err(|_| ArenaError::OutOfSpace { required: need })?;
        self.buf = rest;
        self.cur += need;
        self.peak = self.peak.max(self.cur);
        Ok(slice)
    }

    pub(crate) fn alloc_filled<T>(
        &mut self,
        count: usize,
        value: T,
    ) -> Result<&'s mut [T], ArenaError>
    where
        T: Copy + FromBytes + IntoBytes + KnownLayout + Immutable,
    {
        let slice = self.alloc_slice(count)?;
        slice.fill(value);
        Ok(slice)
    }

    pub(crate) fn alloc_vec<T>(&mut self, cap: usize) -> Result<FixedVec<'s, T>, ArenaError>
    where
        T: FromBytes + IntoBytes + KnownLayout + Immutable,
    {
        Ok(FixedVec::new(self.alloc_slice(cap)?))
    }
}

/// Fixed-capacity vector backed by a scratch slice carved from [`BumpArena`].
pub(crate) struct FixedVec<'s, T> {
    buf: &'s mut [T],
    len: usize,
}

impl<'s, T> FixedVec<'s, T> {
    pub(crate) const fn new(buf: &'s mut [T]) -> Self {
        Self { buf, len: 0 }
    }

    pub(crate) const fn as_slice(&self) -> &[T] {
        self.buf.split_at(self.len).0
    }

    pub(crate) fn into_slice(self) -> &'s [T] {
        &self.buf[..self.len]
    }

    pub(crate) fn push(&mut self, value: T) -> Result<u32, ArenaError> {
        if self.len >= self.buf.len() {
            return Err(ArenaError::OutOfSpace {
                required: self.len + 1,
            });
        }
        let idx = u32::try_from(self.len).map_err(|_| ArenaError::Overflow)?;
        self.buf[self.len] = value;
        self.len += 1;
        Ok(idx)
    }
}

/// Returns the power-of-two slot count for an open-addressed [`IdTable`]
/// holding at most `max_entries` items at `<= 50%` load factor (`0` when
/// empty).
pub(crate) fn table_slots(max_entries: usize) -> Result<usize, ArenaError> {
    if max_entries == 0 {
        return Ok(0);
    }
    max_entries
        .checked_mul(2)
        .and_then(usize::checked_next_power_of_two)
        .map(|s| s.max(MIN_HASH_SLOTS))
        .ok_or(ArenaError::Overflow)
}

/// Avalanching two-round 32-bit integer hash suited for power-of-two masked
/// tables, including phandles with power-of-two strides.
#[inline]
pub(crate) const fn hash_u32(v: u32) -> u32 {
    let mut x = v.wrapping_mul(HASH_MULT);
    x ^= x >> 16;
    x = x.wrapping_mul(HASH_MULT);
    x ^ (x >> 16)
}

#[inline]
fn fnv1a_seeded(mut h: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        h ^= u32::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// 32-bit FNV-1a hash of a `(parent_id, name)` pair.
#[inline]
pub(crate) fn fnv1a_pair(parent_id: u32, name: &[u8]) -> u32 {
    fnv1a_seeded(
        fnv1a_seeded(FNV_OFFSET_BASIS, &parent_id.to_le_bytes()),
        name,
    )
}

/// Open-addressed linear-probing hash table storing `u32` IDs (`NONE` = empty).
///
/// Key storage and equality live with the caller so one table implementation
/// serves phandles, child names, symbols, property names, and overlay maps.
pub(crate) struct IdTable<'s> {
    slots: &'s mut [u32],
}

/// Immutable, `Copy` view of an [`IdTable`].
#[derive(Clone, Copy)]
pub(crate) struct IdTableRef<'s> {
    slots: &'s [u32],
}

impl<'s> IdTable<'s> {
    /// Allocates a table sized for up to `max_entries` distinct keys at
    /// `<= 50%` load factor.
    pub(crate) fn new_in(
        arena: &mut BumpArena<'s>,
        max_entries: usize,
    ) -> Result<Self, ArenaError> {
        let slots = table_slots(max_entries)?;
        Ok(Self {
            slots: arena.alloc_filled(slots, NONE)?,
        })
    }

    pub(crate) const fn as_ref(&self) -> IdTableRef<'_> {
        IdTableRef { slots: self.slots }
    }

    pub(crate) const fn into_ref(self) -> IdTableRef<'s> {
        IdTableRef { slots: self.slots }
    }

    pub(crate) fn find(&self, hash: u32, matches: impl FnMut(u32) -> bool) -> Option<u32> {
        self.as_ref().find(hash, matches)
    }

    /// Inserts `id` if no entry satisfies `matches`, returning `Some(existing)`
    /// on duplicate or `None` when newly inserted.
    pub(crate) fn insert_unique(
        &mut self,
        hash: u32,
        id: u32,
        matches: impl FnMut(u32) -> bool,
    ) -> Option<u32> {
        match self.as_ref().probe(hash, matches) {
            Ok(slot) => Some(self.slots[slot]),
            Err(slot) => {
                self.slots[slot] = id;
                None
            }
        }
    }

    /// Inserts `id` into the first empty slot from `hash` without checking for
    /// duplicates.
    pub(crate) fn insert_blind(&mut self, hash: u32, id: u32) {
        let Err(slot) = self.as_ref().probe(hash, |_| false) else {
            unreachable!("always-false predicate cannot match")
        };
        self.slots[slot] = id;
    }

    /// Inserts `entry` into `entries` and indexes it under `hash` if no entry
    /// matches `matches`; otherwise replaces the existing entry when
    /// `overwrite` is `true`.
    pub(crate) fn upsert_entry<T>(
        &mut self,
        entries: &mut FixedVec<'_, T>,
        hash: u32,
        entry: T,
        overwrite: bool,
        mut matches: impl FnMut(&T) -> bool,
    ) -> Result<(), ArenaError> {
        let ro = entries.as_slice();
        if let Some(existing) = self.find(hash, |id| matches(&ro[id as usize])) {
            if overwrite {
                entries.buf[existing as usize] = entry;
            }
            return Ok(());
        }
        let id = entries.push(entry)?;
        self.insert_blind(hash, id);
        Ok(())
    }
}

impl IdTableRef<'_> {
    /// Probes from `hash & mask`, returning `Ok(slot)` for the first matching
    /// entry or `Err(slot)` for the first empty (`NONE`) slot.
    fn probe(self, hash: u32, mut matches: impl FnMut(u32) -> bool) -> Result<usize, usize> {
        assert!(
            !self.slots.is_empty(),
            "cannot probe empty IdTable for insertion"
        );
        let mask = self.slots.len() - 1;
        let mut idx = (hash as usize) & mask;
        for _ in 0..self.slots.len() {
            let entry = self.slots[idx];
            if entry == NONE {
                return Err(idx);
            }
            if matches(entry) {
                return Ok(idx);
            }
            idx = (idx + 1) & mask;
        }
        // `IdTable::new_in` sizes `slots` to at least `2 * max_entries` (power
        // of two), guaranteeing >= 1 empty (`NONE`) slot whenever callers
        // insert at most `max_entries` distinct keys.
        panic!("IdTable load factor exceeded");
    }

    pub(crate) fn find(self, hash: u32, matches: impl FnMut(u32) -> bool) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        self.probe(hash, matches).ok().map(|slot| self.slots[slot])
    }
}

/// Paired exact-name and first-sibling prefix child index built on two
/// [`IdTable`]s.
///
/// Exact queries hash the full node name (avoiding quadratic probe chains on
/// many same-prefix siblings like `cpu@0..N` or `fragment@0..N`); unit-less
/// queries probe `prefix`, which records at most one slot per `(parent,
/// base_name)` in document order.
pub(crate) struct ChildIndex<'s> {
    exact: IdTable<'s>,
    prefix: IdTable<'s>,
}

/// Immutable, `Copy` view of a [`ChildIndex`].
#[derive(Clone, Copy)]
pub(crate) struct ChildIndexRef<'s> {
    exact: IdTableRef<'s>,
    prefix: IdTableRef<'s>,
}

impl<'s> ChildIndex<'s> {
    pub(crate) fn new_in(
        arena: &mut BumpArena<'s>,
        max_entries: usize,
    ) -> Result<Self, ArenaError> {
        Ok(Self {
            exact: IdTable::new_in(arena, max_entries)?,
            prefix: IdTable::new_in(arena, max_entries)?,
        })
    }

    pub(crate) const fn into_ref(self) -> ChildIndexRef<'s> {
        ChildIndexRef {
            exact: self.exact.into_ref(),
            prefix: self.prefix.into_ref(),
        }
    }

    /// Indexes child `child_id` under `parent_id` with `full_name`, keeping the
    /// first child in document order for both exact and prefix lookups.
    pub(crate) fn insert<'a>(
        &mut self,
        parent_id: u32,
        full_name: &[u8],
        child_id: u32,
        mut child_name: impl FnMut(u32) -> Option<&'a [u8]>,
    ) {
        self.exact
            .insert_unique(fnv1a_pair(parent_id, full_name), child_id, |id| {
                child_name(id) == Some(full_name)
            });

        let base = crate::util::name_without_address_bytes(full_name);
        self.prefix
            .insert_unique(fnv1a_pair(parent_id, base), child_id, |id| {
                child_name(id).is_some_and(|n| crate::util::name_without_address_bytes(n) == base)
            });
    }
}

impl ChildIndexRef<'_> {
    pub(crate) fn find_dt<'a>(
        self,
        parent_id: u32,
        query: &[u8],
        mut child_name: impl FnMut(u32) -> Option<&'a [u8]>,
    ) -> Option<u32> {
        if query.contains(&b'@') {
            self.exact.find(fnv1a_pair(parent_id, query), |id| {
                child_name(id) == Some(query)
            })
        } else {
            self.prefix.find(fnv1a_pair(parent_id, query), |id| {
                child_name(id).is_some_and(|n| crate::util::name_without_address_bytes(n) == query)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DemoPools<'s> {
        raw: &'s mut [u8],
        filled: &'s mut [u32],
        items: FixedVec<'s, u64>,
        tbl: IdTable<'s>,
        kids: ChildIndex<'s>,
    }

    impl<'s> DemoPools<'s> {
        fn alloc_in(arena: &mut BumpArena<'s>) -> Result<Self, ArenaError> {
            Ok(Self {
                raw: arena.alloc_slice(5)?,
                filled: arena.alloc_filled(7, NONE)?,
                items: arena.alloc_vec(7)?,
                tbl: IdTable::new_in(arena, 7)?,
                kids: ChildIndex::new_in(arena, 7)?,
            })
        }
    }

    #[test]
    fn dry_run_sizing_matches_bump_arena_for_all_alignments() {
        let mut sizing = BumpArena::sizing();
        let _ = DemoPools::alloc_in(&mut sizing).unwrap();
        let required = sizing.total_required().unwrap();

        let mut backing = [0u8; 512];
        for offset in 0..ARENA_ALIGN {
            let mut arena = BumpArena::new(&mut backing[offset..offset + required]);
            let mut pools = DemoPools::alloc_in(&mut arena).unwrap();
            assert_eq!(pools.raw.len(), 5);
            assert_eq!(pools.filled[0], NONE);
            assert_eq!(pools.items.push(42), Ok(0));
            assert_eq!(pools.items.into_slice(), &[42]);
            assert_eq!(pools.tbl.insert_unique(1, 0, |_| false), None);
            assert_eq!(pools.tbl.insert_unique(1, 1, |x| x == 0), Some(0));
            pools.tbl.insert_blind(2, 2);
            assert_eq!(pools.tbl.find(1, |x| x == 0), Some(0));
            assert_eq!(pools.tbl.into_ref().find(2, |x| x == 2), Some(2));
            let names: [&[u8]; 2] = [b"cpu@0", b"cpu@1"];
            pools
                .kids
                .insert(0, names[0], 0, |id| Some(names[id as usize]));
            let kids_ref = pools.kids.into_ref();
            assert_eq!(
                kids_ref.find_dt(0, b"cpu", |id| Some(names[id as usize])),
                Some(0)
            );
            assert_eq!(
                kids_ref.find_dt(0, b"cpu@0", |id| Some(names[id as usize])),
                Some(0)
            );
            assert_eq!(arena.consumed(), sizing.peak());
        }
    }

    #[test]
    fn hash_u32_distributes_power_of_two_strides() {
        const SLOTS: usize = 128;
        let mask = SLOTS - 1;
        for shift in [16u32, 20, 22, 24] {
            let mut seen = [false; SLOTS];
            for i in 1u32..=32 {
                seen[(hash_u32(i << shift) as usize) & mask] = true;
            }
            let distinct = seen.iter().filter(|&&b| b).count();
            assert!(
                distinct >= 16,
                "only {distinct} distinct slots for 2^{shift}-stride keys"
            );
        }
        assert_ne!(fnv1a_pair(0, b"foo"), fnv1a_pair(0, b"bar"));
        assert_eq!(table_slots(0), Ok(0));
        assert_eq!(table_slots(1), Ok(MIN_HASH_SLOTS));
        assert_eq!(table_slots(3), Ok(8));
    }

    #[test]
    fn empty_id_table_find_returns_none() {
        let mut backing = [0u8; 16];
        let mut arena = BumpArena::new(&mut backing);
        let tbl = IdTable::new_in(&mut arena, 0).unwrap();
        assert_eq!(tbl.find(123, |_| true), None);
    }

    #[test]
    #[should_panic(expected = "cannot probe empty IdTable")]
    fn empty_id_table_insert_panics() {
        let mut backing = [0u8; 16];
        let mut arena = BumpArena::new(&mut backing);
        let mut tbl = IdTable::new_in(&mut arena, 0).unwrap();
        let _ = tbl.insert_unique(123, 0, |_| false);
    }
}
