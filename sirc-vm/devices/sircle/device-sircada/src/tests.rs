use crate::colour::{ppu_colour_to_rgb, shade_colour};
use crate::new_headless_video_device;
use crate::sprite::{SpriteFirstWord, SpriteSecondWord};
use crate::tile_data::{
    pack_tiles, DIGIT_TILES, PALETTE_1, PALETTE_2, TEST_PATTERNS, TEST_TILEMAP,
};
use crate::types::PpuPixel;
use crate::types::{Backgrounds, PaletteRegister, PaletteSize, TileLine, TilemapEntry};
use crate::{
    new_video_device, unpack_rgb, RenderStateMachine, VideoDevice, HEIGHT_PIXELS, PALETTE_SIZE,
    WIDTH_PIXELS,
};
use frontend_base::{Frame, Frontend};
use image::ImageFormat;
use oxipng::{optimize_from_memory, Options, StripChunks};
use peripheral_bus::clock::{Region, CYCLES_PER_LINE};
use peripheral_bus::device::{BusAssertions, Device};
use peripheral_bus::memory_mapped_device::MemoryMapped;
use std::io::Cursor;

// Assume orig_digit_tiles: [[u16; 64]; 10] where each u16 is a palette index (0..15)
fn copy_palettes_to_vram(video_device: &mut VideoDevice) {
    video_device.palette[0x0..0x10].copy_from_slice(PALETTE_1.as_slice());
    video_device.palette[0x10..0x20].copy_from_slice(PALETTE_2.as_slice());
}

fn copy_tiles_to_vram(video_device: &mut VideoDevice) {
    let all_tiles = [pack_tiles(&DIGIT_TILES), pack_tiles(&TEST_PATTERNS)];
    for (tile_set_idx, tile_set) in all_tiles.iter().enumerate() {
        for (digit_idx, tile) in tile_set.iter().enumerate() {
            let tile_offset = (tile_set_idx * 10) + digit_idx;
            // vram is mapped to 0x8000, so 0x1000 will actually be 0x9000 when read by CPU
            for base in [0x1000, 0x2000, 0x3000] {
                video_device.vram[base + tile_offset * 16..base + (tile_offset + 1) * 16]
                    .copy_from_slice(tile.as_slice());
            }
        }
    }
}

fn copy_tilemaps_to_vram(video_device: &mut VideoDevice) {
    // vram is mapped to 0x8000, so 0x0100 will actually be 0x8100 when read by CPU
    video_device.vram[0x0100..0x0500].copy_from_slice(TEST_TILEMAP.as_slice());
    video_device.vram[0x0500..0x0900].copy_from_slice(TEST_TILEMAP.as_slice());
    video_device.vram[0x0900..0x0D00].copy_from_slice(TEST_TILEMAP.as_slice());
}

#[test]
fn test_parsing_tilemap() {
    let tilemap_bytes = [0x87, 0xFF];
    let tilemap_from_hex: u16 = u16::from_be_bytes([0x87, 0xFF]);
    let tilemap_from_constructor = TilemapEntry::new()
        .with_flip_vertical(1)
        .with_flip_horizontal(0)
        .with_priority(0)
        .with_palette_select(1)
        .with_tile_index(0x3FF);

    let x: u16 = tilemap_from_constructor.into();
    assert_eq!(tilemap_from_hex, x);
    assert_eq!(tilemap_bytes, x.to_be_bytes());
}

#[test]
fn test_parsing_tile() {
    let tile_hex = [0x12, 0x34];
    let tile: TileLine = u16::from_be_bytes(tile_hex).into();
    assert_eq!(tile.pixel_1(), 1);
    assert_eq!(tile.pixel_2(), 2);
    assert_eq!(tile.pixel_3(), 3);
    assert_eq!(tile.pixel_4(), 4);
}

#[test]
fn the_frame_follows_the_region() {
    let ntsc = new_headless_video_device(Region::Ntsc);
    let pal = new_headless_video_device(Region::Pal);
    assert_eq!((ntsc.total_lines, pal.total_lines), (262, 312));
    assert!((ntsc.vsync_frequency - 60.10).abs() < 0.005);
    assert!((pal.vsync_frequency - 50.01).abs() < 0.005);
}

#[test]
fn a_line_is_682_polls_and_a_frame_is_the_regions_cycles_per_frame() {
    // One poll is one CLKI cycle (system manual, Clocks and Timing Between the Chips).
    for region in [Region::Ntsc, Region::Pal] {
        let frame = region.cycles_per_frame();
        let mut video_device = new_headless_video_device(region);
        let mut line = video_device.line;
        let mut line_changes = vec![];
        let mut frame_starts = vec![];
        // Two frames and a bit. The device says it has a frame when the beam is back at the top.
        for poll in 0..frame * 2 + 10 {
            let assertions = video_device.poll(BusAssertions::default(), false);
            if assertions.frame_complete {
                frame_starts.push(poll);
            }
            if video_device.line != line {
                line = video_device.line;
                line_changes.push(poll);
            }
        }
        assert_eq!(frame_starts, vec![0, frame, frame * 2], "{region}: frame");
        // Every line, the wrap to the next frame included, is the same length.
        for pair in line_changes.windows(2) {
            assert_eq!(pair[1] - pair[0], CYCLES_PER_LINE, "{region}: line");
        }
        assert_eq!(
            line_changes.len(),
            usize::from(region.lines_per_frame()) * 2,
            "{region}: lines in two frames"
        );
    }
}

const NMI: u8 = peripheral_bus::device::LEVEL_FIVE_INTERRUPT;
const IRQ4: u8 = peripheral_bus::device::LEVEL_FOUR_INTERRUPT;
const INTCTL_VIE: u16 = 0b01;
const INTCTL_LIE: u16 = 0b10;
const VBL: u16 = 0x80;
const LIP: u16 = 0x40;

/// Polls the device once and gives back the interrupt lines it holds that cycle.
fn step(device: &mut VideoDevice) -> u8 {
    device
        .poll(BusAssertions::default(), false)
        .interrupt_assertion
}

fn step_n(device: &mut VideoDevice, polls: u32) {
    for _ in 0..polls {
        let _ = step(device);
    }
}

#[test]
fn vline_and_vbl_change_at_the_first_cycle_of_each_line() {
    for region in [Region::Ntsc, Region::Pal] {
        let mut device = new_headless_video_device(region);
        for poll in 0..region.cycles_per_frame() * 2 {
            let _ = step(&mut device);
            // The poll that began a line has already published it
            let line = (poll / CYCLES_PER_LINE) % u32::from(region.lines_per_frame());
            let status = read(&device, 0x0019);
            assert_eq!(
                u32::from(read(&device, 0x001A)),
                line,
                "{region}: VLINE after poll {poll}"
            );
            let blanking = line >= u32::from(HEIGHT_PIXELS);
            assert_eq!(status & VBL != 0, blanking, "{region}: VBL on line {line}");
            // The other bits of STATUS keep their reset values
            assert_eq!(
                status & !VBL,
                if region == Region::Pal { 0x11 } else { 0x01 }
            );
        }
    }
}

#[test]
fn the_vertical_sync_is_one_nmi_pulse_at_the_first_cycle_of_line_224_when_vie_is_set() {
    for region in [Region::Ntsc, Region::Pal] {
        let mut device = new_headless_video_device(region);
        device.write_address(0x0016, INTCTL_VIE);
        let mut pulses = vec![];
        for poll in 0..region.cycles_per_frame() * 2 {
            let lines = step(&mut device);
            assert_eq!(lines & IRQ4, 0, "{region}: no line compare asked for");
            if lines & NMI != 0 {
                pulses.push(poll);
            }
        }
        let first = 224 * CYCLES_PER_LINE;
        assert_eq!(
            pulses,
            vec![first, first + region.cycles_per_frame()],
            "{region}"
        );
    }
}

#[test]
fn with_vie_clear_there_is_no_vertical_sync() {
    let mut device = new_headless_video_device(Region::Ntsc);
    for _ in 0..Region::Ntsc.cycles_per_frame() * 2 {
        assert_eq!(step(&mut device), 0);
    }
}

#[test]
fn the_line_compare_holds_irq4_from_the_first_cycle_of_its_line_until_a_write_to_line() {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x0017, 100);
    device.write_address(0x0016, INTCTL_LIE);
    // Up to the last cycle of line 99
    step_n(&mut device, 100 * CYCLES_PER_LINE);
    assert_eq!(read(&device, 0x0019) & LIP, 0, "not yet");
    // The next poll is the first cycle of line 100
    assert_eq!(step(&mut device), IRQ4);
    assert_ne!(
        read(&device, 0x0019) & LIP,
        0,
        "LIP is set while it is pending"
    );
    // Level-sensitive: it stays asserted through the rest of the frame
    for _ in 0..Region::Ntsc.cycles_per_frame() / 2 {
        assert_eq!(step(&mut device), IRQ4);
    }
    // Any value acknowledges it, and it lets go at once
    device.write_address(0x0017, 100);
    assert_eq!(read(&device, 0x0019) & LIP, 0);
    assert_eq!(step(&mut device), 0);
    // The line is reached again in the next frame
    step_n(&mut device, Region::Ntsc.cycles_per_frame() - 2);
    let mut asserted_at = None;
    for poll in 0..Region::Ntsc.cycles_per_frame() {
        if step(&mut device) == IRQ4 {
            asserted_at = Some(poll);
            break;
        }
    }
    assert!(asserted_at.is_some(), "the next frame's line 100");
}

#[test]
fn only_the_line_field_of_line_is_compared_and_the_reserved_bits_read_back() {
    let mut device = new_headless_video_device(Region::Ntsc);
    // Bit 9 is reserved: the line is 0x064 = 100
    device.write_address(0x0017, 0x0264);
    device.write_address(0x0016, INTCTL_LIE);
    assert_eq!(read(&device, 0x0017), 0x0264);
    step_n(&mut device, 100 * CYCLES_PER_LINE);
    assert_eq!(step(&mut device), IRQ4);
}

#[test]
fn clearing_lie_lets_go_of_a_pending_line_compare() {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x0017, 3);
    device.write_address(0x0016, INTCTL_LIE | INTCTL_VIE);
    step_n(&mut device, 3 * CYCLES_PER_LINE + 1);
    assert_eq!(step(&mut device), IRQ4);
    device.write_address(0x0016, INTCTL_VIE);
    assert_eq!(read(&device, 0x0019) & LIP, 0);
    assert_eq!(step(&mut device), 0);
}

#[test]
fn a_line_at_or_beyond_the_frame_never_matches_and_line_compare_needs_lie() {
    for compare in [262, 311, 0x1FF] {
        let mut device = new_headless_video_device(Region::Ntsc);
        device.write_address(0x0017, compare);
        device.write_address(0x0016, INTCTL_LIE);
        for _ in 0..Region::Ntsc.cycles_per_frame() * 2 {
            assert_eq!(step(&mut device), 0, "LINE {compare}");
        }
    }
    // Without LIE a matching line does nothing
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x0017, 5);
    for _ in 0..Region::Ntsc.cycles_per_frame() {
        assert_eq!(step(&mut device), 0);
    }
    // A line of a PAL frame that an NTSC frame does not have
    let mut device = new_headless_video_device(Region::Pal);
    device.write_address(0x0017, 300);
    device.write_address(0x0016, INTCTL_LIE);
    step_n(&mut device, 300 * CYCLES_PER_LINE);
    assert_eq!(step(&mut device), IRQ4);
}

#[test]
fn a_reset_drops_the_interrupts_and_the_beam_starts_again() {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x0017, 2);
    device.write_address(0x0016, INTCTL_LIE | INTCTL_VIE);
    step_n(&mut device, 2 * CYCLES_PER_LINE + 1);
    assert_eq!(read(&device, 0x0019) & LIP, LIP);
    let _ = device.poll(reset_signal(), false);
    assert_eq!(read(&device, 0x0019), 0x0001);
    assert_eq!(read(&device, 0x001A), 0);
    assert_eq!(step(&mut device), 0, "INTCTL is zero again");
}

/// A frontend that writes down what it is asked, where the test can see it.
#[derive(Debug, Default)]
struct Seen {
    frames: Vec<(usize, usize, usize)>,
    frame_rate_hz: Option<f64>,
}

#[derive(Debug)]
struct Recorder {
    seen: std::rc::Rc<std::cell::RefCell<Seen>>,
    open: bool,
    quit: bool,
}

impl Frontend for Recorder {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), frontend_base::FrontendError> {
        self.seen
            .borrow_mut()
            .frames
            .push((frame.width(), frame.height(), frame.pixels().len()));
        Ok(())
    }
    fn push_audio(&mut self, _: &[frontend_base::StereoSample]) {}
    fn poll_input(&mut self) -> frontend_base::InputState {
        frontend_base::InputState {
            quit_requested: self.quit,
            ..frontend_base::InputState::default()
        }
    }
    fn service(&mut self) -> bool {
        self.quit
    }
    fn is_open(&self) -> bool {
        self.open
    }
    fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        self.seen.borrow_mut().frame_rate_hz = Some(frame_rate_hz);
    }
}

fn polls_with_a_frontend(open: bool, frames: u32) -> Seen {
    polls_with_a_frontend_for(Region::Ntsc, open, frames)
}

fn polls_with_a_frontend_for(region: Region, open: bool, frames: u32) -> Seen {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
    let mut video_device = new_video_device(
        region,
        Box::new(Recorder {
            seen: seen.clone(),
            open,
            quit: false,
        }),
    );
    for _ in 0..region.cycles_per_frame() * frames + 10 {
        video_device.poll(BusAssertions::default(), false);
    }
    drop(video_device);
    std::rc::Rc::try_unwrap(seen).unwrap().into_inner()
}

#[test]
fn a_pal_device_hands_the_frontend_the_same_size_of_picture_at_its_own_rate() {
    let seen = polls_with_a_frontend_for(Region::Pal, true, 2);
    let size = usize::from(WIDTH_PIXELS) * usize::from(HEIGHT_PIXELS);
    assert_eq!(
        seen.frames,
        vec![(usize::from(WIDTH_PIXELS), usize::from(HEIGHT_PIXELS), size); 2]
    );
    assert_eq!(seen.frame_rate_hz, Some(Region::Pal.frame_rate_hz()));
    assert_ne!(Region::Pal.frame_rate_hz(), Region::Ntsc.frame_rate_hz());
}

#[test]
fn each_frame_is_handed_to_the_frontend_once_at_the_screen_size() {
    let seen = polls_with_a_frontend(true, 3);
    let size = usize::from(WIDTH_PIXELS) * usize::from(HEIGHT_PIXELS);
    assert_eq!(
        seen.frames,
        vec![(usize::from(WIDTH_PIXELS), usize::from(HEIGHT_PIXELS), size); 3]
    );
    // The frontend is told the rate the chip runs at (the NTSC field rate, 60 a second).
    assert_eq!(seen.frame_rate_hz, Some(Region::Ntsc.frame_rate_hz()));
}

/// The clock, counted from 1, at which the device first asks for the simulation to end, if ever.
fn first_exit_clock(quit: bool, frames: u32) -> Option<u32> {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
    let mut video_device = new_video_device(
        Region::Ntsc,
        Box::new(Recorder {
            seen,
            open: !quit,
            quit,
        }),
    );
    (1..=Region::Ntsc.cycles_per_frame() * frames + 10).find(|_| {
        video_device
            .poll(BusAssertions::default(), false)
            .exit_simulation
    })
}

#[test]
fn a_frontend_that_asks_to_quit_ends_the_simulation_when_the_frame_ends() {
    // Not before the end of the first frame, and then at the very next clock.
    let clock = first_exit_clock(true, 3).expect("the quit was never passed on");
    assert!(
        clock > Region::Ntsc.cycles_per_frame() / 2,
        "ended at clock {clock}, before the frame was over"
    );
    assert!(
        clock <= Region::Ntsc.cycles_per_frame() + 2,
        "ended at clock {clock}, later than the first frame"
    );
}

#[test]
fn the_window_is_looked_after_by_the_host_servicing_call_and_a_quit_is_reported() {
    for quit in [false, true] {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
        let mut video_device = new_video_device(
            Region::Ntsc,
            Box::new(Recorder {
                seen,
                open: true,
                quit,
            }),
        );
        assert_eq!(video_device.service_host(), quit);
    }
}

// Looking after the window at a breakpoint is not a frame, so the controllers must not change.
#[test]
fn servicing_the_host_leaves_the_controllers_as_the_last_frame_had_them() {
    use frontend_base::pad::{PadBridge, PadButtons, SharedPad};

    let pads: [SharedPad; 2] = Default::default();
    pads[0].set(Some(PadButtons::A));
    let mut host = frontend_base::HeadlessFrontend::new();
    host.set_input(frontend_base::InputState {
        pads: [Some(PadButtons::B), None],
        ..frontend_base::InputState::default()
    });
    let mut video_device = new_video_device(
        Region::Ntsc,
        Box::new(PadBridge::new(Box::new(host), pads.clone())),
    );

    assert!(!video_device.service_host());
    assert_eq!(pads[0].get(), Some(PadButtons::A));
}

#[test]
fn a_frontend_that_does_not_ask_to_quit_leaves_the_simulation_running() {
    assert_eq!(first_exit_clock(false, 3), None);
}

/// A word of the segment as the CPU would see it, with no wait states: a read and then a write.
fn read(device: &VideoDevice, address: u32) -> u16 {
    device.read_address(address)
}

#[test]
fn the_palette_is_256_words_and_what_follows_it_is_open_bus() {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x6000, 0x1234);
    device.write_address(0x60FF, 0x4321);
    assert_eq!(read(&device, 0x6000), 0x1234);
    assert_eq!(read(&device, 0x60FF), 0x4321);
    // One past the end, and the rest of the range up to the sprite table
    for address in [0x6100, 0x6101, 0x6FFF] {
        device.write_address(address, 0xFFFF);
        assert_eq!(read(&device, address), 0, "{address:#06X}");
    }
    // The write past the end did not land on the last entry or the first
    assert_eq!(read(&device, 0x60FF), 0x4321);
    assert_eq!(read(&device, 0x6000), 0x1234);
}

#[test]
fn the_sprite_table_is_256_words_and_what_follows_it_is_open_bus() {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x7000, 0x1111);
    device.write_address(0x70FF, 0x2222);
    assert_eq!(read(&device, 0x7000), 0x1111);
    assert_eq!(read(&device, 0x70FF), 0x2222);
    for address in [0x7100, 0x7FFF] {
        device.write_address(address, 0xFFFF);
        assert_eq!(read(&device, address), 0, "{address:#06X}");
    }
    assert_eq!(read(&device, 0x70FF), 0x2222);
}

#[test]
fn the_gaps_between_the_regions_are_open_bus_and_video_memory_fills_the_top_half() {
    let mut device = new_headless_video_device(Region::Ntsc);
    // Between the registers and the palette: writes are ignored, reads are zero
    for address in [0x0100, 0x0101, 0x5FFF] {
        device.write_address(address, 0xFFFF);
        assert_eq!(read(&device, address), 0, "{address:#06X}");
    }
    device.write_address(0x8000, 0xAAAA);
    device.write_address(0xFFFF, 0x5555);
    assert_eq!(read(&device, 0x8000), 0xAAAA);
    assert_eq!(read(&device, 0xFFFF), 0x5555);
}

#[test]
fn a_device_made_for_a_region_says_so_in_status() {
    assert_eq!(
        read(&new_headless_video_device(Region::Ntsc), 0x0019),
        0x0001
    );
    assert_eq!(
        read(&new_headless_video_device(Region::Pal), 0x0019),
        0x0011
    );
    assert_eq!(
        read(&new_headless_video_device(Region::Ntsc), 0x0000),
        0x8078
    );
}

/// What the bus does to every device when the machine is reset (RSTO).
fn reset_signal() -> BusAssertions {
    BusAssertions {
        reset_devices_on_bus: true,
        ..BusAssertions::default()
    }
}

#[test]
fn a_reset_on_the_bus_puts_the_registers_back_and_leaves_the_memories_alone() {
    let mut device = new_headless_video_device(Region::Pal);
    for address in 0..=0x18 {
        device.write_address(address, 0xFFFF);
    }
    device.write_address(0x6000, 0x1234);
    device.write_address(0x7000, 0x5678);
    device.write_address(0x8000, 0x9ABC);
    for _ in 0..1000 {
        let _ = device.poll(BusAssertions::default(), false);
    }
    assert_ne!(
        device.line_clock, 0,
        "the beam should be part way along a line"
    );

    // The bus reaches the device through poll. The device answers nothing that cycle.
    let answer = device.poll(reset_signal(), false);
    assert_eq!(
        format!("{answer:?}"),
        format!("{:?}", BusAssertions::default())
    );

    assert_eq!(read(&device, 0x0000), 0x8078, "blank again");
    assert_eq!(read(&device, 0x0019), 0x0011, "still a PAL device");
    for address in 0x0001..=0x0018 {
        assert_eq!(read(&device, address), 0, "{address:#06X}");
    }
    assert_eq!((device.line, device.line_clock), (0, 0));
    // The memories are undefined at reset, so a reset has no reason to clear them
    assert_eq!(read(&device, 0x6000), 0x1234);
    assert_eq!(read(&device, 0x7000), 0x5678);
    assert_eq!(read(&device, 0x8000), 0x9ABC);
}

#[test]
fn a_device_held_in_reset_does_not_advance_its_beam() {
    let mut device = new_headless_video_device(Region::Ntsc);
    for _ in 0..50 {
        let _ = device.poll(reset_signal(), false);
    }
    assert_eq!((device.line, device.line_clock), (0, 0));
}

#[test]
fn the_renderer_reads_nothing_below_video_memory_and_wraps_at_sixteen_bits() {
    let mut device = new_headless_video_device(Region::Ntsc);
    // A word at the bottom of the palette and in the registers that is not zero
    device.write_address(0x6000, 0xFFFF);
    device.write_address(0x0000, 0xFFFF);
    device.write_address(0x8000, 0x1234);
    assert_eq!(device.fetch_vram(0x0000), 0, "registers");
    assert_eq!(device.fetch_vram(0x6000), 0, "palette");
    assert_eq!(device.fetch_vram(0x7FFF), 0, "just below video memory");
    assert_eq!(device.fetch_vram(0x8000), 0x1234);
    // Base registers at the top of the address range wrap, instead of stopping a debug build,
    // and the picture is still drawn
    for address in [0x0002, 0x0003, 0x0004, 0x0006, 0x0007, 0x0008] {
        device.write_address(address, 0xFFFF);
    }
    for _ in 0..Region::Ntsc.cycles_per_frame() * 2 {
        let _ = device.poll(BusAssertions::default(), false);
    }
}

#[test]
fn a_frontend_that_has_closed_is_shown_nothing() {
    assert_eq!(polls_with_a_frontend(false, 2).frames, vec![]);
}

/// A small picture to check the geometry with. Background 1 has tilemap at 0x9000 and tile data at
/// 0xA000; backgrounds 2 and 3 are all transparent. Tile 1 is solid (every pixel 15), and tile 0 is
/// transparent.
struct Scene {
    device: VideoDevice,
}

impl Scene {
    const MAP: u32 = 0x9000;
    const TILES: u32 = 0xA000;

    fn new() -> Self {
        let mut device = new_headless_video_device(Region::Ntsc);
        device.write_address(0x6000 + 15, 0x7FFF); // the colour of pixel value 15
                                                   // Tile 1, 8 by 8: every word is solid
        for word in 0..16 {
            device.write_address(Self::TILES + 16 + word, 0xFFFF);
        }
        device.write_address(0x0002, u16::try_from(Self::MAP).unwrap());
        device.write_address(0x0006, u16::try_from(Self::TILES).unwrap());
        // Backgrounds 2 and 3 read zeros from the end of video memory
        for background in 1..3 {
            device.write_address(0x0002 + background, 0xE000);
            device.write_address(0x0006 + background, 0xE000);
        }
        for background in 0..3 {
            device.write_address(0x0012 + background, 0x0002); // 16 colours, offset 0
        }
        device.write_address(0x0000, 0x0078);
        Self { device }
    }

    fn entry(&mut self, column: u32, row: u32, value: u16) {
        self.device
            .write_address(Self::MAP + row * 32 + column, value);
    }

    fn draw(&mut self) -> Vec<Vec<bool>> {
        self.draw_rest_of_frame(0)
    }

    /// Runs to the end of the frame, `done` cycles of which have been run already.
    fn draw_rest_of_frame(&mut self, done: u32) -> Vec<Vec<bool>> {
        step_n(&mut self.device, Region::Ntsc.cycles_per_frame() - done);
        let width = usize::from(WIDTH_PIXELS);
        self.device
            .buffer
            .chunks(width)
            .map(|row| row.iter().map(|pixel| *pixel != 0).collect())
            .collect()
    }
}

/// Four backgrounds with a solid tile 1 each (and a transparent tile 0), to check the order of the
/// layers. Background `b` has its tilemap at `0x8000 + 0x400 * b`, its tile data at `0xA000 + 0x100 * b`
/// and 16-colour palettes at offset `16 * b`, so its pixel of value `v` is palette entry `16 * b + v`,
/// which shows as `colour(16 * b + v)`. Palette entry 0, the backdrop, is `colour(0)`.
struct Layers {
    device: VideoDevice,
}

impl Layers {
    const GD_CLEAR: u16 = 0x0078;
    const B1D: u16 = 0x4000;
    const B2D: u16 = 0x2000;
    const B3D: u16 = 0x1000;

    fn map(background: u32) -> u32 {
        0x8000 + 0x400 * background
    }

    fn tiles(background: u32) -> u32 {
        0xA000 + 0x100 * background
    }

    /// The colour of palette entry `entry` as it is drawn.
    fn colour(entry: u32) -> u32 {
        ppu_colour_to_rgb(PpuPixel::from(Self::word(entry)))
    }

    /// The colour word of palette entry `entry`: each has its own shade of grey.
    fn word(entry: u32) -> u16 {
        u16::try_from(0x0421 * (entry % 31 + 1)).unwrap()
    }

    fn new() -> Self {
        let mut device = new_headless_video_device(Region::Ntsc);
        for entry in 0..u32::try_from(PALETTE_SIZE).unwrap() {
            device.write_address(0x6000 + entry, Self::word(entry));
        }
        for background in 0..4 {
            let address = |base: u32| u16::try_from(base).unwrap();
            device.write_address(0x0002 + background, address(Self::map(background)));
            device.write_address(0x0006 + background, address(Self::tiles(background)));
            // 16 colours, offset 16 * background
            device.write_address(
                0x0012 + background,
                u16::try_from((background * 16) << 8).unwrap() | 0x0002,
            );
            // Tile 1, 8 by 8, is solid with value 1
            for word in 0..16 {
                device.write_address(Self::tiles(background) + 16 + word, 0x1111);
            }
            device.write_address(Self::map(background), 1);
        }
        Self { device }
    }

    /// The colour of the top left pixel of line 4 once the picture is drawn with `config`.
    fn top_left(&mut self, config: u16) -> u32 {
        self.device.write_address(0x0000, config);
        step_n(&mut self.device, Region::Ntsc.cycles_per_frame());
        self.device.buffer[4 * usize::from(WIDTH_PIXELS)]
    }
}

#[test]
fn the_layers_are_in_front_of_each_other_in_the_order_1_2_3_4_and_the_backdrop_is_behind_all() {
    let mut layers = Layers::new();
    let gd = Layers::GD_CLEAR;
    assert_eq!(layers.top_left(gd), Layers::colour(1));
    assert_eq!(layers.top_left(gd | Layers::B1D), Layers::colour(17));
    assert_eq!(
        layers.top_left(gd | Layers::B1D | Layers::B2D),
        Layers::colour(33)
    );
    assert_eq!(
        layers.top_left(gd | Layers::B1D | Layers::B2D | Layers::B3D),
        Layers::colour(49),
        "background 4 is the last layer"
    );
    assert_eq!(
        layers.top_left(gd | 0x7800),
        Layers::colour(0),
        "the backdrop"
    );
}

/// Mode 2, with every sprite layer and the layers Mode 2 does not draw switched off.
const MODE_2: u16 = 0x1F79;

/// Slices `art` for background `background` (0 or 1) at `scroll` and puts it in video memory with
/// its tilemap at `map_base` and its tiles at `tile_base`, and sets the background's registers.
#[allow(clippy::too_many_arguments)]
fn load_iso_layer(
    device: &mut VideoDevice,
    background: u32,
    geometry: crate::fetch::Geometry,
    scroll: (u16, u16),
    palette_offset: u16,
    map_base: u16,
    tile_base: u16,
    art: &dyn Fn(i32, i32) -> u8,
) {
    load_iso_layer_with(
        device,
        background,
        geometry,
        false,
        scroll,
        palette_offset,
        map_base,
        tile_base,
        art,
    );
}

/// As [`load_iso_layer`], with 2-bit tiles if `two_bit` is set.
#[allow(clippy::too_many_arguments)]
fn load_iso_layer_with(
    device: &mut VideoDevice,
    background: u32,
    geometry: crate::fetch::Geometry,
    two_bit: bool,
    scroll: (u16, u16),
    palette_offset: u16,
    map_base: u16,
    tile_base: u16,
    art: &dyn Fn(i32, i32) -> u8,
) {
    let sliced = crate::iso::slicer::slice_layer_with(
        geometry,
        two_bit,
        i32::from(WIDTH_PIXELS),
        i32::from(HEIGHT_PIXELS),
        (i32::from(scroll.0), i32::from(scroll.1)),
        art,
    )
    .unwrap();
    for (at, entry) in (0..).zip(&sliced.tilemap) {
        device.write_address(u32::from(map_base) + at, *entry);
    }
    for (at, data) in (0..).zip(sliced.tiles.iter().flatten()) {
        device.write_address(u32::from(tile_base) + at, *data);
    }
    device.write_address(0x0002 + background, map_base);
    device.write_address(0x0006 + background, tile_base);
    device.write_address(0x000A + background, scroll.0);
    device.write_address(0x000E + background, scroll.1);
    device.write_address(
        0x0012 + background,
        palette_offset << 8 | if two_bit { 0x0004 } else { 0x0002 },
    );
}

fn iso_device(double_width: bool, double_height: bool) -> VideoDevice {
    iso_device_for(Region::Ntsc, double_width, double_height)
}

fn iso_device_for(region: Region, double_width: bool, double_height: bool) -> VideoDevice {
    let mut device = new_headless_video_device(region);
    for entry in 0..u32::try_from(PALETTE_SIZE).unwrap() {
        device.write_address(0x6000 + entry, Layers::word(entry));
    }
    // Both isometric backgrounds have the map size asked for (the doubling bits of B1 and B2)
    let size = if double_width { 0x00C0 } else { 0 } | if double_height { 0x000C } else { 0 };
    device.write_address(0x0001, size);
    device
}

fn drawn_pixel(device: &VideoDevice, x: i32, y: i32) -> u32 {
    device.buffer
        [usize::try_from(y).unwrap() * usize::from(WIDTH_PIXELS) + usize::try_from(x).unwrap()]
}

#[test]
fn mode_2_draws_a_picture_sliced_for_it_exactly_at_every_scroll() {
    let art = |x: i32, y: i32| u8::try_from((x * 3 + y * 5 + (x ^ y)) & 0xF).unwrap();
    for (wide, high, scroll) in [
        (false, false, (0, 0)),
        (false, false, (3, 7)),
        (false, false, (130, 9)),
        (true, true, (1023, 511)),
        (true, true, (777, 300)),
    ] {
        let mut device = iso_device(wide, high);
        load_iso_layer(
            &mut device,
            0,
            crate::iso::map_geometry(wide, high),
            scroll,
            0,
            0x8000,
            0x9000,
            &art,
        );
        // Line 0 is always black
        device.write_address(0x0000, MODE_2 | 0x2000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in 1..i32::from(HEIGHT_PIXELS) {
            for x in 0..i32::from(WIDTH_PIXELS) {
                assert_eq!(
                    drawn_pixel(&device, x, y),
                    Layers::colour(u32::from(art(x, y))),
                    "scroll {scroll:?}, pixel ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn the_picture_is_the_same_on_ntsc_and_pal() {
    let art = |x: i32, y: i32| u8::try_from((x * 3 + y * 5 + (x ^ y)) & 0xF).unwrap();
    let mut frames = Vec::new();
    for region in [Region::Ntsc, Region::Pal] {
        let mut device = iso_device_for(region, false, false);
        load_iso_layer(
            &mut device,
            0,
            crate::iso::map_geometry(false, false),
            (9, 4),
            0,
            0x8000,
            0x9000,
            &art,
        );
        device.write_address(0x0000, MODE_2 | 0x2000);
        // Two frames, so that the second is not the first after a reset
        step_n(&mut device, region.cycles_per_frame() * 2);
        assert_eq!(
            device.buffer.len(),
            usize::from(WIDTH_PIXELS) * usize::from(HEIGHT_PIXELS)
        );
        frames.push(device.buffer.clone());
    }
    assert_eq!(frames[0], frames[1]);
    // Line 0 is black, and the rest shows the picture
    assert!(frames[1][..usize::from(WIDTH_PIXELS)]
        .iter()
        .all(|p| *p == 0));
    assert!(frames[1][usize::from(WIDTH_PIXELS)..]
        .iter()
        .any(|p| *p != 0));
}

#[test]
fn mode_2_background_1_is_in_front_of_background_2_and_its_value_0_is_transparent() {
    let front = |x: i32, y: i32| if (x / 8 + y / 8) % 2 == 0 { 0 } else { 3 };
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(&mut device, 0, geometry, (0, 0), 0, 0x8000, 0x9000, &front);
    // Background 2 is flat value 5 in palette entries 16 and up, scrolled differently
    load_iso_layer(
        &mut device,
        1,
        geometry,
        (9, 2),
        16,
        0xF000,
        0xF400,
        &|_, _| 5,
    );
    device.write_address(0x0000, MODE_2);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    for y in 1..i32::from(HEIGHT_PIXELS) {
        for x in 0..i32::from(WIDTH_PIXELS) {
            let expected = match front(x, y) {
                0 => Layers::colour(21),
                value => Layers::colour(u32::from(value)),
            };
            assert_eq!(drawn_pixel(&device, x, y), expected, "pixel ({x}, {y})");
        }
    }
}

#[test]
fn mode_2_reads_the_first_two_groups_in_their_back_porch_slots() {
    let flat = |value: u8| move |_: i32, _: i32| value;
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    // The same map, with tiles of value 9 at 0xA000 and, loaded last, of value 7 at 0x9000
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0xA000,
        &flat(9),
    );
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0x9000,
        &flat(7),
    );
    device.write_address(0x0000, MODE_2 | 0x2000);
    // Line 1 up to the cycle after the eight slots of the two groups of background 1, which are the
    // cycles from the sampling of the scroll at clock 228 to clock 242
    step_n(&mut device, 682 + 123);
    device.write_address(0x0006, 0xA000);
    // The rest of line 1
    step_n(&mut device, 600);
    // The first eight pixels of line 1 are the two groups already read; the rest read the new base
    let row: Vec<u32> = (0..12).map(|x| drawn_pixel(&device, x, 1)).collect();
    let expected: Vec<u32> = (0..12)
        .map(|x| Layers::colour(if x < 8 { 7 } else { 9 }))
        .collect();
    assert_eq!(row, expected);
}

/// A device in Mode 2 with background 1 flat in value 5, every cell of it shaded as `flags` say
/// (the V and H bits of the tilemap entry, as 0x8000 and 0x4000).
fn shaded_ground(flags: u16) -> VideoDevice {
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0x9000,
        &|_, _| 5,
    );
    for at in 0..1024 {
        let entry = device.read_address(0x8000 + at);
        if entry != 0 {
            device.write_address(0x8000 + at, entry | flags);
        }
    }
    device
}

fn shaded(shade: i8) -> u32 {
    ppu_colour_to_rgb(shade_colour(PpuPixel::from(Layers::word(5)), shade))
}

#[test]
fn the_flip_bits_of_an_isometric_tile_darken_and_lighten_it() {
    // Palette entry 5 is r = g = b = 6: halved is 3, and halfway to 31 is 6 + 12 = 18
    let channels = |shade| {
        let colour = shade_colour(PpuPixel::from(Layers::word(5)), shade);
        (colour.r(), colour.g(), colour.b())
    };
    assert_eq!(channels(0), (6, 6, 6));
    assert_eq!(channels(-1), (3, 3, 3));
    assert_eq!(channels(1), (18, 18, 18));
    for (flags, shade) in [(0, 0), (0x8000, -1), (0x4000, 1), (0xC000, 0)] {
        let mut device = shaded_ground(flags);
        device.write_address(0x0000, MODE_2 | 0x2000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        assert_eq!(
            drawn_pixel(&device, 100, 100),
            shaded(shade),
            "flags {flags:#x}"
        );
        assert_eq!(
            drawn_pixel(&device, 255, 223),
            shaded(shade),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn a_shadow_sprite_darkens_an_isometric_tile_but_not_twice_and_a_lightened_one_becomes_normal() {
    // A shadow (palette 7, value 15) on layer S1 at (0, 2), with SHD set
    for (flags, shade) in [(0, -1), (0x8000, -1), (0x4000, 0), (0xC000, -1)] {
        let mut device = shaded_ground(flags);
        device.write_address(0x0018, 0xE000);
        for word in 0..16 {
            device.write_address(0xE000 + 16 + word, 0xFFFF);
        }
        for index in 0..128 {
            device.write_address(0x7000 + 2 * index, 0x0600);
        }
        device.write_address(0x7000, 7 << 11);
        device.write_address(0x7001, 2 << 8 | 1);
        device.write_address(0x0000, (MODE_2 & !0x0400 | 0x0080) | 0x2000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        assert_eq!(
            drawn_pixel(&device, 0, 4),
            shaded(shade),
            "flags {flags:#x}"
        );
        // Away from the shadow the tile is as its own bits say
        let own = match flags {
            0x8000 => -1,
            0x4000 => 1,
            _ => 0,
        };
        assert_eq!(
            drawn_pixel(&device, 100, 100),
            shaded(own),
            "flags {flags:#x}"
        );
    }
}

#[test]
fn mode_2_uses_the_palette_configuration_of_the_time_of_the_fetch() {
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0x9000,
        &|_, _| 5,
    );
    device.write_address(0x0000, MODE_2 | 0x2000);
    // Line 1 up to the cycle after the eight slots of background 1's first two groups, then a new
    // offset (16): the two groups were fetched with offset 0, the ones after with 16
    step_n(&mut device, 682 + 123);
    device.write_address(0x0012, 16 << 8 | 0x0002);
    step_n(&mut device, 600);
    let row: Vec<u32> = (0..12).map(|x| drawn_pixel(&device, x, 1)).collect();
    let expected: Vec<u32> = (0..12)
        .map(|x| Layers::colour(if x < 8 { 5 } else { 21 }))
        .collect();
    assert_eq!(row, expected);
}

/// The status layer of the tests: a tilemap of five tiles at 0xC000, tiles at 0xD000 and palette
/// offset 32. The pixel of tile `n` at (`p`, `r`) has value `(n + p + 2 * r) % 15 + 1`, and the tile in
/// column `c` and row `r` of the map is `(c + 3 * r) % 5 + 1`.
fn status_value(x: usize, y: usize) -> u32 {
    let tile = (x / 8 + 3 * (y / 8)) % 5 + 1;
    u32::try_from((tile + x % 8 + 2 * (y % 8)) % 15 + 1).unwrap()
}

fn status_device(priority: bool, two_bit: bool) -> VideoDevice {
    let mut device = iso_device(false, false);
    for row in 0..32_u32 {
        for column in 0..32_u32 {
            let tile = (column + 3 * row) % 5 + 1;
            let entry = u16::try_from(tile).unwrap() | if priority { 0x2000 } else { 0 };
            device.write_address(0xC000 + 32 * row + column, entry);
        }
    }
    for tile in 1..6_u32 {
        for row in 0..8_u32 {
            let value = |pixel: u32| (tile + pixel + 2 * row) % 15 + 1;
            if two_bit {
                // Eight 2-bit pixels, values 1 to 3
                let word = (0..8).fold(0_u32, |word, pixel| word << 2 | (value(pixel) % 3 + 1));
                device.write_address(0xD000 + 8 * tile + row, u16::try_from(word).unwrap());
            } else {
                for half in 0..2 {
                    let word =
                        (0..4).fold(0_u32, |word, pixel| word << 4 | value(4 * half + pixel));
                    device.write_address(
                        0xD000 + 16 * tile + 2 * row + half,
                        u16::try_from(word).unwrap(),
                    );
                }
            }
        }
    }
    device.write_address(0x0004, 0xC000);
    device.write_address(0x0008, 0xD000);
    device.write_address(0x0014, 32 << 8 | if two_bit { 0x0004 } else { 0x0002 });
    device
}

/// Mode 2 with only the status layer on.
const STATUS_ONLY: u16 = 0x6F79;

fn expected_status(x: usize, y: usize, two_bit: bool) -> u32 {
    let value = status_value(x, y);
    Layers::colour(32 + if two_bit { value % 3 + 1 } else { value })
}

#[test]
fn the_status_layer_is_a_map_of_8_by_8_tiles_that_does_not_scroll() {
    for two_bit in [false, true] {
        let mut device = status_device(false, two_bit);
        // The scroll registers of background 3 are ignored
        device.write_address(0x000C, 77);
        device.write_address(0x0010, 55);
        device.write_address(0x0000, STATUS_ONLY);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in 1..usize::from(HEIGHT_PIXELS) {
            for x in 0..usize::from(WIDTH_PIXELS) {
                assert_eq!(
                    device.buffer[y * usize::from(WIDTH_PIXELS) + x],
                    expected_status(x, y, two_bit),
                    "pixel ({x}, {y}), two bit {two_bit}"
                );
            }
        }
    }
}

#[test]
fn the_status_layer_is_behind_the_isometric_layers_unless_its_tile_has_priority() {
    for priority in [false, true] {
        let mut device = status_device(priority, false);
        let geometry = crate::iso::map_geometry(false, false);
        // Background 1 is value 5 in the left half of the screen and transparent in the right
        load_iso_layer(
            &mut device,
            0,
            geometry,
            (0, 0),
            0,
            0x8000,
            0x9000,
            &|x, _| if x < 128 { 5 } else { 0 },
        );
        device.write_address(0x0000, 0x6F79 & !0x4000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for (x, y) in [(10, 10), (100, 100), (200, 50), (250, 200)] {
            let expected = if x < 128 && !priority {
                Layers::colour(5)
            } else {
                expected_status(x, y, false)
            };
            assert_eq!(
                device.buffer[y * usize::from(WIDTH_PIXELS) + x],
                expected,
                "({x}, {y}), priority {priority}"
            );
        }
    }
}

#[test]
fn the_status_layer_is_whole_for_any_scrolls_of_the_isometric_layers_that_use_the_slots() {
    // Both isometric layers are busy, and the status layer is in front of them: any group it was late
    // with would show the ground, not its own tile
    let geometry = crate::iso::map_geometry(false, false);
    let art = |x: i32, y: i32| u8::try_from((x * 3 + y * 5 + (x ^ y)) & 0xF).unwrap() | 1;
    for (two_bit, (scroll_1, scroll_2)) in [false, true].into_iter().flat_map(|two_bit| {
        [
            (0, 0),
            (1, 2),
            (2, 1),
            (3, 3),
            (5, 9),
            (11, 6),
            (13, 13),
            (30, 17),
        ]
        .map(move |pair| (two_bit, pair))
    }) {
        let mut device = status_device(true, false);
        load_iso_layer_with(
            &mut device,
            0,
            geometry,
            two_bit,
            (scroll_1, 0),
            0,
            0x8000,
            0x9000,
            &art,
        );
        load_iso_layer_with(
            &mut device,
            1,
            geometry,
            two_bit,
            (scroll_2, 3),
            16,
            0xF000,
            0xF400,
            &art,
        );
        device.write_address(0x0000, 0x0F79 & !0x0700 | 0x0700);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in 1..usize::from(HEIGHT_PIXELS) {
            for x in 0..usize::from(WIDTH_PIXELS) {
                assert_eq!(
                    device.buffer[y * usize::from(WIDTH_PIXELS) + x],
                    expected_status(x, y, false),
                    "pixel ({x}, {y}), scrolls {scroll_1} and {scroll_2}, two bit {two_bit}"
                );
            }
        }
    }
}

#[test]
fn a_write_to_b3d_takes_effect_on_the_next_line() {
    let mut device = status_device(false, false);
    device.write_address(0x0000, STATUS_ONLY);
    // Part way along line 1, after its status queue was started
    step_n(&mut device, 682 + 300);
    device.write_address(0x0000, STATUS_ONLY | 0x1000);
    // To the end of line 2's picture
    step_n(&mut device, 1100);
    for x in 0..usize::from(WIDTH_PIXELS) {
        assert_eq!(
            device.buffer[usize::from(WIDTH_PIXELS) + x],
            expected_status(x, 1, false),
            "line 1, column {x}"
        );
        assert_eq!(
            device.buffer[2 * usize::from(WIDTH_PIXELS) + x],
            Layers::colour(0),
            "line 2, column {x}"
        );
    }
}

#[test]
fn b3d_is_sampled_at_clock_228_with_the_scroll_and_the_status_queue_is_filled_regardless() {
    // A write is made before the poll at this clock of line 1, and the picture of line 1 is checked.
    // The sample is taken at the poll at clock 228, so a write at 222 is in time and one at 230 is not.
    for (write_at, disabled_before, disabled_after, shown) in [
        (222, false, true, false),
        (230, false, true, true),
        (222, true, false, true),
        (230, true, false, false),
    ] {
        let mut device = status_device(false, false);
        let config = |disabled: bool| STATUS_ONLY | if disabled { 0x1000 } else { 0 };
        device.write_address(0x0000, config(disabled_before));
        step_n(&mut device, 682 + write_at / 2);
        device.write_address(0x0000, config(disabled_after));
        step_n(&mut device, 682);
        for x in 0..usize::from(WIDTH_PIXELS) {
            let expected = if shown {
                expected_status(x, 1, false)
            } else {
                Layers::colour(0)
            };
            assert_eq!(
                device.buffer[usize::from(WIDTH_PIXELS) + x],
                expected,
                "write at {write_at}, {disabled_before} to {disabled_after}, column {x}"
            );
        }
    }
}

#[test]
fn a_group_of_two_cells_has_the_palette_offset_of_each_cells_fetch() {
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0x9000,
        &|_, _| 5,
    );
    device.write_address(0x0000, MODE_2 | 0x2000);
    // The first group on line 1 that has a second cell, from the third, which is the first read in
    // a visible slot (the picture's group G is read during group G - 2)
    let line = 1;
    let (target, plan) = (2..60)
        .map(|group| (group, crate::iso::group_at(geometry, 4 * group, line)))
        .find(|(_, plan)| plan.cell_count == 2)
        .unwrap();
    // The slots of group G start 2 clocks into it: B1's tile word for cell A is slot 1, and for cell
    // B slot 3. Write between them, once the poll at 4 clocks has been made.
    let group = u16::try_from(target - 2).unwrap();
    let clock = 260 + 16 * group + 6;
    step_n(&mut device, 682 + u32::from(clock / 2));
    device.write_address(0x0012, 16 << 8 | 0x0002);
    step_n(&mut device, 682);
    for k in 0..4 {
        let x = 4 * target + k;
        let from_cell_a = plan.pixel_cell[usize::try_from(k).unwrap()] == 0;
        assert_eq!(
            drawn_pixel(&device, x, line),
            Layers::colour(if from_cell_a { 5 } else { 21 }),
            "pixel {x}"
        );
    }
}

#[test]
fn mode_2_draws_2_bit_tiles_at_every_scroll_including_ones_that_start_on_half_a_group_of_eight() {
    let art = |x: i32, y: i32| u8::try_from((x * 3 + y * 5 + (x ^ y)) & 3).unwrap();
    for (wide, high, scroll) in [
        (false, false, (0, 0)),
        (false, false, (4, 7)),
        (false, false, (5, 1)),
        (false, false, (12, 9)),
        (false, false, (130, 9)),
        (true, true, (1023, 511)),
        (true, true, (777, 300)),
    ] {
        let mut device = iso_device(wide, high);
        load_iso_layer_with(
            &mut device,
            0,
            crate::iso::map_geometry(wide, high),
            true,
            scroll,
            0,
            0x8000,
            0x9000,
            &art,
        );
        device.write_address(0x0000, MODE_2 | 0x2000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in 1..i32::from(HEIGHT_PIXELS) {
            for x in 0..i32::from(WIDTH_PIXELS) {
                assert_eq!(
                    drawn_pixel(&device, x, y),
                    Layers::colour(u32::from(art(x, y))),
                    "scroll {scroll:?}, pixel ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn mode_2_backgrounds_choose_4_bit_or_2_bit_tiles_each_for_itself() {
    let geometry = crate::iso::map_geometry(false, false);
    // Values 0 to 3 fit both kinds, so the two backgrounds can swap
    let picture = |multiplier: i32| {
        move |x: i32, y: i32| u8::try_from((x * multiplier + y + (x ^ y)) & 3).unwrap()
    };
    for front_two_bit in [false, true] {
        let mut device = iso_device(false, false);
        let (front, back) = (picture(1), picture(5));
        let load = |device: &mut VideoDevice, layer, two_bit, scroll, offset, map, tiles, art| {
            load_iso_layer_with(
                device, layer, geometry, two_bit, scroll, offset, map, tiles, art,
            );
        };
        load(
            &mut device,
            0,
            front_two_bit,
            (3, 2),
            0,
            0x8000,
            0x9000,
            &front,
        );
        load(
            &mut device,
            1,
            !front_two_bit,
            (6, 5),
            16,
            0xF000,
            0xF400,
            &back,
        );
        device.write_address(0x0000, MODE_2);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in 1..i32::from(HEIGHT_PIXELS) {
            for x in 0..i32::from(WIDTH_PIXELS) {
                let expected = match (front(x, y), back(x, y)) {
                    (0, 0) => Layers::colour(0),
                    (0, behind) => Layers::colour(16 + u32::from(behind)),
                    (value, _) => Layers::colour(u32::from(value)),
                };
                assert_eq!(
                    drawn_pixel(&device, x, y),
                    expected,
                    "({x}, {y}), front 2-bit {front_two_bit}"
                );
            }
        }
    }
}

fn frame_png(device: &VideoDevice) -> Vec<u8> {
    let mut image = image::ImageBuffer::new(u32::from(WIDTH_PIXELS), u32::from(HEIGHT_PIXELS));
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let packed = device.buffer[(x + y * u32::from(WIDTH_PIXELS)) as usize];
        *pixel = image::Rgb::from(<[u8; 3]>::from(unpack_rgb(packed)));
    }
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).unwrap();
    optimize_from_memory(
        png.into_inner().as_slice(),
        &Options {
            // Strip metadata that would make the snapshot differ
            strip: StripChunks::All,
            force: true,
            ..Options::default()
        },
    )
    .unwrap()
}

#[test]
fn the_manuals_example_scene_is_drawn_with_no_differing_pixel() {
    use crate::iso_demo::{building_art, ground_art, BUILDING_PALETTE, GROUND_PALETTE};
    let colour = |(r, g, b): (u8, u8, u8)| PpuPixel::new().with_r(r).with_g(g).with_b(b);
    let mut device = new_headless_video_device(Region::Ntsc);
    for (entry, rgb) in (0..).zip(GROUND_PALETTE) {
        device.write_address(0x6000 + entry, colour(rgb).into());
    }
    for (entry, rgb) in (0..).zip(BUILDING_PALETTE) {
        device.write_address(0x6010 + entry, colour(rgb).into());
    }
    let geometry = crate::iso::map_geometry(false, false);
    // The tables of the manual: background 1 holds the buildings and background 2 the ground, with the
    // tilemaps at 0x8000 and 0x8400 and the tiles at 0x9000 and 0xA000. The buildings are sliced for
    // a scroll of (0, 8), and the picture on the screen is the same however it is sliced.
    let ground = crate::iso::slicer::slice_layer(geometry, 256, 224, (0, 0), &ground_art).unwrap();
    let buildings =
        crate::iso::slicer::slice_layer(geometry, 256, 224, (0, 8), &building_art).unwrap();
    // The manual: 15 tiles of ground and 28 of buildings, counting the empty tile 0
    assert_eq!((ground.tiles.len(), buildings.tiles.len()), (15, 28));
    let mut load_layer = |sliced: &crate::iso::slicer::SlicedLayer, map: u32, tiles: u32| {
        for (at, entry) in (0..).zip(&sliced.tilemap) {
            device.write_address(map + at, *entry);
        }
        for (at, word) in (0..).zip(sliced.tiles.iter().flatten()) {
            device.write_address(tiles + at, *word);
        }
    };
    load_layer(&buildings, 0x8000, 0x9000);
    load_layer(&ground, 0x8400, 0xA000);
    // Register values of the manual's table: both with 16 colours, offsets 0x10 and 0
    for (register, value) in [
        (0x0002, 0x8000),
        (0x0003, 0x8400),
        (0x0006, 0x9000),
        (0x0007, 0xA000),
        (0x000A, 0),
        (0x000B, 0),
        (0x000E, 8),
        (0x000F, 0),
        (0x0012, 0x1002),
        (0x0013, 0x0002),
    ] {
        device.write_address(register, value);
    }
    device.write_address(0x0000, MODE_2);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    for y in 1..i32::from(HEIGHT_PIXELS) {
        for x in 0..i32::from(WIDTH_PIXELS) {
            let shown = match building_art(x, y) {
                0 => GROUND_PALETTE[usize::from(ground_art(x, y))],
                building => BUILDING_PALETTE[usize::from(building)],
            };
            assert_eq!(
                drawn_pixel(&device, x, y),
                ppu_colour_to_rgb(colour(shown)),
                "pixel ({x}, {y})"
            );
        }
    }
    insta::assert_binary_snapshot!("iso_demo.png", frame_png(&device));
}

/// Mode 3, with every sprite layer and background 4 switched off.
const MODE_3: u16 = 0x0F7A;

/// The value of pixel `(x, y)` of the plane of an orthogonal test background: it depends on the tile
/// (one of 16, from the tile column and row modulo 4) and the place in the tile, so that 16 tiles
/// serve a whole map, and it is 0 (transparent) for some of the pixels.
fn orthogonal_art(x: i32, y: i32, two_bit: bool) -> u8 {
    let (column, row) = ((x / 8) & 3, (y / 8) & 3);
    let value = (x % 8) * 3 + (y % 8) * 5 + column * 7 + row * 11 + ((x % 8) ^ (y % 8));
    u8::try_from(value & if two_bit { 3 } else { 0xF }).unwrap()
}

/// Loads orthogonal background `background`: 8 by 8 tiles in a 32 by 32 map that draw
/// [`orthogonal_art`], with the scroll and palette offset given.
#[allow(clippy::too_many_arguments)]
fn load_orthogonal_layer(
    device: &mut VideoDevice,
    background: u32,
    two_bit: bool,
    scroll: (u16, u16),
    palette_offset: u16,
    map_base: u16,
    tile_base: u16,
) {
    let words = if two_bit { 8 } else { 16 };
    for row in 0..32 {
        for column in 0..32 {
            let tile = 1 + (column & 3) * 4 + (row & 3);
            device.write_address(
                u32::from(map_base) + row * 32 + column,
                u16::try_from(tile).unwrap(),
            );
        }
    }
    for tile in 0..16 {
        for line in 0..8 {
            // Pixel `p` of the row, as the plane position the tile draws it at in column and row `tile`
            let value = |p: i32| {
                i32::from(orthogonal_art(
                    (tile / 4) * 8 + p,
                    (tile % 4) * 8 + line,
                    two_bit,
                ))
            };
            let at = u32::from(tile_base) + (1 + u32::try_from(tile).unwrap()) * words;
            if two_bit {
                let word =
                    (0..8).fold(0u16, |word, p| word << 2 | u16::try_from(value(p)).unwrap());
                device.write_address(at + u32::try_from(line).unwrap(), word);
            } else {
                for half in 0..2 {
                    let word = (0..4).fold(0u16, |word, p| {
                        word << 4 | u16::try_from(value(half * 4 + p)).unwrap()
                    });
                    device.write_address(at + u32::try_from(line * 2 + half).unwrap(), word);
                }
            }
        }
    }
    device.write_address(0x0002 + background, map_base);
    device.write_address(0x0006 + background, tile_base);
    device.write_address(0x000A + background, scroll.0);
    device.write_address(0x000E + background, scroll.1);
    device.write_address(
        0x0012 + background,
        palette_offset << 8 | if two_bit { 0x0004 } else { 0x0002 },
    );
}

/// A Mode 3 device: two orthogonal backgrounds with palette offsets 0x10 and 0x20 over an isometric
/// ground with offset 0x30, each scrolled as given, with 2-bit tiles where `two_bit` says.
fn mode_3_device(scrolls: [(u16, u16); 3], two_bit: [bool; 3], config: u16) -> VideoDevice {
    let mut device = iso_device(false, false);
    load_orthogonal_layer(&mut device, 0, two_bit[0], scrolls[0], 0x10, 0x8000, 0x8400);
    load_orthogonal_layer(&mut device, 1, two_bit[1], scrolls[1], 0x20, 0x8800, 0x8C00);
    load_iso_layer_with(
        &mut device,
        2,
        crate::iso::map_geometry(false, false),
        two_bit[2],
        scrolls[2],
        0x30,
        0x9400,
        0x9800,
        &mode_3_ground,
    );
    device.write_address(0x0000, config);
    device
}

fn mode_3_ground(x: i32, y: i32) -> u8 {
    u8::try_from((x * 3 + y * 5 + (x ^ y)) & 0xF).unwrap()
}

/// What Mode 3 shows at screen position `(x, y)`: the first of the layers, front to back, that is not 0.
fn mode_3_expected(scrolls: [(u16, u16); 3], two_bit: [bool; 3], x: i32, y: i32) -> u32 {
    let orthogonal = |layer: usize, offset: u32| {
        let (sx, sy) = scrolls[layer];
        // The plane is 256 pixels square
        let value = orthogonal_art(
            (x + i32::from(sx)).rem_euclid(256),
            (y + i32::from(sy)).rem_euclid(256),
            two_bit[layer],
        );
        (value != 0).then(|| Layers::colour(offset + u32::from(value)))
    };
    let ground = {
        let value = mode_3_ground(x, y) & if two_bit[2] { 3 } else { 0xF };
        (value != 0).then(|| Layers::colour(0x30 + u32::from(value)))
    };
    orthogonal(0, 0x10)
        .or_else(|| orthogonal(1, 0x20))
        .or(ground)
        .unwrap_or_else(|| Layers::colour(0))
}

fn check_mode_3(scrolls: [(u16, u16); 3], two_bit: [bool; 3]) {
    let mut device = mode_3_device(scrolls, two_bit, MODE_3);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    for y in 1..i32::from(HEIGHT_PIXELS) {
        for x in 0..i32::from(WIDTH_PIXELS) {
            assert_eq!(
                drawn_pixel(&device, x, y),
                mode_3_expected(scrolls, two_bit, x, y),
                "scrolls {scrolls:?}, 2-bit {two_bit:?}, pixel ({x}, {y})"
            );
        }
    }
}

#[test]
fn mode_3_draws_two_orthogonal_backgrounds_over_an_isometric_one_at_any_scroll() {
    for scrolls in [
        [(0, 0), (0, 0), (0, 0)],
        [(3, 5), (1, 2), (7, 9)],
        [(250, 250), (4, 12), (130, 9)],
        [(13, 255), (255, 1), (1000, 300)],
    ] {
        check_mode_3(scrolls, [false, false, false]);
    }
}

#[test]
fn mode_3_backgrounds_choose_4_bit_or_2_bit_tiles_each_for_itself() {
    let scrolls = [(5, 3), (10, 1), (6, 7)];
    for two_bit in [
        [true, false, false],
        [false, true, false],
        [false, false, true],
        [true, true, true],
    ] {
        check_mode_3(scrolls, two_bit);
    }
}

#[test]
fn the_second_group_of_a_two_bit_word_uses_the_entry_read_for_the_first() {
    {
        let mode = 2u16;
        let mut device = iso_device(false, false);
        // Two maps of one tile each, with 2-bit tiles of value 1 (tile 1) and 2 (tile 2)
        for (tile, value) in [(1u32, 0x5555u16), (2, 0xAAAA)] {
            for line in 0..8 {
                device.write_address(0x9000 + 8 * tile + line, value);
            }
        }
        for entry in 0..1024 {
            device.write_address(0x8000 + entry, 1);
            device.write_address(0x8400 + entry, 2);
        }
        device.write_address(0x0002, 0x8000);
        device.write_address(0x0006, 0x9000);
        device.write_address(0x0012, 0x0004);
        device.write_address(0x0000, 0x0F78 | 0x3000 | mode);
        // The map moves after the first group's tile data word (cycle 1 of the Mode 3 back porch) and
        // before the second group's entry (cycle 2)
        step_n(&mut device, 682 + 114 + 2);
        device.write_address(0x0002, 0x8400);
        step_n(&mut device, 600);
        // Pixels 0 to 7 are one word of the first tile, the rest are of the second
        let row: Vec<u32> = (0..16).map(|x| drawn_pixel(&device, x, 1)).collect();
        let expected: Vec<u32> = (0..16)
            .map(|x| Layers::colour(if x < 8 { 1 } else { 2 }))
            .collect();
        assert_eq!(row, expected, "mode value {mode}");
    }
}

#[test]
fn a_change_from_4_bit_to_2_bit_tiles_between_two_groups_reads_the_second_groups_entry() {
    let mut device = iso_device(false, false);
    // Tile 1 is 4-bit with value 1 in every pixel; as 2-bit it is read as words of 0x1111, which are
    // not value 2. Tile 4 is 2-bit (words 32 to 39) with value 2 in every pixel.
    for word in 0..16 {
        device.write_address(0x9000 + 16 + word, 0x1111);
    }
    for word in 0..8 {
        device.write_address(0x9000 + 32 + word, 0xAAAA);
    }
    for entry in 0..1024 {
        device.write_address(0x8000 + entry, 1);
        device.write_address(0x8400 + entry, 4);
    }
    device.write_address(0x0002, 0x8000);
    device.write_address(0x0006, 0x9000);
    device.write_address(0x0012, 0x0002);
    device.write_address(0x0000, MODE_3 | 0x3000);
    // After the first group's tile data word (cycle 1 of the back porch) the map and the format change
    step_n(&mut device, 682 + 114 + 2);
    device.write_address(0x0002, 0x8400);
    device.write_address(0x0012, 0x0004);
    step_n(&mut device, 600);
    let row: Vec<u32> = (0..8).map(|x| drawn_pixel(&device, x, 1)).collect();
    let expected: Vec<u32> = (0..8)
        .map(|x| Layers::colour(if x < 4 { 1 } else { 2 }))
        .collect();
    assert_eq!(row, expected);
}

/// A device showing only the backdrop, palette entry 0, as the colour 31, 20, 7, with `config` written.
fn backdrop_device(config: u16) -> VideoDevice {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(
        0x6000,
        PpuPixel::new().with_r(31).with_g(20).with_b(7).into(),
    );
    device.write_address(0x0000, config);
    device
}

/// Every layer switched off, the picture on, and brightness `brt`.
fn backdrop_config(brt: u16) -> u16 {
    0x7F00 | 0x0800 | brt << 3
}

#[test]
fn brightness_multiplies_each_channel_by_brt_plus_1_over_16_rounding_down() {
    for brt in 0..16u8 {
        let mut device = backdrop_device(backdrop_config(u16::from(brt)));
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        let scale =
            |channel: u8| u8::try_from(u16::from(channel) * (u16::from(brt) + 1) / 16).unwrap();
        let expected = ppu_colour_to_rgb(
            PpuPixel::new()
                .with_r(scale(31))
                .with_g(scale(20))
                .with_b(scale(7)),
        );
        assert_eq!(drawn_pixel(&device, 100, 5), expected, "BRT {brt}");
    }
    // Full brightness leaves the colour alone, and 0 is nearly black but not black
    let full = ppu_colour_to_rgb(PpuPixel::new().with_r(31).with_g(20).with_b(7));
    let mut device = backdrop_device(backdrop_config(15));
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    assert_eq!(drawn_pixel(&device, 0, 100), full);
    let mut device = backdrop_device(backdrop_config(0));
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    assert_ne!(drawn_pixel(&device, 0, 100), 0);
}

#[test]
fn brightness_is_sampled_at_clock_228_like_the_scroll() {
    // A write is made before the poll at cycle `written_at` of line 5. The sample is taken at the poll
    // at cycle 114, so a write before it is seen by that line and one after it by the next.
    for (written_at, line_5, line_6) in [(114, 7u8, 7u8), (115, 15, 7)] {
        let mut device = backdrop_device(backdrop_config(15));
        step_n(&mut device, 5 * 682 + written_at);
        device.write_address(0x0000, backdrop_config(7));
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        let seen = |brt: u8| {
            let scale =
                |channel: u8| u8::try_from(u16::from(channel) * (u16::from(brt) + 1) / 16).unwrap();
            ppu_colour_to_rgb(
                PpuPixel::new()
                    .with_r(scale(31))
                    .with_g(scale(20))
                    .with_b(scale(7)),
            )
        };
        assert_eq!(
            drawn_pixel(&device, 40, 5),
            seen(line_5),
            "written at {written_at}"
        );
        assert_eq!(
            drawn_pixel(&device, 40, 6),
            seen(line_6),
            "written at {written_at}"
        );
    }
}

#[test]
fn brightness_is_applied_after_shading() {
    // Palette entry 5 is 6 in each channel. Lightened (the H bit) it is 6 + 12 = 18, and at BRT 7 that
    // is 18 * 8 / 16 = 9. Scaled first it would be 3, and then lightened 3 + 14 = 17.
    let mut device = shaded_ground(0x4000);
    // Mode 2, brightness 7, background 1 only
    device.write_address(0x0000, 0x3F01 | 7 << 3);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    let expected = ppu_colour_to_rgb(PpuPixel::new().with_r(9).with_g(9).with_b(9));
    assert_eq!(drawn_pixel(&device, 20, 20), expected);
}

#[test]
fn a_line_drawn_with_gd_set_is_black_at_any_brightness_and_gd_is_sampled_at_the_start_of_the_line()
{
    // GD is set by a write in the middle of line 10: line 10 is still drawn, line 11 is black
    let mut device = backdrop_device(backdrop_config(15));
    step_n(&mut device, 10 * 682 + 300);
    device.write_address(0x0000, backdrop_config(15) | 0x8000);
    step_n(
        &mut device,
        Region::Ntsc.cycles_per_frame() - (10 * 682 + 300),
    );
    assert_ne!(drawn_pixel(&device, 30, 10), 0, "line 10");
    for x in [0, 30, 255] {
        assert_eq!(drawn_pixel(&device, x, 11), 0, "line 11, column {x}");
        assert_eq!(drawn_pixel(&device, x, 100), 0, "line 100, column {x}");
    }
    // And cleared in the middle of line 10 it is drawn from line 11
    let mut device = backdrop_device(backdrop_config(15) | 0x8000);
    step_n(&mut device, 10 * 682 + 300);
    device.write_address(0x0000, backdrop_config(15));
    step_n(
        &mut device,
        Region::Ntsc.cycles_per_frame() - (10 * 682 + 300),
    );
    assert_eq!(drawn_pixel(&device, 30, 10), 0, "line 10");
    assert_ne!(drawn_pixel(&device, 30, 11), 0, "line 11");
    assert_ne!(drawn_pixel(&device, 30, 200), 0, "line 200");
}

#[test]
fn with_the_picture_off_the_renderer_makes_no_reads_in_any_mode() {
    for (config, name) in [
        (0x0F78u16, "Mode 1"),
        (MODE_2, "Mode 2"),
        (MODE_3, "Mode 3"),
    ] {
        let mut device = mode_3_device([(0, 0); 3], [false; 3], config | 0x8000);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        assert_eq!(device.vram_reads.get(), 0, "{name}, picture off");
        // The same device with the picture on does read
        device.write_address(0x0000, config);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        assert!(device.vram_reads.get() > 10_000, "{name}, picture on");
    }
}

#[test]
fn a_picture_turned_on_part_way_down_the_frame_is_drawn_whole_from_its_first_line() {
    // GD is cleared in line 49, so line 50 is the first drawn: its first pixels are right, which
    // they could not be if the prefetch of its first groups had been skipped
    let mut device = mode_3_device([(3, 5), (1, 2), (7, 9)], [false; 3], MODE_3 | 0x8000);
    step_n(&mut device, 49 * 682 + 300);
    device.write_address(0x0000, MODE_3);
    step_n(
        &mut device,
        Region::Ntsc.cycles_per_frame() - (49 * 682 + 300),
    );
    assert!(
        (0..256).all(|x| drawn_pixel(&device, x, 49) == 0),
        "line 49 is black"
    );
    for y in [50, 51, 120] {
        for x in 0..i32::from(WIDTH_PIXELS) {
            assert_eq!(
                drawn_pixel(&device, x, y),
                mode_3_expected([(3, 5), (1, 2), (7, 9)], [false; 3], x, y),
                "pixel ({x}, {y})"
            );
        }
    }
}

#[test]
fn mode_3_does_not_draw_background_4_and_the_disables_work_on_each_layer() {
    let scrolls = [(2, 2), (3, 3), (4, 4)];
    for (disables, shown) in [
        (0x4000, [false, true, true]),
        (0x2000, [true, false, true]),
        (0x1000, [true, true, false]),
        (0x7000, [false, false, false]),
    ] {
        let mut device = mode_3_device(scrolls, [false; 3], MODE_3 | disables);
        // Background 4 is not disabled by the bit, and has the same tiles as background 1
        device.write_address(0x0005, 0x8000);
        device.write_address(0x0009, 0x8400);
        device.write_address(0x0015, 0x1002);
        step_n(&mut device, Region::Ntsc.cycles_per_frame());
        for y in (1..i32::from(HEIGHT_PIXELS)).step_by(7) {
            for x in 0..i32::from(WIDTH_PIXELS) {
                let mut expected = Layers::colour(0);
                for (layer, offset) in [(2, 0x30), (1, 0x20), (0, 0x10)] {
                    if !shown[layer] {
                        continue;
                    }
                    let value = if layer == 2 {
                        mode_3_ground(x, y)
                    } else {
                        let (sx, sy) = scrolls[layer];
                        orthogonal_art(
                            (x + i32::from(sx)).rem_euclid(256),
                            (y + i32::from(sy)).rem_euclid(256),
                            false,
                        )
                    };
                    if value != 0 {
                        expected = Layers::colour(offset + u32::from(value));
                    }
                }
                assert_eq!(
                    drawn_pixel(&device, x, y),
                    expected,
                    "disables {disables:#06x}, pixel ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn mode_3_reads_the_first_two_groups_of_each_layer_in_their_back_porch_slots() {
    let flat = |value: u8| move |_: i32, _: i32| value;
    // Cycles are counted from the sample of the scroll at clock 228, which is cycle 114 of line 1.
    // Background 1 reads cycles 0 to 3 (its two groups), background 2 cycles 4 to 7 and background 3
    // cycles 8 to 15, its second group in 12 to 15.
    let sample = 682 + 114;

    // Orthogonal background 1: tile data of value 7 at 0x9000 and of value 9 at 0xA000
    let mut device = iso_device(false, false);
    for (tiles, value) in [(0xA000u32, 9u16), (0x9000, 7)] {
        for word in 0..16 {
            device.write_address(tiles + 16 + word, value * 0x1111);
        }
    }
    for entry in 0..1024 {
        device.write_address(0x8000 + entry, 1);
    }
    device.write_address(0x0002, 0x8000);
    device.write_address(0x0006, 0x9000);
    device.write_address(0x0012, 0x0002);
    device.write_address(0x0000, MODE_3 | 0x3000);
    // After the second tile data word it reads (cycle 3), the tile data moves
    step_n(&mut device, sample + 4);
    device.write_address(0x0006, 0xA000);
    step_n(&mut device, 600);
    let row: Vec<u32> = (0..12).map(|x| drawn_pixel(&device, x, 1)).collect();
    let expected: Vec<u32> = (0..12)
        .map(|x| Layers::colour(if x < 8 { 7 } else { 9 }))
        .collect();
    assert_eq!(row, expected, "background 1");

    // Isometric background 3: the same map with tile data of value 3 at 0xC000 and of value 5 at 0xB000
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(
        &mut device,
        2,
        geometry,
        (0, 0),
        0,
        0xA800,
        0xC000,
        &flat(3),
    );
    load_iso_layer(
        &mut device,
        2,
        geometry,
        (0, 0),
        0,
        0xA800,
        0xB000,
        &flat(5),
    );
    device.write_address(0x0000, MODE_3 | 0x6000);
    // After the cycles of its first group (8 to 11) the tile data moves
    step_n(&mut device, sample + 12);
    device.write_address(0x0008, 0xC000);
    step_n(&mut device, 600);
    let row: Vec<u32> = (0..12).map(|x| drawn_pixel(&device, x, 1)).collect();
    let expected: Vec<u32> = (0..12)
        .map(|x| Layers::colour(if x < 4 { 5 } else { 3 }))
        .collect();
    assert_eq!(row, expected, "background 3");
}

#[test]
fn a_mode_3_scene_of_an_isometric_ground_under_a_status_bar_and_a_dialog_is_drawn_exactly() {
    use crate::iso_demo::{
        bar_art, dialog_art, ground_art, BAR_PALETTE, DIALOG, DIALOG_PALETTE, GROUND_PALETTE,
    };
    let colour = |(r, g, b): (u8, u8, u8)| PpuPixel::new().with_r(r).with_g(g).with_b(b);
    let mut device = new_headless_video_device(Region::Ntsc);
    for (base, palette) in [
        (0u32, &GROUND_PALETTE[..]),
        (0x20, &BAR_PALETTE[..]),
        (0x30, &DIALOG_PALETTE[..]),
    ] {
        for (entry, rgb) in (0..).zip(palette) {
            device.write_address(0x6000 + base + entry, colour(*rgb).into());
        }
    }
    // Orthogonal tiles are cut from the art of their place in the scene: `place` is the tile
    // column and row to take each tile's pixels from
    let load_tiles = |device: &mut VideoDevice,
                      art: &dyn Fn(i32, i32) -> u8,
                      tiles: u32,
                      places: &[(i32, i32)]| {
        for (number, (column, row)) in (0..).zip(places) {
            for line in 0..8 {
                for half in 0..2 {
                    let word = (0..4).fold(0u16, |word, p| {
                        let x = column * 8 + half * 4 + p;
                        word << 4 | u16::from(art(x, row * 8 + line))
                    });
                    let at = tiles + 16 * (1 + number) + u32::try_from(line * 2 + half).unwrap();
                    device.write_address(at, word);
                }
            }
        }
    };
    // Background 1: tile 1 is a bar tile and tile 2 is the one with the light line
    load_tiles(&mut device, &bar_art, 0x8400, &[(0, 0), (0, 1)]);
    for column in 0..32 {
        device.write_address(0x8000 + column, 1);
        device.write_address(0x8000 + 32 + column, 2);
    }
    // Background 2: the nine tiles of the dialog (corners, edges and the fill) in its 16 by 8 cells
    let (left, top, width, height) = DIALOG;
    let (columns, rows) = (width / 8, height / 8);
    let places: Vec<(i32, i32)> = [0, 1, columns - 1]
        .iter()
        .flat_map(|c| [0, 1, rows - 1].map(|r| (left / 8 + c, top / 8 + r)))
        .collect();
    load_tiles(&mut device, &dialog_art, 0x8C00, &places);
    for row in 0..rows {
        for column in 0..columns {
            let class = |at: i32, size: i32| {
                if at == 0 {
                    0
                } else if at == size - 1 {
                    2
                } else {
                    1
                }
            };
            let tile = class(column, columns) * 3 + class(row, rows) + 1;
            let cell = (top / 8 + row) * 32 + left / 8 + column;
            device.write_address(
                0x8800 + u32::try_from(cell).unwrap(),
                u16::try_from(tile).unwrap(),
            );
        }
    }
    for (background, map, tiles, offset) in [
        (0u32, 0x8000u16, 0x8400u16, 0x20u16),
        (1, 0x8800, 0x8C00, 0x30),
    ] {
        device.write_address(0x0002 + background, map);
        device.write_address(0x0006 + background, tiles);
        device.write_address(0x0012 + background, offset << 8 | 0x0002);
    }
    // Background 3: the ground of the Mode 2 scene
    load_iso_layer(
        &mut device,
        2,
        crate::iso::map_geometry(false, false),
        (0, 0),
        0,
        0xA800,
        0xB000,
        &ground_art,
    );
    device.write_address(0x0000, MODE_3);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    for y in 1..i32::from(HEIGHT_PIXELS) {
        for x in 0..i32::from(WIDTH_PIXELS) {
            let shown = match (bar_art(x, y), dialog_art(x, y)) {
                (0, 0) => GROUND_PALETTE[usize::from(ground_art(x, y))],
                (0, dialog) => DIALOG_PALETTE[usize::from(dialog)],
                (bar, _) => BAR_PALETTE[usize::from(bar)],
            };
            assert_eq!(
                drawn_pixel(&device, x, y),
                ppu_colour_to_rgb(colour(shown)),
                "pixel ({x}, {y})"
            );
        }
    }
    insta::assert_binary_snapshot!("mode_3_demo.png", frame_png(&device));
}

#[test]
fn mode_2_ignores_the_priority_bit_and_the_tile_size_bits() {
    let mut device = iso_device(false, false);
    let geometry = crate::iso::map_geometry(false, false);
    load_iso_layer(
        &mut device,
        0,
        geometry,
        (0, 0),
        0,
        0x8000,
        0x9000,
        &|_, _| 7,
    );
    // Every tilemap entry gets the priority bit, and the tile size is 8 by 8 for every background
    for at in 0..1024 {
        let entry = device.read_address(0x8000 + at);
        device.write_address(0x8000 + at, entry | 0x2000);
    }
    device.write_address(0x0001, 0);
    device.write_address(0x0000, MODE_2);
    step_n(&mut device, Region::Ntsc.cycles_per_frame());
    assert_eq!(drawn_pixel(&device, 100, 100), Layers::colour(7));
    assert_eq!(drawn_pixel(&device, 255, 223), Layers::colour(7));
}

#[test]
fn the_last_slot_of_a_group_reads_the_tile_data_of_its_own_group() {
    // Background 4's tile data is read in the last slot of the group: its tile 2 has a row of
    // 1 2 3 4 5 6 7 8, and each half of it must be drawn in its own group of four pixels
    let mut layers = Layers::new();
    layers
        .device
        .write_address(Layers::tiles(3) + 32 + 8, 0x1234);
    layers
        .device
        .write_address(Layers::tiles(3) + 32 + 9, 0x5678);
    for column in 0..4 {
        layers.device.write_address(Layers::map(3) + column, 2);
    }
    let behind_three = Layers::GD_CLEAR | Layers::B1D | Layers::B2D | Layers::B3D;
    layers.top_left(behind_three);
    let row = &layers.device.buffer[4 * usize::from(WIDTH_PIXELS)..][..32];
    let expected: Vec<u32> = (0..32)
        .map(|pixel| Layers::colour(48 + pixel % 8 + 1))
        .collect();
    assert_eq!(row, expected);
}

#[test]
fn background_4_is_drawn_in_mode_1_only() {
    let mut layers = Layers::new();
    let behind_three = Layers::GD_CLEAR | Layers::B1D | Layers::B2D | Layers::B3D;
    assert_eq!(layers.top_left(behind_three), Layers::colour(49));
    assert_eq!(
        layers.top_left(behind_three | 2),
        Layers::colour(0),
        "Mode 3"
    );
}

#[test]
fn a_tile_with_priority_is_in_front_of_the_layers_that_have_none_and_is_transparent_at_value_0() {
    let mut layers = Layers::new();
    let gd = Layers::GD_CLEAR;
    // Background 4's tile has priority: it comes before background 1
    layers.device.write_address(Layers::map(3), 0x2001);
    assert_eq!(layers.top_left(gd), Layers::colour(49));
    // Backgrounds 3 and 4 both have priority: background 3 is in front of 4
    layers.device.write_address(Layers::map(2), 0x2001);
    assert_eq!(layers.top_left(gd), Layers::colour(33));
    // A priority tile's value 0 shows what is behind it, here tile 0 of background 3 and 4
    layers.device.write_address(Layers::map(2), 0x2000);
    layers.device.write_address(Layers::map(3), 0x2000);
    assert_eq!(layers.top_left(gd), Layers::colour(1));
}

#[test]
fn a_two_bit_tile_is_eight_pixels_in_a_word_with_values_0_to_3() {
    let mut layers = Layers::new();
    // Background 1: 2-bit tiles, 16 colours; tile 1 is 8 words at 8 * 1, a row of 1 2 3 0 1 2 3 0
    layers.device.write_address(0x0012, 0x0006);
    for row in 0..8 {
        layers
            .device
            .write_address(Layers::tiles(0) + 8 + row, 0b01_10_11_00_01_10_11_00);
    }
    layers
        .device
        .write_address(0x0000, Layers::GD_CLEAR | 0x3000 | 0x0800);
    step_n(&mut layers.device, Region::Ntsc.cycles_per_frame());
    let row = &layers.device.buffer[4 * usize::from(WIDTH_PIXELS)..][..8];
    let expected = [1, 2, 3, 0, 1, 2, 3, 0].map(Layers::colour);
    assert_eq!(row, expected);

    // Flipped across, the row is read from the other end
    layers.device.write_address(Layers::map(0), 0x4001);
    step_n(&mut layers.device, Region::Ntsc.cycles_per_frame());
    let row = &layers.device.buffer[4 * usize::from(WIDTH_PIXELS)..][..8];
    let expected = [0, 3, 2, 1, 0, 3, 2, 1].map(Layers::colour);
    assert_eq!(row, expected);
}

#[test]
fn a_background_disable_is_sampled_114_cycles_into_the_line() {
    // (cycles into line 4 at which B1D is written, colour of line 4, colour of line 5)
    for (written_at, line_4, line_5) in [(113, 17, 17), (120, 1, 17), (300, 1, 17)] {
        let mut layers = Layers::new();
        layers.device.write_address(0x0000, Layers::GD_CLEAR);
        step_n(&mut layers.device, 4 * CYCLES_PER_LINE + written_at);
        layers
            .device
            .write_address(0x0000, Layers::GD_CLEAR | Layers::B1D);
        step_n(
            &mut layers.device,
            Region::Ntsc.cycles_per_frame() - 4 * CYCLES_PER_LINE - written_at,
        );
        let width = usize::from(WIDTH_PIXELS);
        let pixel = |line: usize| layers.device.buffer[line * width];
        assert_eq!(
            pixel(4),
            Layers::colour(line_4),
            "line 4, written at {written_at}"
        );
        assert_eq!(
            pixel(5),
            Layers::colour(line_5),
            "line 5, written at {written_at}"
        );
    }
}

#[test]
fn the_second_group_of_a_two_bit_word_uses_the_word_read_for_the_first() {
    let mut layers = Layers::new();
    // Background 1, 2-bit tiles: tile 1 at the second column of the map is eight pixels of value 1
    layers.device.write_address(0x0012, 0x0006);
    for row in 0..8 {
        layers
            .device
            .write_address(Layers::tiles(0) + 8 + row, 0b01_01_01_01_01_01_01_01);
    }
    layers.device.write_address(Layers::map(0) + 1, 1);
    layers
        .device
        .write_address(0x0000, Layers::GD_CLEAR | 0x3000 | 0x0800);
    // Its word is read at the end of group 0 and again, if it were, at the end of group 1: change it
    // between, 140 cycles into line 4
    let word = Layers::tiles(0) + 8 + 4;
    step_n(&mut layers.device, 4 * CYCLES_PER_LINE + 140);
    layers.device.write_address(word, 0b10_10_10_10_10_10_10_10);
    step_n(
        &mut layers.device,
        Region::Ntsc.cycles_per_frame() - 4 * CYCLES_PER_LINE - 140,
    );
    let row = &layers.device.buffer[4 * usize::from(WIDTH_PIXELS)..][8..16];
    assert_eq!(row, [Layers::colour(1); 8], "one word, one colour");
}

/// Sprites over a device that has four backgrounds (see `Layers`) or none. The sprite tile data is
/// at `0xB000`: tile 1 is solid with value 3, tile 2 has the pixels 1 2 3 4 5 6 7 8 in every row, and
/// tile 4 has the value `row + 1` across row `row`. Every palette entry is its own colour.
struct Sprites {
    device: VideoDevice,
}

impl Sprites {
    const TILES: u32 = 0xB000;

    fn new() -> Self {
        let mut layers = Layers::new();
        let device = &mut layers.device;
        device.write_address(0x0018, u16::try_from(Self::TILES).unwrap());
        for word in 0..16 {
            device.write_address(Self::TILES + 16 + word, 0x3333);
            device.write_address(Self::TILES + 32 + word, [0x1234, 0x5678][word as usize % 2]);
            device.write_address(
                Self::TILES + 64 + word,
                0x1111 * (u16::try_from(word).unwrap() / 2 + 1),
            );
        }
        // The table is undefined at power on: a program hides every entry it does not use (layer 3)
        for index in 0..128 {
            device.write_address(
                0x7000 + 2 * index,
                SpriteFirstWord::new().with_layer(3).into(),
            );
        }
        // Backgrounds draw nothing: take their solid tiles away
        for background in 0..4 {
            device.write_address(Layers::map(background), 0);
        }
        Self {
            device: layers.device,
        }
    }

    /// Entry `index` of the table: palette `palette` on layer `layer`, with its left edge at `x`, its
    /// top at `y` and tile `tile`. `flips` are the V and H bits.
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, index: u32, layer: u16, palette: u16, flips: u16, x: u16, y: u16, tile: u16) {
        let first = SpriteFirstWord::new()
            .with_x(x & 0x1FF)
            .with_layer(u8::try_from(layer).unwrap())
            .with_palette(u8::try_from(palette).unwrap())
            .with_flip_horizontal(u8::try_from(flips & 1).unwrap())
            .with_flip_vertical(u8::try_from(flips >> 1).unwrap());
        let second = SpriteSecondWord::new()
            .with_y(u8::try_from(y).unwrap())
            .with_tile(u8::try_from(tile).unwrap());
        self.device.write_address(0x7000 + 2 * index, first.into());
        self.device.write_address(0x7001 + 2 * index, second.into());
    }

    fn draw(&mut self, config: u16) {
        self.device.write_address(0x0000, config);
        step_n(&mut self.device, Region::Ntsc.cycles_per_frame());
    }

    fn pixel(&self, column: usize, line: usize) -> u32 {
        self.device.buffer[line * usize::from(WIDTH_PIXELS) + column]
    }

    /// The first and last columns of `line` that are not the backdrop.
    fn extent(&self, line: usize) -> Option<(usize, usize)> {
        let drawn: Vec<usize> = (0..256)
            .filter(|column| self.pixel(*column, line) != Layers::colour(0))
            .collect();
        Some((*drawn.first()?, *drawn.last()?))
    }
}

const GD_CLEAR: u16 = Layers::GD_CLEAR;

#[test]
fn a_sprite_is_drawn_at_its_position_and_a_pixel_selects_the_upper_half_of_the_palette() {
    let mut sprites = Sprites::new();
    sprites.put(0, 0, 2, 0, 10, 20, 1);
    sprites.draw(GD_CLEAR);
    for line in 20..28 {
        assert_eq!(sprites.extent(line), Some((10, 17)), "line {line}");
        // Palette 2, value 3
        assert_eq!(sprites.pixel(10, line), Layers::colour(0x80 + 32 + 3));
    }
    assert_eq!(sprites.extent(19), None);
    assert_eq!(sprites.extent(28), None);
}

#[test]
fn a_sprite_with_y_0_loses_its_first_row_because_line_0_is_blank() {
    let mut sprites = Sprites::new();
    sprites.put(0, 0, 0, 0, 0, 0, 1);
    sprites.draw(GD_CLEAR);
    assert_eq!(sprites.pixel(0, 0), crate::BLACK, "line 0 is blank");
    assert_eq!(sprites.extent(1), Some((0, 7)));
    assert_eq!(sprites.extent(7), Some((0, 7)));
    assert_eq!(sprites.extent(8), None);
}

#[test]
fn a_sprite_enters_from_above_the_screen_and_from_the_left_and_is_cut_at_the_right() {
    let mut sprites = Sprites::new();
    // Y 252 is rows 0 to 3 off the top: rows 4 to 7 are on lines 0 to 3 (line 0 is blank)
    sprites.put(0, 0, 0, 0, 100, 252, 1);
    // X -3: the first three columns are off the left
    sprites.put(1, 0, 0, 0, 0x1FD, 40, 1);
    // X 252: only four columns are on
    sprites.put(2, 0, 0, 0, 252, 60, 1);
    sprites.draw(GD_CLEAR);
    assert_eq!(sprites.extent(1), Some((100, 107)));
    assert_eq!(sprites.extent(3), Some((100, 107)));
    assert_eq!(sprites.extent(4), None);
    assert_eq!(sprites.extent(40), Some((0, 4)));
    assert_eq!(sprites.extent(60), Some((252, 255)));
}

#[test]
fn a_flipped_sprite_is_mirrored() {
    let mut sprites = Sprites::new();
    sprites.put(0, 0, 0, 0, 0, 10, 2);
    sprites.put(1, 0, 0, 0b01, 16, 10, 2);
    sprites.put(2, 0, 0, 0, 32, 30, 4);
    sprites.put(3, 0, 0, 0b10, 48, 30, 4);
    sprites.draw(GD_CLEAR);
    let values = |column: usize, line: usize| -> Vec<u32> {
        (column..column + 8)
            .map(|column| sprites.pixel(column, line))
            .collect()
    };
    let entries = |entries: [u16; 8]| -> Vec<u32> {
        entries
            .map(|value| Layers::colour(0x80 + u32::from(value)))
            .to_vec()
    };
    assert_eq!(values(0, 10), entries([1, 2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(values(16, 10), entries([8, 7, 6, 5, 4, 3, 2, 1]), "H");
    // Tile 4 has the value row + 1 across each row
    assert_eq!(values(32, 30), entries([1; 8]));
    assert_eq!(values(32, 37), entries([8; 8]));
    assert_eq!(values(48, 30), entries([8; 8]), "V");
    assert_eq!(values(48, 37), entries([1; 8]), "V");
}

#[test]
fn a_16_by_16_sprite_is_four_quadrants() {
    let mut sprites = Sprites::new();
    // Layer 1 sprites are 16 by 16. Tile 1 is words 64 to 127: the quadrants hold 1, 2, 3, 4
    let size = crate::types::TileSizeRegister::new()
        .with_s1_size(crate::types::TileSize::SixteenBySixteen);
    sprites.device.write_address(0x0001, size.into());
    for quadrant in 0..4 {
        for word in 0..16 {
            sprites.device.write_address(
                Sprites::TILES + 64 + 16 * quadrant + word,
                0x1111 * u16::try_from(quadrant + 1).unwrap(),
            );
        }
    }
    sprites.put(0, 0, 0, 0, 20, 50, 1);
    sprites.draw(GD_CLEAR);
    let entry = |column, line| sprites.pixel(column, line);
    assert_eq!(entry(20, 50), Layers::colour(0x81));
    assert_eq!(entry(28, 50), Layers::colour(0x82));
    assert_eq!(entry(20, 58), Layers::colour(0x83));
    assert_eq!(entry(35, 65), Layers::colour(0x84));
    assert_eq!(sprites.extent(66), None);
    assert_eq!(sprites.extent(65), Some((20, 35)));
}

#[test]
fn sprite_layers_are_among_the_backgrounds_s1_b1_s2_b2_s3_b3_b4() {
    // Backgrounds 1 to 4 are solid at the top left; a sprite on each layer covers it
    let sprite = Layers::colour(0x83);
    for (layer, disabled, expected) in [
        (0, 0, sprite),
        (1, 0, Layers::colour(1)),
        (1, Layers::B1D, sprite),
        (2, Layers::B1D, Layers::colour(17)),
        (2, Layers::B1D | Layers::B2D, sprite),
    ] {
        let mut sprites = Sprites::new();
        for background in 0..4 {
            sprites.device.write_address(Layers::map(background), 1);
        }
        sprites.put(0, layer, 0, 0, 0, 2, 1);
        sprites.draw(GD_CLEAR | disabled);
        assert_eq!(
            sprites.pixel(0, 4),
            expected,
            "layer {layer}, disabled {disabled:#x}"
        );
    }
    // A tile with its priority bit is in front of sprite layer 1
    let mut sprites = Sprites::new();
    sprites.device.write_address(Layers::map(2), 0x2001);
    sprites.put(0, 0, 0, 0, 0, 2, 1);
    sprites.draw(GD_CLEAR);
    assert_eq!(sprites.pixel(0, 4), Layers::colour(33));
}

#[test]
fn a_hidden_sprite_and_a_disabled_layer_are_not_drawn() {
    let mut sprites = Sprites::new();
    sprites.put(0, 3, 0, 0, 0, 20, 1);
    sprites.put(1, 1, 0, 0, 20, 20, 1);
    sprites.draw(GD_CLEAR | 0x0200);
    assert_eq!(sprites.extent(20), None, "layer 3 is hidden and S2D is set");
    sprites.draw(GD_CLEAR);
    assert_eq!(sprites.extent(20), Some((20, 27)));
}

#[test]
fn no_more_than_32_sprites_are_kept_for_a_line_and_the_rest_set_sov() {
    let mut sprites = Sprites::new();
    for index in 0..33 {
        sprites.put(index, 0, 0, 0, u16::try_from(index).unwrap() * 7, 100, 1);
    }
    sprites.draw(GD_CLEAR);
    // The 33rd is the only one that reaches column 231
    assert_eq!(sprites.extent(100), Some((0, 224)));
    assert_eq!(sprites.device.read_address(0x0019) & 0x20, 0x20, "SOV");

    // The flag is cleared at the start of the next frame
    sprites.put(32, 3, 0, 0, 0, 0, 0);
    step_n(&mut sprites.device, Region::Ntsc.cycles_per_frame());
    assert_eq!(sprites.device.read_address(0x0019) & 0x20, 0);
    assert_eq!(sprites.extent(100), Some((0, 224)));
}

#[test]
fn the_table_is_scanned_one_entry_a_cycle_through_the_visible_part_of_the_line_before() {
    // Entry 0 is read 130 cycles into line 20, for line 21
    for (written_at, drawn_on_21) in [(129, true), (131, false)] {
        let mut sprites = Sprites::new();
        sprites.device.write_address(0x0000, GD_CLEAR);
        step_n(&mut sprites.device, 20 * CYCLES_PER_LINE + written_at);
        sprites.put(0, 0, 0, 0, 10, 21, 1);
        step_n(
            &mut sprites.device,
            Region::Ntsc.cycles_per_frame() - 20 * CYCLES_PER_LINE - written_at,
        );
        assert_eq!(
            sprites.extent(21).is_some(),
            drawn_on_21,
            "written at {written_at}"
        );
        assert!(sprites.extent(22).is_some(), "the line after is in time");
    }
}

#[test]
fn a_shadow_darkens_what_is_behind_its_layer_when_shd_is_set() {
    // Background 1 is solid. A shadow on layer 1 is in front of it: halved
    for (config, expected) in [
        (GD_CLEAR | 0x0080, Layers::colour(0)),
        (GD_CLEAR, Layers::colour(0xFF)),
    ] {
        let mut sprites = Sprites::new();
        sprites.device.write_address(Layers::map(0), 1);
        // Value 15 in every pixel of tile 1
        for word in 0..16 {
            sprites
                .device
                .write_address(Sprites::TILES + 16 + word, 0xFFFF);
        }
        sprites.put(0, 0, 7, 0, 0, 2, 1);
        sprites.draw(config);
        assert_eq!(sprites.pixel(0, 4), expected, "config {config:#x}");
    }
}

#[test]
fn sprite_disables_and_shadows_are_sampled_114_cycles_into_the_line_before() {
    // The sprite is scanned and painted during the line before each it is on. A write at or before the
    // sample in line 20 (or line 2, for the shadow) is seen for the next line; one after it first
    // shows on the line after that.
    for (written_at, on_21, on_22) in [(114, false, false), (115, true, false)] {
        let mut sprites = Sprites::new();
        sprites.put(0, 0, 0, 0, 10, 21, 1);
        sprites.device.write_address(0x0000, GD_CLEAR);
        step_n(&mut sprites.device, 20 * CYCLES_PER_LINE + written_at);
        sprites.device.write_address(0x0000, GD_CLEAR | 0x0400);
        step_n(
            &mut sprites.device,
            Region::Ntsc.cycles_per_frame() - 20 * CYCLES_PER_LINE - written_at,
        );
        assert_eq!(sprites.extent(21).is_some(), on_21, "S1D at {written_at}");
        assert_eq!(sprites.extent(22).is_some(), on_22, "S1D at {written_at}");
    }
    for (written_at, on_21, on_22) in [
        (114, Layers::colour(0), Layers::colour(0)),
        (115, Layers::colour(0xFF), Layers::colour(0)),
    ] {
        let mut sprites = Sprites::new();
        sprites.device.write_address(Layers::map(0), 1);
        for word in 0..16 {
            sprites
                .device
                .write_address(Sprites::TILES + 16 + word, 0xFFFF);
        }
        sprites.put(0, 0, 7, 0, 0, 3, 1);
        sprites.device.write_address(0x0000, GD_CLEAR);
        step_n(&mut sprites.device, 2 * CYCLES_PER_LINE + written_at);
        sprites.device.write_address(0x0000, GD_CLEAR | 0x0080);
        step_n(
            &mut sprites.device,
            Region::Ntsc.cycles_per_frame() - 2 * CYCLES_PER_LINE - written_at,
        );
        assert_eq!(sprites.pixel(0, 3), on_21, "SHD at {written_at}");
        assert_eq!(sprites.pixel(0, 4), on_22, "SHD at {written_at}");
    }
}

#[test]
fn with_the_picture_off_nothing_is_scanned_or_drawn_and_sov_stays_clear() {
    let mut sprites = Sprites::new();
    for index in 0..33 {
        sprites.put(index, 0, 0, 0, u16::try_from(index).unwrap() * 7, 100, 1);
    }
    sprites.draw(0x8078);
    assert_eq!(sprites.device.read_address(0x0019) & 0x20, 0, "SOV");
    // The picture is off, so every line is black: no sprite, and not even the backdrop
    for line in [1, 50, 100, 101, 223] {
        assert!(
            (0..256).all(|column| sprites.pixel(column, line) == 0),
            "line {line}"
        );
    }
    // Turning the picture on shows them from the next line
    sprites.draw(GD_CLEAR);
    assert_eq!(sprites.extent(100), Some((0, 224)));
}

#[test]
fn a_sprite_fetch_under_way_stops_at_the_boundary_where_gd_takes_effect() {
    // 32 sprites of 8 by 8 on line 100: their 64 words are fetched from the end of line 99, which
    // takes longer than the horizontal blanking interval, so some are still to read at line 100
    let reads_in_line_100 = |set_gd_in_line_99: bool| {
        let mut sprites = Sprites::new();
        for index in 0..32 {
            sprites.put(index, 0, 0, 0, u16::try_from(index).unwrap() * 7, 100, 1);
        }
        sprites.device.write_address(0x0000, GD_CLEAR);
        step_n(&mut sprites.device, 99 * CYCLES_PER_LINE + 300);
        if set_gd_in_line_99 {
            sprites.device.write_address(0x0000, GD_CLEAR | 0x8000);
        }
        step_n(&mut sprites.device, CYCLES_PER_LINE - 300);
        sprites.device.vram_reads.set(0);
        step_n(&mut sprites.device, 60);
        sprites.device.vram_reads.get()
    };
    assert!(
        reads_in_line_100(false) > 0,
        "the fetch runs on with the picture on"
    );
    assert_eq!(
        reads_in_line_100(true),
        0,
        "and stops where GD takes effect"
    );
}

#[test]
fn a_palette_write_is_seen_by_the_next_pixel_drawn() {
    // A solid sprite on lines 21 to 28, palette 0 value 3: entry 0x83. Pixel 1 of line 21 is output at
    // cycle 132 and 133 of the line, pixel 2 at 134.
    let mut sprites = Sprites::new();
    sprites.put(0, 0, 0, 0, 0, 21, 1);
    sprites.device.write_address(0x0000, GD_CLEAR);
    step_n(&mut sprites.device, 21 * CYCLES_PER_LINE + 134);
    sprites.device.write_address(0x6083, Layers::word(0x90));
    step_n(
        &mut sprites.device,
        Region::Ntsc.cycles_per_frame() - 21 * CYCLES_PER_LINE - 134,
    );
    assert_eq!(sprites.pixel(1, 21), Layers::colour(0x83));
    assert_eq!(sprites.pixel(2, 21), Layers::colour(0x90));
    assert_eq!(sprites.pixel(3, 21), Layers::colour(0x90));
}

/// The columns of `row` that are lit, as a list of runs (first, last).
fn runs(row: &[bool]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = vec![];
    for (x, lit) in row.iter().enumerate() {
        if *lit {
            match runs.last_mut() {
                Some(run) if run.1 + 1 == x => run.1 = x,
                _ => runs.push((x, x)),
            }
        }
    }
    runs
}

fn column_zero_is_solid() -> Scene {
    let mut scene = Scene::new();
    for row in 0..32 {
        scene.entry(0, row, 1);
    }
    scene
}

#[test]
fn an_unscrolled_background_starts_at_the_left_edge_of_the_picture() {
    let mut scene = column_zero_is_solid();
    let picture = scene.draw();
    assert_eq!(runs(&picture[20]), vec![(0, 7)]);
}

#[test]
fn horizontal_scroll_moves_the_picture_a_pixel_at_a_time_and_the_plane_wraps() {
    for (scroll, expected) in [
        (1, vec![(0, 6), (255, 255)]),
        (3, vec![(0, 4), (253, 255)]),
        (4, vec![(0, 3), (252, 255)]),
        (8, vec![(248, 255)]),
        (11, vec![(245, 252)]),
        (256, vec![(0, 7)]),
    ] {
        let mut scene = column_zero_is_solid();
        scene.device.write_address(0x000A, scroll);
        let picture = scene.draw();
        assert_eq!(runs(&picture[20]), expected, "SCRX {scroll}");
    }
}

#[test]
fn scroll_is_sampled_114_cycles_into_the_line_and_a_later_write_waits_for_the_next_line() {
    // (cycles into line 20 at which SCRX is written, what row 20 shows, what row 21 shows)
    let shifted = vec![(248, 255)];
    let plain = vec![(0, 7)];
    for (written_at, row_20, row_21) in [
        (113, &shifted, &shifted),
        (114, &shifted, &shifted),
        (115, &plain, &shifted),
        (300, &plain, &shifted),
    ] {
        let mut scene = column_zero_is_solid();
        step_n(&mut scene.device, 20 * CYCLES_PER_LINE + written_at);
        scene.device.write_address(0x000A, 8);
        let picture = scene.draw_rest_of_frame(20 * CYCLES_PER_LINE + written_at);
        assert_eq!(
            &runs(&picture[20]),
            row_20,
            "row 20, written at {written_at}"
        );
        assert_eq!(
            &runs(&picture[21]),
            row_21,
            "row 21, written at {written_at}"
        );
    }
}

#[test]
fn vertical_scroll_moves_the_picture_up_and_the_plane_wraps() {
    let mut scene = Scene::new();
    for column in 0..32 {
        scene.entry(column, 4, 1); // plane lines 32 to 39
    }
    scene.device.write_address(0x000E, 5);
    let picture = scene.draw();
    let lit: Vec<usize> = (0..224).filter(|y| picture[*y][100]).collect();
    assert_eq!(lit, (27..=34).collect::<Vec<_>>());
    // A scroll that puts the lit row over the wrap: 256 pixels of plane
    scene.device.write_address(0x000E, 32 + 256 - 3);
    let picture = scene.draw();
    let lit: Vec<usize> = (0..224).filter(|y| picture[*y][100]).collect();
    assert_eq!(lit, (3..=10).collect::<Vec<_>>());
}

#[test]
fn a_background_can_use_16_by_16_tiles() {
    let mut scene = column_zero_is_solid();
    // The 8 by 8 tile 1 of the scene overlaps 16 by 16 tile 0: blank it, as tile 0 is transparent
    for word in 0..16 {
        scene.device.write_address(Scene::TILES + 16 + word, 0);
    }
    // Tile 1 of a 16 by 16 set is words 64 to 127
    for word in 0..64 {
        scene.device.write_address(Scene::TILES + 64 + word, 0xFFFF);
    }
    scene.device.write_address(0x0001, 1 << 15); // B1S
    let picture = scene.draw();
    assert_eq!(runs(&picture[20]), vec![(0, 15)]);
    // Rows: the map rows are 16 lines now, so column 0 is lit all the way down
    assert!(picture[100][5] && picture[223][5]);
    // 32 entries of 16 pixels is 512: at a scroll of 496 the last column is the first on screen, and
    // the lit first column comes round after it
    scene.device.write_address(0x000A, 496);
    let picture = scene.draw();
    assert_eq!(
        runs(&picture[20]),
        vec![(16, 31)],
        "the plane wraps at 512, not 256"
    );
}

#[test]
fn a_tilemap_can_be_two_screens_wide_and_two_high() {
    let mut scene = Scene::new();
    // Screen B is 1024 words after screen A, and a map 64 wide wraps after 512 pixels
    scene.device.write_address(0x0001, 1 << 7); // B1X
    scene.device.write_address(Scene::MAP + 1024 + 2, 1); // column 34 of row 0
    scene.device.write_address(0x000A, 34 * 8 - 16);
    let picture = scene.draw();
    assert_eq!(runs(&picture[3]), vec![(16, 23)]);
    // 64 entries: column 64 is column 0 again
    let mut scene = Scene::new();
    scene.device.write_address(0x0001, 1 << 7);
    scene.entry(0, 0, 1);
    scene.device.write_address(0x000A, 512 - 8);
    let picture = scene.draw();
    assert_eq!(runs(&picture[3]), vec![(8, 15)]);

    // Two high: screen B is under A
    let mut scene = Scene::new();
    scene.device.write_address(0x0001, 1 << 3); // B1Y
    scene.device.write_address(Scene::MAP + 1024, 1); // column 0, row 32
    scene.device.write_address(0x000E, 32 * 8 - 10);
    let picture = scene.draw();
    let lit: Vec<usize> = (0..224).filter(|y| picture[*y][3]).collect();
    assert_eq!(lit, (10..=17).collect::<Vec<_>>());
}

#[test]
fn flipping_a_tile_mirrors_it() {
    // A tile with only its top left pixel set
    let mut scene = Scene::new();
    scene.device.write_address(Scene::TILES + 32, 0xF000); // tile 2, row 0, left half
    scene.entry(0, 3, 2);
    let picture = scene.draw();
    assert_eq!(runs(&picture[24]), vec![(0, 0)]);
    assert_eq!(
        (0..224).filter(|y| picture[*y][0]).collect::<Vec<_>>(),
        vec![24]
    );

    scene.entry(0, 3, 2 | 1 << 14); // H
    let picture = scene.draw();
    assert_eq!(runs(&picture[24]), vec![(7, 7)]);

    scene.entry(0, 3, 2 | 1 << 15); // V
    let picture = scene.draw();
    assert_eq!(runs(&picture[31]), vec![(0, 0)]);
    assert!(picture[24].iter().all(|lit| !lit));
}

/// Makes one bus access the way the bus master does, holding the request until the device says
/// `BACK`. Gives the data and the number of cycles it took.
fn bus_access(
    device: &mut VideoDevice,
    offset: u32,
    op: peripheral_bus::device::BusOperation,
    data: u16,
) -> (u16, u32) {
    for cycles in 1..=8 {
        let response = device.poll(
            BusAssertions {
                address: offset,
                data,
                op,
                bus_access_strobe: true,
                ..BusAssertions::default()
            },
            true,
        );
        if response.bus_acknowledge {
            return (response.data, cycles);
        }
    }
    panic!("no BACK for {offset:#x}");
}

fn bus_read(device: &mut VideoDevice, offset: u32) -> (u16, u32) {
    bus_access(
        device,
        offset,
        peripheral_bus::device::BusOperation::Read,
        0,
    )
}

fn bus_write(device: &mut VideoDevice, offset: u32, data: u16) -> u32 {
    bus_access(
        device,
        offset,
        peripheral_bus::device::BusOperation::Write,
        data,
    )
    .1
}

/// A device that is drawing a picture, part way along the first visible line.
fn drawing_device() -> VideoDevice {
    let mut device = new_headless_video_device(Region::Ntsc);
    device.write_address(0x0000, 0x0078); // GD clear
    step_n(&mut device, 1000);
    device
}

#[test]
fn video_memory_takes_two_cycles_and_everything_else_in_the_device_takes_one() {
    // At reset GD is set, so the memories are open
    let mut device = new_headless_video_device(Region::Ntsc);
    assert_eq!(bus_write(&mut device, 0x8000, 0x1111), 2);
    assert_eq!(bus_read(&mut device, 0x8000), (0x1111, 2));
    assert_eq!(bus_write(&mut device, 0xFFFF, 0x2222), 2);
    for offset in [0x0000, 0x0016, 0x6000, 0x7000, 0x0100, 0x6100] {
        assert_eq!(bus_write(&mut device, offset, 0x8003), 1, "{offset:#x}");
        assert_eq!(bus_read(&mut device, offset).1, 1, "{offset:#x}");
    }
    assert_eq!(bus_read(&mut device, 0x7000).0, 0x8003, "the sprite table");
}

#[test]
fn while_the_picture_is_drawn_video_memory_and_the_sprite_table_ignore_writes_and_read_zero() {
    let mut device = new_headless_video_device(Region::Ntsc);
    // Load while it is open, then start the picture
    bus_write(&mut device, 0x8000, 0xAAAA);
    bus_write(&mut device, 0x7000, 0xBBBB);
    bus_write(&mut device, 0x6000, 0xCCCC);
    device.write_address(0x0000, 0x0078);
    step_n(&mut device, 1000);
    assert!(device.line < HEIGHT_PIXELS);

    // Still two cycles, and BACK, whether or not it takes effect
    assert_eq!(bus_write(&mut device, 0x8000, 0x1234), 2);
    assert_eq!(bus_read(&mut device, 0x8000), (0, 2));
    assert_eq!(bus_write(&mut device, 0x7000, 0x1234), 1);
    assert_eq!(bus_read(&mut device, 0x7000), (0, 1));
    // The palette and the registers are always open
    assert_eq!(bus_write(&mut device, 0x6000, 0x0123), 1);
    assert_eq!(bus_read(&mut device, 0x6000), (0x0123, 1));
    assert_eq!(bus_write(&mut device, 0x0017, 9), 1);
    assert_eq!(bus_read(&mut device, 0x0017), (9, 1));

    // Nothing was written: the old contents are there when it is open again (GD is sampled at the
    // start of a line, so it is the next line that is open)
    device.write_address(0x0000, 0x8078);
    step_n(&mut device, CYCLES_PER_LINE);
    assert_eq!(bus_read(&mut device, 0x8000), (0xAAAA, 2));
    assert_eq!(bus_read(&mut device, 0x7000), (0xBBBB, 1));
}

#[test]
fn vertical_blanking_opens_video_memory_and_the_first_visible_line_closes_it() {
    let mut device = drawing_device();
    step_n(&mut device, 224 * CYCLES_PER_LINE - 1000);
    assert_eq!(device.line, 224);
    assert_eq!(bus_write(&mut device, 0x8000, 0x4321), 2);
    assert_eq!(bus_read(&mut device, 0x8000), (0x4321, 2));
    // On to the first cycle of line 0 of the next frame (the two accesses took four polls)
    step_n(
        &mut device,
        Region::Ntsc.cycles_per_frame() - 224 * CYCLES_PER_LINE - 4,
    );
    assert_eq!(device.line, 0);
    assert_eq!(bus_read(&mut device, 0x8000), (0, 2));
}

#[test]
fn a_change_to_gd_takes_effect_at_the_start_of_the_next_line() {
    // Setting GD in the middle of a drawn line does not open the memory until the next line
    let mut device = drawing_device();
    let line = device.line;
    device.write_address(0x0000, 0x8078);
    assert_eq!(bus_write(&mut device, 0x8000, 0x1111), 2);
    assert_eq!(bus_write(&mut device, 0x7000, 0x1111), 1);
    assert_eq!(
        (device.vram[0], device.sprite_table[0]),
        (0, 0),
        "neither was written"
    );
    step_n(&mut device, CYCLES_PER_LINE);
    assert_ne!(device.line, line);
    assert_eq!(bus_write(&mut device, 0x8000, 0x2222), 2);
    assert_eq!(device.vram[0], 0x2222);

    // And clearing GD in the middle of a line leaves the memory open until the line ends
    device.write_address(0x0000, 0x0078);
    assert_eq!(bus_write(&mut device, 0x8001, 0x3333), 2);
    assert_eq!(device.vram[1], 0x3333);
    step_n(&mut device, CYCLES_PER_LINE);
    assert_eq!(bus_write(&mut device, 0x8001, 0x4444), 2);
    assert_eq!(device.vram[1], 0x3333);
}

#[test]
fn an_access_is_decided_at_its_first_cycle() {
    // Begun on the last cycle of line 223, a write is ignored although its second cycle is in line 224
    let mut device = drawing_device();
    step_n(&mut device, 224 * CYCLES_PER_LINE - 1000 - 1);
    assert_eq!(device.line, 223);
    assert_eq!(bus_write(&mut device, 0x8000, 0x9999), 2);
    assert_eq!(device.line, 224);
    assert_eq!(device.vram[0], 0, "the write was ignored");
}

#[test]
fn a_reset_abandons_an_access_in_progress() {
    let mut device = new_headless_video_device(Region::Ntsc);
    let write = BusAssertions {
        address: 0x8000,
        data: 0x7777,
        op: peripheral_bus::device::BusOperation::Write,
        bus_access_strobe: true,
        ..BusAssertions::default()
    };
    let first = device.poll(write, true);
    assert!(!first.bus_acknowledge && first.device_was_activated);
    let _ = device.poll(reset_signal(), false);
    let after = device.poll(BusAssertions::default(), false);
    assert!(!after.bus_acknowledge, "nothing is left to answer");
    assert_eq!(device.vram[0], 0);
}

#[test]
fn a_palette_offset_and_a_texel_that_pass_255_wrap_to_the_start_of_the_palette() {
    use crate::colour::palette_entry;
    assert_eq!(palette_entry(255, 1), Some(0));
    assert_eq!(palette_entry(254, 2), Some(0));
    assert_eq!(palette_entry(10, 3), Some(13));
    assert_eq!(palette_entry(10, 0), None, "transparent");
}

#[test]
fn the_first_line_of_the_picture_is_black_whatever_the_registers_hold() {
    let mut device = new_headless_video_device(Region::Ntsc);
    copy_palettes_to_vram(&mut device);
    copy_tiles_to_vram(&mut device);
    copy_tilemaps_to_vram(&mut device);
    device.ppu_registers.tilemap_addr = [0x8100, 0x8500, 0x8900, 0];
    device.ppu_registers.tile_addr = [0x9000, 0xA000, 0xB000, 0];
    for config in &mut device.ppu_registers.palette_config[..3] {
        *config = PaletteRegister::new().with_palette_size(PaletteSize::Sixteen);
    }
    // Mode 1 with the picture on: it is off at reset
    device.write_address(0x0000, 0x0078);
    // The device writes the picture into a buffer as it goes, so poll one whole frame
    for _ in 0..Region::Ntsc.cycles_per_frame() {
        let _ = step(&mut device);
    }
    let width = usize::from(WIDTH_PIXELS);
    let rows: Vec<&[u32]> = device.buffer.chunks(width).collect();
    assert_eq!(rows.len(), usize::from(HEIGHT_PIXELS));
    assert!(rows[0].iter().all(|pixel| *pixel == 0), "line 0 is black");
    // The picture is not black as a whole, or the check above would say nothing
    assert!(
        rows[1..]
            .iter()
            .any(|row| row.iter().any(|pixel| *pixel != 0)),
        "the lines after it are drawn"
    );
    // And line 1 is the first line of the picture that has the picture on it
    assert!(rows[1].iter().any(|pixel| *pixel != 0), "line 1 is drawn");
}

#[test]
fn test_video_line_timing() {
    let mut video_device = new_headless_video_device(Region::Ntsc);
    // Mode 1 with the picture on: it is off at reset
    video_device.write_address(0x0000, 0x0078);

    copy_palettes_to_vram(&mut video_device);
    copy_tiles_to_vram(&mut video_device);
    copy_tilemaps_to_vram(&mut video_device);

    video_device.ppu_registers.tilemap_addr[0] = 0x8100;
    video_device.ppu_registers.tilemap_addr[1] = 0x8500;
    video_device.ppu_registers.tilemap_addr[2] = 0x8900;
    video_device.ppu_registers.tile_addr[0] = 0x9000;
    video_device.ppu_registers.tile_addr[1] = 0xA000;
    video_device.ppu_registers.tile_addr[2] = 0xB000;
    video_device.ppu_registers.palette_config[0] = PaletteRegister::new()
        .with_palette_size(PaletteSize::Sixteen)
        .with_palette_offset(0);
    video_device.ppu_registers.palette_config[1] = PaletteRegister::new()
        .with_palette_size(PaletteSize::Sixteen)
        .with_palette_offset(0);
    video_device.ppu_registers.palette_config[2] = PaletteRegister::new()
        .with_palette_size(PaletteSize::Sixteen)
        .with_palette_offset(0);

    for line in 0..Region::Ntsc.lines_per_frame() {
        // Clocks are divided by two to turn master clocks into PPU clocks
        for clock in 0..video_device.line_preamble_clocks / 2 {
            let assertions = video_device.poll(BusAssertions::default(), true);
            // Neither interrupt is enabled, so the device asserts none
            assert_eq!(assertions.interrupt_assertion, 0x0);
            // The VM paces itself to the display on this, not on the interrupt line.
            assert_eq!(assertions.frame_complete, line == 0 && clock == 0);
            assert_eq!(video_device.state, RenderStateMachine::FrontPorch);
        }
        for clock in 0..video_device.line_visible_clocks / 2 {
            let assertions = video_device.poll(BusAssertions::default(), true);
            assert_eq!(0x0, assertions.interrupt_assertion);
            let seq = clock % 8;
            let expected_state = match seq {
                // Two ppu/frame clocks for every call to poll() because the ppu runs at half the master clock rate
                // A pixel is output every 4 ppu clocks so 4 pixels every 16 clock cycle
                // So we have 16 ppu clocks to mux four pixels
                // A tile covers 8 pixels (in 8x8 mode) so
                0 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1), // Tilemap x incremented every 32 ppu/frame clocks
                1 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg2),
                2 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg3),
                3 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg4),
                4 => RenderStateMachine::FetchTile(Backgrounds::Bg1),
                5 => RenderStateMachine::FetchTile(Backgrounds::Bg2),
                6 => RenderStateMachine::FetchTile(Backgrounds::Bg3),
                7 => RenderStateMachine::FetchTile(Backgrounds::Bg4),
                _ => panic!("seq out of range"),
            };
            assert_eq!(expected_state, video_device.state);
        }
        for _ in 0..video_device.line_postamble_clocks / 2 {
            let assertions = video_device.poll(BusAssertions::default(), true);
            assert_eq!(0x0, assertions.interrupt_assertion);
            assert_eq!(RenderStateMachine::BackPorch, video_device.state);
        }
    }

    let result = frame_png(&video_device);
    insta::assert_binary_snapshot!("last_frame.png", result);
}
