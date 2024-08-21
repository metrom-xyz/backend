use metrom_commons::{
    traits::ToPrimitive,
    types::{BigDecimal, BigUint},
};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum HumanizeTokenAmountError {
    #[error("Could not convert humanized amount {0} to f64")]
    ToF64(BigDecimal),
}

pub fn humanize_token_amount(
    amount: BigUint,
    decimals: u32,
) -> Result<f64, HumanizeTokenAmountError> {
    let divider: BigDecimal = 10i64.pow(decimals).into();
    let amount: BigDecimal = amount.into();
    let amount = (amount / divider).with_scale(4);
    amount
        .clone()
        .to_f64()
        .ok_or(HumanizeTokenAmountError::ToF64(amount))
}
