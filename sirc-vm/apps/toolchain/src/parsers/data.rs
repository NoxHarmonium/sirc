use super::shared::{parse_constant_reference, parse_numeric_operand};
use crate::types::numeric::NumericOperand;
use nom::{
    branch::alt,
    character::complete::char,
    combinator::{cut, map},
    error::{ErrorKind, FromExternalError},
};
use nom_supreme::error::ErrorTree;
use nom_supreme::tag::complete::tag;
use nom_supreme::ParserExt;

use super::shared::{lexeme, parse_number, parse_placeholder, parse_symbol_reference, AsmResult};
use crate::types::data::{
    is_string_character, RefToken, DB_TOKEN, DB_VALUE, DQ_TOKEN, DQ_VALUE, DW_TOKEN, DW_VALUE,
    EQU_TOKEN, STR_TOKEN,
};
use crate::types::shared::Token;
use crate::types::{
    data::{DataToken, DataType, EquToken},
    object::RefType,
};

pub fn override_ref_token_type_if_implied(
    ref_token: &RefToken,
    override_ref_type: RefType,
) -> RefToken {
    match ref_token.ref_type {
        RefType::Implied => RefToken {
            name: ref_token.name.clone(),
            ref_type: override_ref_type,
        },
        _ => RefToken {
            name: ref_token.name.clone(),
            ref_type: ref_token.ref_type,
        },
    }
}

fn parse_data_type(i: &str) -> AsmResult<DataType> {
    alt((
        // TODO: Make sure that numbers are defined consistently in SIRC Asm
        // category=Toolchain
        // There should probably be a hash before the number here. (Also check .ORG)
        map(parse_number, DataType::Value).context("number"),
        map(parse_symbol_reference, |ref_token| {
            DataType::SymbolRef(ref_token)
        })
        .context("symbol reference"),
        map(parse_constant_reference, DataType::PlaceHolder).context("placeholder"),
    ))(i)
}

/// The character that a backslash followed by `code` stands for.
const fn unescape(code: char) -> Option<char> {
    match code {
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        '0' => Some('\0'),
        '\\' | '"' => Some(code),
        _ => None,
    }
}

fn string_error<'a, O>(input: &'a str, message: &str) -> AsmResult<'a, 'a, O> {
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Verify,
        message,
    )))
}

/// A string in double quotes, holding printable ASCII and escapes. It cannot span lines.
fn parse_string(i: &str) -> AsmResult<String> {
    let (body, _) = char('"')(i)?;
    let mut text = String::new();
    let mut characters = body.char_indices();
    while let Some((position, character)) = characters.next() {
        match character {
            '"' => return Ok((&body[position + 1..], text)),
            '\\' => match characters.next().and_then(|(_, code)| unescape(code)) {
                Some(escaped) => text.push(escaped),
                None => {
                    return string_error(
                        &body[position..],
                        r#"Unknown escape; use \n, \r, \t, \0, \\ or \""#,
                    )
                }
            },
            '\n' | '\r' => break,
            '\t' => return string_error(&body[position..], r"Write a tab in a string as \t"),
            _ if is_string_character(character) => text.push(character),
            _ => {
                return string_error(
                    &body[position..],
                    "A string can only hold printable ASCII characters and escapes",
                )
            }
        }
    }
    string_error(i, "This string has no closing quote")
}

fn parse_data_(i: &str) -> AsmResult<(u8, DataType)> {
    let (i, tag) = lexeme(alt((
        tag(DB_TOKEN),
        tag(DW_TOKEN),
        tag(DQ_TOKEN),
        tag(STR_TOKEN),
    )))(i)?;
    let text = |i| map(parse_string, DataType::Text)(i);
    let (rest, value) = match tag {
        STR_TOKEN => cut(text)(i)?,
        DB_TOKEN => alt((text, parse_data_type))(i)?,
        _ if i.starts_with('"') => return string_error(i, "Only .DB and .STR take a string"),
        _ => parse_data_type(i)?,
    };
    if tag == DB_TOKEN && matches!(&value, DataType::Text(text) if text.is_empty()) {
        return string_error(
            i,
            r#".DB requires at least one character. Use .STR "" for an empty, zero-terminated string."#,
        );
    }

    let i = rest;
    let size = match tag {
        DB_TOKEN => Ok(DB_VALUE),
        DW_TOKEN | STR_TOKEN => Ok(DW_VALUE),
        DQ_TOKEN => Ok(DQ_VALUE),
        _ => {
            let error_string = format!(
                "Only DB (byte), DW (word) or DQ (quad) data directives are supported. Got [{tag}]"
            );
            Err(nom::Err::Error(ErrorTree::from_external_error(
                i,
                ErrorKind::Fail,
                error_string.as_str(),
            )))
        }
    }?;

    Ok((i, (size, value)))
}

fn parse_data(i: &str) -> AsmResult<(u8, DataType)> {
    lexeme(parse_data_)(i)
}

fn parse_equ_(i: &str) -> AsmResult<(String, NumericOperand)> {
    let (i, _) = lexeme(tag(EQU_TOKEN))(i)?;
    let (i, placeholder_name) = parse_placeholder(i)?;
    let (i, value) = parse_numeric_operand(i)?;

    Ok((i, (placeholder_name, value)))
}

fn parse_equ(i: &str) -> AsmResult<(String, NumericOperand)> {
    lexeme(parse_equ_)(i)
}

pub fn parse_data_token_(i: &str) -> AsmResult<Token> {
    let input_length = i.len();
    let (i, (size_bytes, value)) = parse_data(i)?;

    let override_value = if let DataType::SymbolRef(ref_token) = value {
        DataType::SymbolRef(override_ref_token_type_if_implied(
            &ref_token,
            RefType::FullAddress,
        ))
    } else {
        value
    };

    Ok((
        i,
        Token::Data(DataToken {
            input_length,
            size_bytes,
            value: override_value,
        }),
    ))
}

pub fn parse_data_token(i: &str) -> AsmResult<Token> {
    lexeme(parse_data_token_)(i)
}

pub fn parse_equ_token_(i: &str) -> AsmResult<Token> {
    let (i, (placeholder_name, value)) = parse_equ(i)?;

    Ok((
        i,
        Token::Equ(EquToken {
            placeholder_name,
            value,
        }),
    ))
}

pub fn parse_equ_token(i: &str) -> AsmResult<Token> {
    lexeme(parse_equ_token_)(i)
}
