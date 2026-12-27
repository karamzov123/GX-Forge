//! Guest-memory model: MEM1 location and main.rel section resolution.

use crate::Result;

pub const MEM1_BASE: u32 = 0x8000_0000;
pub const MEM1_SIZE: u32 = 0x0180_0000;
pub const DISC_MAGIC: u32 = 0xC233_9F3D;
/// OS module queue head.
pub const MODULE_QUEUE: u32 = 0x8000_30C8;
/// main.rel module id and its (retail GFZE01) section count / text size.
pub const MAIN_REL_ID: u32 = 1;
pub const MAIN_REL_SECTIONS: u32 = 18;
pub const MAIN_REL_TEXT_SIZE: u32 = 0x0015_F62C;
pub const TEXT: usize = 1;
pub const DATA5: usize = 5;
pub const BSS: usize = 6;

/// Read/write access to emulated GameCube MEM1.
pub trait GuestMemory {
    fn read(&self, addr: u32, len: usize) -> Result<Vec<u8>>;
    fn write(&self, addr: u32, data: &[u8]) -> Result<()>;

    fn u32(&self, addr: u32) -> Result<u32> {
        let bytes = self.read(addr, 4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

/// Host addresses, stepped by 4 MiB, inside Dolphin's shm mappings that could
/// hold MEM1 (`/proc/<pid>/maps` text).
pub fn mem1_candidates(maps: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for line in maps.lines() {
        if !line.contains("/dev/shm/dolphin-emu") {
            continue;
        }
        let Some((start, end)) = line
            .split_whitespace()
            .next()
            .and_then(|range| range.split_once('-'))
        else {
            continue;
        };
        let (Ok(start), Ok(end)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16))
        else {
            continue;
        };
        let mut base = start;
        while end
            .checked_sub(base)
            .is_some_and(|room| room >= u64::from(MEM1_SIZE))
        {
            out.push(base);
            base += 0x40_0000;
        }
    }
    out
}

/// Game id if `head` (the first 0x20 bytes of a candidate) is a disc header.
pub fn probe_disc_header(head: &[u8]) -> Option<String> {
    let id = head.get(..6)?;
    let magic = head.get(0x1C..0x20)?;
    if !id
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || u32::from_be_bytes([magic[0], magic[1], magic[2], magic[3]]) != DISC_MAGIC
    {
        return None;
    }
    Some(String::from_utf8_lossy(id).into_owned())
}

/// Runtime addresses of main.rel's sections, from the OS module queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainRelSections {
    pub addresses: Vec<u32>,
}

impl MainRelSections {
    /// `Ok(None)` while main.rel is not linked yet.
    pub fn resolve(memory: &impl GuestMemory) -> Result<Option<Self>> {
        let in_mem1 = |addr: u32| (MEM1_BASE..MEM1_BASE + MEM1_SIZE).contains(&addr);
        let mut module = memory.u32(MODULE_QUEUE)?;
        // The queue is bounded: a corrupt or cyclic list ends the walk.
        for _ in 0..64 {
            if !in_mem1(module) {
                return Ok(None);
            }
            if memory.u32(module)? == MAIN_REL_ID {
                let count = memory.u32(module + 0x0C)?;
                let table = memory.u32(module + 0x10)?;
                let table_end = table.checked_add(MAIN_REL_SECTIONS * 8);
                if count != MAIN_REL_SECTIONS
                    || !in_mem1(table)
                    || !table_end.is_some_and(|end| end <= MEM1_BASE + MEM1_SIZE)
                {
                    return Ok(None);
                }
                let raw = memory.read(table, MAIN_REL_SECTIONS as usize * 8)?;
                let word = |at: usize| {
                    u32::from_be_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]])
                };
                let addresses: Vec<u32> = (0..MAIN_REL_SECTIONS as usize)
                    .map(|index| word(index * 8) & !1)
                    .collect();
                if word(TEXT * 8 + 4) != MAIN_REL_TEXT_SIZE
                    || !in_mem1(addresses[TEXT])
                    || !in_mem1(addresses[BSS])
                {
                    return Ok(None);
                }
                return Ok(Some(Self { addresses }));
            }
            module = memory.u32(module + 4)?;
        }
        Ok(None)
    }

    pub fn address(&self, section: usize, offset: u32) -> u32 {
        self.addresses[section].wrapping_add(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestError;
    use std::cell::RefCell;

    /// MEM1 image backed by a vector.
    struct VecMemory(RefCell<Vec<u8>>);

    impl VecMemory {
        fn new() -> Self {
            Self(RefCell::new(vec![0; MEM1_SIZE as usize]))
        }
        fn put_u32(&self, addr: u32, value: u32) {
            self.write(addr, &value.to_be_bytes()).unwrap();
        }
    }

    impl GuestMemory for VecMemory {
        fn read(&self, addr: u32, len: usize) -> Result<Vec<u8>> {
            let start = addr.wrapping_sub(MEM1_BASE) as usize;
            self.0
                .borrow()
                .get(start..start + len)
                .map(<[u8]>::to_vec)
                .ok_or(TestError::OutOfRange { addr, len })
        }
        fn write(&self, addr: u32, data: &[u8]) -> Result<()> {
            let start = addr.wrapping_sub(MEM1_BASE) as usize;
            self.0.borrow_mut()[start..start + data.len()].copy_from_slice(data);
            Ok(())
        }
    }

    #[test]
    fn finds_4mib_steps_in_dolphin_shm_mappings_only() {
        let maps = "\
7f0d14000000-7f0d16000000 rw-s 00000000 00:1a 42 /dev/shm/dolphin-emu.1234 (deleted)
7f0d16000000-7f0d17800000 rw-p 00000000 00:00 0
7f0f14000000-7f0f15800000 rw-s 00000000 00:1a 42 /dev/shm/dolphin-emu.1234 (deleted)
garbage line
";
        assert_eq!(
            mem1_candidates(maps),
            [
                0x7f0d_1400_0000,
                0x7f0d_1440_0000,
                0x7f0d_1480_0000,
                0x7f0f_1400_0000
            ]
        );
    }

    #[test]
    fn probes_disc_header_game_id_and_magic() {
        let mut head = [0u8; 0x20];
        head[..6].copy_from_slice(b"GFZE01");
        head[0x1c..].copy_from_slice(&DISC_MAGIC.to_be_bytes());
        assert_eq!(probe_disc_header(&head).as_deref(), Some("GFZE01"));
        head[0x1f] ^= 1;
        assert_eq!(probe_disc_header(&head), None);
        head[0x1f] ^= 1;
        head[0] = b'g';
        assert_eq!(probe_disc_header(&head), None);
        assert_eq!(probe_disc_header(&head[..0x10]), None);
    }

    fn link_main_rel(memory: &VecMemory, module: u32, text: u32, bss: u32) {
        let table = module + 0x40;
        memory.put_u32(MODULE_QUEUE, 0x8000_4000);
        // A first, unrelated module links to main.rel.
        memory.put_u32(0x8000_4000, 7);
        memory.put_u32(0x8000_4004, module);
        memory.put_u32(module, MAIN_REL_ID);
        memory.put_u32(module + 0x0C, MAIN_REL_SECTIONS);
        memory.put_u32(module + 0x10, table);
        memory.put_u32(table + 8, text | 1);
        memory.put_u32(table + 12, MAIN_REL_TEXT_SIZE);
        memory.put_u32(table + 5 * 8, 0x8032_7CA0);
        memory.put_u32(table + 6 * 8, bss);
    }

    #[test]
    fn resolves_main_rel_sections_through_the_module_queue() {
        let memory = VecMemory::new();
        link_main_rel(&memory, 0x801B_A6A0, 0x801B_A77C, 0x8037_46E0);
        let sections = MainRelSections::resolve(&memory).unwrap().unwrap();
        assert_eq!(sections.address(TEXT, 0x13D0C), 0x801C_E488);
        assert_eq!(sections.address(DATA5, 0x1DFAC), 0x8034_5C4C);
        assert_eq!(sections.address(BSS, 0x3C30), 0x8037_8310);
    }

    #[test]
    fn main_rel_is_unresolved_until_linked_or_when_shape_differs() {
        let memory = VecMemory::new();
        assert_eq!(MainRelSections::resolve(&memory).unwrap(), None);
        link_main_rel(&memory, 0x801B_A6A0, 0x801B_A77C, 0);
        assert_eq!(MainRelSections::resolve(&memory).unwrap(), None);
        link_main_rel(&memory, 0x801B_A6A0, 0x801B_A77C, 0x8037_46E0);
        memory.put_u32(0x801B_A6A0 + 0x40 + 12, 0x1234);
        assert_eq!(MainRelSections::resolve(&memory).unwrap(), None);
    }

    #[test]
    fn module_queue_cycles_do_not_hang() {
        let memory = VecMemory::new();
        memory.put_u32(MODULE_QUEUE, 0x8000_4000);
        memory.put_u32(0x8000_4000, 7);
        memory.put_u32(0x8000_4004, 0x8000_4000);
        assert_eq!(MainRelSections::resolve(&memory).unwrap(), None);
    }
}
