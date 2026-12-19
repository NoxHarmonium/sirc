pub use super::super::optional_machine::Machine;
use peripheral_bus::device::{BusAccessType, BusAssertions};
use peripheral_cpu::{
    coprocessors::{dma::DmaCoprocessor, processing_unit::definitions::ConditionFlags},
    CpuConfig,
};

// Raw ISA command encodings: default pair is a; magnitude is ORed in by tests.
// Keep these independent of the implementation to catch encoding regressions.
pub const DMAR: u16 = 0x2800;
pub const DMAW: u16 = 0x2900;
pub const DMAT: u16 = 0x2a00;
pub const BACKWARD: u16 = 0x0020;
pub const ADDRESS_PAIR_SHIFT: u16 = 6;
pub const RESERVED_PAIR: u16 = 0x00c0;
pub const RESERVED_DMA_OPCODE: u16 = 0x2b00;
pub const FAULT_LINK: usize = 6;
pub const FAULT_METADATA_LINK: usize = 7;
pub const LEVEL_FIVE_PIN: u8 = 0b1_0000;
pub const RETE: u16 = 0x1a00;
pub const TRACE_VECTOR: u32 = 0x0c;
pub const L5_CONFLICT_VECTOR: u32 = 0x0e;
pub const L5_VECTOR: u32 = 0x20;
pub const L1_VECTOR: u32 = 0xa0;

impl Machine {
    pub fn new(command: u16, register_call: bool) -> Self {
        Self::conditional(command, register_call, ConditionFlags::Always)
    }
    pub fn conditional(command: u16, register_call: bool, condition_flag: ConditionFlags) -> Self {
        Self::with_config(
            command,
            register_call,
            condition_flag,
            CpuConfig {
                optional_coprocessors: vec![Box::new(DmaCoprocessor::default())],
            },
        )
    }
    pub fn dma_accesses(&self) -> Vec<BusAssertions> {
        self.accesses
            .iter()
            .copied()
            .filter(|r| {
                matches!(
                    r.bus_access_type,
                    BusAccessType::DmaReadBurst | BusAccessType::DmaWriteBurst
                )
            })
            .collect()
    }
}

/// Words a DMAT buffers in r1..r7 per chunk.
pub const COPY_CHUNK_WORDS: usize = 7;

/// The cycles after the setup cycle of a DMA command, in order: `true` is a bus access and
/// `false` is a cycle with BAS deasserted. A change between reading and writing leaves one such
/// idle cycle, and none follows the last write. DMAR and DMAW never change direction.
pub fn dma_cycle_plan(operation: u16, count: usize) -> Vec<bool> {
    if operation != DMAT {
        return vec![true; count];
    }
    let mut plan = Vec::new();
    let mut remaining = count;
    while remaining > 0 {
        let chunk = remaining.min(COPY_CHUNK_WORDS);
        plan.extend(vec![true; chunk]);
        plan.push(false);
        plan.extend(vec![true; chunk]);
        remaining -= chunk;
        if remaining > 0 {
            plan.push(false);
        }
    }
    plan
}

/// Total cycles of a DMA command with no wait states, from the manual's closed forms
/// (reference manual, appendix B): `6 + 6 ceil((n + 1) / 6)` for DMAR and DMAW,
/// `6 + 6 ceil((2n + 2 ceil(n / 7)) / 6)` for DMAT. Includes the 6-cycle COPI slot. The manual
/// states the DMAT zero-count no-op separately: the setup cycle alone, so 12 cycles, where the
/// closed form would give 6.
pub fn dma_cycles(operation: u16, count: usize) -> usize {
    let accesses_and_idle = if operation == DMAT && count > 0 {
        2 * count + 2 * count.div_ceil(COPY_CHUNK_WORDS)
    } else {
        count + 1
    };
    6 + 6 * accesses_and_idle.div_ceil(6)
}
