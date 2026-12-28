use crate::{
    parsers::{instruction::ImmediateType, mnemonic::Mnemonic},
    types::{
        numeric::{NumericField, NumericPlaceholder},
        shared::{NumberToken, NumberType},
    },
};
pub mod arithmetic_immediate;
pub mod arithmetic_register;
pub mod branching;
pub mod coprocessor;
pub mod coprocessor_meta;
pub mod exception;
pub mod ldea;
pub mod ldel;
pub mod ljmp;
pub mod ljsr;
pub mod load;
pub mod meta;
pub mod mov;
pub mod store;

use device_cpu::registers::{AddressRegisterName, RegisterName};
use nom::error::{ErrorKind, FromExternalError};
use nom_supreme::error::ErrorTree;

fn address_register_halves(address_register: AddressRegisterName) -> (RegisterName, RegisterName) {
    match address_register {
        AddressRegisterName::LinkRegister => (RegisterName::Lh, RegisterName::Ll),
        AddressRegisterName::Address => (RegisterName::Ah, RegisterName::Al),
        AddressRegisterName::StackPointer => (RegisterName::Sh, RegisterName::Sl),
        AddressRegisterName::ProgramCounter => (RegisterName::Ph, RegisterName::Pl),
    }
}

fn direct_register_aliases_address_register(
    register: RegisterName,
    address_register: AddressRegisterName,
) -> bool {
    let (high_register, low_register) = address_register_halves(address_register);
    register == high_register || register == low_register
}

fn reject_aliased_address_register_write<'a>(
    input: &'a str,
    mnemonic: Mnemonic,
    details: &str,
) -> Result<(), nom::Err<ErrorTree<&'a str>>> {
    let error_string = format!("Aliased register writes are undefined for {mnemonic}: {details}");
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}

/// Bind an immediate operand to its encoding field. Constants keep that field's
/// validation and original source context in the AST until object generation.
fn numeric_field<'a>(
    input: &'a str,
    operand: &ImmediateType,
    field: NumericField,
) -> Result<(u16, Vec<NumericPlaceholder>), nom::Err<ErrorTree<&'a str>>> {
    match operand {
        ImmediateType::PlaceHolder(reference) => {
            Ok((0, vec![NumericPlaceholder::new(reference.clone(), field)]))
        }
        ImmediateType::Value(value) => {
            let number = if matches!(field, NumericField::DmaRegisterCount) {
                NumberToken {
                    value: i32::from(value.cast_signed()).cast_unsigned(),
                    number_type: NumberType::SignedDecimal,
                }
            } else {
                NumberToken {
                    value: u32::from(*value),
                    number_type: NumberType::Hex,
                }
            };
            field
                .encode(&number)
                .map(|encoded| (encoded, Vec::new()))
                .map_err(|message| {
                    nom::Err::Failure(ErrorTree::from_external_error(
                        input,
                        ErrorKind::Verify,
                        message,
                    ))
                })
        }
        ImmediateType::SymbolRef(_) => Err(nom::Err::Failure(ErrorTree::from_external_error(
            input,
            ErrorKind::Verify,
            "Expected a number or named constant, not a label relocation",
        ))),
    }
}

/// One example of each operand form that an instruction accepts, without the mnemonic.
/// A test assembles every example, so this cannot drift from the parsers without failing.
pub fn operand_examples(mnemonic: Mnemonic) -> &'static [&'static str] {
    match mnemonic {
        Mnemonic::Addi
        | Mnemonic::Adci
        | Mnemonic::Subi
        | Mnemonic::Sbci
        | Mnemonic::Andi
        | Mnemonic::Orri
        | Mnemonic::Xori
        | Mnemonic::Cmni
        | Mnemonic::Cnci
        | Mnemonic::Cmpi
        | Mnemonic::Cpci
        | Mnemonic::Tsai
        | Mnemonic::Tsoi
        | Mnemonic::Tsxi => &["r1, #1", "r1, @label", "r1, #1, LSL #1"],
        Mnemonic::Shft => &["r1, LSL #1", "r1, LSL r2"],
        Mnemonic::Addr
        | Mnemonic::Adcr
        | Mnemonic::Subr
        | Mnemonic::Sbcr
        | Mnemonic::Andr
        | Mnemonic::Orrr
        | Mnemonic::Xorr => &[
            "r1, r2",
            "r1, r2, LSL #1",
            "r1, r2, r3",
            "r1, r2, r3, LSL #1",
        ],
        Mnemonic::Cmnr
        | Mnemonic::Cncr
        | Mnemonic::Cmpr
        | Mnemonic::Cpcr
        | Mnemonic::Tsar
        | Mnemonic::Tsor
        | Mnemonic::Tsxr => &["r1, r2", "r1, r2, LSL #1"],
        Mnemonic::Bran | Mnemonic::Brsr => &["#2", "@label"],
        Mnemonic::Copi => &["#1"],
        Mnemonic::Copr => &["r1"],
        Mnemonic::Dmar | Mnemonic::Dmaw => &["a, #1"],
        Mnemonic::Dmat => &["a, l, #1"],
        Mnemonic::Excp => &["#64"],
        Mnemonic::Etfr => &["#1", "a, #1", "r7, #1"],
        Mnemonic::Ettr => &["#1", "#1, a", "#1, r7"],
        Mnemonic::Ldea => &["a, (#1, s)", "a, (r1, s)", "a, -(#1, s)", "a, -(r1, s)"],
        Mnemonic::Ldel => &["a, (#1, s)", "a, (r1, s)", "a, (#1, s)+", "a, (r1, s)+"],
        Mnemonic::Ljmp => &["a", "a, #1", "a, @label", "a, r1"],
        Mnemonic::Ljsr => &["a", "a, #1", "a, @label", "a, r1", "(#1, s)+", "(r1, s)+"],
        Mnemonic::Load => &["r1, (#1, a)", "r1, (r2, a)", "r1, (#1, a)+", "r1, (r2, a)+"],
        Mnemonic::Stor => &[
            "(#1, a), r1",
            "(r2, a), r1",
            "(r2, a), r1, LSL #1",
            "-(#1, a), r1",
            "-(r2, a), r1",
            "-(r2, a), r1, LSL #1",
        ],
        Mnemonic::Movi => &["r1, #1", "r1, @label"],
        Mnemonic::Movr => &["r1, r2"],
        Mnemonic::Mulu
        | Mnemonic::Muls
        | Mnemonic::Divu
        | Mnemonic::Divs
        | Mnemonic::Wait
        | Mnemonic::Rete
        | Mnemonic::Rset
        | Mnemonic::Rets
        | Mnemonic::Noop => &[],
    }
}

fn invalid_operands<O>(input: &str, mnemonic: Mnemonic) -> Result<O, nom::Err<ErrorTree<&str>>> {
    let examples = operand_examples(mnemonic);
    let error_string = if examples.is_empty() {
        format!("Invalid addressing mode for {mnemonic}: it takes no operands")
    } else {
        let forms = examples.join(&format!("\n  {mnemonic} "));
        format!(
            "Invalid addressing mode for {mnemonic}\nexpected a form like:\n  {mnemonic} {forms}"
        )
    };
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}
