//! Single-device ATA PIO transport. The task file and command behavior
//! follow T13/1153D, ATA/ATAPI-4 draft revision 18 (1998), §§7–9.

mod compact_flash;

use std::sync::Arc;

pub use compact_flash::{CompactFlashCard, InvalidCompactFlashImage};

const SECTOR_BYTES: usize = 512;
const BSY: u8 = 0x80;
const READY: u8 = 0x50; // DRDY | DSC
const DRQ: u8 = 0x08;
const ERR: u8 = 0x01;
const ABRT: u8 = 0x04;
const IDNF: u8 = 0x10;
const NIEN: u8 = 0x02;
const SRST: u8 = 0x04;
const LBA: u8 = 0x40;
const DEVICE_1: u8 = 0x10;
const MAX_MULTIPLE: u8 = 16;

pub(crate) const DATA: u32 = 0;
pub(crate) const STATUS: u32 = 7;
const CONTROL: u32 = 0x406;

/// Geometry must describe the complete raw image in 512-byte sectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IdeGeometry {
    /// Number of cylinders.
    pub cylinders: u16,
    /// Number of heads (1–16).
    pub heads: u8,
    /// Number of sectors per track (1–63).
    pub sectors: u8,
}

/// The raw image cannot be represented by the supplied ATA geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidIdeImage;

impl std::fmt::Display for InvalidIdeImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ATA image size must match a nonzero CHS geometry with 1–16 heads and 1–63 sectors per track")
    }
}

impl std::error::Error for InvalidIdeImage {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
enum Transfer {
    Identify {
        word: usize,
    },
    Read {
        offset: usize,
        remaining: u16,
        sectors_in_block: u8,
        block_size: u8,
    },
    Write(WriteBlock),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct WriteBlock {
    lba: usize,
    remaining: u16,
    block_size: u8,
    bytes: Vec<u8>,
}

impl WriteBlock {
    fn sectors(&self) -> u16 {
        self.remaining.min(u16::from(self.block_size))
    }

    fn byte_count(&self) -> usize {
        usize::from(self.sectors()) * SECTOR_BYTES
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Pending {
    Command(u8),
    NextBlock,
    Reset,
    CommitWrite,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Ide {
    #[serde(with = "image_bytes")]
    image: Arc<[u8]>,
    writable: bool,
    geometry: IdeGeometry,
    heads: u8,
    sectors: u8,
    control: u8,
    device: u8,
    error: u8,
    count: u8,
    address: [u8; 3],
    status: u8,
    multiple: u8,
    interrupt: bool,
    pending: Option<Pending>,
    transfer: Option<Transfer>,
}

impl Ide {
    pub(crate) fn new(
        bytes: Vec<u8>,
        geometry: IdeGeometry,
        writable: bool,
    ) -> Result<Self, InvalidIdeImage> {
        if !valid_image(geometry, bytes.len()) {
            return Err(InvalidIdeImage);
        }
        Ok(Self::with_geometry(bytes, geometry, writable))
    }

    /// A drive whose geometry the caller has checked.
    fn with_geometry(bytes: Vec<u8>, geometry: IdeGeometry, writable: bool) -> Self {
        Self {
            image: bytes.into(),
            writable,
            geometry,
            heads: geometry.heads,
            sectors: geometry.sectors,
            control: 0,
            device: 0,
            error: 1,
            count: 1,
            address: [1, 0, 0],
            status: READY,
            multiple: 0,
            interrupt: false,
            pending: None,
            transfer: None,
        }
    }

    pub(crate) const fn irq(&self) -> bool {
        self.interrupt && self.control & NIEN == 0 && self.device & DEVICE_1 == 0
    }

    pub(crate) const fn len(&self) -> u64 {
        (self.geometry.cylinders as u64)
            * (self.geometry.heads as u64)
            * (self.geometry.sectors as u64)
            * (SECTOR_BYTES as u64)
    }

    pub(crate) const fn position(&self) -> Option<u64> {
        match self.transfer {
            Some(Transfer::Read { offset, .. }) => Some(offset as u64),
            Some(Transfer::Write(ref block)) => {
                Some((block.lba * SECTOR_BYTES + block.bytes.len()) as u64)
            }
            _ => None,
        }
    }

    pub(crate) const fn peek(&self, reg: u32) -> u8 {
        if self.device & DEVICE_1 != 0 {
            return if matches!(reg, STATUS | CONTROL) {
                1
            } else {
                0
            };
        }
        if self.status & BSY != 0 {
            return self.status;
        }
        match reg {
            1 => self.error,
            2 => self.count,
            3..=5 => self.address[(reg - 3) as usize],
            6 => self.device | 0xa0,
            STATUS | CONTROL => self.status,
            _ => 0xff,
        }
    }

    pub(crate) fn read(&mut self, reg: u32) -> u8 {
        let value = self.peek(reg);
        if reg == STATUS {
            self.interrupt = false;
        }
        value
    }

    pub(crate) fn write(&mut self, reg: u32, value: u8) {
        if reg == CONTROL {
            let was_reset = self.control & SRST != 0;
            self.control = value;
            if value & SRST != 0 {
                self.status = BSY;
                self.interrupt = false;
                self.pending = None;
                self.transfer = None;
            } else if was_reset {
                self.pending = Some(Pending::Reset);
            }
            return;
        }
        if self.status & BSY != 0 {
            return;
        }
        match reg {
            2 => self.count = value,
            3..=5 => self.address[(reg - 3) as usize] = value,
            6 => self.device = value,
            STATUS if self.device & DEVICE_1 == 0 => {
                self.interrupt = false;
                self.transfer = None;
                self.status = BSY;
                self.pending = Some(Pending::Command(value));
            }
            _ => {}
        }
    }

    pub(crate) fn service(&mut self) {
        match self.pending.take() {
            Some(Pending::Command(command)) => self.command(command),
            Some(Pending::NextBlock) => {
                self.status = READY | DRQ;
                self.interrupt = true;
            }
            Some(Pending::Reset) => self.reset(),
            Some(Pending::CommitWrite) => self.commit_write(),
            None => {}
        }
    }

    pub(crate) fn power_cycle(&mut self) {
        self.control = 0;
        self.reset();
    }

    fn reset(&mut self) {
        self.device = 0;
        self.error = 1;
        self.count = 1;
        self.address = [1, 0, 0];
        self.status = READY;
        self.multiple = 0;
        self.interrupt = false;
        self.pending = None;
        self.transfer = None;
        self.heads = self.geometry.heads;
        self.sectors = self.geometry.sectors;
    }

    fn command(&mut self, command: u8) {
        self.status = READY;
        self.error = 0;
        self.interrupt = true;
        match command {
            0x10..=0x1f => {} // RECALIBRATE
            0x90 => {
                // EXECUTE DEVICE DIAGNOSTIC
                self.reset();
                self.interrupt = true;
            }
            0x91 if (1..=63).contains(&self.count) => {
                self.heads = (self.device & 0x0f) + 1;
                self.sectors = self.count;
            }
            0xc6 if self.count <= MAX_MULTIPLE
                && (self.count == 0 || self.count.is_power_of_two()) =>
            {
                self.multiple = self.count;
            }
            0xec => {
                self.transfer = Some(Transfer::Identify { word: 0 });
                self.status |= DRQ;
            }
            0x20 | 0x21 => self.start_read(1),
            0xc4 if self.multiple != 0 => self.start_read(self.multiple),
            0x30 | 0x31 if self.writable => self.start_write(1),
            0xc5 if self.writable && self.multiple != 0 => self.start_write(self.multiple),
            0xe7 if self.writable => {} // Completed blocks already reside in the image.
            _ => self.fail(ABRT),
        }
    }

    /// End a command that moves no data.
    fn succeed(&mut self) {
        self.status = READY;
        self.error = 0;
        self.interrupt = true;
    }

    /// End a command that only looks for its sectors: `count` of them, or one.
    fn check_addresses(&mut self, count: bool) {
        self.succeed();
        let found = if count {
            self.transfer_range().is_some()
        } else {
            self.lba()
                .is_some_and(|lba| lba < self.image.len() / SECTOR_BYTES)
        };
        if !found {
            self.fail(IDNF);
        }
    }

    fn fail(&mut self, error: u8) {
        self.status = READY | ERR;
        self.error = error;
    }

    fn lba(&self) -> Option<usize> {
        let [sector, low, high] = self.address;
        let head = self.device & 0x0f;
        if self.device & LBA != 0 {
            return Some(u32::from_le_bytes([sector, low, high, head]) as usize);
        }
        if sector == 0 || sector > self.sectors || head >= self.heads {
            return None;
        }
        let cylinder = usize::from(u16::from_le_bytes([low, high]));
        Some(
            (cylinder * usize::from(self.heads) + usize::from(head)) * usize::from(self.sectors)
                + usize::from(sector - 1),
        )
    }

    fn set_lba(&mut self, lba: usize) {
        let (head, address) = if self.device & LBA != 0 {
            let [sector, low, high, head] = (lba as u32).to_le_bytes();
            (head, [sector, low, high])
        } else {
            let track = lba / usize::from(self.sectors);
            let sector = (lba % usize::from(self.sectors)) as u8 + 1;
            let [low, high] = ((track / usize::from(self.heads)) as u16).to_le_bytes();
            ((track % usize::from(self.heads)) as u8, [sector, low, high])
        };
        self.device = (self.device & 0xf0) | (head & 0x0f);
        self.address = address;
    }

    fn transfer_range(&self) -> Option<(usize, u16)> {
        let remaining = if self.count == 0 {
            256
        } else {
            u16::from(self.count)
        };
        let lba = self.lba()?;
        (lba + usize::from(remaining) <= self.image.len() / SECTOR_BYTES)
            .then_some((lba, remaining))
    }

    fn start_read(&mut self, block_size: u8) {
        let Some((lba, remaining)) = self.transfer_range() else {
            self.fail(IDNF);
            return;
        };
        self.transfer = Some(Transfer::Read {
            offset: lba * SECTOR_BYTES,
            remaining,
            sectors_in_block: block_size,
            block_size,
        });
        self.status |= DRQ;
    }

    pub(crate) const fn peek_word(&self) -> u16 {
        if self.status & DRQ == 0 || self.device & DEVICE_1 != 0 {
            return 0xffff;
        }
        match self.transfer {
            // Byte-addressable data is available only through the 16-bit port.
            Some(Transfer::Identify { word }) => self.identity_word(word).swap_bytes(),
            Some(Transfer::Read { .. } | Transfer::Write(_)) | None => 0xffff,
        }
    }

    pub(crate) fn data_word(&self) -> u16 {
        if self.status & DRQ != 0
            && self.device & DEVICE_1 == 0
            && let Some(Transfer::Read { offset, .. }) = self.transfer
        {
            // Gayle places ATA D7–D0 on the upper Amiga data byte. The
            // ATA low byte carries the first byte of a raw disk sector.
            return u16::from_be_bytes([self.image[offset], self.image[offset + 1]]);
        }
        self.peek_word()
    }

    pub(crate) fn read_word(&mut self) -> u16 {
        let value = self.data_word();
        if self.status & DRQ == 0 || self.device & DEVICE_1 != 0 {
            return value;
        }
        if matches!(self.transfer, Some(Transfer::Write(_))) {
            return value;
        }
        self.transfer = match self.transfer.take() {
            Some(Transfer::Identify { word }) if word < 255 => {
                Some(Transfer::Identify { word: word + 1 })
            }
            Some(Transfer::Read {
                mut offset,
                mut remaining,
                mut sectors_in_block,
                block_size,
            }) => {
                offset += 2;
                if offset.is_multiple_of(SECTOR_BYTES) {
                    remaining -= 1;
                    self.count = remaining as u8;
                    if remaining == 0 {
                        self.status = READY;
                        self.transfer = None;
                        return value;
                    }
                    self.set_lba(offset / SECTOR_BYTES);
                    sectors_in_block -= 1;
                    if sectors_in_block == 0 {
                        sectors_in_block = block_size;
                        self.status = BSY;
                        self.pending = Some(Pending::NextBlock);
                    }
                }
                Some(Transfer::Read {
                    offset,
                    remaining,
                    sectors_in_block,
                    block_size,
                })
            }
            _ => {
                self.status = READY;
                None
            }
        };
        value
    }

    fn start_write(&mut self, block_size: u8) {
        let Some((lba, remaining)) = self.transfer_range() else {
            self.fail(IDNF);
            return;
        };
        self.transfer = Some(Transfer::Write(WriteBlock {
            lba,
            remaining,
            block_size,
            bytes: Vec::with_capacity(usize::from(block_size) * SECTOR_BYTES),
        }));
        // ATA/ATAPI-4 §9.8 Figure 13: the host polls for the first data-out
        // block. Later blocks and completion assert INTRQ.
        self.interrupt = false;
        self.status = READY | DRQ;
    }

    pub(crate) fn write_word(&mut self, value: u16) {
        if self.status & DRQ == 0 || self.device & DEVICE_1 != 0 {
            return;
        }
        let Some(Transfer::Write(block)) = &mut self.transfer else {
            return;
        };
        // The upper Amiga data byte is the first byte of a raw disk sector.
        block.bytes.extend_from_slice(&value.to_be_bytes());
        if block.bytes.len() == block.byte_count() {
            self.status = BSY;
            self.pending = Some(Pending::CommitWrite);
        }
    }

    fn commit_write(&mut self) {
        let Some(Transfer::Write(mut block)) = self.transfer.take() else {
            return;
        };
        let start = block.lba * SECTOR_BYTES;
        Arc::make_mut(&mut self.image)[start..start + block.bytes.len()]
            .copy_from_slice(&block.bytes);
        let sectors = block.sectors();
        block.remaining -= sectors;
        self.count = block.remaining as u8;
        self.status = READY;
        self.interrupt = true;
        if block.remaining != 0 {
            block.lba += usize::from(sectors);
            self.set_lba(block.lba);
            block.bytes.clear();
            self.transfer = Some(Transfer::Write(block));
            self.status |= DRQ;
        }
    }

    pub(crate) fn export(&self) -> Option<&[u8]> {
        if !self.writable
            || matches!(self.transfer, Some(Transfer::Write(_)))
            || matches!(self.pending, Some(Pending::Command(0x30 | 0x31 | 0xc5)))
        {
            return None;
        }
        Some(&self.image)
    }

    pub(crate) const fn is_writable(&self) -> bool {
        self.writable
    }

    pub(crate) const fn geometry(&self) -> IdeGeometry {
        self.geometry
    }

    pub(crate) fn valid_snapshot(&self) -> bool {
        valid_image(self.geometry, self.image.len()) && self.valid_transport()
    }

    /// Whether the registers and any transfer fit the image.
    fn valid_transport(&self) -> bool {
        if !(1..=16).contains(&self.heads)
            || !(1..=63).contains(&self.sectors)
            || (self.multiple != 0
                && (self.multiple > MAX_MULTIPLE || !self.multiple.is_power_of_two()))
        {
            return false;
        }
        let sectors = self.image.len() / SECTOR_BYTES;
        let committing = matches!(self.pending, Some(Pending::CommitWrite));
        match &self.transfer {
            Some(Transfer::Identify { word }) => *word < 256 && !committing,
            Some(Transfer::Read {
                offset,
                remaining,
                sectors_in_block,
                block_size,
            }) => {
                *offset < self.image.len()
                    && offset.is_multiple_of(2)
                    && (1..=256).contains(remaining)
                    && usize::from(*remaining) <= sectors - offset / SECTOR_BYTES
                    && (1..=MAX_MULTIPLE).contains(block_size)
                    && (1..=*block_size).contains(sectors_in_block)
                    && !committing
            }
            Some(Transfer::Write(block)) => {
                self.writable
                    && (1..=256).contains(&block.remaining)
                    && block
                        .lba
                        .checked_add(usize::from(block.remaining))
                        .is_some_and(|end| end <= sectors)
                    && (1..=MAX_MULTIPLE).contains(&block.block_size)
                    && block.bytes.len().is_multiple_of(2)
                    && if committing {
                        self.status == BSY && block.bytes.len() == block.byte_count()
                    } else {
                        self.status == READY | DRQ && block.bytes.len() < block.byte_count()
                    }
            }
            None => !committing,
        }
    }

    const fn identity_word(&self, word: usize) -> u16 {
        let total = self.len() / SECTOR_BYTES as u64;
        let cylinders = total / ((self.heads as u64) * (self.sectors as u64));
        let translated = cylinders * (self.heads as u64) * (self.sectors as u64);
        match word {
            0 => 0x0040, // Fixed ATA disk.
            1 => self.geometry.cylinders,
            3 => self.geometry.heads as u16,
            6 => self.geometry.sectors as u16,
            10..=19 => identify_string(b"0001", word - 10),
            23..=26 => identify_string(b"1.0", word - 23),
            27..=46 => identify_string(b"Emu198x IDE", word - 27),
            47 => 0x8000 | MAX_MULTIPLE as u16,
            49 => 0x0200, // LBA, PIO only.
            53 => 1,
            54 => {
                if cylinders > u16::MAX as u64 {
                    u16::MAX
                } else {
                    cylinders as u16
                }
            }
            55 => self.heads as u16,
            56 => self.sectors as u16,
            57 => translated as u16,
            58 => (translated >> 16) as u16,
            59 => 0x0100 | self.multiple as u16,
            60 => total as u16,
            61 => (total >> 16) as u16,
            _ => 0,
        }
    }
}

fn valid_image(geometry: IdeGeometry, len: usize) -> bool {
    geometry.cylinders != 0
        && (1..=16).contains(&geometry.heads)
        && (1..=63).contains(&geometry.sectors)
        && (usize::from(geometry.cylinders)
            * usize::from(geometry.heads)
            * usize::from(geometry.sectors))
        .checked_mul(SECTOR_BYTES)
            == Some(len)
}

mod image_bytes {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<[u8]>, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(Into::into)
    }
}

const fn identify_string(string: &[u8], word: usize) -> u16 {
    let first = if word * 2 < string.len() {
        string[word * 2]
    } else {
        b' '
    };
    let second = if word * 2 + 1 < string.len() {
        string[word * 2 + 1]
    } else {
        b' '
    };
    u16::from_be_bytes([first, second])
}

#[cfg(test)]
mod tests {
    use crate::{GAYLE_CS_IDE, Gayle, IdeGeometry};

    const DATA: u32 = 0xda0000;
    const ERROR: u32 = 0xda0004;
    const COUNT: u32 = 0xda0008;
    const SECTOR: u32 = 0xda000c;
    const DEVICE: u32 = 0xda0018;
    const STATUS: u32 = 0xda001c;
    const ALT_STATUS: u32 = 0xda1018;
    const REQUEST: u32 = 0xda9000;
    const ENABLE: u32 = 0xdaa000;

    fn drive() -> Gayle {
        let geometry = IdeGeometry {
            cylinders: 2,
            heads: 1,
            sectors: 4,
        };
        let mut bytes = vec![0; 4096];
        for (sector, data) in bytes.as_chunks_mut::<512>().0.iter_mut().enumerate() {
            data[0] = 0x52;
            data[1] = sector as u8;
        }
        let mut gayle = Gayle::new();
        gayle
            .attach_read_only_ide(bytes, geometry)
            .expect("valid geometry");
        gayle
    }

    #[test]
    fn a1200_gayle_identification_shifts_on_bus_reads_only() {
        let mut gayle = drive();
        let port = crate::AGA_GAYLE_ID_PORT;
        gayle.write(port, 0);
        let mut id = 0;
        for _ in 0..8 {
            assert_eq!(gayle.peek_bus_word(port), u16::from(gayle.read(port)) << 8);
            id = (id << 1) | (gayle.read_bus(port) >> 7);
        }
        assert_eq!(id, 0xd1);
        assert_eq!(gayle.read_bus(port), 0);
        gayle.write_word(port, 0);
        assert_eq!(gayle.read_bus_word(port), 0x8000);
    }

    #[test]
    fn identify_distinguishes_ata_status_from_gayles_irq_latch() {
        let mut gayle = drive();
        gayle.write(ENABLE, GAYLE_CS_IDE);
        gayle.write(STATUS, 0xec);
        assert_eq!(gayle.read_bus(ALT_STATUS), 0x80);
        assert!(!gayle.int2_pending());
        gayle.service_ide();
        assert_eq!(gayle.read_bus(ALT_STATUS), 0x58);
        assert!(gayle.ide_irq_pending());
        assert!(gayle.int2_pending());
        assert_eq!(gayle.read(STATUS), 0x58);
        assert!(gayle.ide_irq_pending());
        assert_eq!(gayle.read_bus(STATUS), 0x58);
        assert!(!gayle.ide_irq_pending());
        assert!(gayle.int2_pending());
        gayle.write(REQUEST, 0x7c);
        assert!(!gayle.int2_pending());

        assert_eq!(gayle.peek_bus_word(DATA), 0x4000);
        let identity: Vec<_> = (0..256).map(|_| gayle.read_bus_word(DATA)).collect();
        assert_eq!(identity[0], 0x4000);
        assert_eq!(identity[1], 0x0200);
        assert_eq!(identity[6], 0x0400);
        assert_eq!(identity[60], 0x0800);
        assert_eq!(gayle.read_bus(STATUS), 0x50);
    }

    #[test]
    fn read_multiple_crosses_a_chs_track_and_interrupts_per_block() {
        let mut gayle = drive();
        gayle.write(COUNT, 2);
        gayle.write(STATUS, 0xc6);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        gayle.write(COUNT, 3);
        gayle.write(SECTOR, 4);
        gayle.write(STATUS, 0xc4);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x58);
        for sector in 3..5 {
            assert_eq!(gayle.peek_bus_word(DATA), 0x5200 | sector);
            assert_eq!(gayle.read_bus_word(DATA + 2), 0x5200 | sector);
            for _ in 1..256 {
                assert_eq!(gayle.read_bus_word(DATA), 0);
            }
        }
        assert_eq!(gayle.read_bus(STATUS), 0x80);
        assert!(!gayle.ide_irq_pending());
        gayle.service_ide();
        assert!(gayle.ide_irq_pending());
        assert_eq!(gayle.read_bus(STATUS), 0x58);
        assert_eq!(gayle.read_bus(COUNT), 1);
        assert_eq!(gayle.read_bus(SECTOR), 2);
        assert_eq!(gayle.read_bus_word(DATA), 0x5205);
        for _ in 1..256 {
            gayle.read_bus_word(DATA);
        }
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        assert_eq!(gayle.read_bus(COUNT), 0);
    }

    #[test]
    fn failed_replacement_keeps_the_disk_and_power_cycle_cancels_pio() {
        let mut gayle = drive();
        let geometry = IdeGeometry {
            cylinders: 2,
            heads: 1,
            sectors: 4,
        };
        assert_eq!(
            gayle
                .attach_read_only_ide(vec![0; 512], geometry)
                .expect_err("a partial image cannot replace the disk"),
            crate::InvalidIdeImage,
        );

        gayle.write(ENABLE, GAYLE_CS_IDE);
        gayle.write(SECTOR, 2);
        gayle.write(STATUS, 0x20);
        gayle.service_ide();
        assert!(gayle.int2_pending());
        assert_eq!(
            gayle.diagnostic_snapshot().ide.media_position_bytes,
            Some(512)
        );
        assert_eq!(gayle.read_bus_word(DATA), 0x5201);

        gayle.reset();
        assert!(gayle.has_ide());
        assert!(!gayle.int2_pending());
        assert_eq!(gayle.read_bus_word(DATA), 0xffff);
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        assert_eq!(gayle.read_bus(COUNT), 1);
        assert_eq!(gayle.read_bus(SECTOR), 1);
        gayle.write(STATUS, 0x20);
        gayle.service_ide();
        assert_eq!(gayle.read_bus_word(DATA), 0x5200);
    }

    fn writable_drive() -> Gayle {
        let mut gayle = Gayle::new();
        gayle
            .attach_writable_ide(
                vec![0; 4096],
                IdeGeometry {
                    cylinders: 2,
                    heads: 1,
                    sectors: 4,
                },
            )
            .expect("valid writable image");
        gayle
    }

    #[test]
    fn write_multiple_interrupts_after_each_block_and_survives_restore() {
        let mut gayle = writable_drive();
        assert!(!gayle.diagnostic_snapshot().ide.writes_discarded);
        gayle.write(ENABLE, GAYLE_CS_IDE);
        gayle.write(COUNT, 2);
        gayle.write(STATUS, 0xc6);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        gayle.write(REQUEST, 0x7c);

        gayle.write(COUNT, 3);
        gayle.write(SECTOR, 4);
        gayle.write(STATUS, 0xc5);
        assert!(gayle.export_writable_ide().is_none());
        gayle.service_ide();
        assert_eq!(gayle.read_bus(ALT_STATUS), 0x58);
        assert!(!gayle.int2_pending());
        assert_eq!(gayle.read_bus_word(DATA), 0xffff);
        gayle.write_word(DATA, 0x0123);
        assert_eq!(
            gayle.diagnostic_snapshot().ide.media_position_bytes,
            Some(1538)
        );

        let state = gayle.ide_state().expect("mounted state");
        assert_eq!(state.geometry().cylinders, 2);
        let mut restored = Gayle::from_register_state(gayle.register_state());
        restored
            .restore_ide_state(Some(state))
            .expect("valid write state");
        assert!(restored.export_writable_ide().is_none());
        for _ in 1..512 {
            restored.write_word(DATA + 2, 0x4567);
        }
        assert_eq!(restored.read_bus(ALT_STATUS), 0x80);
        assert!(!restored.int2_pending());
        assert!(restored.export_writable_ide().is_none());
        let pending = restored.ide_state();
        restored.restore_ide_state(pending).expect("pending block");
        restored.service_ide();
        assert!(restored.int2_pending());
        assert_eq!(restored.read_bus(STATUS), 0x58);
        assert_eq!(restored.read_bus(COUNT), 1);
        assert_eq!(restored.read_bus(SECTOR), 2);
        assert_eq!(restored.read_bus(0xda0010), 1);
        restored.write(REQUEST, 0x7c);
        for _ in 0..256 {
            restored.write_word(DATA, 0x89ab);
        }
        restored.service_ide();
        assert!(restored.int2_pending());
        assert_eq!(restored.read_bus(STATUS), 0x50);
        assert_eq!(restored.read_bus(COUNT), 0);
        let image = restored.export_writable_ide().expect("complete image");
        assert_eq!(&image[1536..1540], &[0x01, 0x23, 0x45, 0x67]);
        assert!(
            image[1540..2560]
                .as_chunks::<2>()
                .0
                .iter()
                .all(|&word| word == [0x45, 0x67])
        );
        assert!(
            image[2560..3072]
                .as_chunks::<2>()
                .0
                .iter()
                .all(|&word| word == [0x89, 0xab])
        );
        assert_eq!(&image[3072..], &[0; 1024]);
        gayle.reset();
        assert_eq!(
            gayle.export_writable_ide().expect("original clone"),
            &[0; 4096]
        );
    }

    #[test]
    fn write_sectors_rejects_out_of_range_and_reset_discards_partial_data() {
        let mut gayle = writable_drive();
        gayle.write(DEVICE, 0xe0);
        gayle.write(SECTOR, 8);
        gayle.write(STATUS, 0x30);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x51);
        assert_eq!(gayle.read_bus(ERROR), 0x10);

        gayle.write(SECTOR, 7);
        gayle.write(STATUS, 0x31);
        gayle.service_ide();
        for _ in 0..256 {
            gayle.write_word(DATA, 0x1234);
        }
        gayle.service_ide();
        gayle.write(SECTOR, 6);
        gayle.write(COUNT, 1);
        gayle.write(STATUS, 0x30);
        gayle.service_ide();
        gayle.write_word(DATA, 0xabcd);
        gayle.write(ALT_STATUS, 4);
        gayle.write(ALT_STATUS, 0);
        gayle.service_ide();
        let image = gayle
            .export_writable_ide()
            .expect("write no longer pending");
        assert_eq!(&image[3072..3584], &[0; 512]);
        assert!(
            image[3584..]
                .as_chunks::<2>()
                .0
                .iter()
                .all(|&word| word == [0x12, 0x34])
        );
        gayle.write(STATUS, 0xe7);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        gayle.restore_ide_state(None).expect("unmount");
        assert!(!gayle.has_ide());
        assert!(gayle.ide_state().is_none());
    }

    #[test]
    fn restore_checks_transport_bounds_before_replacing_the_drive() {
        let mut gayle = drive();
        for command in [0xec, 0x20] {
            gayle.write(STATUS, command);
            gayle.service_ide();
            let state = gayle.ide_state().expect("mounted drive");
            assert!(state.is_valid());
            let mut invalid = state.clone();
            match invalid.ide.transfer.as_mut().expect("data transfer") {
                super::Transfer::Identify { word } => *word = 256,
                super::Transfer::Read { offset, .. } => *offset = usize::MAX,
                super::Transfer::Write(_) => unreachable!("read command"),
            }
            assert!(gayle.restore_ide_state(Some(invalid)).is_err());
            assert!(gayle.ide_state().expect("unchanged drive").is_valid());
            gayle.restore_ide_state(Some(state)).expect("valid state");
        }
        let mut state = gayle.ide_state().expect("mounted drive");
        state.ide.heads = 0;
        assert!(!state.is_valid());
        state.ide.heads = 1;
        state.ide.transfer = None;
        state.ide.pending = Some(super::Pending::CommitWrite);
        assert!(!state.is_valid());
    }

    #[test]
    fn write_aborts_and_lba_reads_the_original_bytes() {
        let mut gayle = drive();
        gayle.write(ALT_STATUS, 2); // nIEN masks the line.
        gayle.write(DEVICE, 0xe0);
        gayle.write(SECTOR, 6);
        gayle.write(STATUS, 0x30);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(ALT_STATUS), 0x51);
        assert_eq!(gayle.read_bus(ERROR), 4);
        assert!(!gayle.ide_irq_pending());
        for _ in 0..256 {
            gayle.write_word(DATA, 0xffff);
        }
        gayle.write(ALT_STATUS, 0);
        assert!(gayle.ide_irq_pending());
        gayle.write(STATUS, 0x20);
        gayle.service_ide();
        assert_eq!(gayle.read_bus_word(DATA), 0x5206);
        gayle.write(ALT_STATUS, 4); // SRST cancels the transfer.
        assert_eq!(gayle.read_bus(ALT_STATUS), 0x80);
        gayle.write(ALT_STATUS, 0);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x50);
        assert_eq!(gayle.read_bus(ERROR), 1);
        gayle.write(DEVICE, 0xf0);
        assert_eq!(gayle.read_bus(STATUS), 1);
        gayle.write(DEVICE, 0xe0);
        gayle.write(SECTOR, 8);
        gayle.write(STATUS, 0x20);
        gayle.service_ide();
        assert_eq!(gayle.read_bus(STATUS), 0x51);
        assert_eq!(gayle.read_bus(ERROR), 0x10);
    }
}
