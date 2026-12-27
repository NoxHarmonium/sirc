use crate::{
    parsers::instruction::ImmediateType,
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

fn address_register_halves(address_register: &AddressRegisterName) -> (RegisterName, RegisterName) {
    match address_register {
        AddressRegisterName::LinkRegister => (RegisterName::Lh, RegisterName::Ll),
        AddressRegisterName::Address => (RegisterName::Ah, RegisterName::Al),
        AddressRegisterName::StackPointer => (RegisterName::Sh, RegisterName::Sl),
        AddressRegisterName::ProgramCounter => (RegisterName::Ph, RegisterName::Pl),
    }
}

fn direct_register_aliases_address_register(
    register: &RegisterName,
    address_register: &AddressRegisterName,
) -> bool {
    let (high_register, low_register) = address_register_halves(address_register);
    *register == high_register || *register == low_register
}

fn reject_aliased_address_register_write<'a>(
    input: &'a str,
    instruction: &str,
    details: &str,
) -> Result<(), nom::Err<ErrorTree<&'a str>>> {
    let error_string =
        format!("Aliased register writes are undefined for {instruction}: {details}");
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
pub fn operand_examples(tag: &str) -> &'static [&'static str] {
    match tag {
        "ADDI" | "ADCI" | "SUBI" | "SBCI" | "ANDI" | "ORRI" | "XORI" | "CMNI" | "CNCI" | "CMPI"
        | "CPCI" | "TSAI" | "TSOI" | "TSXI" => &["r1, #1", "r1, #1, LSL #1"],
        "SHFT" => &["r1, LSL #1", "r1, LSL r2"],
        "ADDR" | "ADCR" | "SUBR" | "SBCR" | "ANDR" | "ORRR" | "XORR" => &[
            "r1, r2",
            "r1, r2, LSL #1",
            "r1, r2, r3",
            "r1, r2, r3, LSL #1",
        ],
        "CMNR" | "CNCR" | "CMPR" | "CPCR" | "TSAR" | "TSOR" | "TSXR" => {
            &["r1, r2", "r1, r2, LSL #1"]
        }
        "BRAN" | "BRSR" => &["#2", "@label"],
        "COPI" => &["#1"],
        "COPR" => &["r1"],
        "DMAR" | "DMAW" => &["a, #1"],
        "DMAT" => &["a, l, #1"],
        "EXCP" => &["#64"],
        "ETFR" => &["#1", "a, #1", "r7, #1"],
        "ETTR" => &["#1", "#1, a", "#1, r7"],
        "LDEA" => &["a, (#1, s)", "a, (r1, s)", "a, -(#1, s)", "a, -(r1, s)"],
        "LDEL" => &["a, (#1, s)", "a, (r1, s)", "a, (#1, s)+", "a, (r1, s)+"],
        "LJMP" => &["a", "a, #1", "a, @label", "a, r1"],
        "LJSR" => &["a", "a, #1", "a, @label", "a, r1", "(#1, s)+", "(r1, s)+"],
        "LOAD" => &["r1, (#1, a)", "r1, (r2, a)", "r1, (#1, a)+", "r1, (r2, a)+"],
        "STOR" => &[
            "(#1, a), r1",
            "(r2, a), r1",
            "(r2, a), r1, LSL #1",
            "-(#1, a), r1",
            "-(r2, a), r1",
            "-(r2, a), r1, LSL #1",
        ],
        "MOVI" => &["r1, #1", "r1, @label"],
        "MOVR" => &["r1, r2"],
        _ => &[],
    }
}

fn invalid_operands<'a, O>(input: &'a str, tag: &str) -> Result<O, nom::Err<ErrorTree<&'a str>>> {
    let examples = operand_examples(tag);
    let error_string = if examples.is_empty() {
        format!("Invalid addressing mode for {tag}: it takes no operands")
    } else {
        let forms = examples.join(&format!("\n  {tag} "));
        format!("Invalid addressing mode for {tag}\nexpected a form like:\n  {tag} {forms}")
    };
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}
