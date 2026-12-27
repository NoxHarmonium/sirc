//! The instruction mnemonics that the assembler accepts.
//!
//! These are not the CPU's opcodes: `ADDI` can assemble to more than one of them, and `SHFT` and
//! `NOOP` have no opcode of their own.

use strum::{Display, IntoStaticStr, VariantArray};

/// Each variant is written in source as its name in upper case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, IntoStaticStr, VariantArray)]
#[strum(serialize_all = "UPPERCASE")]
pub enum Mnemonic {
    Copi,
    Copr,

    Dmar,
    Dmaw,
    Dmat,
    Mulu,
    Muls,
    Divu,
    Divs,

    Addi,
    Adci,
    Subi,
    Sbci,
    Andi,
    Orri,
    Xori,
    Cmni,
    Cnci,
    Cmpi,
    Cpci,
    Tsai,
    Tsoi,
    Tsxi,
    Shft,

    Addr,
    Adcr,
    Subr,
    Sbcr,
    Andr,
    Orrr,
    Xorr,
    Cmnr,
    Cncr,
    Cmpr,
    Cpcr,
    Tsar,
    Tsor,
    Tsxr,

    Bran,
    Brsr,

    Rets,
    Noop,

    Ldea,
    Ldel,
    Ljmp,
    Ljsr,

    Movi,
    Movr,

    Load,
    Stor,

    Excp,
    Wait,
    Rete,
    Rset,
    Etfr,
    Ettr,
}

impl Mnemonic {
    pub const ALL: &'static [Self] = Self::VARIANTS;

    /// How the mnemonic is written in source.
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}
