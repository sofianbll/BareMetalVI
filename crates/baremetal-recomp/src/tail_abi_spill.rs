//! Proof of the narrow tail spill for one C translation unit (docs/recompiler.md#lift-options-745).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use baremetal_core::switches::LIFT_TAIL_ABI_SPILL;
use baremetal_pe::layout::dir;
use iced_x86::{Mnemonic, OpKind, Register};

use crate::host_lib::HostLibMode;
use crate::image::{Func, Image, SCN_EXEC, SCN_WRITE};
use crate::lift::FuncIn;
use crate::write_spill::Mode;

pub(crate) struct Proof<'a> {
    img: &'a Image<'a>,
    overlaps: HashSet<u32>,
}

impl<'a> Proof<'a> {
    pub(crate) fn new(img: &'a Image<'a>, host: HostLibMode) -> Option<Self> {
        if !LIFT_TAIL_ABI_SPILL.on() || host != HostLibMode::Off || crate::write_spill() != Mode::Full {
            return None;
        }
        let (rva, size) = img.dir(dir::EXCEPTION)?;
        if size % 12 != 0 || img.bytes(rva, size as usize)?.len() != size as usize
            || Self::section_flags(img, rva..rva.checked_add(size)?).is_none()
        {
            return None;
        }
        // Discovery deduplicates starts, and grouping can drop orphaned chained entries. Check the original extents.
        let mut overlaps = HashSet::new();
        let (mut begin, mut end) = (0, 0);
        for f in img.functions().ok()? {
            if f.begin < end {
                overlaps.extend([begin, f.begin]);
            }
            if f.end > end {
                (begin, end) = (f.begin, f.end);
            }
        }
        Some(Self { img, overlaps })
    }

    fn section_flags(img: &Image, range: Range<u32>) -> Option<u32> {
        let mut sections = img.info.sections.iter().filter_map(|s| {
            let size = if s.virtual_size == 0 { s.file_size } else { s.virtual_size };
            let end = s.rva.checked_add(size)?;
            (size != 0 && s.rva < range.end && range.start < end).then_some((s, end))
        });
        let (s, end) = sections.next()?;
        (s.rva <= range.start && range.end <= end && sections.next().is_none()).then_some(s.characteristics)
    }

    fn body(&self, meta: &Func, f: &FuncIn, entries: &HashMap<u32, Vec<u64>>) -> Option<&'a [u8]> {
        // Only roots from group_chained reach this proof; chained parts are in f.extra.
        // Use explicit .pdata bounds with an empty unwind record, not discovery's guessed extent.
        if meta.unwind == 0 || meta.unwind % 4 != 0 || self.overlaps.contains(&meta.begin)
            || self.img.bytes(meta.unwind, 4)? != [1, 0, 0, 0]
            || Self::section_flags(self.img, meta.unwind..meta.unwind.checked_add(4)?).is_none()
            || !f.extra.is_empty() || !f.landing_pads.is_empty() || !f.tables.is_empty()
            || entries.contains_key(&meta.begin)
            || Self::section_flags(self.img, meta.begin..meta.end)? & (SCN_EXEC | SCN_WRITE) != SCN_EXEC
        {
            return None;
        }
        let end = f.ins.iter().try_fold(f.begin_va, |ip, i| (!i.is_invalid() && i.ip() == ip).then_some(i.next_ip()))?;
        if end != f.end_va {
            return None;
        }
        let size = meta.end.checked_sub(meta.begin)? as usize;
        self.img.bytes(meta.begin, size).filter(|b| b.len() == size)
    }

    pub(crate) fn sites<'b>(
        &self,
        bodies: impl Iterator<Item = (&'b Func, &'b FuncIn<'b>)>,
        entries: &HashMap<u32, Vec<u64>>,
    ) -> BTreeMap<u64, u64> {
        let mut targets = HashSet::new();
        let mut jumps = Vec::new();
        let volatile = |r: Register| matches!(r.full_register(), Register::RAX | Register::RCX | Register::RDX | Register::R8 | Register::R9 | Register::R10 | Register::R11);
        for (meta, f) in bodies {
            let Some(bytes) = self.body(meta, f, entries) else { continue };
            if let [mov, jmp] = f.ins
                && matches!(bytes, [0x48, 0x8b, 0x0d, _, _, _, _, 0xeb, _] | [0x48, 0x8b, 0x0d, _, _, _, _, 0xe9, _, _, _, _])
                && mov.len() == 7 && jmp.op0_kind() == OpKind::NearBranch64
                && let Some(slot) = mov.ip_rel_memory_address().checked_sub(self.img.info.image_base).and_then(|r| u32::try_from(r).ok())
                && let Some(end) = slot.checked_add(8)
                && Self::section_flags(self.img, slot..end).is_some_and(|flags| flags & SCN_EXEC == 0)
                && !self.img.info.imports.iter().chain(&self.img.info.delay_imports).flat_map(|m| &m.entries)
                    .any(|e| e.iat_slot_rva < end && e.iat_slot_rva.saturating_add(8) > slot)
            {
                jumps.push((f.begin_va, jmp.ip(), jmp.near_branch_target()));
            }
            if let Some((ret, moves)) = f.ins.split_last()
                && ret.len() == 1 && bytes.last() == Some(&0xc3)
                && moves.iter().all(|i| {
                    let opcode = &bytes[(i.ip() - f.begin_va) as usize..(i.next_ip() - f.begin_va) as usize];
                    matches!(opcode, [0x88..=0x8b, _] | [0x40..=0x4f, 0x88..=0x8b, _]
                        | [0x66, 0x89 | 0x8b, _] | [0x66, 0x40..=0x47, 0x89 | 0x8b, _])
                        && i.mnemonic() == Mnemonic::Mov && i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Register
                        && volatile(i.op0_register()) && volatile(i.op1_register())
                })
            {
                targets.insert(f.begin_va);
            }
        }
        jumps.into_iter().filter(|&(from, _, to)| from != to && targets.contains(&to)).map(|(from, ip, _)| (from, ip)).collect()
    }
}
