//! The instruction mnemonics that the assembler accepts.
//!
//! These are not the CPU's opcodes: `ADDI` can assemble to more than one of them, and `SHFT` and
//! `NOOP` have no opcode of their own.

use std::fmt;

/// Defines the enum from one list, so that each variant is spelled once and `ALL` is complete.
macro_rules! mnemonics {
    ($($variant:ident = $spelling:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Mnemonic {
            $($variant),+
        }

        impl Mnemonic {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// How the mnemonic is written in source.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $spelling),+
                }
            }
        }
    };
}

mnemonics! {
    Addi = "ADDI", Adci = "ADCI", Subi = "SUBI", Sbci = "SBCI", Andi = "ANDI", Orri = "ORRI",
    Xori = "XORI", Cmni = "CMNI", Cnci = "CNCI", Cmpi = "CMPI", Cpci = "CPCI", Tsai = "TSAI",
    Tsoi = "TSOI", Tsxi = "TSXI", Shft = "SHFT",
    Addr = "ADDR", Adcr = "ADCR", Subr = "SUBR", Sbcr = "SBCR", Andr = "ANDR", Orrr = "ORRR",
    Xorr = "XORR", Cmnr = "CMNR", Cncr = "CNCR", Cmpr = "CMPR", Cpcr = "CPCR", Tsar = "TSAR",
    Tsor = "TSOR", Tsxr = "TSXR",
    Bran = "BRAN", Brsr = "BRSR",
    Copi = "COPI", Copr = "COPR",
    Dmar = "DMAR", Dmaw = "DMAW", Dmat = "DMAT", Mulu = "MULU", Muls = "MULS", Divu = "DIVU",
    Divs = "DIVS",
    Excp = "EXCP", Wait = "WAIT", Rete = "RETE", Rset = "RSET", Etfr = "ETFR", Ettr = "ETTR",
    Rets = "RETS", Noop = "NOOP",
    Ldea = "LDEA", Ldel = "LDEL", Ljmp = "LJMP", Ljsr = "LJSR", Load = "LOAD", Stor = "STOR",
    Movi = "MOVI", Movr = "MOVR",
}

impl fmt::Display for Mnemonic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}
