//! Commodore Gayle gate array — IDE interface, PCMCIA slot, and
//! address decoding for the Amiga 600 and Amiga 1200.
//!
//! Gayle sits between the CPU and the $D80000-$DFFFFF address range,
//! providing:
//!
//! - IDE task-file registers at `$DA0000-$DA3FFF`.
//! - Four Gayle control registers at `$DA8000-$DABFFF` (Card Status,
//!   Interrupt Request, Interrupt Enable, Configuration).
//! - PCMCIA slot routing for common memory (`$600000-$9FFFFF`),
//!   attribute (`$A00000-$A1FFFF`), I/O (`$A20000-$A3FFFF`), and card reset
//!   (`$A40000-$A5FFFF`).
//!
//! Address-space split:
//! - `$D80000-$DFFFFF` (Gayle IDE and control registers): reads outside
//!   Gayle's A1200 filter (`local & 0x000A_0000 != 0x000A_0000`) return `0`.
//! - `$600000-$A5FFFF` (PCMCIA slot windows): reads with no card inserted,
//!   while the slot is disabled (`GAYLE_CS_DIS`), or while card reset is
//!   asserted return `$FF` (`0xFFFF` for word reads). That value is a
//!   placeholder, not a measurement: Commodore's specification gives these
//!   addresses to Zorro II when no card is present, so the machine decides
//!   what an empty slot reads.
//!
//! The status lines, their change bits and their interrupt levels follow
//! section 19 of Commodore's "GAYLE Specification, Gate array for A300/A500+"
//! (10 July 1991). That document predates the A600 and A1200, and its memory
//! map differs from theirs. The window addresses here are the A1200's.
//!
//! An optional ATA device serves raw sectors over the IDE task file.
//! The board supplies service events and routes Gayle’s interrupt outputs.
//! [`CompactFlashCard`] is the same device as a card for the PCMCIA slot.

mod ide;

pub use ide::{CompactFlashCard, IdeGeometry, InvalidCompactFlashImage, InvalidIdeImage};

// ── Gayle Card Status register bit definitions ────────────────────

/// Gayle identification port. Kickstart samples bit 7 on each read, and
/// starts `card.resource` only if the first four bits are `$D`. The ROMs of the
/// A600 (2.05) and the A1200 (3.0 and 3.1) make the same test.
pub const AGA_GAYLE_ID_PORT: u32 = 0x00DE_1000;

// AA Gayle identification, most significant bit first (WinUAE gayle2_read;
// the A1200 Kickstart 3.1 probe reads the first four bits at $DE1000).
const AGA_GAYLE_ID: u8 = 0xd1;
// The A600's Gayle, from the same function. Kickstart reads only the first
// four bits, which are the same on both.
const A600_GAYLE_ID: u8 = 0xd0;

/// IDE interrupt active.
pub const GAYLE_CS_IDE: u8 = 0x80;
/// Card detect — card is inserted.
pub const GAYLE_CS_CCDET: u8 = 0x40;
/// Battery voltage detect 1.
pub const GAYLE_CS_BVD1: u8 = 0x20;
/// Battery voltage detect 2.
pub const GAYLE_CS_BVD2: u8 = 0x10;
/// Write protect — card is writable when set.
pub const GAYLE_CS_WR: u8 = 0x08;
/// Busy / IRQ — PCMCIA card interrupt pending.
pub const GAYLE_CS_BSY: u8 = 0x04;
/// PCMCIA digital-audio path enable.
pub const GAYLE_CS_DAEN: u8 = 0x02;
/// Disable — when set, PCMCIA slot is disabled.
pub const GAYLE_CS_DIS: u8 = 0x01;

/// Open-bus return value for IDE registers with no drive attached.
const IDE_NO_DRIVE_OPEN_BUS: u8 = 0xFF;

/// STATUS register value when no drive is attached. Reads as $7F
/// across WinUAE and fs-uae's IDE controllers: BSY clear, DRDY set,
/// DRQ clear, ERR clear, plus the unused bits high.
const IDE_NO_DRIVE_STATUS: u8 = 0x7F;

/// IDE STATUS register offset within the IDE task-file window.
const IDE_REG_STATUS: u32 = 0x1C;

/// Bits shared by Gayle's interrupt-request and interrupt-enable source fields.
const GAYLE_INTERRUPT_SOURCE_MASK: u8 = 0xFC;
/// RESET control bit in the Gayle interrupt-request register.
const GAYLE_IRQ_RESET: u8 = 0x02;
/// BERR control bit in the Gayle interrupt-request register.
const GAYLE_IRQ_BERR: u8 = 0x01;
/// Interrupt-enable bit routing `BVD1`/`BVD2` to `INT6` (`1`) or `INT2` (`0`).
pub const GAYLE_INT_BVD_LEV: u8 = 0x02;
/// Interrupt-enable bit routing `BSY` to `INT6` (`1`) or `INT2` (`0`).
pub const GAYLE_INT_BSY_LEV: u8 = 0x01;

/// Base address of the 4 MiB PCMCIA common-memory window.
pub const PCMCIA_COMMON_START: u32 = 0x0060_0000;
/// Exclusive end address of the PCMCIA common-memory window.
pub const PCMCIA_COMMON_END: u32 = 0x00A0_0000;
/// Base address of the 128 KiB PCMCIA attribute-memory window.
pub const PCMCIA_ATTR_START: u32 = 0x00A0_0000;
/// Exclusive end address of the PCMCIA attribute-memory window.
pub const PCMCIA_ATTR_END: u32 = 0x00A2_0000;
/// Base address of the 128 KiB PCMCIA I/O window.
pub const PCMCIA_IO_START: u32 = 0x00A2_0000;
/// Exclusive end address of the PCMCIA I/O window.
pub const PCMCIA_IO_END: u32 = 0x00A4_0000;
/// Base address of the 128 KiB PCMCIA card-reset window.
pub const PCMCIA_RESET_START: u32 = 0x00A4_0000;
/// Exclusive end address of the PCMCIA card-reset window.
pub const PCMCIA_RESET_END: u32 = 0x00A6_0000;
/// Placeholder byte returned by an empty, disabled, or reset PCMCIA slot.
pub const PCMCIA_OPEN_BUS: u8 = 0xFF;

/// Addressable PCMCIA memory/register space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PcmciaSpace {
    /// 4 MiB common-memory window (`$600000-$9FFFFF`).
    CommonMemory,
    /// 128 KiB attribute-memory / CIS tuple window (`$A00000-$A1FFFF`).
    AttributeMemory,
    /// 128 KiB I/O space (`$A20000-$A3FFFF`).
    Io,
}

/// Decoded PCMCIA slot window for a 24-bit Amiga CPU address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PcmciaWindow {
    /// Access targeting a card space at the given window-relative byte offset.
    Space {
        /// Target PCMCIA space.
        space: PcmciaSpace,
        /// Byte offset within that space.
        offset: u32,
    },
    /// Access targeting the card-reset region (`$A40000-$A5FFFF`).
    Reset,
}

/// Decode a 24-bit Amiga address into a PCMCIA slot window, if in range.
#[must_use]
pub const fn decode_pcmcia_window(addr: u32) -> Option<PcmciaWindow> {
    let addr24 = addr & 0x00FF_FFFF;
    if addr24 >= PCMCIA_COMMON_START && addr24 < PCMCIA_COMMON_END {
        Some(PcmciaWindow::Space {
            space: PcmciaSpace::CommonMemory,
            offset: addr24 - PCMCIA_COMMON_START,
        })
    } else if addr24 >= PCMCIA_ATTR_START && addr24 < PCMCIA_ATTR_END {
        Some(PcmciaWindow::Space {
            space: PcmciaSpace::AttributeMemory,
            offset: addr24 - PCMCIA_ATTR_START,
        })
    } else if addr24 >= PCMCIA_IO_START && addr24 < PCMCIA_IO_END {
        Some(PcmciaWindow::Space {
            space: PcmciaSpace::Io,
            offset: addr24 - PCMCIA_IO_START,
        })
    } else if addr24 >= PCMCIA_RESET_START && addr24 < PCMCIA_RESET_END {
        Some(PcmciaWindow::Reset)
    } else {
        None
    }
}

/// Live hardware status reported by an attached PCMCIA card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct PcmciaCardStatus {
    /// Card is physically present in the slot (`CCDET`).
    pub card_detected: bool,
    /// First battery-voltage / status-change line (`BVD1`).
    pub battery_voltage_detect_1: bool,
    /// Second battery-voltage / digital-audio line (`BVD2`).
    pub battery_voltage_detect_2: bool,
    /// Card is writable (`WR`).
    pub writable: bool,
    /// Card is asserting busy / interrupt (`BSY` / `IRQ`).
    pub irq_pending: bool,
    /// Size of the card's common-memory space in bytes, if exposed.
    pub common_memory_size_bytes: Option<u64>,
    /// Size of the card's attribute-memory space in bytes, if exposed.
    pub attribute_memory_size_bytes: Option<u64>,
    /// Size of the card's I/O space in bytes, if exposed.
    pub io_space_size_bytes: Option<u64>,
}

impl PcmciaCardStatus {
    /// Card Status bits for these lines. With no card detected, every line
    /// reads as negated.
    const fn to_cs_bits(self) -> u8 {
        if !self.card_detected {
            return 0;
        }
        let mut bits = GAYLE_CS_CCDET;
        if self.battery_voltage_detect_1 {
            bits |= GAYLE_CS_BVD1;
        }
        if self.battery_voltage_detect_2 {
            bits |= GAYLE_CS_BVD2;
        }
        if self.writable {
            bits |= GAYLE_CS_WR;
        }
        if self.irq_pending {
            bits |= GAYLE_CS_BSY;
        }
        bits
    }
}

/// Interface implemented by PCMCIA card backends attached to Gayle.
pub trait PcmciaCard {
    /// Return the card's current status lines and space sizes.
    fn status(&self) -> PcmciaCardStatus;

    /// Read a byte from `space` at window-relative `offset`.
    fn read_byte(&self, space: PcmciaSpace, offset: u32) -> u8;

    /// Write a byte to `space` at window-relative `offset`. A write-protected
    /// card must ignore writes to its memory; Gayle passes them through.
    fn write_byte(&mut self, space: PcmciaSpace, offset: u32, val: u8);

    /// Read a big-endian 16-bit word from `space` at window-relative `offset`.
    fn read_word(&self, space: PcmciaSpace, offset: u32) -> u16 {
        let hi = self.read_byte(space, offset) as u16;
        let lo = self.read_byte(space, offset.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    /// Write a big-endian 16-bit word to `space` at window-relative `offset`.
    fn write_word(&mut self, space: PcmciaSpace, offset: u32, val: u16) {
        self.write_byte(space, offset, (val >> 8) as u8);
        self.write_byte(space, offset.wrapping_add(1), val as u8);
    }

    /// Read a byte as a CPU cycle does, with whatever that changes on the card.
    /// A card whose reads change nothing needs only [`Self::read_byte`].
    fn read_bus_byte(&mut self, space: PcmciaSpace, offset: u32) -> u8 {
        self.read_byte(space, offset)
    }

    /// Read a word as a CPU cycle does, with whatever that changes on the card.
    fn read_bus_word(&mut self, space: PcmciaSpace, offset: u32) -> u16 {
        self.read_word(space, offset)
    }

    /// Carry on with anything the card is doing. The board calls this from its
    /// clock. Register accesses take no time of their own.
    fn service(&mut self) {}

    /// Notify the card when Gayle's PCMCIA reset signal is asserted or released.
    fn set_reset(&mut self, asserted: bool) {
        let _ = asserted;
    }
}

/// Side-effect-free view of Gayle's four implemented control registers.
///
/// These are the exact values retained by the component. The configuration
/// register has already been masked to its implemented low nibble.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleRegisterDiagnosticSnapshot {
    /// Raw Card Status register at `$DA8000`.
    pub card_status: u8,
    /// Raw Interrupt Request register at `$DA9000`.
    pub interrupt_request: u8,
    /// Raw Interrupt Enable register at `$DAA000`.
    pub interrupt_enable: u8,
    /// Effective low nibble of the Configuration register at `$DAB000`.
    pub configuration: u8,
}

/// Decoded Card Status register signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleCardStatusDiagnosticSnapshot {
    /// Raw Card Status register.
    pub raw: u8,
    /// IDE interrupt-active signal (`IDE`, bit 7).
    pub ide_interrupt_active: bool,
    /// PCMCIA card-detect signal (`CCDET`, bit 6).
    pub card_detected: bool,
    /// First PCMCIA battery-voltage signal (`BVD1`, bit 5).
    pub battery_voltage_detect_1: bool,
    /// Second PCMCIA battery-voltage signal (`BVD2`, bit 4).
    pub battery_voltage_detect_2: bool,
    /// PCMCIA write-status signal (`WR`, bit 3).
    pub card_writable: bool,
    /// PCMCIA busy/interrupt signal (`BSY`, bit 2).
    pub card_interrupt_pending: bool,
    /// PCMCIA digital-audio enable signal (`DAEN`, bit 1).
    pub digital_audio_enabled: bool,
    /// PCMCIA disable signal (`DIS`, bit 0).
    pub pcmcia_disabled: bool,
}

/// Decoded values for the six Gayle interrupt-source bits.
///
/// The type is used for the request, enable, and enabled-request views so
/// diagnostic consumers can compare the same signals without decoding masks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleInterruptSourceDiagnosticSnapshot {
    /// IDE signal (`IDE`, bit 7).
    pub ide: bool,
    /// PCMCIA card-detect signal (`CCDET`, bit 6).
    pub ccdet: bool,
    /// First PCMCIA battery-voltage signal (`BVD1`, bit 5).
    pub bvd1: bool,
    /// Second PCMCIA battery-voltage signal (`BVD2`, bit 4).
    pub bvd2: bool,
    /// PCMCIA write-status signal (`WR`, bit 3).
    pub wr: bool,
    /// PCMCIA busy/interrupt signal (`BSY`, bit 2).
    pub bsy: bool,
}

impl GayleInterruptSourceDiagnosticSnapshot {
    const fn from_register(value: u8) -> Self {
        Self {
            ide: value & GAYLE_CS_IDE != 0,
            ccdet: value & GAYLE_CS_CCDET != 0,
            bvd1: value & GAYLE_CS_BVD1 != 0,
            bvd2: value & GAYLE_CS_BVD2 != 0,
            wr: value & GAYLE_CS_WR != 0,
            bsy: value & GAYLE_CS_BSY != 0,
        }
    }
}

/// Side-effect-free view of Gayle's interrupt registers and decoded signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleInterruptDiagnosticSnapshot {
    /// Raw Interrupt Request register.
    pub request_register: u8,
    /// Raw Interrupt Enable register.
    pub enable_register: u8,
    /// Interrupt-source bits currently present in the request register.
    pub requested_sources: GayleInterruptSourceDiagnosticSnapshot,
    /// Interrupt-source bits currently present in the enable register.
    pub enabled_sources: GayleInterruptSourceDiagnosticSnapshot,
    /// Raw source mask produced by `request_register & enable_register`.
    pub enabled_request_mask: u8,
    /// Decoded source mask produced by `request_register & enable_register`.
    pub enabled_requested_sources: GayleInterruptSourceDiagnosticSnapshot,
    /// Directly stored RESET control bit from the request register.
    pub reset: bool,
    /// Directly stored BERR control bit from the request register.
    pub bus_error: bool,
    /// Low two enable-register bits, for which this implementation assigns no
    /// interrupt-source behavior.
    pub non_source_enable_bits: u8,
    /// Physical IDE IRQ input.
    pub ide_irq_line_pending: bool,
}

/// Side-effect-free decoded view of Gayle's four-bit configuration register.
///
/// The component does not yet assign behavior to individual configuration
/// bits, so their bit positions are exposed without speculative names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleConfigurationDiagnosticSnapshot {
    /// Effective low-nibble register value.
    pub raw: u8,
    /// Configuration bit 0.
    pub bit_0: bool,
    /// Configuration bit 1.
    pub bit_1: bool,
    /// Configuration bit 2.
    pub bit_2: bool,
    /// Configuration bit 3.
    pub bit_3: bool,
}

/// Side-effect-free view of the currently implemented IDE interface.
///
/// Reports the task file and optional media metadata without copying media.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleIdeDiagnosticSnapshot {
    /// Whether an IDE drive backend is attached.
    pub drive_attached: bool,
    /// Physical IDE interrupt input.
    pub irq_line_pending: bool,
    /// Value returned by the IDE STATUS register.
    pub status_register: u8,
    /// Value returned by byte reads from other IDE task-file registers.
    pub task_file_open_bus: u8,
    /// Value returned by word reads from the IDE DATA register.
    pub data_register_open_bus: u16,
    /// Attached-media size, absent while no drive backend exists.
    pub media_size_bytes: Option<u64>,
    /// Attached-media byte position, absent while no drive backend exists.
    pub media_position_bytes: Option<u64>,
    /// Whether ATA commands cannot write to the image.
    pub writes_discarded: bool,
}

/// Side-effect-free view of the currently implemented PCMCIA interface.
///
/// The Card Status fields remain software-writeable in the Stage A model, so
/// `reported_card_detected` is kept distinct from `backend_attached`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GaylePcmciaDiagnosticSnapshot {
    /// Whether a PCMCIA card backend is attached.
    pub backend_attached: bool,
    /// Card-detect level reported by the Card Status register.
    pub reported_card_detected: bool,
    /// Whether the Card Status register disables the slot.
    pub slot_disabled: bool,
    /// Busy/interrupt level reported by the Card Status register.
    pub interrupt_pending: bool,
    /// Write-status level reported by the Card Status register.
    pub card_writable: bool,
    /// Whether the Card Status register enables the PCMCIA digital-audio path.
    pub digital_audio_enabled: bool,
    /// First battery-voltage level reported by the Card Status register.
    pub battery_voltage_detect_1: bool,
    /// Second battery-voltage level reported by the Card Status register.
    pub battery_voltage_detect_2: bool,
    /// Common-memory backend size, absent while no card backend exists.
    pub common_memory_size_bytes: Option<u64>,
    /// Attribute-memory backend size, absent while no card backend exists.
    pub attribute_memory_size_bytes: Option<u64>,
    /// I/O-space backend size, absent while no card backend exists.
    pub io_space_size_bytes: Option<u64>,
}

/// Side-effect-free description of Gayle's implemented address decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleAddressDecodeDiagnosticSnapshot {
    /// Mask applied to obtain the local address within Gayle's 1 MiB region.
    pub local_address_mask: u32,
    /// Address bits which must all be set for the A1200 Gayle filter to match.
    pub required_address_bits: u32,
    /// Bit selecting the control-register half of the decoded window.
    pub control_register_select_bit: u32,
    /// Mask selecting one of the four control registers.
    pub control_register_index_mask: u32,
    /// Mask used to obtain an IDE task-file offset.
    pub ide_register_offset_mask: u32,
    /// IDE STATUS register offset within the task-file window.
    pub ide_status_offset: u32,
}

/// Complete side-effect-free diagnostic view of the implemented Gayle state.
///
/// The snapshot contains every private mutable field retained by [`Gayle`],
/// decoded register signals, and the fixed behavior of the current absent IDE
/// and PCMCIA backends. It never reads or copies backing media payload bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleDiagnosticSnapshot {
    /// Exact values retained by Gayle's four control registers.
    pub registers: GayleRegisterDiagnosticSnapshot,
    /// Decoded Card Status register.
    pub card_status: GayleCardStatusDiagnosticSnapshot,
    /// Interrupt request, enable, and physical IDE-line state.
    pub interrupts: GayleInterruptDiagnosticSnapshot,
    /// Decoded low-nibble Configuration register.
    pub configuration: GayleConfigurationDiagnosticSnapshot,
    /// IDE task-file and media state.
    pub ide: GayleIdeDiagnosticSnapshot,
    /// Implemented PCMCIA backend and reported Card Status signals.
    pub pcmcia: GaylePcmciaDiagnosticSnapshot,
    /// Implemented CPU-address decoder.
    pub address_decode: GayleAddressDecodeDiagnosticSnapshot,
}

/// The four raw control registers in their original saved-state order.
///
/// Boards with register-only snapshots can serialize this value independently
/// of attached device state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GayleRegisterState {
    gayle_cs: u8,
    gayle_irq: u8,
    gayle_int: u8,
    gayle_cfg: u8,
}

/// Versioned IDE media and transport state, including in-progress transfers.
///
/// Save alongside [`GayleRegisterState`], which carries the interrupt latch
/// and other control registers.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GayleIdeState {
    ide: ide::Ide,
    aga_id_shift: u8,
}

impl GayleIdeState {
    /// The geometry of the attached disk.
    #[must_use]
    pub const fn geometry(&self) -> IdeGeometry {
        self.ide.geometry()
    }

    /// Check media size and transfer bounds before installing a decoded state.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.ide.valid_snapshot()
    }
}

/// Gayle gate array state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Gayle {
    /// Bits software has written to Card Status at `$DA8000`. A `1` in a
    /// line's position makes it read as asserted whatever the card does; the
    /// card's own lines are added by [`Gayle::card_status`].
    gayle_cs: u8,
    /// Interrupt Request register at `$DA9000`. Bits 2..7 are
    /// write-to-clear; bits 0..1 (RESET/BERR) are written directly.
    gayle_irq: u8,
    /// Interrupt Enable register at `$DAA000`.
    gayle_int: u8,
    /// Configuration register at `$DAB000`. Only the low nibble is
    /// significant.
    gayle_cfg: u8,
    /// Whether the PCMCIA card-reset line (`$A40000-$A5FFFF`) is currently asserted.
    #[serde(default)]
    pcmcia_reset: bool,
    /// Cached status of the currently attached PCMCIA card backend, if any.
    #[serde(default)]
    pcmcia_card_status: Option<PcmciaCardStatus>,
    // Media and transport state are external to the existing snapshot schema.
    #[serde(skip)]
    ide: Option<ide::Ide>,
    /// The identification that a write to the port starts again.
    #[serde(skip, default = "aga_gayle_id")]
    id: u8,
    #[serde(skip, default = "aga_gayle_id")]
    aga_id_shift: u8,
}

const fn aga_gayle_id() -> u8 {
    AGA_GAYLE_ID
}

impl Gayle {
    /// Construct a fresh Gayle with no IDE drive and no PCMCIA card.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gayle_cs: 0,
            gayle_irq: 0,
            gayle_int: 0,
            gayle_cfg: 0,
            pcmcia_reset: false,
            pcmcia_card_status: None,
            ide: None,
            id: AGA_GAYLE_ID,
            aga_id_shift: AGA_GAYLE_ID,
        }
    }

    /// Identify as the A600's Gayle instead of the A1200's.
    #[must_use]
    pub const fn for_a600(mut self) -> Self {
        self.id = A600_GAYLE_ID;
        self.aga_id_shift = A600_GAYLE_ID;
        self
    }

    /// Capture the raw control registers for a register-only snapshot.
    #[must_use]
    pub const fn register_state(&self) -> GayleRegisterState {
        GayleRegisterState {
            gayle_cs: self.gayle_cs,
            gayle_irq: self.gayle_irq,
            gayle_int: self.gayle_int,
            gayle_cfg: self.gayle_cfg,
        }
    }

    /// The identification bits still to be read at [`AGA_GAYLE_ID_PORT`], for
    /// a save. [`GayleIdeState`] holds them too, when a drive is attached.
    #[must_use]
    pub const fn id_register(&self) -> u8 {
        self.aga_id_shift
    }

    /// Restore the bits that [`Self::id_register`] gave.
    pub const fn restore_id_register(&mut self, bits: u8) {
        self.aga_id_shift = bits;
    }

    /// Restore the control registers on a fresh Gayle without attached devices.
    #[must_use]
    pub fn from_register_state(state: GayleRegisterState) -> Self {
        Self {
            gayle_cs: state.gayle_cs,
            gayle_irq: state.gayle_irq,
            gayle_int: state.gayle_int,
            gayle_cfg: state.gayle_cfg,
            ..Self::new()
        }
    }

    /// Attach one read-only ATA device as device 0. The caller must supply
    /// an exact raw-image geometry. Use [`Self::ide_state`] to save the device.
    pub fn attach_read_only_ide(
        &mut self,
        bytes: Vec<u8>,
        geometry: IdeGeometry,
    ) -> Result<(), InvalidIdeImage> {
        self.attach_ide(bytes, geometry, false)
    }

    /// Attach a writable ATA device. Changes stay in memory until exported.
    pub fn attach_writable_ide(
        &mut self,
        bytes: Vec<u8>,
        geometry: IdeGeometry,
    ) -> Result<(), InvalidIdeImage> {
        self.attach_ide(bytes, geometry, true)
    }

    fn attach_ide(
        &mut self,
        bytes: Vec<u8>,
        geometry: IdeGeometry,
        writable: bool,
    ) -> Result<(), InvalidIdeImage> {
        self.ide = Some(ide::Ide::new(bytes, geometry, writable)?);
        self.gayle_irq &= !GAYLE_CS_IDE;
        self.aga_id_shift = self.id;
        Ok(())
    }

    /// Return committed image bytes from a writable drive when no write is pending.
    #[must_use]
    pub fn export_writable_ide(&self) -> Option<&[u8]> {
        self.ide.as_ref()?.export()
    }

    /// Capture a mounted drive and its current transport state.
    #[must_use]
    pub fn ide_state(&self) -> Option<GayleIdeState> {
        Some(GayleIdeState {
            ide: self.ide.as_ref()?.clone(),
            aga_id_shift: self.aga_id_shift,
        })
    }

    /// Restore the IDE portion of a snapshot. Invalid input leaves Gayle intact.
    pub fn restore_ide_state(
        &mut self,
        state: Option<GayleIdeState>,
    ) -> Result<(), InvalidIdeImage> {
        match state {
            Some(state) if state.is_valid() => {
                self.ide = Some(state.ide);
                self.aga_id_shift = state.aga_id_shift;
            }
            Some(_) => return Err(InvalidIdeImage),
            None => {
                self.ide = None;
                self.aga_id_shift = self.id;
            }
        }
        Ok(())
    }

    /// Reset the gate array and its task file, keeping the mounted raw image.
    pub fn reset(&mut self) {
        let mut ide = self.ide.take();
        if let Some(ide) = &mut ide {
            ide.power_cycle();
        }
        *self = Self {
            ide,
            id: self.id,
            aga_id_shift: self.id,
            ..Self::new()
        };
    }

    /// Whether an ATA device is attached.
    #[must_use]
    pub const fn has_ide(&self) -> bool {
        self.ide.is_some()
    }

    /// Service a pending ATA operation and sample the IRQ line. Call from
    /// the board clock. Register accesses do not advance device time.
    pub fn service_ide(&mut self) {
        if let Some(ide) = &mut self.ide {
            ide.service();
            if ide.irq() {
                self.gayle_irq |= GAYLE_CS_IDE;
            }
        }
    }

    /// Read a byte on the CPU bus, acknowledging ATA Status on a live read.
    pub fn read_bus(&mut self, addr: u32) -> u8 {
        if addr == AGA_GAYLE_ID_PORT {
            let bit = self.aga_id_shift & 0x80;
            self.aga_id_shift <<= 1;
            return bit;
        }
        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &mut self.ide
        {
            return ide.read(reg);
        }
        self.read(addr)
    }

    /// Read a word on the CPU bus, consuming one word from the ATA data port.
    pub fn read_bus_word(&mut self, addr: u32) -> u16 {
        if addr == AGA_GAYLE_ID_PORT {
            return u16::from(self.read_bus(addr)) << 8;
        }
        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &mut self.ide
        {
            if reg == ide::DATA {
                return ide.read_word();
            }
            return u16::from(ide.read(reg)) * 0x0101;
        }
        self.read_word(addr)
    }

    /// Peek at a byte without acknowledging ATA Status. Callers should only
    /// route addresses in `$D80000-$DFFFFF` here; addresses outside
    /// the A1200 Gayle filter return `0`.
    #[must_use]
    pub const fn read(&self, addr: u32) -> u8 {
        if addr == AGA_GAYLE_ID_PORT {
            return self.aga_id_shift & 0x80;
        }
        let local = addr & 0x000F_FFFF;

        // A1200 address filter: only respond when bits 17 and 19 are
        // both set. Bit-19 is the `$80000` half of `$D80000`; bit-17
        // is the `$20000` half of `$DA0000`.
        if local & 0x000A_0000 != 0x000A_0000 {
            return 0;
        }

        // Gayle control registers at `$DA8000-$DABFFF`: bit 15 set.
        if local & 0x8000 != 0 {
            return match (local >> 12) & 0x03 {
                0 => self.card_status(),
                1 => self.gayle_irq,
                2 => self.gayle_int,
                _ => self.gayle_cfg & 0x0F,
            };
        }

        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &self.ide
        {
            return ide.peek(reg);
        }

        // IDE task-file registers at `$DA0000-$DA3FFF`. With no drive
        // attached, STATUS reads $7F and everything else reads $FF.
        if (local & 0x3FFF) == IDE_REG_STATUS {
            IDE_NO_DRIVE_STATUS
        } else {
            IDE_NO_DRIVE_OPEN_BUS
        }
    }

    /// Peek at a word without consuming ATA data or acknowledging Status.
    /// Use [`Self::peek_bus_word`] to inspect attached media data.
    #[must_use]
    pub const fn read_word(&self, addr: u32) -> u16 {
        if addr == AGA_GAYLE_ID_PORT {
            return (self.read(addr) as u16) << 8;
        }
        let local = addr & 0x000F_FFFF;
        if local & 0x000A_0000 != 0x000A_0000 {
            return 0;
        }
        if local & 0x8000 != 0 {
            return self.read(addr) as u16;
        }
        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &self.ide
        {
            if reg == ide::DATA {
                return ide.peek_word();
            }
            return (ide.peek(reg) as u16) * 0x0101;
        }
        // IDE no-drive: open bus across both lanes.
        0xFFFF
    }

    /// Inspect a CPU bus word without altering any ATA state.
    #[must_use]
    pub fn peek_bus_word(&self, addr: u32) -> u16 {
        if let Some(ide::DATA) = ide_register(addr)
            && let Some(ide) = &self.ide
        {
            return ide.data_word();
        }
        self.read_word(addr)
    }

    /// Write a byte to a Gayle-decoded address.
    pub fn write(&mut self, addr: u32, val: u8) {
        if addr == AGA_GAYLE_ID_PORT {
            self.aga_id_shift = self.id;
            return;
        }
        let local = addr & 0x000F_FFFF;

        if local & 0x000A_0000 != 0x000A_0000 {
            return;
        }

        if local & 0x8000 != 0 {
            match (local >> 12) & 0x03 {
                0 => {
                    let before = self.pcmcia_lines();
                    self.gayle_cs = val;
                    self.latch_line_changes(before);
                }
                1 => {
                    // Bits 2..7: writing 0 clears the corresponding
                    // flag. Bits 0..1 (RESET / BERR) are written
                    // directly.
                    self.gayle_irq = (self.gayle_irq & val) | (val & 0x03);
                }
                2 => self.gayle_int = val,
                _ => self.gayle_cfg = val & 0x0F,
            }
            return;
        }

        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &mut self.ide
        {
            ide.write(reg, val);
        }
    }

    /// Write a 16-bit word to a Gayle-decoded address.
    pub fn write_word(&mut self, addr: u32, val: u16) {
        if addr == AGA_GAYLE_ID_PORT {
            self.write(addr, 0);
            return;
        }
        let local = addr & 0x000F_FFFF;
        if local & 0x000A_0000 != 0x000A_0000 {
            return;
        }
        if local & 0x8000 != 0 {
            self.write(addr, val as u8);
            return;
        }
        if let Some(reg) = ide_register(addr)
            && let Some(ide) = &mut self.ide
        {
            if reg == ide::DATA {
                ide.write_word(val);
            } else {
                ide.write(reg, (val >> 8) as u8);
            }
        }
    }

    /// IDE IRQ line. Always low with no drive attached.
    #[must_use]
    pub const fn ide_irq_pending(&self) -> bool {
        match &self.ide {
            Some(ide) => ide.irq(),
            None => false,
        }
    }

    /// Update Gayle's view of the attached PCMCIA card (`None` when the slot is
    /// empty), latching a change bit for every status line that moved.
    pub fn sync_pcmcia_card(&mut self, card: Option<&dyn PcmciaCard>) {
        let before = self.pcmcia_lines();
        self.pcmcia_card_status = card.map(PcmciaCard::status);
        self.latch_line_changes(before);
    }

    /// Card lines as Gayle sees them. Disabling the slot makes them all appear
    /// inactive.
    const fn pcmcia_lines(&self) -> u8 {
        match self.pcmcia_card_status {
            Some(status) if self.gayle_cs & GAYLE_CS_DIS == 0 => status.to_cs_bits(),
            _ => 0,
        }
    }

    /// Latch a change bit for each card line that differs from `before`, in
    /// either direction. A disabled slot latches nothing, and routing digital
    /// audio disconnects `BVD2` from the interrupt logic.
    const fn latch_line_changes(&mut self, before: u8) {
        if self.gayle_cs & GAYLE_CS_DIS != 0 {
            return;
        }
        let mut changed = before ^ self.pcmcia_lines();
        if self.gayle_cs & GAYLE_CS_DAEN != 0 {
            changed &= !GAYLE_CS_BVD2;
        }
        self.gayle_irq |= changed;
    }

    /// Read a byte from a PCMCIA slot window (`$600000-$A5FFFF`).
    ///
    /// Reading the reset window (`$A40000-$A5FFFF`) deasserts card reset.
    /// Returns [`PCMCIA_OPEN_BUS`] (`$FF`) when the slot is empty, disabled
    /// (`GAYLE_CS_DIS`), or held in reset.
    pub fn read_pcmcia(&mut self, mut card: Option<&mut dyn PcmciaCard>, addr: u32) -> u8 {
        match decode_pcmcia_window(addr) {
            Some(PcmciaWindow::Reset) => {
                self.pcmcia_reset = false;
                if let Some(c) = card.as_deref_mut() {
                    c.set_reset(false);
                }
                PCMCIA_OPEN_BUS
            }
            Some(PcmciaWindow::Space { space, offset }) => {
                if self.pcmcia_reset || self.gayle_cs & GAYLE_CS_DIS != 0 {
                    return PCMCIA_OPEN_BUS;
                }
                card.map_or(PCMCIA_OPEN_BUS, |c| c.read_bus_byte(space, offset))
            }
            None => PCMCIA_OPEN_BUS,
        }
    }

    /// Read a 16-bit big-endian word from a PCMCIA slot window (`$600000-$A5FFFF`).
    pub fn read_pcmcia_word(&mut self, mut card: Option<&mut dyn PcmciaCard>, addr: u32) -> u16 {
        match decode_pcmcia_window(addr) {
            Some(PcmciaWindow::Reset) => {
                self.pcmcia_reset = false;
                if let Some(c) = card.as_deref_mut() {
                    c.set_reset(false);
                }
                u16::from(PCMCIA_OPEN_BUS) << 8 | u16::from(PCMCIA_OPEN_BUS)
            }
            Some(PcmciaWindow::Space { space, offset }) => {
                if self.pcmcia_reset || self.gayle_cs & GAYLE_CS_DIS != 0 {
                    return 0xFFFF;
                }
                card.map_or(0xFFFF, |c| c.read_bus_word(space, offset))
            }
            None => 0xFFFF,
        }
    }

    /// Write a byte to a PCMCIA slot window (`$600000-$A5FFFF`).
    ///
    /// Writing the reset window (`$A40000-$A5FFFF`) asserts card reset.
    /// Writes to card spaces are dropped while the slot is disabled or in reset.
    pub fn write_pcmcia(&mut self, card: Option<&mut dyn PcmciaCard>, addr: u32, val: u8) {
        match decode_pcmcia_window(addr) {
            Some(PcmciaWindow::Reset) => {
                self.pcmcia_reset = true;
                if let Some(c) = card {
                    c.set_reset(true);
                }
            }
            Some(PcmciaWindow::Space { space, offset }) => {
                if self.pcmcia_reset || self.gayle_cs & GAYLE_CS_DIS != 0 {
                    return;
                }
                if let Some(c) = card {
                    c.write_byte(space, offset, val);
                }
            }
            None => {}
        }
    }

    /// Write a 16-bit big-endian word to a PCMCIA slot window (`$600000-$A5FFFF`).
    pub fn write_pcmcia_word(&mut self, card: Option<&mut dyn PcmciaCard>, addr: u32, val: u16) {
        match decode_pcmcia_window(addr) {
            Some(PcmciaWindow::Reset) => {
                self.pcmcia_reset = true;
                if let Some(c) = card {
                    c.set_reset(true);
                }
            }
            Some(PcmciaWindow::Space { space, offset }) => {
                if self.pcmcia_reset || self.gayle_cs & GAYLE_CS_DIS != 0 {
                    return;
                }
                if let Some(c) = card {
                    c.write_word(space, offset, val);
                }
            }
            None => {}
        }
    }

    /// Whether the PCMCIA card-reset line is currently asserted.
    #[must_use]
    pub const fn pcmcia_reset_asserted(&self) -> bool {
        self.pcmcia_reset
    }

    /// Whether Gayle is currently asserting Amiga `INT2` (level 2).
    #[must_use]
    pub const fn int2_pending(&self) -> bool {
        let active = self.gayle_irq & self.gayle_int & GAYLE_INTERRUPT_SOURCE_MASK;
        if active & (GAYLE_CS_IDE | GAYLE_CS_WR) != 0 {
            return true;
        }
        if (self.gayle_int & GAYLE_INT_BVD_LEV == 0)
            && (active & (GAYLE_CS_BVD1 | GAYLE_CS_BVD2) != 0)
        {
            return true;
        }
        (self.gayle_int & GAYLE_INT_BSY_LEV == 0) && (active & GAYLE_CS_BSY != 0)
    }

    /// Whether Gayle is currently asserting Amiga `INT6` (level 6).
    #[must_use]
    pub const fn int6_pending(&self) -> bool {
        let active = self.gayle_irq & self.gayle_int & GAYLE_INTERRUPT_SOURCE_MASK;
        if active & GAYLE_CS_CCDET != 0 {
            return true;
        }
        if (self.gayle_int & GAYLE_INT_BVD_LEV != 0)
            && (active & (GAYLE_CS_BVD1 | GAYLE_CS_BVD2) != 0)
        {
            return true;
        }
        (self.gayle_int & GAYLE_INT_BSY_LEV != 0) && (active & GAYLE_CS_BSY != 0)
    }

    /// Card Status as software reads it: the bits it wrote, plus the card's lines.
    #[must_use]
    pub const fn card_status(&self) -> u8 {
        self.gayle_cs
            | self.pcmcia_lines()
            | if self.ide_irq_pending() {
                GAYLE_CS_IDE
            } else {
                0
            }
    }

    /// Borrow the current IRQ register value (debug / query).
    #[must_use]
    pub const fn irq_register(&self) -> u8 {
        self.gayle_irq
    }

    /// Borrow the current Interrupt Enable register value (debug / query).
    #[must_use]
    pub const fn int_register(&self) -> u8 {
        self.gayle_int
    }

    /// Borrow the current Configuration register value (debug / query).
    #[must_use]
    pub const fn cfg_register(&self) -> u8 {
        self.gayle_cfg & 0x0F
    }

    /// Return a complete side-effect-free view of all implemented Gayle state.
    ///
    /// This reports the exact retained register values alongside decoded
    /// signals and the fixed no-drive/no-card interface behavior. No mutable
    /// latch is advanced and no backing media payload is read.
    #[must_use]
    pub const fn diagnostic_snapshot(&self) -> GayleDiagnosticSnapshot {
        let status = self.card_status();
        let card_status = GayleCardStatusDiagnosticSnapshot {
            raw: status,
            ide_interrupt_active: status & GAYLE_CS_IDE != 0,
            card_detected: status & GAYLE_CS_CCDET != 0,
            battery_voltage_detect_1: status & GAYLE_CS_BVD1 != 0,
            battery_voltage_detect_2: status & GAYLE_CS_BVD2 != 0,
            card_writable: status & GAYLE_CS_WR != 0,
            card_interrupt_pending: status & GAYLE_CS_BSY != 0,
            digital_audio_enabled: status & GAYLE_CS_DAEN != 0,
            pcmcia_disabled: status & GAYLE_CS_DIS != 0,
        };
        let enabled_request_mask = self.gayle_irq & self.gayle_int & GAYLE_INTERRUPT_SOURCE_MASK;
        let configuration = self.gayle_cfg & 0x0F;

        GayleDiagnosticSnapshot {
            registers: GayleRegisterDiagnosticSnapshot {
                card_status: status,
                interrupt_request: self.gayle_irq,
                interrupt_enable: self.gayle_int,
                configuration,
            },
            card_status,
            interrupts: GayleInterruptDiagnosticSnapshot {
                request_register: self.gayle_irq,
                enable_register: self.gayle_int,
                requested_sources: GayleInterruptSourceDiagnosticSnapshot::from_register(
                    self.gayle_irq,
                ),
                enabled_sources: GayleInterruptSourceDiagnosticSnapshot::from_register(
                    self.gayle_int,
                ),
                enabled_request_mask,
                enabled_requested_sources: GayleInterruptSourceDiagnosticSnapshot::from_register(
                    enabled_request_mask,
                ),
                reset: self.gayle_irq & GAYLE_IRQ_RESET != 0,
                bus_error: self.gayle_irq & GAYLE_IRQ_BERR != 0,
                non_source_enable_bits: self.gayle_int & !GAYLE_INTERRUPT_SOURCE_MASK,
                ide_irq_line_pending: self.ide_irq_pending(),
            },
            configuration: GayleConfigurationDiagnosticSnapshot {
                raw: configuration,
                bit_0: configuration & 0x01 != 0,
                bit_1: configuration & 0x02 != 0,
                bit_2: configuration & 0x04 != 0,
                bit_3: configuration & 0x08 != 0,
            },
            ide: GayleIdeDiagnosticSnapshot {
                drive_attached: self.has_ide(),
                irq_line_pending: self.ide_irq_pending(),
                status_register: self.read(0xDA001C),
                task_file_open_bus: IDE_NO_DRIVE_OPEN_BUS,
                data_register_open_bus: u16::MAX,
                media_size_bytes: match &self.ide {
                    Some(ide) => Some(ide.len()),
                    None => None,
                },
                media_position_bytes: match &self.ide {
                    Some(ide) => ide.position(),
                    None => None,
                },
                writes_discarded: !matches!(&self.ide, Some(ide) if ide.is_writable()),
            },
            pcmcia: GaylePcmciaDiagnosticSnapshot {
                backend_attached: self.pcmcia_card_status.is_some(),
                reported_card_detected: card_status.card_detected,
                slot_disabled: card_status.pcmcia_disabled,
                interrupt_pending: card_status.card_interrupt_pending,
                card_writable: card_status.card_writable,
                digital_audio_enabled: card_status.digital_audio_enabled,
                battery_voltage_detect_1: card_status.battery_voltage_detect_1,
                battery_voltage_detect_2: card_status.battery_voltage_detect_2,
                common_memory_size_bytes: match self.pcmcia_card_status {
                    Some(status) => status.common_memory_size_bytes,
                    None => None,
                },
                attribute_memory_size_bytes: match self.pcmcia_card_status {
                    Some(status) => status.attribute_memory_size_bytes,
                    None => None,
                },
                io_space_size_bytes: match self.pcmcia_card_status {
                    Some(status) => status.io_space_size_bytes,
                    None => None,
                },
            },
            address_decode: GayleAddressDecodeDiagnosticSnapshot {
                local_address_mask: 0x000F_FFFF,
                required_address_bits: 0x000A_0000,
                control_register_select_bit: 0x8000,
                control_register_index_mask: 0x3000,
                ide_register_offset_mask: 0x3FFF,
                ide_status_offset: IDE_REG_STATUS,
            },
        }
    }
}

// Gayle ignores A0/A1 on the task file and mirrors it across A5 and A13.
const fn ide_register(addr: u32) -> Option<u32> {
    let local = addr & 0x000F_FFFF;
    if local & 0x000F_C000 != 0x000A_0000 {
        return None;
    }
    let reg = (local & 0x3fff & !0x2020) >> 2;
    match reg {
        0..=7 | 0x406 => Some(reg),
        _ => None,
    }
}

impl Default for Gayle {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_starts_with_all_control_registers_zero() {
        let g = Gayle::new();
        assert_eq!(g.card_status(), 0);
        assert_eq!(g.irq_register(), 0);
        assert_eq!(g.int_register(), 0);
        assert_eq!(g.cfg_register(), 0);
    }

    #[test]
    fn register_state_preserves_raw_registers_without_device_state() {
        let registers = GayleRegisterState {
            gayle_cs: 0x10,
            gayle_irq: 0x80,
            gayle_int: 0x40,
            gayle_cfg: 0x03,
        };
        let mut gayle = Gayle::from_register_state(registers);
        gayle.pcmcia_reset = true;
        gayle.pcmcia_card_status = Some(PcmciaCardStatus {
            card_detected: true,
            ..PcmciaCardStatus::default()
        });
        assert_ne!(gayle.card_status(), registers.gayle_cs);
        assert_eq!(gayle.register_state(), registers);

        let restored = Gayle::from_register_state(gayle.register_state());
        assert_eq!(restored.register_state(), registers);
        assert_eq!(restored.card_status(), registers.gayle_cs);
        assert!(!restored.pcmcia_reset_asserted());
        assert!(!restored.has_ide());
    }

    #[test]
    fn ide_status_reads_seven_f_with_no_drive() {
        let g = Gayle::new();
        assert_eq!(g.read(0x00DA_001C), IDE_NO_DRIVE_STATUS);
    }

    #[test]
    fn other_ide_registers_read_open_bus_with_no_drive() {
        let g = Gayle::new();
        for reg in [0x00, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18] {
            assert_eq!(g.read(0x00DA_0000 | reg), IDE_NO_DRIVE_OPEN_BUS);
        }
    }

    #[test]
    fn ide_word_reads_return_open_bus_with_no_drive() {
        let g = Gayle::new();
        assert_eq!(g.read_word(0x00DA_0000), 0xFFFF);
    }

    /// Kickstart 2.05 looks for a card slot this way on an A600 with no drive.
    #[test]
    fn identification_needs_no_drive_and_survives_a_save() {
        let mut g = Gayle::new();
        g.write(AGA_GAYLE_ID_PORT, 0);
        let nibble =
            |g: &mut Gayle| (0..4).fold(0, |id, _| id << 1 | g.read_bus(AGA_GAYLE_ID_PORT) >> 7);
        assert_eq!(nibble(&mut g), 0xD);

        let mut restored = Gayle::from_register_state(g.register_state());
        restored.restore_id_register(g.id_register());
        assert_eq!(nibble(&mut restored), 0x1);
        restored.reset();
        assert_eq!(nibble(&mut restored), 0xD);
    }

    #[test]
    fn an_a600_has_its_own_identification() {
        let mut g = Gayle::new().for_a600();
        for restart in [
            |_: &mut Gayle| {},
            |g: &mut Gayle| g.write(AGA_GAYLE_ID_PORT, 0),
            Gayle::reset,
        ] {
            restart(&mut g);
            let id = (0..8).fold(0_u8, |id, _| id << 1 | g.read_bus(AGA_GAYLE_ID_PORT) >> 7);
            assert_eq!(id, 0xD0);
        }
    }

    #[test]
    fn control_registers_round_trip_writes() {
        let mut g = Gayle::new();
        g.write(0x00DA_8000, 0xA5); // gayle_cs
        assert_eq!(g.read(0x00DA_8000), 0xA5);

        g.write(0x00DA_9000, 0x03); // gayle_irq RESET+BERR bits
        assert_eq!(g.read(0x00DA_9000), 0x03);

        g.write(0x00DA_A000, 0x80); // gayle_int (enable IDE IRQ)
        assert_eq!(g.read(0x00DA_A000), 0x80);

        g.write(0x00DA_B000, 0xFF); // gayle_cfg masks to nibble
        assert_eq!(g.read(0x00DA_B000), 0x0F);
    }

    #[test]
    fn addresses_outside_gayle_filter_read_zero() {
        let g = Gayle::new();
        // bits 17 + 19 must both be set; $D90000 has bit 19 but not bit 17.
        assert_eq!(g.read(0x00D9_0000), 0);
        // $D40000 has neither.
        assert_eq!(g.read(0x00D4_0000), 0);
    }

    #[test]
    fn writes_outside_gayle_filter_drop_silently() {
        let mut g = Gayle::new();
        g.write(0x00D9_0000, 0xAA);
        assert_eq!(g.card_status(), 0);
    }

    #[test]
    fn ide_irq_pending_is_always_low_with_no_drive() {
        let mut g = Gayle::new();
        g.write(0x00DA_A000, 0xFF); // enable everything
        assert!(!g.ide_irq_pending());
    }

    #[test]
    fn diagnostic_snapshot_is_complete_and_non_destructive() {
        let mut g = Gayle {
            gayle_cs: 0xFF,
            gayle_irq: 0xFF,
            gayle_int: 0xAD,
            gayle_cfg: 0x0B,
            pcmcia_reset: false,
            ..Gayle::new()
        };
        let before = [
            g.read(0x00DA_8000),
            g.read(0x00DA_9000),
            g.read(0x00DA_A000),
            g.read(0x00DA_B000),
            g.read(0x00DA_001C),
        ];

        let first = g.diagnostic_snapshot();
        let second = g.diagnostic_snapshot();

        assert_eq!(first, second);
        assert_eq!(
            first.registers.card_status,
            GAYLE_CS_IDE
                | GAYLE_CS_CCDET
                | GAYLE_CS_BVD1
                | GAYLE_CS_BVD2
                | GAYLE_CS_WR
                | GAYLE_CS_BSY
                | GAYLE_CS_DAEN
                | GAYLE_CS_DIS
        );
        assert_eq!(first.registers.interrupt_request, 0xFF);
        assert_eq!(first.registers.interrupt_enable, 0xAD);
        assert_eq!(first.registers.configuration, 0x0B);
        assert_eq!(
            before,
            [
                g.read(0x00DA_8000),
                g.read(0x00DA_9000),
                g.read(0x00DA_A000),
                g.read(0x00DA_B000),
                g.read(0x00DA_001C),
            ]
        );

        // Prove that calling the diagnostic API did not alter later writes.
        g.write(0x00DA_B000, 0x04);
        assert_eq!(g.cfg_register(), 0x04);
    }

    #[test]
    fn diagnostic_snapshot_decodes_all_stored_register_bits() {
        let g = Gayle {
            gayle_cs: 0xFF,
            gayle_irq: 0xFF,
            gayle_int: 0xAD,
            gayle_cfg: 0x0B,
            pcmcia_reset: false,
            ..Gayle::new()
        };

        let snapshot = g.diagnostic_snapshot();
        let status = snapshot.card_status;
        assert!(status.ide_interrupt_active);
        assert!(status.card_detected);
        assert!(status.battery_voltage_detect_1);
        assert!(status.battery_voltage_detect_2);
        assert!(status.card_writable);
        assert!(status.card_interrupt_pending);
        assert!(status.digital_audio_enabled);
        assert!(status.pcmcia_disabled);

        let interrupts = snapshot.interrupts;
        assert!(interrupts.requested_sources.ide);
        assert!(interrupts.requested_sources.ccdet);
        assert!(interrupts.requested_sources.bvd1);
        assert!(interrupts.requested_sources.bvd2);
        assert!(interrupts.requested_sources.wr);
        assert!(interrupts.requested_sources.bsy);
        assert!(interrupts.enabled_sources.ide);
        assert!(!interrupts.enabled_sources.ccdet);
        assert!(interrupts.enabled_sources.bvd1);
        assert!(!interrupts.enabled_sources.bvd2);
        assert!(interrupts.enabled_sources.wr);
        assert!(interrupts.enabled_sources.bsy);
        assert_eq!(interrupts.enabled_request_mask, 0xAC);
        assert!(interrupts.reset);
        assert!(interrupts.bus_error);
        assert_eq!(interrupts.non_source_enable_bits, 0x01);
        assert!(!interrupts.ide_irq_line_pending);

        let configuration = snapshot.configuration;
        assert!(configuration.bit_0);
        assert!(configuration.bit_1);
        assert!(!configuration.bit_2);
        assert!(configuration.bit_3);
    }

    #[test]
    fn diagnostic_snapshot_reports_fixed_absent_backend_behavior() {
        let mut g = Gayle::new();
        g.write(0x00DA_8000, GAYLE_CS_CCDET | GAYLE_CS_DIS);

        let snapshot = g.diagnostic_snapshot();
        assert!(!snapshot.ide.drive_attached);
        assert!(!snapshot.ide.irq_line_pending);
        assert_eq!(snapshot.ide.status_register, IDE_NO_DRIVE_STATUS);
        assert_eq!(snapshot.ide.task_file_open_bus, IDE_NO_DRIVE_OPEN_BUS);
        assert_eq!(snapshot.ide.data_register_open_bus, 0xFFFF);
        assert_eq!(snapshot.ide.media_size_bytes, None);
        assert_eq!(snapshot.ide.media_position_bytes, None);
        assert!(snapshot.ide.writes_discarded);

        assert!(!snapshot.pcmcia.backend_attached);
        assert!(snapshot.pcmcia.reported_card_detected);
        assert!(snapshot.pcmcia.slot_disabled);
        assert!(!snapshot.pcmcia.digital_audio_enabled);
        assert_eq!(snapshot.pcmcia.common_memory_size_bytes, None);
        assert_eq!(snapshot.pcmcia.attribute_memory_size_bytes, None);
        assert_eq!(snapshot.pcmcia.io_space_size_bytes, None);

        assert_eq!(snapshot.address_decode.local_address_mask, 0x000F_FFFF);
        assert_eq!(snapshot.address_decode.required_address_bits, 0x000A_0000);
        assert_eq!(snapshot.address_decode.ide_status_offset, 0x1C);
    }

    /// A card whose lines and memory the test controls directly.
    #[derive(Default)]
    struct ScriptedCard {
        status: PcmciaCardStatus,
        memory: std::collections::HashMap<(u8, u32), u8>,
        reset: Vec<bool>,
    }

    const fn key(space: PcmciaSpace) -> u8 {
        match space {
            PcmciaSpace::CommonMemory => 0,
            PcmciaSpace::AttributeMemory => 1,
            PcmciaSpace::Io => 2,
        }
    }

    impl ScriptedCard {
        fn inserted() -> Self {
            Self {
                status: PcmciaCardStatus {
                    card_detected: true,
                    ..PcmciaCardStatus::default()
                },
                ..Self::default()
            }
        }
    }

    impl PcmciaCard for ScriptedCard {
        fn status(&self) -> PcmciaCardStatus {
            self.status
        }

        fn read_byte(&self, space: PcmciaSpace, offset: u32) -> u8 {
            self.memory.get(&(key(space), offset)).copied().unwrap_or(0)
        }

        fn write_byte(&mut self, space: PcmciaSpace, offset: u32, val: u8) {
            self.memory.insert((key(space), offset), val);
        }

        fn set_reset(&mut self, asserted: bool) {
            self.reset.push(asserted);
        }
    }

    const CS: u32 = 0x00DA_8000;
    const IRQ: u32 = 0x00DA_9000;
    const INT: u32 = 0x00DA_A000;

    #[test]
    fn pcmcia_windows_decode_at_both_edges() {
        let space = |space, offset| Some(PcmciaWindow::Space { space, offset });
        for (addr, expected) in [
            (0x005F_FFFF, None),
            (0x0060_0000, space(PcmciaSpace::CommonMemory, 0)),
            (0x009F_FFFF, space(PcmciaSpace::CommonMemory, 0x003F_FFFF)),
            (0x00A0_0000, space(PcmciaSpace::AttributeMemory, 0)),
            (
                0x00A1_FFFF,
                space(PcmciaSpace::AttributeMemory, 0x0001_FFFF),
            ),
            (0x00A2_0000, space(PcmciaSpace::Io, 0)),
            (0x00A3_FFFF, space(PcmciaSpace::Io, 0x0001_FFFF)),
            (0x00A4_0000, Some(PcmciaWindow::Reset)),
            (0x00A5_FFFF, Some(PcmciaWindow::Reset)),
            (0x00A6_0000, None),
            // Only 24 address bits reach the slot.
            (0xFF60_0000, space(PcmciaSpace::CommonMemory, 0)),
        ] {
            assert_eq!(decode_pcmcia_window(addr), expected, "{addr:08X}");
        }
    }

    #[test]
    fn each_window_reaches_its_own_card_space_in_bytes_and_words() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        for (addr, val) in [
            (PCMCIA_COMMON_START, 0x1234),
            (PCMCIA_ATTR_START, 0x5678),
            (PCMCIA_IO_START, 0x9ABC),
        ] {
            g.write_pcmcia_word(Some(&mut card), addr, val);
            g.write_pcmcia(Some(&mut card), addr + 2, 0xDE);
        }
        for (addr, val) in [
            (PCMCIA_COMMON_START, 0x1234),
            (PCMCIA_ATTR_START, 0x5678),
            (PCMCIA_IO_START, 0x9ABC),
        ] {
            assert_eq!(g.read_pcmcia_word(Some(&mut card), addr), val);
            assert_eq!(g.read_pcmcia(Some(&mut card), addr), (val >> 8) as u8);
            assert_eq!(g.read_pcmcia(Some(&mut card), addr + 1), val as u8);
            assert_eq!(g.read_pcmcia(Some(&mut card), addr + 2), 0xDE);
        }
    }

    #[test]
    fn empty_disabled_and_undecoded_reads_return_the_placeholder() {
        let mut g = Gayle::new();
        assert_eq!(g.read_pcmcia(None, PCMCIA_COMMON_START), PCMCIA_OPEN_BUS);
        assert_eq!(g.read_pcmcia_word(None, PCMCIA_COMMON_START), 0xFFFF);
        g.write_pcmcia(None, PCMCIA_COMMON_START, 1);
        g.write_pcmcia_word(None, PCMCIA_COMMON_START, 1);

        let mut card = ScriptedCard::inserted();
        assert_eq!(g.read_pcmcia(Some(&mut card), 0), PCMCIA_OPEN_BUS);
        assert_eq!(g.read_pcmcia_word(Some(&mut card), 0), 0xFFFF);
        g.write_pcmcia(Some(&mut card), 0, 1);
        g.write_pcmcia_word(Some(&mut card), 0, 1);

        g.write(CS, GAYLE_CS_DIS);
        g.write_pcmcia(Some(&mut card), PCMCIA_COMMON_START, 1);
        g.write_pcmcia_word(Some(&mut card), PCMCIA_COMMON_START, 1);
        assert_eq!(
            g.read_pcmcia(Some(&mut card), PCMCIA_COMMON_START),
            PCMCIA_OPEN_BUS
        );
        assert_eq!(
            g.read_pcmcia_word(Some(&mut card), PCMCIA_COMMON_START),
            0xFFFF
        );
        assert!(card.memory.is_empty());
    }

    #[test]
    fn writing_the_reset_window_holds_the_card_until_it_is_read() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        g.write_pcmcia(Some(&mut card), PCMCIA_COMMON_START, 0x42);

        g.write_pcmcia(Some(&mut card), PCMCIA_RESET_START, 0);
        assert!(g.pcmcia_reset_asserted());
        g.write_pcmcia(Some(&mut card), PCMCIA_COMMON_START, 0x99);
        assert_eq!(
            g.read_pcmcia(Some(&mut card), PCMCIA_COMMON_START),
            PCMCIA_OPEN_BUS
        );

        let _ = g.read_pcmcia(Some(&mut card), PCMCIA_RESET_START);
        assert!(!g.pcmcia_reset_asserted());
        assert_eq!(g.read_pcmcia(Some(&mut card), PCMCIA_COMMON_START), 0x42);

        g.write_pcmcia_word(Some(&mut card), PCMCIA_RESET_START, 0);
        assert!(g.pcmcia_reset_asserted());
        let _ = g.read_pcmcia_word(Some(&mut card), PCMCIA_RESET_START);
        assert!(!g.pcmcia_reset_asserted());
        assert_eq!(card.reset, [true, false, true, false]);
    }

    /// Interrupt levels from the $DAA000 description: card detect is always
    /// INT6, write enable always INT2, and the BVD and BSY lines are
    /// programmable.
    #[test]
    fn each_line_raises_the_interrupt_level_the_specification_gives() {
        for (line, level_bit, int2, int6) in [
            (GAYLE_CS_CCDET, 0, false, true),
            (GAYLE_CS_WR, 0, true, false),
            (GAYLE_CS_BVD1, 0, true, false),
            (GAYLE_CS_BVD1, GAYLE_INT_BVD_LEV, false, true),
            (GAYLE_CS_BVD2, 0, true, false),
            (GAYLE_CS_BVD2, GAYLE_INT_BVD_LEV, false, true),
            (GAYLE_CS_BSY, 0, true, false),
            (GAYLE_CS_BSY, GAYLE_INT_BSY_LEV, false, true),
        ] {
            let mut g = Gayle::new();
            let mut card = ScriptedCard::inserted();
            if line != GAYLE_CS_CCDET {
                g.sync_pcmcia_card(Some(&card));
                g.write(IRQ, 0);
            }
            card.status.battery_voltage_detect_1 = line == GAYLE_CS_BVD1;
            card.status.battery_voltage_detect_2 = line == GAYLE_CS_BVD2;
            card.status.writable = line == GAYLE_CS_WR;
            card.status.irq_pending = line == GAYLE_CS_BSY;
            g.sync_pcmcia_card(Some(&card));
            assert_eq!(g.irq_register(), line);
            assert!(!g.int2_pending() && !g.int6_pending(), "masked {line:02X}");

            g.write(INT, line | level_bit);
            assert_eq!(
                (g.int2_pending(), g.int6_pending()),
                (int2, int6),
                "line {line:02X} level {level_bit:02X}"
            );
            g.write(IRQ, !line);
            assert!(!g.int2_pending() && !g.int6_pending(), "acked {line:02X}");
        }
    }

    #[test]
    fn a_line_latches_a_change_in_both_directions() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        g.sync_pcmcia_card(Some(&card));
        g.write(IRQ, 0);

        for asserted in [true, false] {
            card.status.irq_pending = asserted;
            g.sync_pcmcia_card(Some(&card));
            assert_eq!(g.read(CS) & GAYLE_CS_BSY != 0, asserted);
            assert_eq!(g.read(IRQ), GAYLE_CS_BSY);
            g.write(IRQ, 0);
            g.sync_pcmcia_card(Some(&card));
            assert_eq!(g.read(IRQ), 0, "a steady line is not a change");
        }

        g.sync_pcmcia_card(None);
        assert_eq!(g.read(CS), 0);
        assert_eq!(g.read(IRQ), GAYLE_CS_CCDET);
    }

    #[test]
    fn disabling_the_slot_hides_its_lines_without_latching_a_change() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        card.status.writable = true;
        g.sync_pcmcia_card(Some(&card));
        g.write(IRQ, 0);

        g.write(CS, GAYLE_CS_DIS);
        assert_eq!(g.read(CS), GAYLE_CS_DIS);
        card.status.irq_pending = true;
        g.sync_pcmcia_card(Some(&card));
        assert_eq!(g.read(IRQ), 0);

        g.write(CS, 0);
        let lines = GAYLE_CS_CCDET | GAYLE_CS_WR | GAYLE_CS_BSY;
        assert_eq!(g.read(CS), lines);
        assert_eq!(g.read(IRQ), lines);
    }

    #[test]
    fn a_line_software_forces_reads_back_whatever_the_card_does() {
        let mut g = Gayle::new();
        g.sync_pcmcia_card(Some(&ScriptedCard::inserted()));
        g.write(CS, GAYLE_CS_BVD1);
        assert_eq!(g.read(CS), GAYLE_CS_CCDET | GAYLE_CS_BVD1);
        g.sync_pcmcia_card(None);
        assert_eq!(g.read(CS), GAYLE_CS_BVD1);
        g.write(CS, 0);
        assert_eq!(g.read(CS), 0);
    }

    #[test]
    fn digital_audio_disconnects_bvd2_from_the_interrupts() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        g.sync_pcmcia_card(Some(&card));
        g.write(CS, GAYLE_CS_DAEN);
        g.write(IRQ, 0);
        card.status.battery_voltage_detect_2 = true;
        g.sync_pcmcia_card(Some(&card));
        assert_eq!(g.read(CS) & GAYLE_CS_BVD2, GAYLE_CS_BVD2);
        assert_eq!(g.read(IRQ), 0);
    }

    #[test]
    fn diagnostic_snapshot_reports_the_attached_card() {
        let mut g = Gayle::new();
        let mut card = ScriptedCard::inserted();
        card.status.common_memory_size_bytes = Some(0x0040_0000);
        card.status.attribute_memory_size_bytes = Some(0x200);
        card.status.io_space_size_bytes = Some(0x10);
        g.sync_pcmcia_card(Some(&card));

        let snapshot = g.diagnostic_snapshot();
        assert_eq!(snapshot.registers.card_status, GAYLE_CS_CCDET);
        assert!(snapshot.card_status.card_detected);
        assert!(snapshot.pcmcia.backend_attached);
        assert!(snapshot.pcmcia.reported_card_detected);
        assert_eq!(snapshot.pcmcia.common_memory_size_bytes, Some(0x0040_0000));
        assert_eq!(snapshot.pcmcia.attribute_memory_size_bytes, Some(0x200));
        assert_eq!(snapshot.pcmcia.io_space_size_bytes, Some(0x10));
    }
}
