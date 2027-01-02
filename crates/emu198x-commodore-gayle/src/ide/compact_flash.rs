//! A CompactFlash storage card for the PCMCIA slot, in an adapter.
//!
//! The registers, the lines and the command set follow the CompactFlash
//! Association's *CF+ and CompactFlash Specification*, revision 2.0 (2003). The
//! task file behind them is the same one an IDE drive has.
//!
//! The card starts unconfigured, with its task file in common memory. Software
//! picks one of four places for it by writing a number to the Configuration
//! Option Register (Tables 25 and 31). Any other number is reserved, and the
//! task file then answers nowhere.

use super::{
    BSY, CONTROL, DEVICE_1, DRQ, ERR, IDNF, Ide, IdeGeometry, MAX_MULTIPLE, Pending, READY,
    SECTOR_BYTES, STATUS, Transfer, identify_string,
};
use crate::{PCMCIA_OPEN_BUS, PcmciaCard, PcmciaCardStatus, PcmciaSpace};

/// The most sectors that a 28-bit sector number reaches.
const MAX_SECTORS: usize = 1 << 28;

/// The card has address lines A0 to A10 only, so its memory repeats.
const MEMORY_MASK: u32 = 0x7FF;
/// The configuration registers in attribute memory (section 4.4).
const CONFIG_BASE: u32 = 0x200;

/// Configuration Option Register: hold the card in reset.
const SOFT_RESET: u8 = 0x80;
/// Configuration Option Register: hold an interrupt low until it is served.
const LEVEL_INTERRUPTS: u8 = 0x40;
/// Configuration Option Register: where the task file is.
const CONFIG_INDEX: u8 = 0x3F;
/// Card Configuration and Status Register: the bits software can set.
const STATUS_WRITABLE: u8 = 0x64;
/// Card Configuration and Status Register: signal a change on pin 46.
const SIGNAL_CHANGE: u8 = 0x40;
/// Pin Replacement Register: READY has changed.
const READY_CHANGED: u8 = 0x20;
/// Pin Replacement Register: write-protect has changed.
const PROTECT_CHANGED: u8 = 0x10;
/// Socket and Copy Register: the drive number of a pair of cards.
const DRIVE_NUMBER: u8 = 0x10;

/// The length of a pulse-mode interrupt, in calls to [`PcmciaCard::service`].
/// It is half a microsecond at 28.6 MHz, the fastest an Amiga board calls.
const PULSE: u8 = 15;

// Task-file registers past the eight that an IDE drive has (Table 33).
const DUPLICATE_DATA: u8 = 8;
const DUPLICATE_ODD_DATA: u8 = 9;
const DUPLICATE_ERROR: u8 = 13;
const ALTERNATE_STATUS: u8 = 14;
const DRIVE_ADDRESS: u8 = 15;

/// Extended error codes (Table 40).
const SENSE_NONE: u8 = 0;
const SENSE_WRITE_FAILED: u8 = 0x03;
const SENSE_INVALID_COMMAND: u8 = 0x20;
const SENSE_INVALID_ADDRESS: u8 = 0x21;

/// What the card says it is, one byte to each even address. The tuples are the
/// ones in section 7 of SanDisk's *CompactFlash Memory Card Product Manual*
/// (1998), without the maker's own ones and the 3.3 V entries.
#[rustfmt::skip]
const DESCRIPTION: &[u8] = &[
    // CISTPL_DEVICE: an I/O device of 2 KiB, 700 ns.
    0x01, 4, 0xDF, 0x72, 0x01, 0xFF,
    // CISTPL_DEVICE_OC: 250 ns at 3.3 V, using WAIT.
    0x1C, 4, 0x03, 0xD9, 0x01, 0xFF,
    // CISTPL_JEDEC_C: an ATA card that needs no programming voltage.
    0x18, 2, 0xDF, 0x01,
    // CISTPL_VERS_1: PCMCIA 2.0.
    0x15, 28, 4, 1,
    b'E', b'm', b'u', b'1', b'9', b'8', b'x', 0,
    b'C', b'o', b'm', b'p', b'a', b'c', b't', b'F', b'l', b'a', b's', b'h', 0,
    b'1', b'.', b'0', 0, 0xFF,
    // CISTPL_FUNCID: a fixed disk.
    0x21, 2, 4, 1,
    // CISTPL_FUNCE: the ATA interface, then its options.
    0x22, 2, 1, 1,
    0x22, 3, 2, 0x0C, 0x0F,
    // CISTPL_CONFIG: four registers at $200. Configuration 3 is the last.
    0x1A, 5, 1, 3, 0x00, 0x02, 0x0F,
    // CISTPL_CFTABLE_ENTRY: 0, in memory.
    0x1B, 0x0B, 0xC0, 0xC0, 0xA1, 0x27, 0x55, 0x4D, 0x5D, 0x75, 0x08, 0x00, 0x20,
    // 1, in any 16 bytes of I/O.
    0x1B, 0x0D, 0xC1, 0x41, 0x99, 0x27, 0x55, 0x4D, 0x5D, 0x75, 0x64, 0xF0, 0xFF, 0xFF, 0x20,
    // 2, at a PC's first disk addresses.
    0x1B, 0x12, 0xC2, 0x41, 0x99, 0x27, 0x55, 0x4D, 0x5D, 0x75, 0xEA, 0x61,
    0xF0, 0x01, 7, 0xF6, 0x03, 1, 0xEE, 0x20,
    // 3, at its second disk's.
    0x1B, 0x12, 0xC3, 0x41, 0x99, 0x27, 0x55, 0x4D, 0x5D, 0x75, 0xEA, 0x61,
    0x70, 0x01, 7, 0x76, 0x03, 1, 0xEE, 0x20,
    // CISTPL_NO_LINK, CISTPL_END.
    0x14, 0, 0xFF,
];

/// An image that no CompactFlash card could hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCompactFlashImage;

impl std::fmt::Display for InvalidCompactFlashImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "a CompactFlash image must be a whole number of 512-byte sectors, from 1 to 268435456",
        )
    }
}

impl std::error::Error for InvalidCompactFlashImage {}

/// The byte of a data word that has already gone across, when software moves
/// the two bytes one at a time.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Half {
    Even(u8),
    Odd(u8),
}

/// A CompactFlash storage card and its contents.
///
/// Attach it to [`crate::Gayle`] like any other [`PcmciaCard`]. It serializes
/// whole, with its contents and any transfer in progress. Check
/// [`Self::is_valid`] on one that came from a file.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompactFlashCard {
    ide: Ide,
    /// The RESET pin is held high.
    reset_pin: bool,
    option: u8,
    card_status: u8,
    changed: u8,
    socket: u8,
    /// READY when the Pin Replacement Register last looked at it.
    ready: bool,
    /// The task file's interrupt when a pulse was last considered.
    interrupt: bool,
    /// How much longer a pulse-mode interrupt lasts.
    pulse: u8,
    half: Option<Half>,
    /// Extended error code for the last command but Request Sense.
    sense: u8,
}

impl CompactFlashCard {
    /// A card holding `image`, a raw copy of every sector.
    ///
    /// A real card has no write-protect switch. Unless `writable`, this one
    /// aborts every command that would change it.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidCompactFlashImage`] unless the image is a whole number
    /// of 512-byte sectors that a 28-bit sector number can reach.
    pub fn new(image: Vec<u8>, writable: bool) -> Result<Self, InvalidCompactFlashImage> {
        let geometry = default_geometry(image.len()).ok_or(InvalidCompactFlashImage)?;
        let mut card = Self {
            ide: Ide::with_geometry(image, geometry, writable),
            reset_pin: false,
            option: 0,
            card_status: 0,
            changed: 0,
            socket: 0,
            ready: true,
            interrupt: false,
            pulse: 0,
            half: None,
            sense: SENSE_NONE,
        };
        card.hold_in_reset();
        card.leave_reset();
        Ok(card)
    }

    /// Whether a card that was decoded from a save is one that can exist.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        default_geometry(self.ide.image.len()) == Some(self.ide.geometry)
            && self.ide.valid_transport()
    }

    /// Whether software can change the contents.
    #[must_use]
    pub const fn is_writable(&self) -> bool {
        self.ide.writable
    }

    /// The contents, but for any write that hasn't finished.
    #[must_use]
    pub fn image(&self) -> &[u8] {
        &self.ide.image
    }

    /// The contents of a writable card, or `None` while a command that could
    /// change them is under way.
    #[must_use]
    pub fn export(&self) -> Option<&[u8]> {
        let busy = matches!(self.ide.transfer, Some(Transfer::Write(_)))
            || matches!(self.ide.pending, Some(Pending::Command(_)));
        (self.is_writable() && !busy).then_some(self.image())
    }

    const fn in_reset(&self) -> bool {
        self.reset_pin || self.option & SOFT_RESET != 0
    }

    /// Everything goes back to how it was at power-up (section 4.4.4).
    fn hold_in_reset(&mut self) {
        self.ide.power_cycle();
        self.ide.status = BSY;
        self.option &= SOFT_RESET;
        self.card_status = 0;
        self.changed = 0;
        self.socket = 0;
        self.ready = false;
        self.interrupt = false;
        self.pulse = 0;
        self.half = None;
        self.sense = SENSE_NONE;
    }

    fn leave_reset(&mut self) {
        if !self.in_reset() {
            self.ide.pending = Some(Pending::Reset);
        }
    }

    const fn uses_io(&self) -> bool {
        matches!(self.option & CONFIG_INDEX, 1..=3)
    }

    /// The task-file register at an address, numbered as in Table 33.
    const fn register(&self, space: PcmciaSpace, offset: u32) -> Option<u8> {
        if self.in_reset() {
            return None;
        }
        // Gayle's second 64 KiB of I/O drives A0 high, to reach an odd register
        // over the low half of the bus.
        let port = offset | (offset >> 16) & 1;
        match (self.option & CONFIG_INDEX, space) {
            (0, PcmciaSpace::CommonMemory) if offset & 0x400 != 0 => {
                Some(DUPLICATE_DATA | (offset & 1) as u8)
            }
            (0, PcmciaSpace::CommonMemory) => Some((offset & 15) as u8),
            (1, PcmciaSpace::Io) => Some((port & 15) as u8),
            (index @ (2 | 3), PcmciaSpace::Io) => {
                let base = if index == 2 { 0x1F0 } else { 0x170 };
                match port & 0x3FF {
                    port if port & 0x3F8 == base => Some((port & 7) as u8),
                    port if port & 0x3FE == base + 0x206 => {
                        Some(ALTERNATE_STATUS | (port & 1) as u8)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether a word access moves a word of data. Gayle's second 64 KiB of I/O
    /// is for single bytes.
    const fn is_data_word(&self, space: PcmciaSpace, offset: u32) -> bool {
        offset & 0x1_0000 == 0 && matches!(self.register(space, offset), Some(0 | DUPLICATE_DATA))
    }

    /// The next word of data, first byte high.
    fn data_word(&self) -> u16 {
        match self.ide.transfer {
            Some(Transfer::Identify { word })
                if self.ide.status & DRQ != 0 && self.ide.device & DEVICE_1 == 0 =>
            {
                self.identity_word(word).swap_bytes()
            }
            _ => self.ide.data_word(),
        }
    }

    fn take_data_word(&mut self) -> u16 {
        let word = self.data_word();
        self.ide.read_word();
        self.half = None;
        word
    }

    /// The byte that a data register gives. Two reads of the even register, or
    /// one of each register in either order, take both bytes of a word.
    fn data_byte(&self, register: u8) -> (u8, bool) {
        let [even, odd] = self.data_word().to_be_bytes();
        match (register, self.half) {
            (0 | DUPLICATE_DATA, None) => (even, false),
            (0 | DUPLICATE_DATA, Some(Half::Odd(_))) => (even, true),
            (_, half) => (odd, matches!(half, Some(Half::Even(_)))),
        }
    }

    fn read_data_byte(&mut self, register: u8) -> u8 {
        let (byte, last) = self.data_byte(register);
        if last {
            self.take_data_word();
        } else if matches!(register, 0 | DUPLICATE_DATA) {
            self.half = Some(Half::Even(byte));
        } else {
            self.half = Some(Half::Odd(byte));
        }
        byte
    }

    fn write_data_byte(&mut self, register: u8, byte: u8) {
        let word = match (register, self.half.take()) {
            (0 | DUPLICATE_DATA, None) => {
                self.half = Some(Half::Even(byte));
                return;
            }
            (0 | DUPLICATE_DATA, Some(Half::Odd(odd))) => [byte, odd],
            (_, Some(Half::Even(even))) => [even, byte],
            _ => {
                self.half = Some(Half::Odd(byte));
                return;
            }
        };
        self.ide.write_word(u16::from_be_bytes(word));
    }

    fn peek_register(&self, register: u8) -> u8 {
        match register {
            0 | DUPLICATE_DATA | DUPLICATE_ODD_DATA => self.data_byte(register).0,
            1..=7 => self.ide.peek(u32::from(register)),
            DUPLICATE_ERROR => self.ide.peek(1),
            ALTERNATE_STATUS => self.ide.peek(CONTROL),
            DRIVE_ADDRESS => {
                // Section 6.1.5.9: no write under way, then the head and the
                // selected drive, all active low.
                let select = if self.ide.device & DEVICE_1 == 0 {
                    0b10
                } else {
                    0b01
                };
                0xC0 | (!self.ide.device & 15) << 2 | select
            }
            _ => PCMCIA_OPEN_BUS,
        }
    }

    fn write_register(&mut self, register: u8, value: u8) {
        match register {
            0 | DUPLICATE_DATA | DUPLICATE_ODD_DATA => self.write_data_byte(register, value),
            ALTERNATE_STATUS => {
                self.half = None;
                self.ide.write(CONTROL, value);
            }
            1..=7 => {
                if u32::from(register) == STATUS {
                    self.half = None;
                }
                self.ide.write(u32::from(register), value);
            }
            _ => {}
        }
        self.watch_ready();
    }

    const fn is_ready(&self) -> bool {
        self.ide.status & BSY == 0
    }

    fn watch_ready(&mut self) {
        if self.ready != self.is_ready() {
            self.ready = self.is_ready();
            self.changed |= READY_CHANGED;
        }
    }

    /// An even address of attribute memory.
    fn attribute(&self, offset: u32) -> u8 {
        if offset & 0x400 != 0 {
            return PCMCIA_OPEN_BUS;
        }
        if offset & CONFIG_BASE == 0 {
            return DESCRIPTION
                .get(offset as usize / 2)
                .copied()
                .unwrap_or(PCMCIA_OPEN_BUS);
        }
        match offset - CONFIG_BASE {
            0 => self.option,
            2 => {
                let changed = if self.changed != 0 { 0x80 } else { 0 };
                changed | self.card_status | u8::from(self.ide.irq()) << 1
            }
            4 => self.changed | 0x0C | u8::from(self.is_ready()) << 1,
            6 => self.socket,
            _ => PCMCIA_OPEN_BUS,
        }
    }

    fn write_attribute(&mut self, offset: u32, value: u8) {
        match offset.wrapping_sub(CONFIG_BASE) {
            0 if value & SOFT_RESET != 0 => {
                self.option = SOFT_RESET;
                self.hold_in_reset();
            }
            // Ending a soft reset leaves the card unconfigured.
            0 if self.option & SOFT_RESET != 0 => {
                self.option = 0;
                self.leave_reset();
            }
            _ if self.in_reset() => {}
            0 => {
                self.option = value;
                self.half = None;
            }
            2 => self.card_status = value & STATUS_WRITABLE,
            4 => {
                // The low two bits say which of the change bits to write.
                let mask = (value & 3) << 4;
                self.changed = self.changed & !mask | value & mask;
            }
            6 => self.socket = value & DRIVE_NUMBER,
            _ => {}
        }
        debug_assert_eq!(self.changed & !(READY_CHANGED | PROTECT_CHANGED), 0);
    }

    fn command(&mut self, command: u8) {
        self.half = None;
        let ide = &mut self.ide;
        ide.pending = None;
        if command == 0x03 {
            // Request Sense.
            ide.status = READY;
            ide.error = self.sense;
            ide.interrupt = true;
            return;
        }
        match command {
            // Write Sectors without Erase, and Write Verify.
            0x38 | 0x3C => ide.command(0x30),
            // Write Multiple without Erase.
            0xCD => ide.command(0xC5),
            // Read Verify, Seek.
            0x40 | 0x41 => ide.check_addresses(true),
            0x70..=0x7F => ide.check_addresses(false),
            // Erase Sectors. What an erased sector reads isn't specified.
            0xC0 if ide.writable => {
                ide.check_addresses(true);
                if let (0, Some((lba, sectors))) = (ide.status & ERR, ide.transfer_range()) {
                    let start = lba * SECTOR_BYTES;
                    let end = start + usize::from(sectors) * SECTOR_BYTES;
                    std::sync::Arc::make_mut(&mut ide.image)[start..end].fill(0xFF);
                }
            }
            // Check Power Mode: never asleep.
            0x98 | 0xE5 => {
                ide.succeed();
                ide.count = 0xFF;
            }
            // Idle, Standby, Sleep and Flush Cache have nothing to do.
            0x94..=0x97 | 0x99 | 0xE0..=0xE3 | 0xE6 | 0xE7 => ide.succeed(),
            _ => ide.command(command),
        }
        self.sense = match ide.error {
            _ if ide.status & ERR == 0 => SENSE_NONE,
            error if error & IDNF != 0 => SENSE_INVALID_ADDRESS,
            _ if !ide.writable
                && matches!(command, 0x30 | 0x31 | 0x38 | 0x3C | 0xC0 | 0xC5 | 0xCD) =>
            {
                SENSE_WRITE_FAILED
            }
            _ => SENSE_INVALID_COMMAND,
        };
    }

    /// Identify Drive (Table 39).
    fn identity_word(&self, word: usize) -> u16 {
        let sectors = self.ide.image.len() / SECTOR_BYTES;
        match word {
            0 => 0x848A, // A CompactFlash storage card.
            7 => (sectors >> 16) as u16,
            8 => sectors as u16,
            // Right-justified.
            10..=19 => identify_string(b"                0001", word - 10),
            22 => 4,
            27..=46 => identify_string(b"Emu198x CompactFlash", word - 27),
            47 => 0x8000 | u16::from(MAX_MULTIPLE),
            60 => sectors as u16,
            61 => (sectors >> 16) as u16,
            _ => self.ide.identity_word(word),
        }
    }
}

/// The cylinders, heads and sectors a card of this size reports. They may cover
/// slightly less than the whole card. Logical block addresses reach all of it.
fn default_geometry(bytes: usize) -> Option<IdeGeometry> {
    let sectors = bytes / SECTOR_BYTES;
    if !bytes.is_multiple_of(SECTOR_BYTES) || !(1..=MAX_SECTORS).contains(&sectors) {
        return None;
    }
    let (heads, per_track) = if sectors < 16 * 63 { (1, 1) } else { (16, 63) };
    let cylinders = sectors / (usize::from(heads) * usize::from(per_track));
    Some(IdeGeometry {
        cylinders: u16::try_from(cylinders).unwrap_or(u16::MAX),
        heads,
        sectors: per_track,
    })
}

impl PcmciaCard for CompactFlashCard {
    fn status(&self) -> PcmciaCardStatus {
        let io = self.uses_io();
        let interrupt = if self.option & LEVEL_INTERRUPTS != 0 {
            self.ide.irq()
        } else {
            self.pulse != 0
        };
        PcmciaCardStatus {
            card_detected: true,
            // Pin 46 is -STSCHG on an I/O card, and always high on a memory one.
            battery_voltage_detect_1: !(io
                && self.card_status & SIGNAL_CHANGE != 0
                && self.changed != 0),
            battery_voltage_detect_2: true,
            // Pin 24 is write-protect on a memory card, which this never is. On
            // an I/O card it is -IOIS16, which is high between accesses.
            writable: !io,
            // Pin 37 is READY on a memory card and -IREQ on an I/O one, so it is
            // low when the card is busy, or wants attention.
            irq_pending: if io { interrupt } else { !self.is_ready() },
            common_memory_size_bytes: Some(0x800),
            attribute_memory_size_bytes: Some(0x800),
            io_space_size_bytes: Some(0x400),
        }
    }

    fn read_byte(&self, space: PcmciaSpace, offset: u32) -> u8 {
        if space == PcmciaSpace::AttributeMemory {
            return if offset & 1 == 0 {
                self.attribute(offset & MEMORY_MASK)
            } else {
                PCMCIA_OPEN_BUS
            };
        }
        self.register(space, offset)
            .map_or(PCMCIA_OPEN_BUS, |register| self.peek_register(register))
    }

    fn read_word(&self, space: PcmciaSpace, offset: u32) -> u16 {
        if self.is_data_word(space, offset) {
            return self.data_word();
        }
        u16::from_be_bytes([
            self.read_byte(space, offset),
            self.read_byte(space, offset | 1),
        ])
    }

    fn read_bus_byte(&mut self, space: PcmciaSpace, offset: u32) -> u8 {
        let value = match self.register(space, offset) {
            Some(register @ (0 | DUPLICATE_DATA | DUPLICATE_ODD_DATA)) => {
                self.read_data_byte(register)
            }
            // The Status register acknowledges the interrupt.
            Some(7) => self.ide.read(STATUS),
            _ => self.read_byte(space, offset),
        };
        self.watch_ready();
        value
    }

    fn read_bus_word(&mut self, space: PcmciaSpace, offset: u32) -> u16 {
        if self.is_data_word(space, offset) {
            let word = self.take_data_word();
            self.watch_ready();
            return word;
        }
        u16::from_be_bytes([
            self.read_bus_byte(space, offset),
            self.read_bus_byte(space, offset | 1),
        ])
    }

    fn write_byte(&mut self, space: PcmciaSpace, offset: u32, val: u8) {
        if space == PcmciaSpace::AttributeMemory {
            if offset & 1 == 0 {
                self.write_attribute(offset & MEMORY_MASK, val);
            }
        } else if let Some(register) = self.register(space, offset) {
            self.write_register(register, val);
        }
    }

    fn write_word(&mut self, space: PcmciaSpace, offset: u32, val: u16) {
        if self.is_data_word(space, offset) {
            self.half = None;
            self.ide.write_word(val);
            self.watch_ready();
            return;
        }
        let [even, odd] = val.to_be_bytes();
        self.write_byte(space, offset, even);
        self.write_byte(space, offset | 1, odd);
    }

    fn set_reset(&mut self, asserted: bool) {
        if asserted {
            self.reset_pin = true;
            self.option = 0;
            self.hold_in_reset();
        } else if self.reset_pin {
            self.reset_pin = false;
            self.leave_reset();
        }
    }

    fn service(&mut self) {
        let interrupt = self.ide.irq();
        if interrupt && !self.interrupt {
            self.pulse = PULSE;
        } else {
            self.pulse = self.pulse.saturating_sub(1);
        }
        self.interrupt = interrupt;
        match self.ide.pending {
            None => return,
            Some(Pending::Command(command)) => self.command(command),
            Some(_) => self.ide.service(),
        }
        self.watch_ready();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GAYLE_CS_BSY, GAYLE_CS_BVD1, GAYLE_CS_WR, Gayle};

    const COMMON: u32 = 0x60_0000;
    const ATTRIBUTE: u32 = 0xA0_0000;
    const IO: u32 = 0xA2_0000;
    const ODD_IO: u32 = 0xA3_0000;
    const RESET: u32 = 0xA4_0000;
    const OPTION: u32 = ATTRIBUTE + 0x200;

    /// A card in Gayle's slot, which the test clocks.
    struct Slot {
        gayle: Gayle,
        card: CompactFlashCard,
    }

    impl Slot {
        /// Four sectors, each starting with its own number.
        fn new(writable: bool) -> Self {
            let mut image = vec![0; 2048];
            for (sector, bytes) in image.chunks_mut(512).enumerate() {
                bytes[..4].copy_from_slice(&[0xC0 | sector as u8, 1, 2, 3]);
            }
            let mut slot = Self {
                gayle: Gayle::new(),
                card: CompactFlashCard::new(image, writable).expect("four sectors"),
            };
            slot.tick();
            slot
        }
        fn configured(option: u8, writable: bool) -> Self {
            let mut slot = Self::new(writable);
            slot.write(OPTION, option);
            slot.tick();
            slot.gayle.write(0xDA_9000, 0);
            slot
        }
        fn tick(&mut self) {
            self.gayle.sync_pcmcia_card(Some(&self.card));
            self.card.service();
            self.gayle.sync_pcmcia_card(Some(&self.card));
        }
        fn read(&mut self, addr: u32) -> u8 {
            self.gayle.read_pcmcia(Some(&mut self.card), addr)
        }
        fn read_word(&mut self, addr: u32) -> u16 {
            self.gayle.read_pcmcia_word(Some(&mut self.card), addr)
        }
        fn write(&mut self, addr: u32, value: u8) {
            self.gayle.write_pcmcia(Some(&mut self.card), addr, value);
        }
        fn write_word(&mut self, addr: u32, value: u16) {
            self.gayle
                .write_pcmcia_word(Some(&mut self.card), addr, value);
        }
        /// Start a command at a logical block address, two registers at a time.
        fn command(&mut self, base: u32, command: u8, lba: u8, count: u8) {
            self.write_word(base + 2, u16::from_be_bytes([count, lba]));
            self.write_word(base + 4, 0);
            self.write_word(base + 6, u16::from_be_bytes([0xE0, command]));
            self.tick();
        }
        fn lines(&self) -> u8 {
            self.gayle.card_status()
        }
        /// Registers 2 to 7 and the error, without acknowledging anything.
        fn sense(&mut self) -> u8 {
            self.write(IO + 7, 3);
            self.tick();
            assert_eq!(self.read(IO + 7), 0x50);
            self.read(IO + 13)
        }
    }

    #[test]
    fn the_description_is_a_chain_of_tuples_that_ends() {
        let mut slot = Slot::new(false);
        let mut tuples = Vec::new();
        let mut at = ATTRIBUTE;
        loop {
            let code = slot.read(at);
            tuples.push(code);
            if code == 0xFF {
                break;
            }
            at += 4 + 2 * u32::from(slot.read(at + 2));
        }
        assert_eq!(
            tuples,
            [
                0x01, 0x1C, 0x18, 0x15, 0x21, 0x22, 0x22, 0x1A, 0x1B, 0x1B, 0x1B, 0x1B, 0x14, 0xFF
            ]
        );
        assert!(at < OPTION, "the registers start at $200");
        assert_eq!((at - ATTRIBUTE) as usize / 2 + 1, DESCRIPTION.len());
        assert_eq!(slot.read(ATTRIBUTE + 1), 0xFF, "odd addresses are not used");
        assert_eq!(slot.read(ATTRIBUTE + 0x800), 1, "A11 is not connected");
        slot.write(ATTRIBUTE, 0);
        assert_eq!(slot.read(ATTRIBUTE), 1);
    }

    #[test]
    fn each_configuration_puts_the_task_file_in_its_own_place() {
        // Count, and Alternate Status.
        let places = [
            (0, COMMON + 2, COMMON + 14),
            (1, IO + 2, IO + 14),
            (2, IO + 0x1F2, IO + 0x3F6),
            (3, IO + 0x172, IO + 0x376),
        ];
        for (option, count, status) in places {
            let mut slot = Slot::configured(option, false);
            assert_eq!(slot.read(OPTION), option);
            for (other, other_count, _) in places {
                // The third place is also one of the first's repeats.
                if other != option && !(option == 1 && other > 1) {
                    slot.write(other_count, 0x77);
                }
            }
            assert_eq!(slot.read(count), 1, "configuration {option}");
            assert_eq!(slot.read(status), 0x50, "configuration {option}");
            slot.write(count, 0x5A);
            assert_eq!(slot.read(count), 0x5A, "configuration {option}");
        }
        let mut slot = Slot::configured(4, false);
        for addr in [COMMON + 2, COMMON + 7, IO + 2, IO + 7, IO + 0x1F7] {
            assert_eq!(slot.read(addr), 0xFF, "configuration 4 is reserved");
        }
    }

    #[test]
    fn a_sector_reads_the_same_by_words_bytes_and_window() {
        type Take = fn(&mut Slot) -> [u8; 4];
        let ways: [(u8, u32, Take); 7] = [
            (1, IO, |s| pair(s.read_word(IO), s.read_word(IO))),
            (1, IO, |s| pair(s.read_word(IO + 8), s.read_word(IO + 8))),
            (1, IO, |s| [(); 4].map(|()| s.read(IO + 8))),
            (1, IO, |s| {
                [
                    s.read(IO + 8),
                    s.read(IO + 9),
                    s.read(IO + 8),
                    s.read(IO + 9),
                ]
            }),
            (1, IO, |s| {
                [IO + 8, ODD_IO + 9, IO + 8, ODD_IO + 8].map(|addr| s.read(addr))
            }),
            (1, IO, |s| {
                let (b, a) = (s.read(IO + 9), s.read(IO + 8));
                let (d, c) = (s.read(IO + 9), s.read(IO + 8));
                [a, b, c, d]
            }),
            (0, COMMON, |s| {
                pair(s.read_word(COMMON + 0x400), s.read_word(COMMON + 0x7FE))
            }),
        ];
        for (way, (option, base, take)) in ways.into_iter().enumerate() {
            let mut slot = Slot::configured(option, false);
            slot.command(base, 0x20, 2, 1);
            assert_eq!(slot.read(base + 7), 0x58);
            let space = [PcmciaSpace::CommonMemory, PcmciaSpace::Io][usize::from(option)];
            for _ in 0..2 {
                assert_eq!(
                    slot.card.read_word(space, 8),
                    0xC201,
                    "a peek takes nothing"
                );
                assert_eq!(slot.card.read_byte(space, 8), 0xC2);
            }
            assert_eq!(take(&mut slot), [0xC2, 1, 2, 3], "way {way}");
            for _ in 2..256 {
                assert_eq!(slot.read(base + 14), 0x58);
                slot.read_word(base);
            }
            assert_eq!(slot.read(base + 7), 0x50, "way {way}");
        }
    }

    fn pair(first: u16, second: u16) -> [u8; 4] {
        let ([a, b], [c, d]) = (first.to_be_bytes(), second.to_be_bytes());
        [a, b, c, d]
    }

    #[test]
    fn the_last_byte_ends_the_transfer() {
        let mut slot = Slot::configured(1, false);
        slot.command(IO, 0x20, 0, 1);
        for _ in 0..511 {
            slot.read(IO + 8);
            assert_eq!(slot.read(IO + 14), 0x58);
        }
        slot.read(IO + 9);
        assert_eq!(slot.read(IO + 14), 0x50);
    }

    #[test]
    fn the_card_says_it_is_compact_flash() {
        let mut slot = Slot::configured(1, false);
        slot.command(IO, 0xEC, 0, 0);
        assert_eq!(slot.read(IO + 7), 0x58);
        let words: Vec<_> = (0..256)
            .map(|_| slot.read_word(IO + 8).swap_bytes())
            .collect();
        assert_eq!(slot.read(IO + 7), 0x50);
        assert_eq!(words[0], 0x848A);
        assert_eq!((words[1], words[3], words[6]), (4, 1, 1));
        assert_eq!((words[7], words[8]), (0, 4));
        assert_eq!((words[60], words[61]), (4, 0));
        let name: Vec<_> = words[27..37].iter().flat_map(|w| w.to_be_bytes()).collect();
        assert_eq!(name, b"Emu198x CompactFlash");
        let serial: Vec<_> = words[10..20].iter().flat_map(|w| w.to_be_bytes()).collect();
        assert_eq!(serial, b"                0001");
    }

    #[test]
    fn a_level_interrupt_lasts_until_status_is_read() {
        let mut slot = Slot::configured(0x41, false);
        slot.command(IO, 0x20, 0, 1);
        for _ in 0..100 {
            slot.tick();
        }
        assert_ne!(slot.lines() & GAYLE_CS_BSY, 0);
        assert_eq!(slot.read(OPTION + 2), 0x82, "Changed, and Int");
        assert_eq!(slot.read(IO + 14), 0x58);
        slot.tick();
        assert_ne!(slot.lines() & GAYLE_CS_BSY, 0, "Alternate Status leaves it");
        slot.read(IO + 7);
        slot.tick();
        assert_eq!(slot.lines() & GAYLE_CS_BSY, 0);
        assert_ne!(slot.gayle.irq_register() & GAYLE_CS_BSY, 0);

        // Device Control can mask it.
        slot.write(IO + 14, 2);
        slot.command(IO, 0x20, 0, 1);
        slot.tick();
        assert_eq!(slot.lines() & GAYLE_CS_BSY, 0);
    }

    #[test]
    fn a_pulse_interrupt_ends_by_itself() {
        let mut slot = Slot::configured(1, false);
        slot.command(IO, 0x20, 0, 1);
        let mut length = 0;
        slot.tick();
        while slot.lines() & GAYLE_CS_BSY != 0 {
            length += 1;
            assert!(length < 1000, "it never ends");
            slot.tick();
        }
        assert_eq!(length, u32::from(PULSE));
        for _ in 0..100 {
            slot.tick();
            assert_eq!(slot.lines() & GAYLE_CS_BSY, 0);
        }
        assert_eq!(slot.read(IO + 7), 0x58);
    }

    #[test]
    fn the_lines_change_meaning_with_the_interface() {
        let mut slot = Slot::new(false);
        assert_eq!(slot.lines() & GAYLE_CS_BSY, 0, "ready");
        assert_ne!(slot.lines() & GAYLE_CS_WR, 0);
        slot.write(COMMON + 7, 0xEC);
        slot.gayle.sync_pcmcia_card(Some(&slot.card));
        assert_ne!(slot.lines() & GAYLE_CS_BSY, 0, "busy with a command");
        slot.tick();
        assert_eq!(
            slot.lines() & GAYLE_CS_BSY,
            0,
            "no interrupts in memory mode"
        );

        slot.write(OPTION, 0x41);
        slot.write(OPTION + 4, 0x0F);
        slot.tick();
        assert_ne!(slot.lines() & GAYLE_CS_BSY, 0, "the command's interrupt");
        assert_eq!(slot.lines() & GAYLE_CS_WR, 0, "-IOIS16 is high");
        slot.write(OPTION + 2, 0x40);
        slot.tick();
        assert_ne!(slot.lines() & GAYLE_CS_BVD1, 0);
        slot.write(IO + 7, 0xEC);
        slot.tick();
        assert_eq!(slot.lines() & GAYLE_CS_BVD1, 0, "READY changed");
        assert_eq!(slot.read(OPTION + 4), 0x2E);
        slot.write(OPTION + 4, 0x0D);
        assert_eq!(slot.read(OPTION + 4), 0x2E, "its mask bit was clear");
        slot.write(OPTION + 4, 0x0F);
        slot.tick();
        assert_ne!(slot.lines() & GAYLE_CS_BVD1, 0);
        assert_eq!(slot.read(OPTION + 4), 0x0E);
    }

    #[test]
    fn either_reset_leaves_the_card_unconfigured() {
        for soft in [false, true] {
            let mut slot = Slot::configured(0x41, false);
            slot.write(IO + 2, 9);
            slot.write(OPTION + 2, 0x40);
            slot.write(OPTION + 6, 0x10);
            slot.command(IO, 0x20, 0, 1);
            if soft {
                slot.write(OPTION, 0x80);
            } else {
                slot.write(RESET, 0);
            }
            slot.tick();
            assert_ne!(slot.lines() & GAYLE_CS_BSY, 0, "busy while held");
            if soft {
                slot.write(OPTION, 0);
            } else {
                slot.read(RESET);
            }
            assert_eq!(slot.read(COMMON + 14), 0x80);
            slot.tick();
            assert_eq!(slot.lines() & GAYLE_CS_BSY, 0);
            assert_eq!(slot.read(IO + 14), 0xFF);
            for (register, expected) in [(0, 0), (2, 0x80), (4, 0x2E), (6, 0)] {
                assert_eq!(slot.read(OPTION + register), expected, "{register}");
            }
            assert_eq!(slot.read(COMMON + 14), 0x50);
            assert_eq!(slot.read(COMMON + 2), 1);
        }
    }

    #[test]
    fn the_reset_pin_ends_a_soft_reset_too() {
        let mut slot = Slot::configured(0x80, false);
        slot.write(RESET, 0);
        slot.read(RESET);
        slot.tick();
        assert_eq!(slot.read(OPTION), 0);
        assert_eq!(slot.read(COMMON + 14), 0x50);
    }

    #[test]
    fn a_protected_card_refuses_every_write() {
        for command in [0x30, 0x31, 0x38, 0x3C, 0xC0, 0xC5, 0xCD] {
            let mut slot = Slot::configured(1, false);
            slot.command(IO, 0xC6, 0, 2);
            let before = slot.card.image().to_vec();
            slot.command(IO, command, 1, 1);
            assert_eq!(slot.read(IO + 7), 0x51, "{command:#X}");
            assert_eq!(slot.read(IO + 13), 4);
            for _ in 0..256 {
                slot.write_word(IO + 8, 0x5555);
            }
            slot.tick();
            assert!(slot.card.image() == before);
            assert!(slot.card.export().is_none());
            assert_eq!(slot.sense(), SENSE_WRITE_FAILED);
        }
    }

    #[test]
    fn a_writable_card_takes_words_and_bytes() {
        for command in [0x30, 0x38, 0x3C, 0xC5, 0xCD] {
            let mut slot = Slot::configured(1, true);
            slot.command(IO, 0xC6, 0, 1);
            slot.command(IO, command, 1, 2);
            assert!(slot.card.export().is_none());
            for word in 0..256_u16 {
                slot.write_word(IO + 8, word);
            }
            slot.tick();
            assert_eq!(slot.read(IO + 7), 0x58);
            for _ in 0..128 {
                slot.write(IO + 8, 0xA1);
                slot.write(IO + 9, 0xB2);
                slot.write(ODD_IO + 8, 0xD4);
                slot.write(IO + 8, 0xC3);
            }
            slot.tick();
            assert_eq!(slot.read(IO + 7), 0x50, "{command:#X}");
            let image = slot.card.export().expect("finished");
            assert_eq!(image[512..518], [0, 0, 0, 1, 0, 2]);
            assert_eq!(image[1024..1030], [0xA1, 0xB2, 0xC3, 0xD4, 0xA1, 0xB2]);
            assert_eq!(image[1536], 0xC3);
        }
        let mut slot = Slot::configured(1, true);
        slot.command(IO, 0xC0, 2, 2);
        assert_eq!(slot.read(IO + 7), 0x50);
        assert!(slot.card.image()[1024..].iter().all(|byte| *byte == 0xFF));
        assert_eq!(slot.card.image()[512], 0xC1);
    }

    #[test]
    fn errors_say_why_in_request_sense() {
        for (command, lba, count, sense) in [
            (0x20, 0, 1, SENSE_NONE),
            (0x20, 3, 2, SENSE_INVALID_ADDRESS),
            (0x40, 0, 4, SENSE_NONE),
            (0x40, 4, 1, SENSE_INVALID_ADDRESS),
            (0x70, 3, 9, SENSE_NONE),
            (0x70, 4, 1, SENSE_INVALID_ADDRESS),
            (0xC0, 4, 1, SENSE_INVALID_ADDRESS),
            (0xE1, 0, 0, SENSE_NONE),
            (0xE7, 0, 0, SENSE_NONE),
            (0xA1, 0, 0, SENSE_INVALID_COMMAND),
            (0x00, 0, 0, SENSE_INVALID_COMMAND),
        ] {
            let mut slot = Slot::configured(1, true);
            slot.command(IO, command, lba, count);
            let failed = slot.read(IO + 7) & 1 != 0;
            assert_eq!(failed, sense != SENSE_NONE, "{command:#X}");
            assert_eq!(slot.sense(), sense, "{command:#X}");
        }
        let mut slot = Slot::configured(1, false);
        slot.command(IO, 0xE5, 0, 0);
        assert_eq!(slot.read(IO + 2), 0xFF, "awake");
    }

    #[test]
    fn a_card_is_any_whole_number_of_sectors() {
        for bad in [0, 1, 511, 513] {
            assert!(CompactFlashCard::new(vec![0; bad], false).is_err());
        }
        // 1009 is prime, so no whole geometry covers it.
        for (sectors, cylinders) in [(1, 1), (1007, 1007), (1009, 1), (2016, 2)] {
            let card = CompactFlashCard::new(vec![0; sectors * 512], false).expect("whole");
            assert_eq!(card.ide.geometry.cylinders, cylinders);
            assert_eq!(usize::from(card.identity_word(60)), sectors);
            assert!(card.is_valid());
        }
    }

    #[test]
    fn an_impossible_saved_card_is_found_out() {
        let mut slot = Slot::configured(1, true);
        slot.command(IO, 0x20, 1, 1);
        slot.read_word(IO + 8);
        assert!(slot.card.is_valid());
        let mut short = slot.card.clone();
        short.ide.image = vec![0; 512].into();
        short.ide.geometry = default_geometry(512).expect("one sector");
        assert!(!short.is_valid(), "the transfer is past the end");
        let mut odd = slot.card.clone();
        odd.ide.image = vec![0; 2047].into();
        assert!(!odd.is_valid());
    }
}
