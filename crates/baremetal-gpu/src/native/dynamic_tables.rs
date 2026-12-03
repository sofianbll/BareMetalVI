//! Owned plain-buffer recipes for dynamic table scans.

use super::descriptors::{Decoded, Res, buffer_words, decode, stride_word, typed_buffer};
use crate::descriptor::View;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlainBuffer {
    pub(crate) addr: u64,
    pub(crate) size: u32,
    pub(crate) constant: bool,
    pub(crate) words: ([u32; 8], u32),
}

/// Project only views that need neither a resource lookup nor a read of title memory.
pub(crate) fn project(view: &View) -> Option<PlainBuffer> {
    static NO_RESOURCES: LazyLock<HashMap<usize, Res<()>>> = LazyLock::new(HashMap::new);
    let constant = match view {
        View::Constant(..) => true,
        // Both dimensions must be BUFFER. Accept only the plain raw flag and either the
        // default or R32_TYPELESS format; an image format or a stride makes this ambiguous.
        View::Placed(false, res, d)
            if res[0] == 1
                && d[1] == 1
                && matches!(d[0], 0 | 39)
                && d[7] == 0
                && d[8] == 1
                && d[12] == 0 =>
        {
            let base = u64::from(d[10]) | u64::from(d[11]) << 32;
            let first = u64::from(d[4]) | u64::from(d[5]) << 32;
            if base == 0 {
                return None;
            }
            // Leave overflow to the scalar path; its buffer address arithmetic is unchecked.
            base.checked_add(first.checked_mul(4)?)?;
            false
        }
        _ => return None,
    };
    let resources = &*NO_RESOURCES;
    let Decoded::Buffer { addr, size } = decode(view, resources)? else {
        return None;
    };
    if addr == 0 || typed_buffer(view, resources).is_some() {
        return None;
    }
    let [a, b, c, d] = buffer_words(view, resources)?;
    Some(PlainBuffer {
        addr,
        size,
        constant,
        words: ([a, b, c, d, 0, 0, 0, 0], stride_word(view, resources)),
    })
}

pub(crate) const CAPACITY: usize = 4096;

#[derive(Clone, Copy)]
struct Entry {
    record: [u8; 12],
    plain: PlainBuffer,
}

/// Direct-mapped, allocated on the first eligible creation and kept under `VIEWS`.
pub(crate) struct PlainBuffers(Option<Box<[Option<Entry>]>>);

impl PlainBuffers {
    pub(crate) const fn new() -> Self {
        Self(None)
    }

    fn index(record: [u8; 12]) -> usize {
        u32::from_le_bytes([record[4], record[5], record[6], record[7]]) as usize % CAPACITY
    }

    pub(crate) fn get(&self, record: [u8; 12]) -> Option<PlainBuffer> {
        let entry = self.0.as_ref()?[Self::index(record)].as_ref()?;
        (entry.record == record).then_some(entry.plain)
    }

    pub(crate) fn remember(&mut self, record: [u8; 12], view: &View) {
        if self.get(record).is_some() {
            return;
        }
        if let Some(plain) = project(view) {
            let entries = self
                .0
                .get_or_insert_with(|| vec![None; CAPACITY].into_boxed_slice());
            entries[Self::index(record)] = Some(Entry { record, plain });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_srv(base: u64, first: u64, count: u32) -> ([u32; 14], [u32; 16]) {
        let mut res = [0; 14];
        res[0] = 1;
        let mut d = [0; 16];
        [d[0], d[1], d[4], d[5], d[6], d[8], d[10], d[11]] = [
            39,
            1,
            first as u32,
            (first >> 32) as u32,
            count,
            1,
            base as u32,
            (base >> 32) as u32,
        ];
        (res, d)
    }

    #[test]
    fn projection_matches_scalar_buffer_classification() {
        let (res, raw) = raw_srv(0x12_ffff_fff8, 3, 10);
        let (_, mut saturated) = raw_srv(0x1000, 0x1_0000_0000, u32::MAX);
        saturated[0] = 0;
        let (_, empty) = raw_srv(0x1000, 0, 0);
        let resources = HashMap::<usize, Res<()>>::new();
        for (view, addr, size, constant, head) in [
            (
                View::Constant(0x12_0000_2000, 260),
                0x12_0000_2000,
                260,
                true,
                [0x2000, 0x10_0012, 17, 0x0002_403c],
            ),
            (
                View::Placed(false, res, raw),
                0x13_0000_0004,
                40,
                false,
                [4, 0x13, 40, 0x3101_6fac],
            ),
            (
                View::Placed(false, res, saturated),
                0x4_0000_1000,
                u32::MAX,
                false,
                [0x1000, 4, u32::MAX, 0x3101_6fac],
            ),
            (
                View::Placed(false, res, empty),
                0x1000,
                0,
                false,
                [0x1000, 0, 0, 0x3101_6fac],
            ),
        ] {
            let p = project(&view).expect("owned plain buffer");
            let (words, stride) = p.words;
            assert_eq!((p.addr, p.size, p.constant), (addr, size, constant));
            assert_eq!(words, [head[0], head[1], head[2], head[3], 0, 0, 0, 0]);
            assert_eq!(stride, 4);
            assert_eq!(
                decode(&view, &resources),
                Some(Decoded::Buffer { addr, size })
            );
            assert!(typed_buffer(&view, &resources).is_none());
            assert_eq!(buffer_words(&view, &resources), Some(head));
            assert_eq!(stride_word(&view, &resources), stride);
        }
    }

    #[test]
    fn projection_rejects_nonplain_or_ambiguous_views() {
        let (res, raw) = raw_srv(0x1000, 0, 4);
        let srv = |word, value| {
            let mut d = raw;
            d[word] = value;
            View::Placed(false, res, d)
        };
        let (_, null) = raw_srv(0, 0, 4);
        let (_, add_overflow) = raw_srv(u64::MAX - 2, 1, 4);
        let (_, mul_overflow) = raw_srv(0x1000, 1 << 62, 4);
        for view in [
            View::Constant(0, 256),
            View::Shader(7, Some(raw[..10].try_into().unwrap())),
            View::Unordered(7, 0, None),
            View::Sampler([0; 13]),
            View::Placed(true, res, raw),
            View::Placed(false, [0; 14], raw),
            View::Placed(false, res, null),
            View::Placed(false, res, add_overflow),
            View::Placed(false, res, mul_overflow),
            srv(0, 41), // Typed format with a raw flag.
            srv(1, 2),  // Not a buffer view of a buffer resource.
            srv(7, 4),  // Stride with a raw flag.
            srv(8, 0),  // Not raw.
            srv(8, 3),  // Additional buffer flag.
            srv(12, 1), // Image format.
        ] {
            assert!(project(&view).is_none(), "{view:?}");
        }
    }
}
