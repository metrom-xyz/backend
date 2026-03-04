use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_data_sources::traits::DataSource;

pub mod amm_pool_liquidity;
pub mod amm_pool_net_swap_volume;
pub mod chateau;
pub mod gmx_v1_liquidity;
pub mod liquity_v2;
pub mod odyssey;

async fn enforce_data_source_ready(
    data_source: &dyn DataSource,
    to_timestamp: NaiveDateTime,
    r#type: &str,
    brand: &String,
) -> anyhow::Result<()> {
    if !data_source.ready(to_timestamp).await.with_context(|| {
        format!("Could not determine ready state for {type} data source for brand {brand}")
    })? {
        anyhow::bail!("{type} data source for brand {brand} is not ready",);
    }

    Ok(())
}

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
