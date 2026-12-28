use crate::printers::shared::{print_number_token, print_ref_token};
use crate::types::data::{
    DataToken, DataType, EquToken, DB_TOKEN, DB_VALUE, DQ_TOKEN, DQ_VALUE, DW_TOKEN, DW_VALUE,
    EQU_TOKEN, STR_TOKEN,
};
use crate::types::numeric::NumericOperand;

/// Puts a string back in quotes, with the escapes that the parser reads.
fn print_string(text: &str) -> String {
    let escaped: String = text
        .chars()
        .map(|character| match character {
            '\0' => "\\0".to_string(),
            _ => character.escape_default().to_string(),
        })
        .collect();
    // `escape_default` also escapes single quotes, which the assembler does not accept
    format!("\"{}\"", escaped.replace("\\'", "'"))
}

/// Prints the AST representation of a `DataToken` to a string
///
///```
/// use toolchain::printers::data::print_data_token;
/// use toolchain::types::data::{DataToken, DataType, RefToken};
/// use toolchain::types::object::{RefType, SymbolRef};
/// use toolchain::types::shared::{NumberToken, NumberType};
/// let printed = print_data_token(&DataToken {
///    input_length: 0,
///    size_bytes: 4,
///    value: DataType::SymbolRef(RefToken {
///        name: String::from("some_symbol"),
///        ref_type: RefType::FullAddress,
///    })
/// });
/// assert_eq!(String::from(".DQ @some_symbol"), printed);
/// ```
///
/// IB-5 (docs/reference/review/implementation-bugs.md): explicit `.r`/`.l`/`.u` ref-type
/// suffixes used to panic here, not just `FullAddress`.
///```
/// use toolchain::printers::data::print_data_token;
/// use toolchain::types::data::{DataToken, DataType, RefToken};
/// use toolchain::types::object::{RefType, SymbolRef};
/// use toolchain::types::shared::{NumberToken, NumberType};
/// let printed = print_data_token(&DataToken {
///    input_length: 0,
///    size_bytes: 2,
///    value: DataType::SymbolRef(RefToken {
///        name: String::from("some_symbol"),
///        ref_type: RefType::LowerWord,
///    })
/// });
/// assert_eq!(String::from(".DW @some_symbol.l"), printed);
/// ```
pub fn print_data_token(data_token: &DataToken) -> String {
    let token_string = match data_token.size_bytes {
        DW_VALUE if matches!(data_token.value, DataType::Text(_)) => STR_TOKEN,
        DB_VALUE => DB_TOKEN,
        DW_VALUE => DW_TOKEN,
        DQ_VALUE => DQ_TOKEN,
        _ => panic!(
            "Only 1 (byte), 2 (word) or 4 (quad) data sizes are supported. Got [{}]",
            data_token.size_bytes
        ),
    };

    let value_string = match &data_token.value {
        DataType::Value(value) => print_number_token(value),
        DataType::SymbolRef(ref_token) => print_ref_token(ref_token),
        DataType::PlaceHolder(placeholder_name) => format!("${}", placeholder_name.name),
        DataType::Text(text) => print_string(text),
    };

    format!("{token_string} {value_string}")
}

/// Prints the AST representation of an `EquToken` to a string
///
///```
/// use toolchain::printers::data::print_equ_token;
/// use toolchain::types::data::EquToken;
/// use toolchain::types::shared::{NumberToken, NumberType};
/// let printed = print_equ_token(&EquToken {
///    placeholder_name: String::from("FOO"),
///    value: NumberToken {
///        number_type: NumberType::Hex,
///        value: 0xCAFE
///    }.into()
/// });
/// assert_eq!(String::from(".EQU $FOO #0xCAFE"), printed);
/// ```
pub fn print_equ_token(equ_token: &EquToken) -> String {
    format!(
        "{EQU_TOKEN} ${} {}",
        equ_token.placeholder_name,
        match &equ_token.value {
            NumericOperand::Literal(number) => print_number_token(number),
            NumericOperand::Constant(reference) => format!("${}", reference.name),
        }
    )
}
