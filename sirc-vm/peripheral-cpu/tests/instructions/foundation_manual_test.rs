//! The register model and data representation chapters of the architecture reference (E1.13):
//! the 4-bit register numbers, and the 24-bit address an address register pair forms.

use peripheral_bus::BusPeripheral;
use peripheral_cpu::{
    coprocessors::processing_unit::definitions::{
        ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
    },
    registers::{AddressRegisterIndexing, RegisterIndexing, RegisterName, Registers},
};

use crate::instructions::common;

#[test]
fn the_register_numbers_are_those_of_the_manuals_encoding_table() {
    // Chapter 3, "Register Addressing".
    for (register, id) in [
        (RegisterName::R1, 0x0_u8),
        (RegisterName::R2, 0x1),
        (RegisterName::R3, 0x2),
        (RegisterName::R4, 0x3),
        (RegisterName::R5, 0x4),
        (RegisterName::R6, 0x5),
        (RegisterName::R7, 0x6),
        (RegisterName::Sr, 0x7),
        (RegisterName::Lh, 0x8),
        (RegisterName::Ll, 0x9),
        (RegisterName::Ah, 0xA),
        (RegisterName::Al, 0xB),
        (RegisterName::Sh, 0xC),
        (RegisterName::Sl, 0xD),
        (RegisterName::Ph, 0xE),
        (RegisterName::Pl, 0xF),
    ] {
        assert_eq!(register.to_register_index(), id, "{register:?}");
    }
}

#[test]
fn an_address_uses_the_low_byte_of_the_high_word_and_all_of_the_low_word() {
    // Chapter 3, "Address Register Pairs": bits 15-8 of the high register are not used for
    // addressing and are free for tags. The test machine's scratch memory is segment 0xFA.
    for tag in [0x00_u16, 0x01, 0xAB, 0xFF] {
        let load = InstructionData::Immediate(ImmediateInstructionData {
            op_code: Instruction::LoadRegisterFromIndirectImmediate,
            register: RegisterName::R1.to_register_index(),
            value: 4,
            condition_flag: ConditionFlags::Always,
            additional_flags: 1, // a
        });
        let (_, after) = common::run_instruction(
            &load,
            move |registers: &mut Registers, bus: &mut BusPeripheral| {
                bus.write_address(0x00FA_0104, 0xCAFE);
                registers
                    .set_address_register_at_index(1, (u32::from(tag << 8 | 0xFA) << 16) | 0x0100);
            },
            0xFACE_0000,
        );
        assert_eq!(after.registers.get_at_index(0), 0xCAFE, "tag {tag:#04x}");
        // The tag is still there afterwards: addressing does not strip it.
        assert_eq!(after.registers.ah, tag << 8 | 0xFA);
    }
}
