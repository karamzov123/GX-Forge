//! Guest memory of a Dolphin child process via `/proc/<pid>/mem`.
//!
//! With Yama `ptrace_scope=1` only an ancestor may open another process's
//! memory, so Dolphin must be spawned by this process.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::guest::{GuestMemory, MEM1_BASE, MEM1_SIZE, mem1_candidates, probe_disc_header};
use crate::{Result, TestError};

pub struct ProcessMemory {
    mem: File,
    host_base: u64,
}

impl ProcessMemory {
    /// Treat host address `host_base` of process `pid` as guest 0x80000000.
    pub fn new(pid: u32, host_base: u64) -> Result<Self> {
        let mem = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/proc/{pid}/mem"))?;
        Ok(Self { mem, host_base })
    }

    /// Dump the complete validated MEM1 address space to `path`.
    pub fn dump_mem1(&self, path: &Path) -> Result<()> {
        let image = self.read(MEM1_BASE, MEM1_SIZE as usize)?;
        std::fs::write(path, image)?;
        Ok(())
    }

    /// Find MEM1 in a Dolphin process: the first 4 MiB step of a Dolphin shm
    /// mapping that starts with a disc header. Returns the game id too.
    pub fn locate(pid: u32) -> Result<Option<(Self, String)>> {
        let maps = std::fs::read_to_string(format!("/proc/{pid}/maps"))?;
        for host_base in mem1_candidates(&maps) {
            let memory = Self::new(pid, host_base)?;
            let Ok(head) = memory.read(MEM1_BASE, 0x20) else {
                continue;
            };
            if let Some(game_id) = probe_disc_header(&head) {
                return Ok(Some((memory, game_id)));
            }
        }
        Ok(None)
    }

    fn host(&self, addr: u32, len: usize) -> Result<u64> {
        let offset = addr.checked_sub(MEM1_BASE);
        let in_range = offset.is_some_and(|offset| {
            u64::try_from(len).is_ok_and(|len| u64::from(offset) + len <= u64::from(MEM1_SIZE))
        });
        match offset {
            Some(offset) if in_range => Ok(self.host_base + u64::from(offset)),
            _ => Err(TestError::OutOfRange { addr, len }),
        }
    }
}

impl GuestMemory for ProcessMemory {
    fn read(&self, addr: u32, len: usize) -> Result<Vec<u8>> {
        let host = self.host(addr, len)?;
        let mut data = vec![0u8; len];
        { let mut mem = &self.mem; mem.seek(SeekFrom::Start(host))?; mem.read_exact(&mut data)? };
        Ok(data)
    }

    fn write(&self, addr: u32, data: &[u8]) -> Result<()> {
        let host = self.host(addr, data.len())?;
        { let mut mem = &self.mem; mem.seek(SeekFrom::Start(host))?; mem.write_all(data)? };
        Ok(())
    }
}

// `/proc` is Linux's.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_guest_addresses_through_proc_mem() {
        let mut image = vec![0u8; MEM1_SIZE as usize];
        image[0x30C8..0x30CC].copy_from_slice(&0x8000_4000u32.to_be_bytes());
        let host_base = image.as_mut_ptr() as u64;
        let memory = ProcessMemory::new(std::process::id(), host_base).unwrap();
        assert_eq!(memory.u32(0x8000_30C8).unwrap(), 0x8000_4000);
        memory.write(0x817F_FFFC, &[1, 2, 3, 4]).unwrap();
        assert_eq!(memory.read(0x817F_FFFC, 4).unwrap(), [1, 2, 3, 4]);
        assert_eq!(
            std::hint::black_box(&image)[MEM1_SIZE as usize - 4..],
            [1, 2, 3, 4]
        );
    }

    #[test]
    fn dumps_the_full_mem1_image_to_a_file() {
        let mut image = vec![0u8; MEM1_SIZE as usize];
        image[0x1234] = 0x5A;
        let memory = ProcessMemory::new(std::process::id(), image.as_mut_ptr() as u64).unwrap();
        let path = std::env::temp_dir().join(format!("gx-test-dump-{}", std::process::id()));
        memory.dump_mem1(&path).unwrap();
        let dumped = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(dumped.len(), MEM1_SIZE as usize);
        assert_eq!(dumped[0x1234], 0x5A);
    }

    #[test]
    fn rejects_ranges_outside_mem1() {
        let mut image = vec![0u8; 16];
        let memory = ProcessMemory::new(std::process::id(), image.as_mut_ptr() as u64).unwrap();
        for (addr, len) in [
            (0x7FFF_FFFC, 4),
            (0x817F_FFFE, 4),
            (0x8000_0000, usize::MAX),
            (0xFFFF_FFFF, 1),
        ] {
            assert!(matches!(
                memory.read(addr, len),
                Err(TestError::OutOfRange { .. })
            ));
        }
        assert!(memory.write(0x8180_0000, &[0]).is_err());
    }

    #[test]
    fn locate_finds_nothing_in_a_process_without_dolphin_mappings() {
        assert!(ProcessMemory::locate(std::process::id()).unwrap().is_none());
    }
}
