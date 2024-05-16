use std::ops::{AddAssign, MulAssign};

use diesel::data_types::PgNumeric;
use num::{bigint::Sign, FromPrimitive, Integer, ToPrimitive};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum SignedIntegerToPgNumericError {
    #[error("Cannot convert 10000 to integer")]
    BaseToInteger,
    #[error("Cannot convert remainder of 10000 division to i16")]
    RemainderToI16,
}

pub fn signed_integer_to_pg_numeric<I: Integer + ToPrimitive + FromPrimitive>(
    sign: Sign,
    mut int: I,
) -> Result<PgNumeric, SignedIntegerToPgNumericError> {
    let mut digits = vec![];
    while !int.is_zero() {
        let (quotient, remainder) =
            int.div_rem(&I::from_u16(10_000).ok_or(SignedIntegerToPgNumericError::BaseToInteger)?);
        digits.push(
            remainder
                .to_i16()
                .ok_or(SignedIntegerToPgNumericError::RemainderToI16)?
                .abs(),
        );
        int = quotient;
    }

    let scale = 0; // we're dealing with integers
    let weight = digits.len() as i16 - 1;

    let pg_numeric = match sign {
        Sign::Plus | Sign::NoSign => PgNumeric::Positive {
            weight,
            scale,
            digits,
        },
        Sign::Minus => PgNumeric::Negative {
            weight,
            scale,
            digits,
        },
    };

    Ok(pg_numeric)
}

#[derive(Error, Debug)]
pub enum PgNumericToSignedIntegerError {
    #[error("The given PgNumeric is NaN")]
    NaN,
    #[error("Cannot convert 10000 to integer")]
    BaseToInteger,
    #[error("Cannot convert digit {0} to integer")]
    DigitToInteger(i16),
    #[error("Cannot convert -1 to integer")]
    MinusOneToInteger,
}

pub fn pg_numeric_to_signed_integer<
    I: Integer + ToPrimitive + FromPrimitive + MulAssign + AddAssign + Clone,
>(
    pg_numeric: PgNumeric,
) -> Result<I, PgNumericToSignedIntegerError> {
    let (positive, digits) = match pg_numeric {
        PgNumeric::Positive {
            weight: _,
            scale: _,
            digits,
        } => (true, digits),
        PgNumeric::Negative {
            weight: _,
            scale: _,
            digits,
        } => (false, digits),
        PgNumeric::NaN => return Err(PgNumericToSignedIntegerError::NaN),
    };

    let base = I::from_u16(10000).ok_or(PgNumericToSignedIntegerError::BaseToInteger)?;

    let mut out = I::zero();
    for digit in digits.into_iter().rev() {
        out *= base.clone();
        out += I::from_i16(digit).ok_or(PgNumericToSignedIntegerError::DigitToInteger(digit))?;
    }

    if !positive {
        out *= I::from_i8(-1).ok_or(PgNumericToSignedIntegerError::MinusOneToInteger)?
    }

    Ok(out)
}
