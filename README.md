# commodore-gayle

Commodore's Gayle: the gate array of the Amiga 600 and 1200, as a Rust crate
you can use on its own.

| Crate | Registry |
|---|---|
| [`emu198x-commodore-gayle`](https://github.com/emu198x/commodore-gayle/tree/main/crates/emu198x-commodore-gayle) | [crates.io](https://crates.io/crates/emu198x-commodore-gayle) |

Part of [Emu198x](https://emu198x.github.io/), a family of cycle-accurate
retro-computing emulators. The Amiga machines use it.

## What it models

Gayle sits on the `$D80000-$DFFFFF` address range. This crate covers the
IDE, interrupt and PCMCIA interfaces.

- **IDE task-file registers** at `$DA0000-$DA3FFF`. The optional ATA device reads
  a raw image using CHS or LBA28 and aborts write commands. The attached
  A1200 interface answers Kickstart’s Gayle ID probe at `$DE1000`. With the bus empty, STATUS reads `$7F`, the other registers read `$FF`, word reads of
  the data register return `$FFFF`, and writes are dropped.
- **Four control registers** at `$DA8000-$DABFFF`: Card Status, Interrupt
  Request, Interrupt Enable and Configuration. They store what is written to
  them. In the Interrupt Request register, bits 2 to 7 clear when written as
  zero and bits 0 and 1 (RESET and BERR) are written directly. Only the low
  nibble of Configuration is kept.
- **The A1200 address filter:** an address answers only when bits 17 and 19
  are both set. Anything else reads as `0` and ignores writes.
- **The identification port** at `$DE1000`, which Kickstart reads one bit at a
  time. It answers with or without a drive, as an A1200's Gayle, or as an
  A600's after `for_a600`. `id_register` and `restore_id_register` keep its
  place in a save.
- **The PCMCIA slot's side of a card.** Attach anything that implements
  `PcmciaCard` and Gayle decodes common memory (`$600000-$9FFFFF`), attribute
  memory (`$A00000-$A1FFFF`), I/O (`$A20000-$A3FFFF`) and card reset
  (`$A40000-$A5FFFF`). It shows the card's lines in Card Status, latches a
  change when one moves, and says whether INT2 or INT6 is due.
- **A CompactFlash storage card**, `CompactFlashCard`, for that slot. It holds a
  raw image of a whole card, up to 128 GiB. It describes itself in attribute
  memory, has the four standard configurations (in memory, in any 16 bytes of
  I/O, and at a PC's two disk addresses), and gives level or pulse interrupts.
  Unless it is made writable, it aborts every command that would change it.
- **A diagnostic snapshot** of all of the above, which reads state without
  changing it.

The crate knows nothing about the rest of the machine. The caller supplies
the clock and routes addresses to it.

It models a single Gayle and makes no distinction between the A600 and the
A1200 beyond the identification and the A1200 address filter above. I have not
checked whether any revision behaves differently.

## Using it

```rust
use emu198x_commodore_gayle::Gayle;

let gayle = Gayle::new();

// With no drive attached, the IDE STATUS register reads $7F.
assert_eq!(gayle.read(0x00DA_001C), 0x7F);
```

Call `attach_read_only_ide` or `attach_writable_ide` with the image bytes and
matching CHS geometry. Writable drives keep completed ATA writes in memory.
`export_writable_ide` returns the raw image once no write is in flight.

Route CPU reads through `read_bus` and `read_bus_word`, writes through `write`
and `write_word`, and call `service_ide` from the board clock. To persist a
mounted drive in a board save state, capture `ide_state` alongside
`register_state` and restore both. Gayle's existing serialized control state
has its original layout.

For a CompactFlash card, pass a `CompactFlashCard` to `read_pcmcia`,
`read_pcmcia_word`, `write_pcmcia` and `write_pcmcia_word`. On each board clock,
show its lines to Gayle with `sync_pcmcia_card`, then call its `service`. It
serializes whole, contents included.

The [API documentation](https://docs.rs/emu198x-commodore-gayle) is on
docs.rs.

## How it is checked

The crate has no `tests/` directory. Its tests are unit tests in
[`src/lib.rs`](https://github.com/emu198x/commodore-gayle/blob/main/crates/emu198x-commodore-gayle/src/lib.rs).

| Area | Checked against |
|---|---|
| Control-register reset values and write behaviour, no-drive IDE reads and writes, the address filter, and the diagnostic snapshot | The tests' own expectations. No outside source is named. |
| ATA task file, PIO reads and writes, reset and interrupt acknowledgement | T13/1153D, *ATA/ATAPI-4*, draft revision 18 (1998), §§7–9 and the A1200 register decode in WinUAE |
| Gayle ID shift and reset | The probes at `$DE1000` in the A600's Kickstart 2.05 and the A1200's 3.0 and 3.1, and WinUAE’s `gayle2_read` |
| PCMCIA status lines, change bits, slot disable, digital audio and interrupt levels, using a scripted card | Section 19 of Commodore's *GAYLE Specification, Gate array for A300/A500+* (10 July 1991) |
| CompactFlash configurations, configuration registers, interrupt modes, resets, task file, commands and error codes | CompactFlash Association, *CF+ and CompactFlash Specification*, revision 2.0 (2003), sections 4 and 6 |
| The card's description of itself | SanDisk, *CompactFlash Memory Card Product Manual* (1998), section 7. The maker's own tuples and the 3.3 V entries are left out |
| PCMCIA window addresses, and card reset set by a write and cleared by a read | The A1200's memory map and WinUAE's `gayle.cpp`. The 1991 specification has an earlier map. |

No test here compares the crate with a reference emulator or with a
recording from a real Amiga.

## Known accuracy bugs

Every Emu198x chip shares one issue tracker, in the
[emulator's repository](https://github.com/emu198x/emu198x/issues?q=is%3Aissue%20is%3Aopen%20label%3Achip%3Acommodore-gayle),
where Gayle's issues carry the `chip:commodore-gayle` label. This list was
last checked against it on 10 December 2026.

No accuracy bugs are open against this chip.

## Uncertainties

These are places where I don't know that the crate is right.

- **The no-drive STATUS value.** The source takes `$7F` from WinUAE's and
  FS-UAE's IDE controllers, which are implementations, not measurements of
  hardware. I have not checked it against a real A600 or A1200.
- **What an empty PCMCIA slot reads.** The crate returns `$FF`, as a
  placeholder. The 1991 specification gives those addresses to Zorro II when
  no card is present, and WinUAE returns `0`. I have no measurement from a
  real machine.
  ([emu198x#2719](https://github.com/emu198x/emu198x/issues/2719))
- **Whether the finished chip matches the 1991 specification.** It was written
  before the A600 and A1200 shipped, and their memory map differs from the one
  it gives.
- **How long a CompactFlash card takes.** Each command finishes at the next
  `service`, which no real card does.
- **What a CompactFlash card leaves open.** An erased sector reads `$FF`, and
  attribute memory past the description reads `$FF`. The specification gives no
  value for either. The card answers nowhere in a reserved configuration.
- **Which bit is BVD1 and which is BVD2.** The crate uses bit 5 for BVD1 and
  bit 4 for BVD2, as WinUAE does. The 1991 specification has them the other
  way round. I haven't checked a real machine.

## Not modelled

- **IDE drive features.** Writable media, a second device, ATAPI, DMA, and
  physical disk latency.
  ([emu198x#102](https://github.com/emu198x/emu198x/issues/102))
- **Other PCMCIA cards, and the machine's side of the slot.** Emu198x has the
  A600 and A1200 boards, and a RAM card, in its own repository.
- **Some CompactFlash features.** DMA, CF+ I/O cards, a second card as drive 1,
  and six commands that the card aborts: Format Track (`$50`), Translate Sector
  (`$87`), Read Buffer (`$E4`), Write Buffer (`$E8`), Set Features (`$EF`) and
  Wear Level (`$F5`).
- **Reset or bus error when a card is inserted or removed.** Interrupt Request
  bits 0 and 1 are stored but do nothing.
- **Forced lines raising a change.** Writing `1` to a Card Status line makes it
  read as asserted, but latches no change and raises no interrupt.
- **Configuration register bits.** They are stored, but none has any
  behaviour, including card reset when bits 0 and 1 are both set.

## Reporting a difference from real hardware

Open an issue on
[emu198x/emu198x](https://github.com/emu198x/emu198x/issues/new/choose),
whether you use this crate on its own or inside the emulator. This
repository takes pull requests but not issues, so that every report is in
one place and nobody has to know which chip is at fault before filing.

The most useful reports name the Amiga model and revision, include the
program or register sequence, and say what real hardware does and how you
know: a manual page, a recording, or a test from a suite such as vAmigaTS.

## Contributing

See the [contributing guide](https://github.com/emu198x/.github/blob/main/CONTRIBUTING.md).
A fix should cite the hardware source it follows and come with a test that
fails without it.

## Releases and licence

The crate is versioned on its own and bumps only when it changes; see the
[changelog](https://github.com/emu198x/commodore-gayle/blob/main/crates/emu198x-commodore-gayle/CHANGELOG.md).
Releases go through release-plz: merging its release pull request tags the
crate and publishes it.

Licensed GPL-2.0-or-later.
