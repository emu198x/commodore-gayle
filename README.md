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
part of it that lets Kickstart 3.x probe the chip without crashing. I call
that "Stage A".

- **IDE task-file registers** at `$DA0000-$DA3FFF`, as a bus with no drive
  attached: STATUS reads `$7F`, the other registers read `$FF`, word reads of
  the data register return `$FFFF`, and writes are dropped.
- **Four control registers** at `$DA8000-$DABFFF`: Card Status, Interrupt
  Request, Interrupt Enable and Configuration. They store what is written to
  them. In the Interrupt Request register, bits 2 to 7 clear when written as
  zero and bits 0 and 1 (RESET and BERR) are written directly. Only the low
  nibble of Configuration is kept.
- **The A1200 address filter:** an address answers only when bits 17 and 19
  are both set. Anything else reads as `0` and ignores writes.
- **A diagnostic snapshot** of all of the above, which reads state without
  changing it.

The crate knows nothing about the rest of the machine. The caller supplies
the clock and routes addresses to it.

It models a single Gayle and makes no distinction between the A600 and the
A1200 beyond the A1200 address filter above. I have not checked whether any
revision behaves differently.

## Using it

```rust
use emu198x_commodore_gayle::Gayle;

let gayle = Gayle::new();

// With no drive attached, the IDE STATUS register reads $7F.
assert_eq!(gayle.read(0x00DA_001C), 0x7F);
```

The [API documentation](https://docs.rs/emu198x-commodore-gayle) is on
docs.rs.

## How it is checked

The crate has no `tests/` directory. Its tests are unit tests in
[`src/lib.rs`](https://github.com/emu198x/commodore-gayle/blob/main/crates/emu198x-commodore-gayle/src/lib.rs).
None of them says what it is compared with.

| Area | Checked against |
|---|---|
| Control-register reset values and write behaviour, no-drive IDE reads and writes, the address filter, and the diagnostic snapshot | The tests' own expectations. No outside source is named. |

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
- **What an empty PCMCIA slot reads.** The module documentation says `$FF`;
  a test pins reads outside Gayle's address filter to 0. I don't know which
  a real machine returns, or whether the two describe the same addresses.
  ([emu198x#2664](https://github.com/emu198x/emu198x/issues/2664))

## Not modelled

- **IDE drives.** There is no drive behind the task-file registers.
  ([emu198x#102](https://github.com/emu198x/emu198x/issues/102))
- **The PCMCIA slot.** There is no card backend, and the Card Status
  register is plain read/write storage.
  ([emu198x#43](https://github.com/emu198x/emu198x/issues/43))
- **Configuration register bits.** They are stored, but none has any
  behaviour.
- **Interrupt-enable bits 0 and 1.** They are stored, but assigned no
  interrupt-source behaviour.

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
