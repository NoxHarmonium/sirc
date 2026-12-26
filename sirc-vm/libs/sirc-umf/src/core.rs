//! Clock-accurate behavioural model of SIRCAS, independent of the SIRC bus.
//!
//! One call to [`Sircas::clock`] is one `CLKI` cycle. Everything that the draft specification
//! calls provisional or open is resolved here by an explicit, documented choice, so that the
//! tests and study programs have something deterministic to measure. Each choice is listed in
//! `docs/audio/STATUS.md` in sirc-manuals.

use crate::filter::{FilterMode, SvfConfig, SvfFixed};
use crate::{
    CLKI_PER_FRAME, ENVELOPE_PERIOD, NUM_CHANNELS, NUM_EFFECTS, RAM_WORDS, SCHEDULE_CLOCKS,
    SLOT_CLOCKS,
};

// ---------------------------------------------------------------------------------------------
// Policy: the choices the draft leaves open, switchable so the studies can compare them.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinePolicy {
    /// `SPI = (entry << octave) + FINE` (the draft's literal reading: raw units on the final SPI).
    AfterOctaveShift,
    /// `SPI = (entry + FINE) << octave` (detune scales with the octave).
    BeforeOctaveShift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PitchModLaw {
    /// `delta = M << (S + 4)` raw 16.16 units (the draft).
    Additive,
    /// `delta = SPI * M * 2^S / 2^16` (depth is a constant fraction of the pitch).
    Proportional,
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub fine: FinePolicy,
    pub pitch_mod: PitchModLaw,
    pub filter: SvfConfig,
    /// Skip the instrument reload when a `NOTE` uses the instrument already loaded.
    pub instrument_cache: bool,
    /// Keep every captured output frame (needed for rendering; costs memory).
    pub capture: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            fine: FinePolicy::AfterOctaveShift,
            pitch_mod: PitchModLaw::Additive,
            filter: SvfConfig::SPEC,
            instrument_cache: true,
            capture: false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Register map
// ---------------------------------------------------------------------------------------------

pub mod reg {
    pub const CONFIG: u16 = 0x0000;
    pub const STATUS: u16 = 0x0001;
    pub const STATUSCLR: u16 = 0x0002;
    pub const SEQ_PERIOD: u16 = 0x0003;
    pub const SEQ_DONE: u16 = 0x0004;
    pub const SEQ_INT_EN: u16 = 0x0005;
    pub const INSTR_BASE: u16 = 0x0006;
    pub const MASTER_VOL: u16 = 0x0007;
    pub const FILTER_CONFIG: u16 = 0x0008;
    pub const FILTER_CUTOFF: u16 = 0x0009;
    pub const FILTER_RESONANCE: u16 = 0x000A;
    pub const FILTER_VOL_PAN: u16 = 0x000B;
    /// Bit `n` mutes voice `n`: it adds nothing to the dry mix or the filter input.
    pub const VOICE_MUTE: u16 = 0x000C;
    pub const CH_BASE: u16 = 0x0010;
    pub const CH_CONTROL: u16 = 0;
    pub const CH_VOLUME_PAN: u16 = 1;
    pub const CH_MOD_ROUTE: u16 = 2;
    pub const CH_INSTR: u16 = 3;
    pub const CH_FINE: u16 = 4;
    pub const CH_PORTA_RATE: u16 = 5;
    pub const CH_COMMAND: u16 = 6;
    pub const CH_SEQ_PC: u16 = 7;

    #[must_use]
    pub const fn ch(channel: usize, offset: u16) -> u16 {
        CH_BASE + ((channel as u16) << 4) + offset
    }

    /// Effect channel register blocks: channel `n` is at `SFX_BASE + 16 n`.
    pub const SFX_BASE: u16 = 0x0070;
    pub const SFX_SAMPLE_START: u16 = 0;
    pub const SFX_SAMPLE_LENGTH: u16 = 1;
    pub const SFX_STEP_HI: u16 = 2;
    pub const SFX_STEP_LO: u16 = 3;
    pub const SFX_VOLUME_PAN: u16 = 4;
    pub const SFX_COMMAND: u16 = 5;
    pub const SFX_STATUS: u16 = 6;
    pub const SFX_PLAY: u16 = 1 << 15;
    pub const SFX_STOP: u16 = 1 << 14;
    pub const SFX_ACTIVE: u16 = 1 << 15;

    #[must_use]
    pub const fn sfx(channel: usize, offset: u16) -> u16 {
        SFX_BASE + ((channel as u16) << 4) + offset
    }

    pub const CONTROL_SEQ_EN: u16 = 1 << 15;
    pub const CONTROL_MOD_MODE: u16 = 1 << 14;
    pub const CONTROL_FILTER_EN: u16 = 1 << 13;
    pub const CONTROL_PORTA_EN: u16 = 1 << 12;
    pub const STATUS_VERSION: u16 = 1;
    pub const STATUS_SEQ_IRQ: u16 = 1 << 4;
    pub const STATUS_MEM_OVERRUN: u16 = 1 << 5;
}

/// Modulation destinations (`MOD_ROUTE[15:13]`).
pub mod moddest {
    pub const OFF: u16 = 0;
    pub const PITCH: u16 = 1;
    pub const VOLUME: u16 = 2;
    pub const PAN: u16 = 3;
    pub const FILTER_CUTOFF: u16 = 4;
    pub const MASTER_VOLUME: u16 = 5;
    pub const FILTER_PAN: u16 = 6;
}

/// Encode a `MOD_ROUTE` register value.
#[must_use]
pub fn mod_route(dest: u16, channel: u16, shift: i8, invert: bool) -> u16 {
    (dest << 13) | ((channel & 7) << 10) | (((shift as u16) & 0xF) << 6) | (u16::from(invert) << 5)
}

// ---------------------------------------------------------------------------------------------
// Internal state
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EnvPhase {
    #[default]
    Off,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug, Default)]
struct InstrData {
    start: u16,
    len: u16,
    loop_start: u16,
    spit: u16,
    attack: u8,
    decay: u8,
    sustain: u8,
    release: u8,
    loop_en: bool,
}

#[derive(Clone, Copy, Debug)]
enum LoadKind {
    Full,
    PitchOnly,
}

#[derive(Clone, Copy, Debug)]
struct Load {
    kind: LoadKind,
    /// `INSTR_BASE` when the load began: a write to it is taken the next time a voice loads an
    /// instrument, not part way through one.
    base: u16,
    /// The note came from a write to `COMMAND`, not from a sequence. Until it is applied it is
    /// still the voice's waiting command, and a later write replaces it.
    direct: bool,
    note: u8,
    instr: u8,
    idx: u8,
    words: [u16; 7],
    spit: [u16; 2],
}

#[derive(Clone, Copy, Debug)]
enum Ctl {
    Idle,
    Fetch,
    Load(Load),
}

#[derive(Clone, Debug)]
struct Channel {
    // CPU-visible registers.
    control: u16,
    volume: u8,
    pan: u8,
    mod_route: u16,
    instr: u8,
    fine: i16,
    porta_rate: u16,
    pc: u16,
    // Sequencer.
    halted: bool,
    wait: u16,
    end_count: u8,
    budget: u8,
    ctl: Ctl,
    cmd_pending: Option<u16>,
    tick_clk: u64,
    // Loaded instrument and playback.
    loaded: InstrData,
    loaded_index: Option<u8>,
    playing: bool,
    spa: u32,
    spi_current: u32,
    spi_target: u32,
    // Envelope.
    env_level: u16,
    env_phase: EnvPhase,
    gain_dirty: bool,
    // PCM fetch pipeline.
    cache: Option<(u16, u16)>,
    pcm_job: Option<(u16, bool)>,
    cur_byte: i8,
    cur_valid: bool,
}

impl Channel {
    fn new() -> Self {
        Self {
            control: 0,
            volume: 0,
            pan: 128,
            mod_route: 0,
            instr: 0,
            fine: 0,
            porta_rate: 0,
            pc: 0x8000,
            halted: false,
            wait: 0,
            end_count: 0,
            budget: 0,
            ctl: Ctl::Idle,
            cmd_pending: None,
            tick_clk: 0,
            loaded: InstrData::default(),
            loaded_index: None,
            playing: false,
            spa: 0,
            spi_current: 0,
            spi_target: 0,
            env_level: 0,
            env_phase: EnvPhase::Off,
            gain_dirty: false,
            cache: None,
            pcm_job: None,
            cur_byte: 0,
            cur_valid: false,
        }
    }
    const fn seq_en(&self) -> bool {
        self.control & reg::CONTROL_SEQ_EN != 0
    }
    const fn mod_mode(&self) -> bool {
        self.control & reg::CONTROL_MOD_MODE != 0
    }
    const fn filter_en(&self) -> bool {
        self.control & reg::CONTROL_FILTER_EN != 0
    }
    const fn porta_en(&self) -> bool {
        self.control & reg::CONTROL_PORTA_EN != 0
    }
}

/// One effect channel: a raw one-shot sample added to the mix.
#[derive(Clone, Debug, Default)]
struct Effect {
    // CPU-visible registers.
    start: u16,
    len: u16,
    step: u32,
    volume: u8,
    pan: u8,
    // State.
    /// A `PLAY` has been accepted and takes effect at the next frame boundary.
    pending: bool,
    /// The clock the `PLAY` was written at. One written in the cycle that starts a period belongs
    /// to that period, so the boundary of that same cycle does not start it.
    pending_clk: u64,
    running: bool,
    spa: u64,
    cache: Option<(u16, u16)>,
    pcm_job: Option<(u16, bool)>,
    cur_byte: i8,
    cur_valid: bool,
    /// The last byte has been mixed and is being sent to the converter in this period.
    in_flight: bool,
}

impl Effect {
    /// `ACTIVE`: from an accepted `PLAY` until the last output sample of the effect.
    const fn active(&self) -> bool {
        self.pending || self.running || self.pcm_job.is_some() || self.cur_valid || self.in_flight
    }
}

/// Modulation contributions in force for the current frame (one frame behind their sources).
#[derive(Clone, Copy, Debug, Default)]
struct ModApply {
    pitch: [i32; NUM_CHANNELS],
    volume: [i32; NUM_CHANNELS],
    pan: [i32; NUM_CHANNELS],
    cutoff: i32,
    master: i32,
    filter_pan: i32,
}

/// Counters the studies read out.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub frames: u64,
    pub pcm_reads: u64,
    pub ctl_reads: u64,
    pub idle_audio_slots: u64,
    pub cpu_transactions: u64,
    /// PCM fetches that had not completed at the frame boundary.
    pub pcm_misses: u64,
    /// Sequencer ticks dropped because the channel was still busy with the previous tick.
    pub dropped_ticks: u64,
    pub overruns: u64,
    pub dsp_clocks_max: u32,
    pub dsp_clocks_last: u32,
    pub dsp_overruns: u64,
    /// Longest time from a sequencer tick to a `NOTE` taking effect, in CLKI cycles.
    pub note_latency_max_clocks: u64,
    pub max_audio_slots_in_frame: u32,
    pub filter_saturations: u64,
}

/// A request from the CPU-facing port.
#[derive(Clone, Copy, Debug)]
pub struct CpuReq {
    pub write: bool,
    /// RAM word index, `0..0x8000`.
    pub word: u16,
    pub data: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ChannelSnapshot {
    pub env_level: u16,
    pub env_phase: EnvPhase,
    pub spi: u32,
    pub spi_target: u32,
    pub spa: u32,
    pub pc: u16,
    pub halted: bool,
    pub playing: bool,
    pub wait: u16,
    pub end_count: u8,
}

pub struct Sircas {
    pub policy: Policy,
    ram: Vec<u16>,
    chans: Vec<Channel>,
    fx: Vec<Effect>,
    /// `VOICE_MUTE`: bit `n` silences voice `n` in the mix (it still runs).
    voice_mute: u8,
    clk: u64,
    frame: u64,
    rr: usize,
    // Global registers.
    audio_en: bool,
    seq_period: u16,
    seq_counter: u32,
    /// `SEQ_PERIOD` has been written since the last sample boundary. That boundary ends the sample
    /// period the write was made in, a partial one, so it does not count towards the first tick,
    /// which is a full period after the write.
    seq_restarted: bool,
    seq_done: u8,
    seq_int_en: u8,
    instr_base: u16,
    master_vol: u8,
    filter_cfg: u16,
    filter_cutoff: u8,
    filter_res: u8,
    filter_vol: u8,
    filter_pan: u8,
    mem_overrun: bool,
    // Filter and modulation.
    svf: SvfFixed,
    mod_apply: ModApply,
    /// The boundary of the current cycle has been run early, by a read.
    boundary_ran: bool,
    // CPU port.
    cpu_pending: Option<CpuReq>,
    cpu_inflight: Option<(u64, u16)>,
    cpu_result: Option<u16>,
    // Output.
    audio_slots_this_frame: u32,
    out_latch: (i16, i16),
    /// What `out_latch` was made from, so that a `STOP` can take an effect out of the sample that was
    /// mixed before it: the sum before it saturates, what each effect added to it, and the master
    /// volume.
    latch_raw: (i64, i64),
    latch_fx: [(i64, i64); NUM_EFFECTS],
    latch_master: i64,
    pub last_out: (i16, i16),
    pub captured: Vec<(i16, i16)>,
    /// Output frames not yet taken by `drain_output`. Only kept while `streaming` is on, so a chip
    /// that nobody is listening to does not collect them without end.
    pending_out: Vec<(i16, i16)>,
    streaming: bool,
    pub stats: Stats,
}

fn xorshift(state: &mut u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

const fn sat_i(x: i64, bits: u32) -> i64 {
    let max = (1i64 << (bits - 1)) - 1;
    let min = -(1i64 << (bits - 1));
    if x > max {
        max
    } else if x < min {
        min
    } else {
        x
    }
}

/// `value << (shift)` for positive, arithmetic shift right for negative.
const fn shl_signed(value: i64, shift: i32) -> i64 {
    if shift >= 0 {
        value << shift
    } else {
        value >> -shift
    }
}

impl Sircas {
    #[must_use]
    pub fn new(policy: Policy) -> Self {
        // External SRAM is undefined at power-up: fill with noise so tests can't rely on zeros.
        let mut seed = 0x1234_5678u32;
        let mut s = Self::blank(policy);
        s.ram = (0..RAM_WORDS).map(|_| xorshift(&mut seed) as u16).collect();
        s
    }

    /// Reset everything except RAM (draft section 15).
    pub fn reset_registers(&mut self) {
        let policy = self.policy;
        let ram = std::mem::take(&mut self.ram);
        let captured = std::mem::take(&mut self.captured);
        let pending_out = std::mem::take(&mut self.pending_out);
        let streaming = self.streaming;
        *self = Self {
            ram,
            captured,
            pending_out,
            streaming,
            ..Self::blank(policy)
        };
    }

    fn blank(policy: Policy) -> Self {
        Self {
            policy,
            ram: Vec::new(),
            chans: (0..NUM_CHANNELS).map(|_| Channel::new()).collect(),
            fx: (0..NUM_EFFECTS).map(|_| Effect::default()).collect(),
            voice_mute: 0,
            clk: 0,
            frame: 0,
            rr: 0,
            audio_en: false,
            seq_period: 0,
            seq_counter: 0,
            seq_restarted: false,
            seq_done: 0,
            seq_int_en: 0,
            instr_base: 0x8000,
            master_vol: 255,
            filter_cfg: 0,
            filter_cutoff: 0,
            filter_res: 0,
            filter_vol: 0,
            filter_pan: 0,
            mem_overrun: false,
            svf: SvfFixed::new(policy.filter),
            mod_apply: ModApply::default(),
            boundary_ran: false,
            cpu_pending: None,
            cpu_inflight: None,
            cpu_result: None,
            audio_slots_this_frame: 0,
            out_latch: (0, 0),
            latch_raw: (0, 0),
            latch_fx: [(0, 0); NUM_EFFECTS],
            latch_master: 255,
            last_out: (0, 0),
            captured: Vec::new(),
            pending_out: Vec::new(),
            streaming: false,
            stats: Stats::default(),
        }
    }

    /// Starts or stops keeping the output frames for `drain_output`. Turning it off drops any not
    /// yet taken.
    pub fn set_streaming(&mut self, on: bool) {
        self.streaming = on;
        if !on {
            self.pending_out.clear();
        }
    }

    /// Takes the output frames made since the last call, in order, one for each sample period.
    pub fn drain_output(&mut self) -> std::vec::Drain<'_, (i16, i16)> {
        self.pending_out.drain(..)
    }

    // -----------------------------------------------------------------------------------------
    // Accessors
    // -----------------------------------------------------------------------------------------

    #[must_use]
    pub const fn clk(&self) -> u64 {
        self.clk
    }
    #[must_use]
    pub const fn frame(&self) -> u64 {
        self.frame
    }
    #[must_use]
    pub const fn mem_overrun(&self) -> bool {
        self.mem_overrun
    }
    /// Open-drain IRQ3 level (true = asserted).
    #[must_use]
    pub const fn irq3(&self) -> bool {
        (self.seq_done & self.seq_int_en) != 0
    }

    /// Whether `IRQ3` could be raised before the CPU next writes a register: an interrupt is enabled
    /// in `SEQ_INT_EN`, and a sequence is running or the sequencer tick that starts one is on. While
    /// this is false the level can only be changed by a register access, so a device that is not
    /// being accessed need not be clocked to get the line right.
    #[must_use]
    pub fn may_change_irq3(&self) -> bool {
        self.seq_int_en != 0
            && (self.seq_period != 0 || self.chans.iter().any(|c| !matches!(c.ctl, Ctl::Idle)))
    }

    /// Backdoor RAM access by 16-bit word index (no timing).
    #[must_use]
    pub fn ram_word(&self, index: usize) -> u16 {
        self.ram[index & 0x7FFF]
    }
    pub fn set_ram_word(&mut self, index: usize, value: u16) {
        self.ram[index & 0x7FFF] = value;
    }
    /// Backdoor byte write using the MSB-first packing of the draft (even byte offset = high byte).
    pub fn set_ram_byte(&mut self, byte_offset: usize, value: u8) {
        let w = &mut self.ram[(byte_offset >> 1) & 0x7FFF];
        if byte_offset & 1 == 0 {
            *w = (*w & 0x00FF) | (u16::from(value) << 8);
        } else {
            *w = (*w & 0xFF00) | u16::from(value);
        }
    }
    #[must_use]
    pub fn ram_image(&self) -> &[u16] {
        &self.ram
    }

    /// Modulation contributions currently in force (for tests).
    #[must_use]
    pub fn mod_pitch(&self, c: usize) -> i32 {
        self.mod_apply.pitch[c]
    }
    #[must_use]
    pub fn mod_volume(&self, c: usize) -> i32 {
        self.mod_apply.volume[c]
    }
    #[must_use]
    pub fn mod_cutoff(&self) -> i32 {
        self.mod_apply.cutoff
    }

    /// `SFX_STATUS.ACTIVE` of an effect channel.
    #[must_use]
    pub fn sfx_active(&self, e: usize) -> bool {
        self.fx[e].active()
    }

    #[must_use]
    pub fn snapshot(&self, c: usize) -> ChannelSnapshot {
        let ch = &self.chans[c];
        ChannelSnapshot {
            env_level: ch.env_level,
            env_phase: ch.env_phase,
            spi: ch.spi_current,
            spi_target: ch.spi_target,
            spa: ch.spa,
            pc: ch.pc,
            halted: ch.halted,
            playing: ch.playing,
            wait: ch.wait,
            end_count: ch.end_count,
        }
    }

    // -----------------------------------------------------------------------------------------
    // Register interface
    // -----------------------------------------------------------------------------------------

    /// A register read made by the CPU in the cycle that starts a sample period sees the device as
    /// that period finds it, so the boundary is run first. A write in that cycle is made before it.
    pub fn reg_read_now(&mut self, word: u16) -> u16 {
        self.run_boundary_early();
        self.reg_read(word)
    }

    #[must_use]
    pub fn reg_read(&self, word: u16) -> u16 {
        match word {
            reg::CONFIG => u16::from(self.audio_en) << 15,
            reg::STATUS => {
                reg::STATUS_VERSION
                    | if self.irq3() { reg::STATUS_SEQ_IRQ } else { 0 }
                    | if self.mem_overrun {
                        reg::STATUS_MEM_OVERRUN
                    } else {
                        0
                    }
            }
            reg::SEQ_PERIOD => self.seq_period,
            reg::SEQ_DONE => u16::from(self.seq_done),
            reg::SEQ_INT_EN => u16::from(self.seq_int_en),
            reg::INSTR_BASE => self.instr_base,
            reg::MASTER_VOL => u16::from(self.master_vol),
            reg::FILTER_CONFIG => self.filter_cfg,
            reg::FILTER_CUTOFF => u16::from(self.filter_cutoff),
            reg::FILTER_RESONANCE => u16::from(self.filter_res),
            reg::FILTER_VOL_PAN => (u16::from(self.filter_vol) << 8) | u16::from(self.filter_pan),
            reg::VOICE_MUTE => u16::from(self.voice_mute),
            0x0010..=0x006F => {
                let c = ((word - reg::CH_BASE) >> 4) as usize;
                let ch = &self.chans[c];
                match (word - reg::CH_BASE) & 0xF {
                    reg::CH_CONTROL => ch.control,
                    reg::CH_VOLUME_PAN => (u16::from(ch.volume) << 8) | u16::from(ch.pan),
                    reg::CH_MOD_ROUTE => ch.mod_route,
                    reg::CH_INSTR => u16::from(ch.instr),
                    reg::CH_FINE => ch.fine as u16,
                    reg::CH_PORTA_RATE => ch.porta_rate,
                    reg::CH_SEQ_PC => ch.pc,
                    _ => 0,
                }
            }
            0x0070..=0x008F => {
                let fx = &self.fx[((word - reg::SFX_BASE) >> 4) as usize];
                match (word - reg::SFX_BASE) & 0xF {
                    reg::SFX_SAMPLE_START => fx.start,
                    reg::SFX_SAMPLE_LENGTH => fx.len,
                    reg::SFX_STEP_HI => (fx.step >> 16) as u16,
                    reg::SFX_STEP_LO => fx.step as u16,
                    reg::SFX_VOLUME_PAN => (u16::from(fx.volume) << 8) | u16::from(fx.pan),
                    reg::SFX_STATUS if fx.active() => reg::SFX_ACTIVE,
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    /// Run the boundary of the current cycle now if it starts a period and has not run.
    fn run_boundary_early(&mut self) {
        // The first period starts the device: nothing is in flight for a write to wait behind.
        if self.clk > 0 && self.clk.is_multiple_of(u64::from(CLKI_PER_FRAME)) && !self.boundary_ran
        {
            self.frame_boundary();
            self.boundary_ran = true;
        }
    }

    /// Rebuild the sample waiting to be sent from the mix it was made of, after an effect's share
    /// of it has changed.
    fn remix_latch(&mut self) {
        let remix = |sum: i64| sat_i((sat_i(sum, 20) * self.latch_master) >> 8, 16) as i16;
        self.out_latch = (remix(self.latch_raw.0), remix(self.latch_raw.1));
    }

    fn sfx_write(&mut self, e: usize, offset: u16, value: u16) {
        // The sample and step are held while the channel is active, and it is idle from the start
        // of the period in which its last sample is sent, so a write to them in that cycle is made
        // after the boundary. (PLAY and STOP are made before it, which their own timing relies on.)
        if offset <= reg::SFX_STEP_LO {
            self.run_boundary_early();
        }
        let clk = self.clk;
        if offset == reg::SFX_VOLUME_PAN {
            // Used by the mix of the next period and heard in the second, as a voice's volume is
            // (sirc-manuals#34). A write in the cycle that starts a period is made in that period.
            self.run_boundary_early();
            self.fx[e].volume = (value >> 8) as u8;
            self.fx[e].pan = value as u8;
            return;
        }
        let fx = &mut self.fx[e];
        match offset {
            reg::SFX_COMMAND => {
                if value & reg::SFX_STOP != 0 {
                    // STOP wins over PLAY: the effect ends at the next output sample.
                    fx.pending = false;
                    fx.running = false;
                    fx.pcm_job = None;
                    fx.cur_valid = false;
                    fx.in_flight = false;
                    // The sample mixed at the start of the write's period is sent in the next one,
                    // and the effect is not heard from then. In the cycle that starts a period the
                    // boundary has not run, so the sample waiting is the write's own period's and
                    // stays: the next one is mixed without the effect.
                    if !self.clk.is_multiple_of(u64::from(CLKI_PER_FRAME)) {
                        let (left, right) = std::mem::take(&mut self.latch_fx[e]);
                        self.latch_raw.0 -= left;
                        self.latch_raw.1 -= right;
                        self.remix_latch();
                    }
                } else if value & reg::SFX_PLAY != 0 && fx.len != 0 && fx.step != 0 {
                    fx.pending = true;
                    fx.pending_clk = clk;
                }
            }
            // The sample and step are held while the effect is active.
            _ if fx.active() => {}
            reg::SFX_SAMPLE_START => fx.start = value,
            reg::SFX_SAMPLE_LENGTH => fx.len = value,
            reg::SFX_STEP_HI => fx.step = (fx.step & 0xFFFF) | (u32::from(value) << 16),
            reg::SFX_STEP_LO => fx.step = (fx.step & 0xFFFF_0000) | u32::from(value),
            _ => {}
        }
    }

    /// Registers the device uses from the next sample period. A write in the cycle that starts a
    /// period is made in that period, so the period's boundary runs before it.
    fn taken_next_period(word: u16) -> bool {
        matches!(
            word,
            reg::CONFIG
                | reg::MASTER_VOL
                | reg::VOICE_MUTE
                | reg::FILTER_CONFIG
                | reg::FILTER_CUTOFF
                | reg::FILTER_RESONANCE
                | reg::FILTER_VOL_PAN
        ) || (0x0010..=0x006F).contains(&word)
            && matches!(
                (word - reg::CH_BASE) & 0xF,
                reg::CH_VOLUME_PAN | reg::CH_MOD_ROUTE
            )
    }

    pub fn reg_write(&mut self, word: u16, value: u16) {
        // `SEQ_EN` is taken at the next tick, which is at a boundary the write can precede; the
        // other bits of `CONTROL` are taken with the period.
        let control_bits_change = (0x0010..=0x006F).contains(&word)
            && (word - reg::CH_BASE) & 0xF == reg::CH_CONTROL
            && (self.chans[((word - reg::CH_BASE) >> 4) as usize].control ^ value) & 0x7000 != 0;
        if control_bits_change {
            // `SEQ_EN` is stored before the boundary runs, and the rest of the register after
            let c = ((word - reg::CH_BASE) >> 4) as usize;
            let ch = &mut self.chans[c];
            ch.control = (ch.control & !reg::CONTROL_SEQ_EN) | (value & reg::CONTROL_SEQ_EN);
        }
        if Self::taken_next_period(word) || control_bits_change {
            self.run_boundary_early();
        }
        match word {
            reg::CONFIG => self.audio_en = value & 0x8000 != 0,
            reg::STATUSCLR => {
                if value & reg::STATUS_MEM_OVERRUN != 0 {
                    self.mem_overrun = false;
                }
            }
            reg::SEQ_PERIOD => {
                self.seq_period = value;
                self.seq_counter = 0;
                self.seq_restarted = true;
            }
            reg::SEQ_DONE => self.seq_done &= !(value as u8 & 0x3F),
            reg::SEQ_INT_EN => self.seq_int_en = value as u8 & 0x3F,
            reg::INSTR_BASE => self.instr_base = value,
            reg::MASTER_VOL => self.master_vol = value as u8,
            reg::FILTER_CONFIG => self.filter_cfg = value & 3,
            reg::FILTER_CUTOFF => self.filter_cutoff = value as u8,
            reg::FILTER_RESONANCE => self.filter_res = value as u8,
            reg::FILTER_VOL_PAN => {
                self.filter_vol = (value >> 8) as u8;
                self.filter_pan = value as u8;
            }
            reg::VOICE_MUTE => self.voice_mute = value as u8 & 0x3F,
            0x0010..=0x006F => {
                let c = ((word - reg::CH_BASE) >> 4) as usize;
                self.channel_write(c, (word - reg::CH_BASE) & 0xF, value);
            }
            0x0070..=0x008F => {
                let e = ((word - reg::SFX_BASE) >> 4) as usize;
                self.sfx_write(e, (word - reg::SFX_BASE) & 0xF, value);
            }
            _ => {}
        }
    }

    fn channel_write(&mut self, c: usize, offset: u16, value: u16) {
        let ch = &mut self.chans[c];
        match offset {
            reg::CH_CONTROL => ch.control = value & 0xF000,
            reg::CH_VOLUME_PAN => {
                ch.volume = (value >> 8) as u8;
                ch.pan = value as u8;
                ch.gain_dirty = true;
            }
            reg::CH_MOD_ROUTE => ch.mod_route = value & 0xFFE0,
            reg::CH_INSTR => {
                if !ch.seq_en() {
                    ch.instr = value as u8;
                }
            }
            reg::CH_FINE => {
                if !ch.seq_en() {
                    // Sign-extend from 13 bits.
                    ch.fine = ((value << 3) as i16) >> 3;
                }
            }
            reg::CH_PORTA_RATE => ch.porta_rate = value,
            reg::CH_COMMAND => {
                // A note number above 119 is invalid and the device ignores it: the write does not
                // replace the command that is waiting, or the note that is being read
                let invalid = value & 0x8000 != 0 && value & 0x7F > 119;
                if !ch.seq_en() && !invalid {
                    // One command is held for each voice: a later write replaces one that has not
                    // been applied yet, and that includes one whose instrument and pitch are still
                    // being read, which then never takes effect.
                    if matches!(ch.ctl, Ctl::Load(load) if load.direct) {
                        ch.ctl = Ctl::Idle;
                    }
                    ch.cmd_pending = Some(value);
                }
            }
            reg::CH_SEQ_PC => {
                // Restart: abort any in-flight fetch/load, clear WAIT, END counter and DONE.
                ch.pc = value | 0x8000;
                ch.wait = 0;
                ch.end_count = 0;
                ch.halted = false;
                ch.ctl = Ctl::Idle;
                self.seq_done &= !(1 << c);
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------------------------
    // CPU-facing RAM port
    // -----------------------------------------------------------------------------------------

    /// Queue a CPU RAM request. Returns false if one is already outstanding.
    pub fn cpu_request(&mut self, req: CpuReq) -> bool {
        if self.cpu_pending.is_some() || self.cpu_inflight.is_some() {
            return false;
        }
        self.cpu_pending = Some(req);
        true
    }

    /// Completed read data (or write acknowledge) if the current CPU transaction has finished.
    pub fn cpu_take_result(&mut self) -> Option<u16> {
        self.cpu_result.take()
    }

    // -----------------------------------------------------------------------------------------
    // Clocking
    // -----------------------------------------------------------------------------------------

    /// Advance one `CLKI` cycle.
    pub fn clock(&mut self) {
        let in_frame = (self.clk % u64::from(CLKI_PER_FRAME)) as u32;
        if in_frame == 0 && !self.boundary_ran {
            self.frame_boundary();
        }
        self.boundary_ran = false;
        let phase = (self.clk % u64::from(SCHEDULE_CLOCKS)) as u32;
        if phase.is_multiple_of(SLOT_CLOCKS) {
            let slot = phase / SLOT_CLOCKS;
            if slot == 0 {
                self.audio_slot();
            } else if let Some(req) = self.cpu_pending.take() {
                // Perform the access at slot start; BACK follows when the two clocks elapse.
                let data = if req.write {
                    self.ram[req.word as usize & 0x7FFF] = req.data;
                    0
                } else {
                    self.ram[req.word as usize & 0x7FFF]
                };
                self.stats.cpu_transactions += 1;
                self.cpu_inflight = Some((self.clk + u64::from(SLOT_CLOCKS), data));
            }
        }
        self.clk += 1;
        if let Some((done, data)) = self.cpu_inflight {
            if self.clk >= done {
                self.cpu_inflight = None;
                self.cpu_result = Some(data);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Audio-engine memory slot
    // -----------------------------------------------------------------------------------------

    fn audio_slot(&mut self) {
        for c in 0..NUM_CHANNELS {
            self.maybe_start_direct(c);
        }
        // PCM reads have strict priority.
        for c in 0..NUM_CHANNELS {
            if let Some((word, hi)) = self.chans[c].pcm_job.take() {
                let data = self.ram[word as usize & 0x7FFF];
                let ch = &mut self.chans[c];
                ch.cache = Some((word, data));
                ch.cur_byte = (if hi { data >> 8 } else { data & 0xFF }) as u8 as i8;
                ch.cur_valid = true;
                self.stats.pcm_reads += 1;
                self.audio_slots_this_frame += 1;
                return;
            }
        }
        for e in 0..NUM_EFFECTS {
            if let Some((word, hi)) = self.fx[e].pcm_job.take() {
                let data = self.ram[word as usize & 0x7FFF];
                let fx = &mut self.fx[e];
                fx.cache = Some((word, data));
                fx.cur_byte = (if hi { data >> 8 } else { data & 0xFF }) as u8 as i8;
                fx.cur_valid = true;
                self.stats.pcm_reads += 1;
                self.audio_slots_this_frame += 1;
                return;
            }
        }
        for i in 0..NUM_CHANNELS {
            let c = (self.rr + i) % NUM_CHANNELS;
            if !matches!(self.chans[c].ctl, Ctl::Idle) {
                self.rr = (c + 1) % NUM_CHANNELS;
                self.ctl_step(c);
                self.stats.ctl_reads += 1;
                self.audio_slots_this_frame += 1;
                return;
            }
        }
        self.stats.idle_audio_slots += 1;
    }

    fn cpu_word_to_ram(addr: u16) -> usize {
        (addr & 0x7FFF) as usize
    }

    fn maybe_start_direct(&mut self, c: usize) {
        let ch = &mut self.chans[c];
        if !matches!(ch.ctl, Ctl::Idle) {
            return;
        }
        if ch.seq_en() {
            ch.cmd_pending = None;
            return;
        }
        if let Some(cmd) = ch.cmd_pending.take() {
            ch.tick_clk = self.clk;
            if cmd & 0x8000 == 0 {
                self.stop_channel(c);
            } else {
                self.begin_note(c, (cmd & 0x7F) as u8, true);
            }
        }
    }

    fn stop_channel(&mut self, c: usize) {
        let ch = &mut self.chans[c];
        if ch.env_phase != EnvPhase::Off {
            ch.env_phase = EnvPhase::Release;
        }
    }

    fn begin_note(&mut self, c: usize, note: u8, direct: bool) {
        if note > 119 {
            return; // invalid note numbers are ignored
        }
        let cache = self.policy.instrument_cache;
        let base = self.instr_base;
        let ch = &mut self.chans[c];
        let same = ch.loaded_index == Some(ch.instr);
        let (kind, idx) = if same && cache {
            (LoadKind::PitchOnly, 7)
        } else {
            (LoadKind::Full, 0)
        };
        ch.ctl = Ctl::Load(Load {
            kind,
            base,
            direct,
            note,
            instr: ch.instr,
            idx,
            words: [0; 7],
            spit: [0; 2],
        });
    }

    /// Perform one RAM read on behalf of channel `c`'s control state machine.
    fn ctl_step(&mut self, c: usize) {
        match self.chans[c].ctl {
            Ctl::Idle => {}
            Ctl::Fetch => {
                let pc = self.chans[c].pc;
                let word = self.ram[Self::cpu_word_to_ram(pc)];
                let ch = &mut self.chans[c];
                ch.pc = 0x8000 | (pc.wrapping_add(1) & 0x7FFF);
                ch.budget = ch.budget.saturating_sub(1);
                self.exec(c, word);
            }
            Ctl::Load(mut l) => {
                if l.idx < 7 {
                    let addr = l
                        .base
                        .wrapping_add(u16::from(l.instr) * 8 + u16::from(l.idx));
                    l.words[l.idx as usize] = self.ram[Self::cpu_word_to_ram(addr)];
                    l.idx += 1;
                    self.chans[c].ctl = Ctl::Load(l);
                } else if l.idx == 9 {
                    // The commit that the last slot of the period had no room for
                    self.commit_note(c, &l);
                } else {
                    let spit = match l.kind {
                        LoadKind::Full => l.words[3],
                        LoadKind::PitchOnly => self.chans[c].loaded.spit,
                    };
                    let byte = u32::from(spit) + 4 * u32::from(l.note % 12);
                    let which = (l.idx - 7) as usize;
                    let word_index = ((byte >> 1) as usize + which) & 0x7FFF;
                    l.spit[which] = self.ram[word_index];
                    l.idx += 1;
                    // A retrigger reads byte 0 of its sample in an audio slot after it commits. In
                    // the last slot of a period there is none before the boundary, so the commit
                    // waits for the first slot of the next period and the byte is not lost. A
                    // glide reads nothing and commits at once.
                    let ch = &self.chans[c];
                    let glides = ch.porta_en()
                        && ch.loaded_index == Some(l.instr)
                        && ch.env_phase != EnvPhase::Off
                        && ch.playing;
                    let last_slot = !glides
                        && self.clk % u64::from(CLKI_PER_FRAME)
                            >= u64::from(CLKI_PER_FRAME - SCHEDULE_CLOCKS);
                    if l.idx == 9 && !last_slot {
                        self.commit_note(c, &l);
                    } else {
                        self.chans[c].ctl = Ctl::Load(l);
                    }
                }
            }
        }
    }

    fn after_instruction(&mut self, c: usize) {
        let ch = &mut self.chans[c];
        ch.ctl = if ch.budget > 0 && !ch.halted && ch.wait == 0 {
            Ctl::Fetch
        } else {
            Ctl::Idle
        };
    }

    fn exec(&mut self, c: usize, word: u16) {
        let op = word >> 13;
        let operand = word & 0x1FFF;
        match op {
            0 => {
                // NOTE: continue the instruction stream after the load completes.
                self.chans[c].ctl = Ctl::Idle;
                self.begin_note(c, (operand & 0x7F) as u8, false);
                if matches!(self.chans[c].ctl, Ctl::Idle) {
                    self.after_instruction(c);
                }
            }
            1 => {
                self.stop_channel(c);
                self.after_instruction(c);
            }
            2 => {
                self.chans[c].wait = operand;
                self.after_instruction(c);
            }
            3 => {
                self.chans[c].instr = operand as u8;
                self.after_instruction(c);
            }
            4 => {
                self.chans[c].fine = ((operand << 3) as i16) >> 3;
                self.after_instruction(c);
            }
            5 => {
                let disp = i32::from(((operand << 3) as i16) >> 3);
                let ch = &mut self.chans[c];
                ch.pc = 0x8000 | ((i32::from(ch.pc & 0x7FFF) + disp) & 0x7FFF) as u16;
                self.after_instruction(c);
            }
            6 => {
                let n = (operand & 0xFF) as u8;
                let ch = &mut self.chans[c];
                let mut halt = n == 0;
                if n != 0 {
                    ch.end_count = ch.end_count.saturating_add(1);
                    // Comparison rule used by the prototype: halt once the shared counter has
                    // reached (>=) the operand.
                    halt = ch.end_count >= n;
                }
                if halt {
                    ch.halted = true;
                    self.seq_done |= 1 << c;
                }
                self.after_instruction(c);
            }
            _ => self.after_instruction(c), // reserved opcode: no operation
        }
    }

    fn commit_note(&mut self, c: usize, l: &Load) {
        let clk = self.clk;
        let fine_policy = self.policy.fine;
        let ch = &mut self.chans[c];

        if let LoadKind::Full = l.kind {
            let w = l.words;
            ch.loaded = InstrData {
                start: w[0],
                len: w[1],
                loop_start: w[2],
                spit: w[3],
                attack: (w[4] >> 8) as u8,
                decay: w[4] as u8,
                sustain: (w[5] >> 8) as u8,
                release: w[5] as u8,
                loop_en: w[6] & 0x8000 != 0,
            };
        }
        let same_instrument = ch.loaded_index == Some(l.instr);
        ch.loaded_index = Some(l.instr);

        let entry = (u64::from(l.spit[0]) << 16) | u64::from(l.spit[1]);
        let oct = u32::from(l.note / 12);
        let fine = i64::from(ch.fine);
        let spi = match fine_policy {
            FinePolicy::AfterOctaveShift => (entry << oct) as i64 + fine,
            FinePolicy::BeforeOctaveShift => (entry as i64 + fine) << oct,
        };
        let spi = spi.clamp(0, i64::from(u32::MAX)) as u32;

        let sounding = ch.env_phase != EnvPhase::Off && ch.playing;
        let mut retriggered = false;
        if ch.porta_en() && same_instrument && sounding {
            ch.spi_target = spi; // glide: no retrigger
        } else {
            ch.spi_current = spi;
            ch.spi_target = spi;
            ch.spa = 0;
            ch.playing = ch.loaded.len != 0;
            ch.env_level = 0;
            ch.env_phase = EnvPhase::Attack;
            ch.gain_dirty = true;
            ch.cache = None;
            // The byte already fetched for the previous note is dropped, and byte 0 of the new
            // sample is read at once instead of at the next period, so that the output goes from
            // the old note straight to the new note's first byte with no silent sample between.
            ch.pcm_job = None;
            retriggered = true;
        }
        let latency = clk.saturating_sub(ch.tick_clk);
        if latency > self.stats.note_latency_max_clocks {
            self.stats.note_latency_max_clocks = latency;
        }
        if retriggered {
            self.advance_voice(c);
            // The first envelope step happens at note-on, so the sample is never played into a
            // silent envelope (otherwise up to 64 frames of attack transient would be lost).
            self.envelope_update(c);
        }
        // Continue the instruction stream.
        self.chans[c].ctl = Ctl::Idle;
        if self.chans[c].seq_en() {
            self.after_instruction(c);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Frame boundary: DSP, envelopes, tick, playback advance
    // -----------------------------------------------------------------------------------------

    fn frame_boundary(&mut self) {
        // Anything still outstanding at the boundary is a missed deadline.
        for c in 0..NUM_CHANNELS {
            if self.chans[c].pcm_job.take().is_some() {
                self.stats.pcm_misses += 1;
                self.mem_overrun = true;
                self.stats.overruns += 1;
            }
        }
        for e in 0..NUM_EFFECTS {
            if self.fx[e].pcm_job.take().is_some() {
                self.stats.pcm_misses += 1;
                self.mem_overrun = true;
                self.stats.overruns += 1;
            }
        }
        self.stats.max_audio_slots_in_frame = self
            .stats
            .max_audio_slots_in_frame
            .max(self.audio_slots_this_frame);
        self.audio_slots_this_frame = 0;

        if self.frame > 0 {
            self.dsp_frame();
        }
        self.frame += 1;
        self.stats.frames += 1;

        // Staggered envelope updates: channel c updates when (frame + c*64/6) % 64 == 0.
        for c in 0..NUM_CHANNELS {
            let phase = (c as u64 * u64::from(ENVELOPE_PERIOD)) / NUM_CHANNELS as u64;
            if (self.frame + phase).is_multiple_of(u64::from(ENVELOPE_PERIOD)) {
                self.envelope_update(c);
                self.portamento_step(c);
            }
        }

        // Global sequencer tick.
        if self.seq_period != 0 {
            if self.seq_restarted {
                self.seq_restarted = false;
            } else {
                self.seq_counter += 1;
            }
            if self.seq_counter >= u32::from(self.seq_period) {
                self.seq_counter = 0;
                self.fire_tick();
            }
        } else {
            self.seq_counter = 0;
            self.seq_restarted = false;
        }

        self.advance_playback();
        self.advance_effects();
    }

    /// Start pending effects, schedule each running effect's next byte and step its position.
    fn advance_effects(&mut self) {
        let now = self.clk;
        for fx in &mut self.fx {
            fx.cur_valid = false;
            if fx.pending && fx.pending_clk != now {
                fx.pending = false;
                fx.running = true;
                fx.spa = 0;
                fx.cache = None;
            }
            if !fx.running {
                continue;
            }
            let addr = fx.start.wrapping_add((fx.spa >> 16) as u16);
            let word = addr >> 1;
            let hi = addr & 1 == 0;
            match fx.cache {
                Some((w, data)) if w == word => {
                    fx.cur_byte = (if hi { data >> 8 } else { data & 0xFF }) as u8 as i8;
                    fx.cur_valid = true;
                }
                _ => fx.pcm_job = Some((word, hi)),
            }
            fx.spa += u64::from(fx.step);
            if (fx.spa >> 16) >= u64::from(fx.len) {
                fx.running = false;
            }
        }
    }

    fn fire_tick(&mut self) {
        let clk = self.clk;
        for c in 0..NUM_CHANNELS {
            let ch = &mut self.chans[c];
            if !ch.seq_en() || ch.halted {
                continue;
            }
            if !matches!(ch.ctl, Ctl::Idle) {
                // Previous tick's work has not finished: deadline missed.
                self.stats.dropped_ticks += 1;
                self.stats.overruns += 1;
                self.mem_overrun = true;
                continue;
            }
            if ch.wait > 0 {
                ch.wait -= 1;
                if ch.wait > 0 {
                    continue;
                }
            }
            ch.budget = 8;
            ch.tick_clk = clk;
            ch.ctl = Ctl::Fetch;
        }
    }

    /// Portamento runs on the channel's own envelope clock (every 64 frames, 2 ms), whatever the
    /// sequencer is doing. `PORTA_RATE` is raw 16.16 SPI units per update.
    fn portamento_step(&mut self, c: usize) {
        let ch = &mut self.chans[c];
        if ch.porta_rate != 0 && ch.spi_current != ch.spi_target {
            let rate = u32::from(ch.porta_rate);
            ch.spi_current = if ch.spi_current < ch.spi_target {
                ch.spi_current.saturating_add(rate).min(ch.spi_target)
            } else {
                ch.spi_current.saturating_sub(rate).max(ch.spi_target)
            };
        }
    }

    fn envelope_update(&mut self, c: usize) {
        let ch = &mut self.chans[c];
        let ins = ch.loaded;
        let sustain12 = (u16::from(ins.sustain) << 4) | (u16::from(ins.sustain) >> 4);
        let before = ch.env_level;
        match ch.env_phase {
            EnvPhase::Off | EnvPhase::Sustain => {}
            EnvPhase::Attack => {
                if ins.attack == 0 {
                    ch.env_level = 4095;
                    ch.env_phase = EnvPhase::Decay;
                } else {
                    ch.env_level = (ch.env_level + u16::from(ins.attack)).min(4095);
                    if ch.env_level == 4095 {
                        ch.env_phase = EnvPhase::Decay;
                    }
                }
            }
            EnvPhase::Decay => {
                let step = if ins.decay == 0 {
                    4095
                } else {
                    u16::from(ins.decay)
                };
                ch.env_level = ch.env_level.saturating_sub(step).max(sustain12);
                if ch.env_level <= sustain12 {
                    ch.env_phase = EnvPhase::Sustain;
                }
            }
            EnvPhase::Release => {
                let step = if ins.release == 0 {
                    4095
                } else {
                    u16::from(ins.release)
                };
                ch.env_level = ch.env_level.saturating_sub(step);
                if ch.env_level == 0 {
                    ch.env_phase = EnvPhase::Off;
                }
            }
        }
        if ch.env_level != before {
            ch.gain_dirty = true;
        }
    }

    fn advance_playback(&mut self) {
        for c in 0..NUM_CHANNELS {
            self.advance_voice(c);
        }
    }

    /// Queue the read of the voice's byte at its position and add the step to the position.
    fn advance_voice(&mut self, c: usize) {
        let pitch_delta = self.mod_apply.pitch[c];
        {
            let ch = &mut self.chans[c];
            ch.cur_valid = false;
            if !ch.playing {
                return;
            }
            let ins = ch.loaded;
            let pos = (ch.spa >> 16) as u16;
            let addr = ins.start.wrapping_add(pos);
            let word = addr >> 1;
            let hi = addr & 1 == 0;
            match ch.cache {
                Some((w, data)) if w == word => {
                    ch.cur_byte = (if hi { data >> 8 } else { data & 0xFF }) as u8 as i8;
                    ch.cur_valid = true;
                }
                _ => ch.pcm_job = Some((word, hi)),
            }
            let spi = i64::from(ch.spi_current) + i64::from(pitch_delta);
            let spi = spi.clamp(0, i64::from(u32::MAX)) as u32;
            // The sum keeps its carry (33 bits) for the end and loop tests; only the stored
            // position is 32 bits.
            let mut sum = u64::from(ch.spa) + u64::from(spi);
            if (sum >> 16) >= u64::from(ins.len) {
                if ins.loop_en && ins.len > ins.loop_start {
                    sum -= u64::from(ins.len - ins.loop_start) << 16;
                } else {
                    ch.playing = false;
                }
            }
            ch.spa = sum as u32;
        }
    }

    fn eff_vol(&self, c: usize) -> u8 {
        (i32::from(self.chans[c].volume) + self.mod_apply.volume[c]).clamp(0, 255) as u8
    }

    /// Compute one output frame from the PCM bytes fetched during the previous frame.
    fn dsp_frame(&mut self) {
        // Cycle accounting: a shift-add multiplier costs (coefficient bits + 2) clocks.
        let mul = |bits: u32| bits + 2;
        let mut cost = 0u32;

        let mut acc_l: i64 = 0;
        let mut acc_r: i64 = 0;
        let mut filter_in: i64 = 0;
        let mut mod_values = [0i64; NUM_CHANNELS];
        let mut gain_recomputes = 0u32;

        // A muted voice adds nothing to the dry mix or the filter input; it still runs, and a
        // modulation voice still steers its destination.
        let muted: [bool; NUM_CHANNELS] = std::array::from_fn(|c| self.voice_mute >> c & 1 != 0);

        for c in 0..NUM_CHANNELS {
            let vol = self.eff_vol(c);
            let ch = &mut self.chans[c];
            if ch.gain_dirty || self.mod_apply.volume[c] != 0 {
                gain_recomputes += 1;
                ch.gain_dirty = false;
            }
            let gain = (i64::from(ch.env_level) * i64::from(vol)) >> 8;
            let sample = if ch.cur_valid {
                ((i64::from(ch.cur_byte) << 8) * gain) >> 12
            } else {
                0
            };
            cost += mul(12);
            if ch.mod_mode() {
                mod_values[c] = sample;
            } else if muted[c] {
                // Silent in the mix.
            } else if ch.filter_en() {
                filter_in += sample;
            } else {
                let pan = (i32::from(ch.pan) + self.mod_apply.pan[c]).clamp(0, 255);
                let r = (sample * i64::from(pan)) >> 8;
                cost += mul(8);
                acc_r += r;
                acc_l += sample - r;
            }
        }
        cost += gain_recomputes * mul(8);

        // Effect channels: raw sample times volume, panned, added to the dry mix.
        let mut fx_added = [(0, 0); NUM_EFFECTS];
        for (e, fx) in self.fx.iter_mut().enumerate() {
            fx.in_flight = fx.cur_valid;
            if fx.cur_valid {
                let scaled = i64::from(fx.cur_byte) * i64::from(fx.volume);
                let r = (scaled * i64::from(fx.pan)) >> 8;
                acc_r += r;
                acc_l += scaled - r;
                fx_added[e] = (scaled - r, r);
                cost += mul(8) + mul(8);
            }
        }

        // Shared filter: runs every frame, muted or not.
        let frac = self.policy.filter.frac_bits;
        let cutoff = (i32::from(self.filter_cutoff) + self.mod_apply.cutoff).clamp(0, 255) as u8;
        let out = self.svf.step(filter_in << frac, cutoff, self.filter_res);
        self.stats.filter_saturations = self.svf.saturations;
        let sel = out.select(FilterMode::from_bits(self.filter_cfg)) >> frac;
        let sel = sat_i(sel, 20);
        let fvol = (sel * i64::from(self.filter_vol)) >> 8;
        let fpan = (i32::from(self.filter_pan) + self.mod_apply.filter_pan).clamp(0, 255);
        let fr = (fvol * i64::from(fpan)) >> 8;
        acc_r += fr;
        acc_l += fvol - fr;
        cost += 3 * mul(8) + mul(8) + mul(8);

        let raw = (acc_l, acc_r);
        acc_l = sat_i(acc_l, 20);
        acc_r = sat_i(acc_r, 20);

        let master = (i32::from(self.master_vol) + self.mod_apply.master).clamp(0, 255);
        let out_l = sat_i((acc_l * i64::from(master)) >> 8, 16) as i16;
        let out_r = sat_i((acc_r * i64::from(master)) >> 8, 16) as i16;
        cost += 2 * mul(8) + 2;

        self.stats.dsp_clocks_last = cost;
        self.stats.dsp_clocks_max = self.stats.dsp_clocks_max.max(cost);
        if cost > CLKI_PER_FRAME {
            self.stats.dsp_overruns += 1;
        }

        // Output: the frame computed now is serialised during the next frame.
        let emitted = if self.audio_en {
            self.out_latch
        } else {
            (0, 0)
        };
        self.last_out = emitted;
        if self.policy.capture {
            self.captured.push(emitted);
        }
        if self.streaming {
            self.pending_out.push(emitted);
        }
        self.out_latch = (out_l, out_r);
        self.latch_raw = raw;
        self.latch_fx = fx_added;
        self.latch_master = i64::from(master);

        self.compute_modulation(&mod_values);
    }

    /// Turn this frame's modulation-source values into the contributions applied to the next.
    fn compute_modulation(&mut self, values: &[i64; NUM_CHANNELS]) {
        let mut apply = ModApply::default();
        // Lowest numbered source wins each destination: iterate high to low and overwrite.
        let mut set = [[false; 8]; 8]; // [dest][channel or 0]
        for src in 0..NUM_CHANNELS {
            let ch = &self.chans[src];
            if !ch.mod_mode() {
                continue;
            }
            let route = ch.mod_route;
            let dest = route >> 13;
            let target = ((route >> 10) & 7) as usize;
            let s = i32::from((((route >> 6) & 0xF) as i16) << 12 >> 12);
            let invert = route & 0x20 != 0;
            if dest == moddest::OFF || dest > moddest::FILTER_PAN {
                continue;
            }
            let global = matches!(
                dest,
                moddest::FILTER_CUTOFF | moddest::MASTER_VOLUME | moddest::FILTER_PAN
            );
            let key_c = if global { 0 } else { target };
            if !global && key_c >= NUM_CHANNELS {
                continue;
            }
            if set[dest as usize][key_c] {
                continue;
            }
            set[dest as usize][key_c] = true;

            // Internal M is the 8-bit signed top of the scaled sample.
            let m = (values[src] >> 8).clamp(-128, 127);
            let m = if invert { -m } else { m };
            match dest {
                moddest::PITCH => {
                    let delta = match self.policy.pitch_mod {
                        PitchModLaw::Additive => shl_signed(m, s + 4),
                        PitchModLaw::Proportional => {
                            (i64::from(self.chans[key_c].spi_current) * m) >> (16 - s)
                        }
                    };
                    apply.pitch[key_c] = delta.clamp(-(1 << 30), 1 << 30) as i32;
                }
                moddest::VOLUME => apply.volume[key_c] = shl_signed(m, s) as i32,
                moddest::PAN => apply.pan[key_c] = shl_signed(m, s) as i32,
                moddest::FILTER_CUTOFF => {
                    apply.cutoff = shl_signed(m, s + 4).clamp(-1024, 1024) as i32
                }
                moddest::MASTER_VOLUME => apply.master = shl_signed(m, s) as i32,
                moddest::FILTER_PAN => apply.filter_pan = shl_signed(m, s) as i32,
                _ => {}
            }
        }
        self.mod_apply = apply;
    }
}
