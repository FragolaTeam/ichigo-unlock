//! Locates Unity's frame-pacing state inside a running `UnityPlayer.dll` (Petit Planet).
//!
//! The technique comes from petit-fps-unlocker (see NOTICE). Unity 2022.3's frame
//! limiter waits for `max(vSyncCount / refreshRate, 1 / targetFrameRate)` while VSync is
//! on and for `1 / targetFrameRate` otherwise; a value `<= 0` means no limit. The
//! variables are found through byte signatures of the code that reads them:
//!
//! * `targetFrameRate` is a global `int`, read by `movd xmm, [rip+rel32]` right after the
//!   call that turns `vSyncCount` into a frame time. Two instruction layouts are known
//!   ([`TARGET_FRAME_RATE_READERS`]); the first one that resolves wins.
//! * `vSyncCount` (optional) lives in the active quality level:
//!   `*QualitySettings -> levels[current].vSyncCount`. The same function that reads it
//!   gives the global and every offset ([`VSYNC_READER`]).
//! * The graphics device keeps its own copy, the sync interval it presents with
//!   (optional, [`DEVICE_VSYNC_WRITER`]). Zeroing only `vSyncCount` leaves the device
//!   waiting for each refresh.
//!
//! Differs from `fps_locator` (Genshin) in what the code gives away: Genshin resolves the
//! *destination* of a setter function reached through calls; here the code *reads* the
//! global through a RIP-relative operand, and the VSync values sit behind pointers that
//! must be followed again on every use because the game rebuilds those objects.
//!
//! Hardening, as for Genshin: every candidate is tried; each global must lie in a writable
//! data section of the module (never code, so a false hit cannot patch instructions);
//! values reached through pointers are only touched when they look like what they are
//! (a quality level below 32, a sync interval of 0 to 4).

use super::memory::MemoryReader;
use super::pattern::{scan_region, Pattern};
use super::pe::{self, PeImage};
use crate::error::{Error, Result};

/// Unity stores at most this many quality levels; a larger current index is garbage.
pub const MAX_QUALITY_LEVELS: i32 = 32;
/// `vSyncCount` and the device's sync interval are 0 (off) to 4 (every fourth refresh).
pub const MAX_SYNC_INTERVAL: u32 = 4;
/// Sanity bounds for offsets read from code. Real values are a few hundred bytes.
const MAX_STRIDE: u32 = 0x1_0000;
const MAX_FIELD_OFFSET: u32 = 0x1_0000;

/// An instruction that reads `targetFrameRate` through a RIP-relative operand.
struct RipReference {
    signature: &'static str,
    /// Where the instruction starts inside the match.
    instruction_offset: usize,
    /// Position of the 32-bit displacement inside the instruction.
    disp_offset: usize,
    /// Instruction length (the displacement is relative to its end).
    length: usize,
}

/// Both sit in the frame limiter, right after the call that turns `vSyncCount` into a frame time:
///
/// ```text
/// call <vsync_frame_time>; movaps xmm1, xmm0; movd xmm0, [targetFrameRate]; cvtdq2ps xmm0, xmm0
/// call <vsync_frame_time>; movd xmm2, [targetFrameRate]; xorps xmm1, xmm1; cvtdq2ps xmm2, xmm2
/// ```
const TARGET_FRAME_RATE_READERS: [RipReference; 2] = [
    RipReference {
        signature: "E8 ? ? ? ? 0F 28 C8 66 0F 6E 05 ? ? ? ? 0F 5B C0",
        instruction_offset: 8,
        disp_offset: 4,
        length: 8,
    },
    RipReference {
        signature: "E8 ? ? ? ? 66 0F 6E 15 ? ? ? ? 0F 57 C9 0F 5B D2",
        instruction_offset: 5,
        disp_offset: 4,
        length: 8,
    },
];

/// ```text
///  0: mov rdx, [QualitySettings]       7: test rdx, rdx      10: je ...
/// 12: movsxd rax, [rdx + current]     16: imul rcx, rax, stride
/// 23: mov rax, [rdx + levels]         27: mov reg, [rcx + rax + vSyncCount]
/// ```
const VSYNC_READER: &str = "48 8B 15 ? ? ? ? 48 85 D2 74 ? 48 63 42 ? 48 69 C8 ? ? ? ? 48 8B 42 ? 8B ? 01 ? ? ? ?";

/// Byte positions of each operand inside a [`VSYNC_READER`] match.
mod vsync_operand {
    pub const QUALITY_SETTINGS_AT: usize = 3; // disp32 of the 7-byte mov at 0
    pub const QUALITY_SETTINGS_LENGTH: usize = 7;
    pub const CURRENT_LEVEL_AT: usize = 15; // disp8 of the movsxd at 12
    pub const LEVEL_STRIDE_AT: usize = 19; // imm32 of the imul at 16
    pub const LEVELS_AT: usize = 26; // disp8 of the mov at 23
    pub const VSYNC_COUNT_AT: usize = 30; // disp32 of the mov at 27
}

/// The graphics device's VSync setter, storing the sync interval it presents with:
///
/// ```text
///  0: mov ebx, edx                     2: mov rcx, rax       5: mov r8, [rax]
///  8: call [r8 + 38h]                 12: mov rax, [device_state]
/// 19: mov [rax + sync_interval], ebx
/// ```
const DEVICE_VSYNC_WRITER: &str = "8B DA 48 8B C8 4C 8B 00 41 FF 50 38 48 8B 05 ? ? ? ? 89 98 ? ? ? ?";

/// Byte positions of each operand inside a [`DEVICE_VSYNC_WRITER`] match.
mod device_operand {
    pub const DEVICE_STATE_INSTRUCTION: usize = 12; // the 7-byte mov
    pub const DEVICE_STATE_DISP: usize = 3;
    pub const DEVICE_STATE_LENGTH: usize = 7;
    pub const SYNC_INTERVAL_AT: usize = 21; // disp32 of the mov at 19
}

/// `*quality_settings -> levels[current].vSyncCount`. The offsets come from the code that reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VsyncPath {
    quality_settings: usize,
    current_level_offset: usize,
    levels_offset: usize,
    level_stride: usize,
    vsync_count_offset: usize,
}

/// `*device_state + sync_interval_offset`: the device's own copy of the VSync setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePath {
    device_state: usize,
    sync_interval_offset: usize,
}

/// Everything found in one `UnityPlayer.dll`. Valid for the process that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnityTargets {
    /// Address of the `targetFrameRate` global.
    pub target_frame_rate: usize,
    vsync: Option<VsyncPath>,
    device_vsync: Option<DevicePath>,
}

impl UnityTargets {
    /// Whether the signatures for turning VSync off were found (the frame-rate cap works without them).
    pub fn has_vsync_control(&self) -> bool {
        self.vsync.is_some() || self.device_vsync.is_some()
    }

    /// Addresses of the VSync values that can be reached *right now* and are plausible.
    /// The objects behind them are heap objects that Unity rebuilds and the graphics device
    /// only exists while it is up, so the chain is walked again on every call; a link that
    /// is missing just means "not there at the moment", not an error.
    pub fn vsync_slots<R: MemoryReader>(&self, reader: &R) -> Vec<usize> {
        let quality_level = self.vsync.as_ref().and_then(|path| path.resolve(reader));
        let device = self.device_vsync.as_ref().and_then(|path| path.resolve(reader));
        quality_level.into_iter().chain(device).collect()
    }
}

impl VsyncPath {
    fn resolve<R: MemoryReader>(&self, reader: &R) -> Option<usize> {
        let settings = pointer_at(reader, self.quality_settings)?;
        let current = reader.read_u32_at(settings.checked_add(self.current_level_offset)?)? as i32;
        if !(0..MAX_QUALITY_LEVELS).contains(&current) {
            return None;
        }
        let levels = pointer_at(reader, settings.checked_add(self.levels_offset)?)?;
        let slot = levels
            .checked_add((current as usize).checked_mul(self.level_stride)?)?
            .checked_add(self.vsync_count_offset)?;
        plausible_sync_interval(reader, slot)
    }
}

impl DevicePath {
    fn resolve<R: MemoryReader>(&self, reader: &R) -> Option<usize> {
        let state = pointer_at(reader, self.device_state)?;
        plausible_sync_interval(reader, state.checked_add(self.sync_interval_offset)?)
    }
}

/// A non-null pointer stored at `address`.
fn pointer_at<R: MemoryReader>(reader: &R, address: usize) -> Option<usize> {
    let value = usize::try_from(reader.read_u64_at(address)?).ok()?;
    (value != 0).then_some(value)
}

fn plausible_sync_interval<R: MemoryReader>(reader: &R, address: usize) -> Option<usize> {
    (reader.read_u32_at(address)? <= MAX_SYNC_INTERVAL).then_some(address)
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A one-byte displacement, which the instruction sign-extends: negative ones are not field offsets.
fn disp8_at(bytes: &[u8], at: usize) -> Option<usize> {
    bytes.get(at).copied().filter(|b| *b < 0x80).map(usize::from)
}

/// Resolves a RIP-relative operand: the displacement at `instruction + disp_offset` is relative
/// to the end of the instruction. Wrapping on purpose: these are addresses in another process.
fn rip_target(hit: usize, bytes: &[u8], instruction: usize, disp_offset: usize, length: usize) -> Option<usize> {
    let disp = i32_at(bytes, instruction.checked_add(disp_offset)?)?;
    let end = hit.checked_add(instruction)?.checked_add(length)?;
    Some(end.wrapping_add(disp as isize as usize))
}

/// The module's headers and the rule for what counts as one of its data globals.
struct Image {
    base: usize,
    pe: PeImage,
}

impl Image {
    fn read<R: MemoryReader>(reader: &R, base: usize) -> Result<Image> {
        Ok(Image { base, pe: pe::read_image(reader, base)? })
    }

    /// `address .. address + len` lies in a writable data section of the image.
    fn is_data(&self, address: usize, len: usize) -> bool {
        address
            .checked_sub(self.base)
            .is_some_and(|rva| self.pe.sections.iter().any(|s| s.is_writable_data() && s.contains(rva, len)))
    }

    /// Visits every hit of `pattern` in the executable sections, in address order, until `visit` accepts one.
    fn find_in_code<R: MemoryReader, T>(
        &self,
        reader: &R,
        pattern: &Pattern,
        mut visit: impl FnMut(usize, &[u8]) -> Option<T>,
    ) -> Option<T> {
        let mut bytes = vec![0u8; pattern.len()];
        for section in self.pe.sections.iter().filter(|s| s.is_executable()) {
            let start = self.base.checked_add(section.virtual_address as usize)?;
            let found = scan_region(reader, start, section.scan_len(), pattern, |hit| {
                // The window was matched a moment ago; a failed re-read just rejects this hit.
                if reader.read_exact_at(hit, &mut bytes) {
                    visit(hit, &bytes)
                } else {
                    None
                }
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }
}

pub fn locate_unity_targets<R: MemoryReader>(reader: &R, module_base: usize) -> Result<UnityTargets> {
    let image = Image::read(reader, module_base)?;
    let target_frame_rate = find_target_frame_rate(reader, &image)?;
    Ok(UnityTargets {
        target_frame_rate,
        vsync: find_vsync_path(reader, &image)?,
        device_vsync: find_device_path(reader, &image)?,
    })
}

fn find_target_frame_rate<R: MemoryReader>(reader: &R, image: &Image) -> Result<usize> {
    for reader_signature in &TARGET_FRAME_RATE_READERS {
        let pattern = Pattern::from_signature(reader_signature.signature)?;
        let found = image.find_in_code(reader, &pattern, |hit, bytes| {
            let var = rip_target(
                hit,
                bytes,
                reader_signature.instruction_offset,
                reader_signature.disp_offset,
                reader_signature.length,
            )?;
            // Must be a data global we can read; the value itself is whatever the game set.
            (image.is_data(var, 4) && reader.read_u32_at(var).is_some()).then_some(var)
        });
        if let Some(var) = found {
            return Ok(var);
        }
    }
    Err(Error::PatternNotFound("Failed to locate Unity's targetFrameRate in the game module.".into()))
}

fn find_vsync_path<R: MemoryReader>(reader: &R, image: &Image) -> Result<Option<VsyncPath>> {
    use vsync_operand::*;
    let pattern = Pattern::from_signature(VSYNC_READER)?;
    Ok(image.find_in_code(reader, &pattern, |hit, b| {
        let quality_settings = rip_target(hit, b, 0, QUALITY_SETTINGS_AT, QUALITY_SETTINGS_LENGTH)?;
        let level_stride = u32_at(b, LEVEL_STRIDE_AT)?;
        let vsync_count_offset = u32_at(b, VSYNC_COUNT_AT)?;
        // The field must fit inside one level, and the level must be a sane size.
        let fits = level_stride > 0 && level_stride <= MAX_STRIDE && vsync_count_offset.checked_add(4)? <= level_stride;
        (fits && image.is_data(quality_settings, 8)).then_some(VsyncPath {
            quality_settings,
            current_level_offset: disp8_at(b, CURRENT_LEVEL_AT)?,
            levels_offset: disp8_at(b, LEVELS_AT)?,
            level_stride: level_stride as usize,
            vsync_count_offset: vsync_count_offset as usize,
        })
    }))
}

fn find_device_path<R: MemoryReader>(reader: &R, image: &Image) -> Result<Option<DevicePath>> {
    use device_operand::*;
    let pattern = Pattern::from_signature(DEVICE_VSYNC_WRITER)?;
    Ok(image.find_in_code(reader, &pattern, |hit, b| {
        let device_state = rip_target(hit, b, DEVICE_STATE_INSTRUCTION, DEVICE_STATE_DISP, DEVICE_STATE_LENGTH)?;
        let sync_interval_offset = u32_at(b, SYNC_INTERVAL_AT)?;
        (sync_interval_offset <= MAX_FIELD_OFFSET && image.is_data(device_state, 8))
            .then_some(DevicePath { device_state, sync_interval_offset: sync_interval_offset as usize })
    }))
}

/// Synthetic `UnityPlayer.dll` shared with the session tests: one valid copy of each
/// signature, the globals they point at and the heap objects behind them.
#[cfg(test)]
pub(crate) mod fixture {
    use crate::engine::memory::mock::{pe_header, MockMemory};

    pub const BASE: usize = 0x1_8000_0000;
    pub const TEXT_RVA: usize = 0x1000;
    pub const DATA_RVA: usize = 0x6000;
    pub const IMAGE_SIZE: u32 = 0x8000;

    pub const TARGET_FPS: usize = BASE + DATA_RVA + 0x10;
    pub const DEVICE_STATE_GLOBAL: usize = BASE + DATA_RVA + 0x30;

    // Heap objects (outside the image).
    pub const SETTINGS: usize = 0x2000_0000;
    pub const LEVELS: usize = 0x2001_0000;
    pub const DEVICE: usize = 0x2002_0000;
    pub const CURRENT_LEVEL_AT: usize = 0x6C;
    pub const LEVELS_AT: usize = 0x28;
    pub const STRIDE: usize = 0x150;
    pub const VSYNC_COUNT_AT: usize = 0x8C;
    pub const SYNC_INTERVAL_AT: usize = 0x338;
    pub const ACTIVE_LEVEL: u32 = 1;

    pub const READER_A: usize = 0x100;
    pub const READER_B: usize = 0x300;
    pub const VSYNC_READER_AT: usize = 0x400;
    pub const DEVICE_WRITER_AT: usize = 0x800;

    fn disp(target_rva: usize, instruction_end_in_text: usize) -> [u8; 4] {
        ((target_rva as i64 - (TEXT_RVA + instruction_end_in_text) as i64) as i32).to_le_bytes()
    }

    /// `call; movaps; movd xmm0, [targetFrameRate]; cvtdq2ps`
    pub fn put_reader_a(text: &mut [u8], at: usize, var_rva: usize) {
        text[at..at + 8].copy_from_slice(&[0xE8, 0, 0, 0, 0, 0x0F, 0x28, 0xC8]);
        text[at + 8..at + 12].copy_from_slice(&[0x66, 0x0F, 0x6E, 0x05]);
        text[at + 12..at + 16].copy_from_slice(&disp(var_rva, at + 16));
        text[at + 16..at + 19].copy_from_slice(&[0x0F, 0x5B, 0xC0]);
    }

    /// `call; movd xmm2, [targetFrameRate]; xorps; cvtdq2ps`
    pub fn put_reader_b(text: &mut [u8], at: usize, var_rva: usize) {
        text[at..at + 5].copy_from_slice(&[0xE8, 0, 0, 0, 0]);
        text[at + 5..at + 9].copy_from_slice(&[0x66, 0x0F, 0x6E, 0x15]);
        text[at + 9..at + 13].copy_from_slice(&disp(var_rva, at + 13));
        text[at + 13..at + 18].copy_from_slice(&[0x0F, 0x57, 0xC9, 0x0F, 0x5B]);
        text[at + 18] = 0xD2;
    }

    pub fn put_vsync_reader(text: &mut [u8], at: usize, global_rva: usize) {
        let mut code = vec![0x48, 0x8B, 0x15, 0, 0, 0, 0, 0x48, 0x85, 0xD2, 0x74, 0x00];
        code.extend([0x48, 0x63, 0x42, CURRENT_LEVEL_AT as u8, 0x48, 0x69, 0xC8]);
        code.extend((STRIDE as u32).to_le_bytes());
        code.extend([0x48, 0x8B, 0x42, LEVELS_AT as u8, 0x8B, 0x84, 0x01]);
        code.extend((VSYNC_COUNT_AT as u32).to_le_bytes());
        assert_eq!(code.len(), 34);
        text[at..at + 34].copy_from_slice(&code);
        text[at + 3..at + 7].copy_from_slice(&disp(global_rva, at + 7));
    }

    pub fn put_device_writer(text: &mut [u8], at: usize, global_rva: usize) {
        text[at..at + 12].copy_from_slice(&[0x8B, 0xDA, 0x48, 0x8B, 0xC8, 0x4C, 0x8B, 0x00, 0x41, 0xFF, 0x50, 0x38]);
        text[at + 12..at + 15].copy_from_slice(&[0x48, 0x8B, 0x05]);
        text[at + 15..at + 19].copy_from_slice(&disp(global_rva, at + 19));
        text[at + 19..at + 21].copy_from_slice(&[0x89, 0x98]);
        text[at + 21..at + 25].copy_from_slice(&(SYNC_INTERVAL_AT as u32).to_le_bytes());
    }

    /// Which signatures the synthetic module contains.
    #[derive(Clone, Copy)]
    pub struct Parts {
        pub reader_a: bool,
        pub reader_b: bool,
        pub vsync: bool,
        pub device: bool,
    }

    impl Parts {
        pub const ALL: Parts = Parts { reader_a: true, reader_b: false, vsync: true, device: true };
    }

    /// Initial state: 60 FPS, VSync on (1) in every place it is kept.
    pub fn image(parts: Parts) -> MockMemory {
        let mut text = vec![0x90u8; 0x2000];
        let data_off = |at: usize| DATA_RVA + at;
        if parts.reader_a {
            put_reader_a(&mut text, READER_A, data_off(0x10));
        }
        if parts.reader_b {
            put_reader_b(&mut text, READER_B, data_off(0x10));
        }
        if parts.vsync {
            put_vsync_reader(&mut text, VSYNC_READER_AT, data_off(0x20));
        }
        if parts.device {
            put_device_writer(&mut text, DEVICE_WRITER_AT, data_off(0x30));
        }

        let mut data = vec![0u8; 0x100];
        data[0x10..0x14].copy_from_slice(&60u32.to_le_bytes());
        data[0x20..0x28].copy_from_slice(&(SETTINGS as u64).to_le_bytes());
        data[0x30..0x38].copy_from_slice(&(DEVICE as u64).to_le_bytes());

        let mut settings = vec![0u8; 0x200];
        settings[CURRENT_LEVEL_AT..CURRENT_LEVEL_AT + 4].copy_from_slice(&ACTIVE_LEVEL.to_le_bytes());
        settings[LEVELS_AT..LEVELS_AT + 8].copy_from_slice(&(LEVELS as u64).to_le_bytes());

        let mut levels = vec![0u8; STRIDE * 3];
        for level in 0..3 {
            let at = level * STRIDE + VSYNC_COUNT_AT;
            levels[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        }

        let mut device = vec![0u8; 0x400];
        device[SYNC_INTERVAL_AT..SYNC_INTERVAL_AT + 4].copy_from_slice(&1u32.to_le_bytes());

        let sections = [(TEXT_RVA as u32, 0x2000, 0x6000_0020), (DATA_RVA as u32, 0x1000, 0xC000_0040)];
        MockMemory::new()
            .map(BASE, pe_header(IMAGE_SIZE, &sections))
            .map(BASE + TEXT_RVA, text)
            .map(BASE + DATA_RVA, data)
            .map(SETTINGS, settings)
            .map(LEVELS, levels)
            .map(DEVICE, device)
    }

    pub const ACTIVE_VSYNC_COUNT: usize = LEVELS + ACTIVE_LEVEL as usize * STRIDE + VSYNC_COUNT_AT;
    pub const DEVICE_SYNC_INTERVAL: usize = DEVICE + SYNC_INTERVAL_AT;
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;
    use crate::engine::memory::mock::MockMemory;

    fn read_u32(mem: &impl MemoryReader, address: usize) -> u32 {
        mem.read_u32_at(address).unwrap()
    }

    #[test]
    fn every_signature_constant_parses() {
        for reader in &TARGET_FRAME_RATE_READERS {
            assert!(Pattern::parse(reader.signature).is_some(), "{}", reader.signature);
        }
        assert_eq!(Pattern::parse(VSYNC_READER).map(|p| p.len()), Some(34));
        assert_eq!(Pattern::parse(DEVICE_VSYNC_WRITER).map(|p| p.len()), Some(25));
    }

    #[test]
    fn operand_positions_stay_inside_their_signatures() {
        // The displacement of a reader is the last 4 bytes of its instruction, which ends inside the match.
        for r in &TARGET_FRAME_RATE_READERS {
            let len = Pattern::parse(r.signature).map(|p| p.len()).unwrap();
            assert!(r.instruction_offset + r.length <= len, "{}", r.signature);
            assert!(r.disp_offset + 4 <= r.length);
        }
        let len_of = |sig: &str| Pattern::parse(sig).map(|p| p.len()).unwrap();
        assert!(vsync_operand::VSYNC_COUNT_AT + 4 <= len_of(VSYNC_READER));
        assert!(device_operand::SYNC_INTERVAL_AT + 4 <= len_of(DEVICE_VSYNC_WRITER));
    }

    #[test]
    fn locates_everything_with_the_first_reader_layout() {
        let mem = image(Parts::ALL);
        let targets = locate_unity_targets(&mem, BASE).unwrap();
        assert_eq!(targets.target_frame_rate, TARGET_FPS);
        assert!(targets.has_vsync_control());
        assert_eq!(targets.vsync_slots(&mem), [ACTIVE_VSYNC_COUNT, DEVICE_SYNC_INTERVAL]);
    }

    #[test]
    fn the_second_reader_layout_resolves_to_the_same_variable() {
        let mem = image(Parts { reader_a: false, reader_b: true, ..Parts::ALL });
        assert_eq!(locate_unity_targets(&mem, BASE).unwrap().target_frame_rate, TARGET_FPS);
    }

    #[test]
    fn fails_closed_when_no_reader_matches() {
        let mem = image(Parts { reader_a: false, ..Parts::ALL });
        let e = locate_unity_targets(&mem, BASE).unwrap_err();
        assert!(matches!(e, Error::PatternNotFound(_)), "{e:?}");
        assert_eq!(e.exit_code(), 4);
    }

    #[test]
    fn unreadable_module_is_a_pattern_error() {
        let e = locate_unity_targets(&MockMemory::new(), BASE).unwrap_err();
        assert!(matches!(e, Error::PatternNotFound(_)));
    }

    #[test]
    fn vsync_signatures_are_optional() {
        let mem = image(Parts { vsync: false, device: false, ..Parts::ALL });
        let targets = locate_unity_targets(&mem, BASE).unwrap();
        assert!(!targets.has_vsync_control());
        assert!(targets.vsync_slots(&mem).is_empty());

        let only_device = image(Parts { vsync: false, ..Parts::ALL });
        let targets = locate_unity_targets(&only_device, BASE).unwrap();
        assert_eq!(targets.vsync_slots(&only_device), [DEVICE_SYNC_INTERVAL]);
    }

    /// Overwrites the code at `at` with a first-layout reader that points at `var_rva`.
    fn plant_reader_a(mem: &MockMemory, at: usize, var_rva: usize) {
        let mut text = vec![0x90u8; 0x2000];
        put_reader_a(&mut text, at, var_rva);
        assert!(mem.write(BASE + TEXT_RVA + at, &text[at..at + 19]));
    }

    #[test]
    fn rejects_a_variable_that_is_not_in_a_data_section() {
        // Pointing at code (RVA 0x1800 is inside .text): patching it would corrupt instructions.
        let mem = image(Parts { reader_a: false, ..Parts::ALL });
        plant_reader_a(&mem, READER_A, TEXT_RVA + 0x800);
        assert!(matches!(locate_unity_targets(&mem, BASE), Err(Error::PatternNotFound(_))));

        // ... and pointing outside the image altogether.
        let mem = image(Parts { reader_a: false, ..Parts::ALL });
        plant_reader_a(&mem, READER_A, 0x20_0000);
        assert!(matches!(locate_unity_targets(&mem, BASE), Err(Error::PatternNotFound(_))));
    }

    #[test]
    fn a_decoy_hit_does_not_hide_the_real_one() {
        // An earlier hit that resolves outside the image is skipped; the real reader is still found.
        let mem = image(Parts::ALL);
        plant_reader_a(&mem, 0x10, 0x20_0000);
        assert_eq!(locate_unity_targets(&mem, BASE).unwrap().target_frame_rate, TARGET_FPS);
    }

    #[test]
    fn vsync_chain_follows_the_active_quality_level() {
        let mem = image(Parts::ALL);
        let targets = locate_unity_targets(&mem, BASE).unwrap();
        // The game switches to level 2: the slot moves with it.
        mem.write(SETTINGS + CURRENT_LEVEL_AT, &2u32.to_le_bytes());
        assert_eq!(targets.vsync_slots(&mem)[0], LEVELS + 2 * STRIDE + VSYNC_COUNT_AT);
    }

    #[test]
    fn vsync_chain_skips_what_is_not_there_or_not_plausible() {
        let mem = image(Parts::ALL);
        let targets = locate_unity_targets(&mem, BASE).unwrap();

        // Graphics device torn down (null state pointer): only the quality-level slot remains.
        mem.write(DEVICE_STATE_GLOBAL, &0u64.to_le_bytes());
        assert_eq!(targets.vsync_slots(&mem), [ACTIVE_VSYNC_COUNT]);

        // Quality settings being rebuilt: garbage level index, then a null levels array.
        mem.write(SETTINGS + CURRENT_LEVEL_AT, &99u32.to_le_bytes());
        assert!(targets.vsync_slots(&mem).is_empty());
        mem.write(SETTINGS + CURRENT_LEVEL_AT, &(-1i32 as u32).to_le_bytes());
        assert!(targets.vsync_slots(&mem).is_empty());
        mem.write(SETTINGS + CURRENT_LEVEL_AT, &ACTIVE_LEVEL.to_le_bytes());
        mem.write(SETTINGS + LEVELS_AT, &0u64.to_le_bytes());
        assert!(targets.vsync_slots(&mem).is_empty());

        // A value that cannot be a sync interval is left alone.
        mem.write(SETTINGS + LEVELS_AT, &(LEVELS as u64).to_le_bytes());
        mem.write(ACTIVE_VSYNC_COUNT, &0xDEAD_BEEFu32.to_le_bytes());
        assert!(targets.vsync_slots(&mem).is_empty());
        assert_eq!(read_u32(&mem, ACTIVE_VSYNC_COUNT), 0xDEAD_BEEF, "locating never writes");
    }
}
