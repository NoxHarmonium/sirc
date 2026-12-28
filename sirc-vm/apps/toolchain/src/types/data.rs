use super::numeric::{ConstantReference, NumericOperand};
use crate::types::object::RefType;
use crate::types::shared::NumberToken;
use serde::Serialize;

pub const DB_TOKEN: &str = ".DB";
pub const DW_TOKEN: &str = ".DW";
pub const DQ_TOKEN: &str = ".DQ";
/// Whether a string can hold this character, written directly or as an escape.
#[must_use]
pub const fn is_string_character(character: char) -> bool {
    matches!(character, ' '..='~' | '\n' | '\r' | '\t' | '\0')
}
/// A string with one character to a word, followed by a word of zero.
pub const STR_TOKEN: &str = ".STR";

pub const EQU_TOKEN: &str = ".EQU";

pub const DB_VALUE: u8 = 1;
pub const DW_VALUE: u8 = 2;
pub const DQ_VALUE: u8 = 4;

#[derive(Debug, Clone, Serialize)]
pub struct RefToken {
    pub name: String,
    pub ref_type: RefType,
}

#[derive(Debug, Clone, Serialize)]
pub enum DataType {
    Value(NumberToken),
    SymbolRef(RefToken),
    PlaceHolder(ConstantReference),
    /// A string literal. With `.DB` its characters are packed two to a word, and with `.STR` (the
    /// word size) they take a word each and a zero word follows.
    Text(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct DataToken {
    /// Where the directive starts, as the parser input length left there
    #[serde(skip)]
    pub input_length: usize,
    pub size_bytes: u8,
    pub value: DataType,
}

#[derive(Debug, Clone, Serialize)]
pub struct EquToken {
    pub placeholder_name: String,
    pub value: NumericOperand,
}
