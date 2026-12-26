use super::support::{
    dma_cycle_plan, dma_cycles, Machine, BACKWARD, DMAR, DMAT, DMAW, RESERVED_DMA_OPCODE,
};
use peripheral_bus::device::{BusAccessType, BusAssertions};
use peripheral_cpu::{
    coprocessors::processing_unit::definitions::ConditionFlags,
    registers::{set_sr_bit, StatusRegisterFields},
};

/// The figures the manual gives: 12 cycles for a zero-count command and for DMAT of up to two
/// words, and 594 cycles for DMAT of 255 words (appendix B).
#[test]
fn dma_cycle_counts_match_the_figures_in_the_manual() {
    assert_eq!(dma_cycles(DMAR, 0), 12);
    assert_eq!(dma_cycles(DMAR, 5), 12);
    assert_eq!(dma_cycles(DMAR, 6), 18);
    assert_eq!(dma_cycles(DMAT, 0), 12);
    assert_eq!(dma_cycles(DMAT, 1), 12);
    assert_eq!(dma_cycles(DMAT, 2), 12);
    assert_eq!(dma_cycles(DMAT, 3), 18);
    assert_eq!(dma_cycles(DMAT, 255), 594);
}

/// DMAT leaves one idle cycle between a chunk's reads and its writes and one between its writes
/// and the next chunk's reads, and none after the last write.
#[test]
fn copy_has_an_idle_cycle_at_every_change_between_reading_and_writing() {
    for (count, expected_idle) in [(1, 1), (7, 1), (8, 3), (14, 3), (15, 5), (255, 73)] {
        let idle = dma_cycle_plan(DMAT, count)
            .iter()
            .filter(|access| !**access)
            .count();
        assert_eq!(idle, expected_idle, "count {count}");
    }
    assert!(dma_cycle_plan(DMAR, 7).iter().all(|access| *access));
    assert!(dma_cycle_plan(DMAW, 7).iter().all(|access| *access));
}

#[test]
fn setup_accesses_padding_and_continuations_obey_the_documented_cycle_formula() {
    for (operation, counts) in [
        (DMAR, vec![0, 1, 5, 6, 7]),
        (DMAW, vec![0, 1, 5, 6, 7]),
        (DMAT, vec![0, 1, 3, 7, 8, 14, 15, 255]),
    ] {
        for count in counts {
            for register_call in [false, true] {
                let command = operation | count;
                let mut m = Machine::new(command, register_call);
                let plan = dma_cycle_plan(operation, usize::from(count));
                let accesses = plan.iter().filter(|access| **access).count();
                let elapsed = dma_cycles(operation, usize::from(count));
                // The closed form and the cycle-by-cycle plan are two statements of one rule.
                assert_eq!(elapsed, 6 + 6 * (plan.len() + 1).div_ceil(6));
                for cycle in 0..=elapsed {
                    let out = m.clock(BusAssertions::default(), false);
                    if cycle < 6 {
                        assert_eq!(out.bus_access_strobe, cycle < 2);
                    } else if cycle < elapsed {
                        assert!(!out.instruction_sync);
                        assert_eq!(
                            out.bus_access_strobe,
                            cycle >= 7 && plan.get(cycle - 7).copied().unwrap_or(false),
                            "operation={operation:04x} count={count} cycle={cycle}"
                        );
                        assert_eq!(m.cpu.registers.coprocessor_select_register, command);
                        if out.bus_access_strobe {
                            assert!(matches!(
                                out.bus_access_type,
                                BusAccessType::DmaReadBurst | BusAccessType::DmaWriteBurst
                            ));
                        }
                    } else {
                        assert!(out.instruction_sync);
                        assert!(out.bus_access_strobe);
                        assert_eq!(out.address, 0x0202);
                        assert_eq!(m.cpu.registers.coprocessor_select_register, 0);
                    }
                    assert_eq!(usize::from(m.cpu.phase), (cycle + 1) % 6);
                }
                assert_eq!(m.dma_accesses().len(), accesses);
            }
        }
    }
}

#[test]
fn skipped_dma_commands_use_only_the_call_slot_even_in_protected_mode() {
    for command in [
        (DMAR | 7),
        (DMAW | BACKWARD | 7),
        (DMAT | 255),
        (RESERVED_DMA_OPCODE | 1),
    ] {
        for register_call in [false, true] {
            let mut m = Machine::conditional(command, register_call, ConditionFlags::Never);
            set_sr_bit(StatusRegisterFields::ProtectedMode, &mut m.cpu.registers);
            let mut expected = m.cpu.registers;
            expected.pl = 0x0202;
            assert_eq!(m.run_to_resume(), 6);
            assert!(m.dma_accesses().is_empty());
            assert_eq!(m.cpu.registers, expected);
        }
    }
}
