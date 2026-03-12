use metrom_commons::types::{
    address::{Address, B256Address},
    amm::Amm,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
    chain_type::ChainType,
    specification::{Distribution, KpiDistribution, KpiGoal, PriceRange, Specification, Weighting},
};

use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio_postgres::NoTls;

#[tokio::test]
async fn test_types_sql_serde() {
    let pg = Postgres::default().start().await.unwrap();

    let (client, connection) = tokio_postgres::connect(
        &format!(
            "postgres://postgres:postgres@{}:{}/postgres",
            pg.get_host().await.unwrap(),
            pg.get_host_port_ipv4(5432).await.unwrap(),
        ),
        NoTls,
    )
    .await
    .unwrap();

    tokio::spawn(async move {
        if let Err(e) = connection.await {
            eprintln!("connection error: {}", e);
        }
    });

    test_specification(&client).await;
    test_amm(&client).await;
    test_chain_type(&client).await;
    test_address(&client).await;
    test_amm_pool_liquidity_type(&client).await;
}

async fn test_specification(client: &tokio_postgres::Client) {
    // empty
    let value = Specification {
        whitelist: None,
        blacklist: None,
        price_range: None,
        weighting: None,
        distribution: None,
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // whitelist
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: None,
        price_range: None,
        weighting: None,
        distribution: None,
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // blacklist
    let value = Specification {
        whitelist: None,
        blacklist: Some(vec![Address::random()]),
        price_range: None,
        weighting: None,
        distribution: None,
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // both lists
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        price_range: None,
        weighting: None,
        distribution: None,
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // kpi, no minimum payout
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        price_range: None,
        weighting: None,
        distribution: Some(Distribution::Kpi(KpiDistribution {
            minimum_payout_percentage: None,
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        })),
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // kpi, with minimum payout
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        price_range: None,
        weighting: None,
        distribution: Some(Distribution::Kpi(KpiDistribution {
            minimum_payout_percentage: Some(90.0),
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        })),
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // price range
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        price_range: Some(PriceRange { from: 0, to: 10 }),
        weighting: None,
        distribution: Some(Distribution::Kpi(KpiDistribution {
            minimum_payout_percentage: Some(90.0),
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        })),
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // weighting
    let value = Specification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        price_range: Some(PriceRange { from: 0, to: 10 }),
        weighting: Some(Weighting {
            token0: 2000,
            token1: 3000,
            liquidity: 6000,
        }),
        distribution: Some(Distribution::Kpi(KpiDistribution {
            minimum_payout_percentage: Some(90.0),
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        })),
    };
    let from_db: Specification = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}

async fn test_amm(client: &tokio_postgres::Client) {
    // multi-word
    let value = Amm::AlgebraIntegral;
    let from_db: Amm = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // single word
    let value = Amm::Croc;
    let from_db: Amm = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}

async fn test_chain_type(client: &tokio_postgres::Client) {
    let value: ChainType = ChainType::Evm;
    let from_db: ChainType = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    let value: ChainType = ChainType::Aptos;
    let from_db: ChainType = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}

async fn test_address(client: &tokio_postgres::Client) {
    // b160
    let value = Address::B160(alloy::primitives::Address::random());
    let from_db: Address = client
        .query_one("SELECT $1::BYTEA as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    // b256
    let value = Address::B256(B256Address(alloy::primitives::B256::random()));
    let from_db: Address = client
        .query_one("SELECT $1::BYTEA as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}

async fn test_amm_pool_liquidity_type(client: &tokio_postgres::Client) {
    let value = AmmPoolLiquidityType::Concentrated;
    let from_db: AmmPoolLiquidityType = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);

    let value = AmmPoolLiquidityType::FullRange;
    let from_db: AmmPoolLiquidityType = client
        .query_one("SELECT $1::VARCHAR as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}
