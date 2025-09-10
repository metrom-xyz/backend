pub mod amm_pool_liquidity;
pub mod amm_pool_net_swap_volume;
pub mod base;
pub mod gmx_v1_liquidity;

#[cfg(test)]
mod test {
    #[macro_export]
    macro_rules! timestamp {
        ($value:expr) => {
            chrono::DateTime::from_timestamp($value, 0)
                .unwrap()
                .naive_utc()
        };
    }
}
