# Changelog

## [0.5.0](https://github.com/NoxHarmonium/sirc/compare/sirc-vm-v0.4.0...sirc-vm-v0.5.0) (2027-01-02)


### Features

* **sirculate:** convert PNG backgrounds to SIRCADA tiles, palettes and maps ([1f812d6](https://github.com/NoxHarmonium/sirc/commit/1f812d6844f6df1614ab98e5330d390f2f361039)), refs [#903](https://github.com/NoxHarmonium/sirc/issues/903)
* **sirculate:** convert PNG sprite sheets to SIRCADA tiles and palettes ([21469ae](https://github.com/NoxHarmonium/sirc/commit/21469ae4269ad79f776c75588dd28ce84c7154fb)), refs [#903](https://github.com/NoxHarmonium/sirc/issues/903)
* **sirculate:** PNG backgrounds to SIRCADA tiles, palettes and maps ([ebbcafd](https://github.com/NoxHarmonium/sirc/commit/ebbcafd0c18c9dea59bc90c60fd1144a06f53d7b))
* **sirculate:** PNG sprite sheets to SIRCADA sprite data ([464a2b6](https://github.com/NoxHarmonium/sirc/commit/464a2b6687810ff2943dff1e1a53447738ff3c0a))
* **toolchain:** add sirclet to send a program, or what changed, to the monitor ([ebb890d](https://github.com/NoxHarmonium/sirc/commit/ebb890db1b3535fc2a3ba043d615aef5fbdaff01))
* **toolchain:** keep modules in place between links with a layout file ([b1787aa](https://github.com/NoxHarmonium/sirc/commit/b1787aa61e1fccc05255f7a83c2f0302cab7e3dc))
* **toolchain:** module layouts and sirclet, for sending only what changed ([d48566c](https://github.com/NoxHarmonium/sirc/commit/d48566c750ddf2db2e1931b62de28a6c1c22b01e))
* **toolchain:** sirclet --verify, and a hint for '#$NAME' ([d66ea33](https://github.com/NoxHarmonium/sirc/commit/d66ea33bba9f06c4c888070adfbb7e94c664eff0))
* **toolchain:** sirclet --verify, and a hint for '#$NAME' ([b0b8fc0](https://github.com/NoxHarmonium/sirc/commit/b0b8fc0ed481dd6f6d9e1e370f6b06fbfcaf3ee3))


### Bug Fixes

* **deps:** update rust crate toml to v1 ([a116780](https://github.com/NoxHarmonium/sirc/commit/a1167803f16a347cf2f06e7f9749f6f6a85730c5))
* **sirculate:** fall back to tight palettes when spreading costs tiles ([1987c38](https://github.com/NoxHarmonium/sirc/commit/1987c389a2abcc2a8de421abeea8bbe4c83deab4))
* **sirculate:** keep the palette search off a deep stack ([d865003](https://github.com/NoxHarmonium/sirc/commit/d865003a2112d0d9d520d43ea44f2dc15161dc34))
* **sirculate:** protect source files, search for palettes, report usage ([938ab0a](https://github.com/NoxHarmonium/sirc/commit/938ab0aaa0d10f99188c8ac30f3a23941441733c))
* **sirculate:** README sprite palette, private palette words, gave-up wording ([995d656](https://github.com/NoxHarmonium/sirc/commit/995d656ef43fbc30e143df8981b1a489cbd6fac6))
* **sirculate:** spread colours before searching for palettes ([6709de2](https://github.com/NoxHarmonium/sirc/commit/6709de2e383ecbdf36e9e4b2dd032a906a33b073))
* **sirculate:** sprite palette message, checked sprite size, trim report ([c57eff3](https://github.com/NoxHarmonium/sirc/commit/c57eff3c1246ca409a55c64e72d5677606153287))
* **sirculate:** try spreading colours before searching for palettes ([12651aa](https://github.com/NoxHarmonium/sirc/commit/12651aa2eaf9cb3326c427de34fb4707986de962))
* **toolchain:** refuse an odd slot size in a layout file ([b7ca1dd](https://github.com/NoxHarmonium/sirc/commit/b7ca1ddaa4e0f6118ae82a9ca9c736312a744cc1))
* **toolchain:** send only changed words, and keep unused layout slots ([c17a9c9](https://github.com/NoxHarmonium/sirc/commit/c17a9c975c0a061e0ba4f12e8f613be60778a3de))
* **toolchain:** sirclet -v keeps the monitor's number base ([6386590](https://github.com/NoxHarmonium/sirc/commit/6386590590f1db63c070d67b5b14fa69280be1c8))

## [0.4.0](https://github.com/NoxHarmonium/sirc/compare/sirc-vm-v0.3.0...sirc-vm-v0.4.0) (2026-12-31)


### Features

* **web:** give the empty slot its square opening ([7e2c1b3](https://github.com/NoxHarmonium/sirc/commit/7e2c1b34faf54034e1a6b75ddea931ba095cdabb))
* **web:** show an empty slot when there is no cartridge ([1abd453](https://github.com/NoxHarmonium/sirc/commit/1abd453dfb9f6cd8303565582ee29c73d5a5573f))

## [0.3.0](https://github.com/NoxHarmonium/sirc/compare/sirc-vm-v0.2.0...sirc-vm-v0.3.0) (2026-12-31)


### Features

* **web:** keep cartridge saves, and give the console its serial port ([dc310d0](https://github.com/NoxHarmonium/sirc/commit/dc310d08ab38705861665406253fab49fce45847))
* **web:** run SIRCNET in the page ([fda9271](https://github.com/NoxHarmonium/sirc/commit/fda9271679584a6130600e20479538bf59b1ad8e))


### Bug Fixes

* **web:** keep each cartridge's save apart, and say when it is not kept ([d67333b](https://github.com/NoxHarmonium/sirc/commit/d67333b8bb8f25bd66bd8a2c117d2f3c1eb69feb))
* **web:** let one tab at a time keep what SIRCNET holds ([eac2377](https://github.com/NoxHarmonium/sirc/commit/eac2377592b1ec446defb94188e457c470189a44))
* **web:** run without sound where there is no audio worklet, and open audio at the click ([251fbc9](https://github.com/NoxHarmonium/sirc/commit/251fbc980574cad538b9036928a7ed81ece44716))
* **web:** sound on phones, and no failure without it ([2855c0d](https://github.com/NoxHarmonium/sirc/commit/2855c0d07a695d0f1a700b0b3ad2c798eedf21ee))


### Performance Improvements

* merge only interrupt lines for devices the bus skips ([eebbbc8](https://github.com/NoxHarmonium/sirc/commit/eebbbc862ecda1a5cfa159dd26edb1ffa775e899))

## [0.2.0](https://github.com/NoxHarmonium/sirc/compare/sirc-vm-v0.1.0...sirc-vm-v0.2.0) (2026-12-30)


### Features

* **web:** a television to play on, and the demo scene to play ([68bb90f](https://github.com/NoxHarmonium/sirc/commit/68bb90f5df94131e28610842113c0b82f5a22bc1))


### Bug Fixes

* **web:** fit the DMA and maths units to the CPU ([52f0083](https://github.com/NoxHarmonium/sirc/commit/52f00830f716eb38ec134eb7338ab1ebdc614784))
* **web:** keep the page's keys and full screen out of the console's way ([87ca74b](https://github.com/NoxHarmonium/sirc/commit/87ca74b97a1847b6975a6642ebc1eed97c9d5e9d))
