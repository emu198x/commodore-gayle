# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.7](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.6...emu198x-commodore-gayle-v0.1.7) - 2027-01-02

### Added

- *(gayle)* add a CompactFlash card for the PCMCIA slot

## [0.1.6](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.5...emu198x-commodore-gayle-v0.1.6) - 2027-01-02

### Added

- identify Gayle to Kickstart without a drive

## [0.1.5](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.4...emu198x-commodore-gayle-v0.1.5) - 2026-12-22

### Added

- support writable in-memory ATA images

## [0.1.4](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.3...emu198x-commodore-gayle-v0.1.4) - 2026-12-22

### Fixed

- preserve register-only Gayle snapshots

## [0.1.3](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.2...emu198x-commodore-gayle-v0.1.3) - 2026-12-22

### Added

- Serve read-only ATA images through Gayle

### Fixed

- Present ATA words on the Amiga data lanes
- Answer the A1200 Kickstart Gayle ID probe

## [0.1.2](https://github.com/emu198x/commodore-gayle/compare/emu198x-commodore-gayle-v0.1.1...emu198x-commodore-gayle-v0.1.2) - 2026-12-22

### Added

- let a PCMCIA card be attached to Gayle's slot

## [0.1.1] - 2026-12-01

### Changed

- Released from its own repository, [emu198x/commodore-gayle](https://github.com/emu198x/commodore-gayle), with its history. No change to the code.

## 0.1.0

### Added

- First release under the `emu198x-commodore-gayle` name. Until now the crate was
  `commodore-gayle`, versioned with the Emu198x suite and unpublished; the entries below are from that name.

### Added

- Add a complete, side-effect-free Gayle diagnostic snapshot covering all
  retained control registers, decoded card and interrupt signals, configuration
  bits, address decoding, and the current absent IDE/PCMCIA backend behavior.

## [0.2.0](https://github.com/emu198x/emu198x/releases/tag/commodore-gayle-v0.2.0) - 2026-06-04

### Other

- *(release)* independent per-machine versioning, baseline 0.2.0
- Open Emu198x for public release
- A1200 Stage A: AGA chipset + Gayle + machine scaffold
