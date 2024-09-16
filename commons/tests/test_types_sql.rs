use alloy::{
    primitives::{Address as AlloyAddress, TxKind, U256},
    rpc::types::TransactionRequest,
};
use diesel::{
    sql_types::{Bytea, Jsonb, Numeric},
    Connection, IntoSql, PgConnection, RunQueryDsl,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use metrom_commons::types::{
    raw_specification::{KpiGoal, KpiSpecification, RawSpecification},
    Address, BigInt, BigUint, Bytes32, RawMerkleTree, Tx,
};

use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../schemas/db/migrations");

#[tokio::test]
async fn test_types_sql_serde() {
    let pg = Postgres::default().start().await.unwrap();
    let mut connection = PgConnection::establish(&format!(
        "postgres://postgres:postgres@{}:{}/postgres",
        pg.get_host().await.unwrap(),
        pg.get_host_port_ipv4(5432).await.unwrap()
    ))
    .unwrap();

    connection.run_pending_migrations(MIGRATIONS).unwrap();

    test_address(&mut connection);
    test_bigint(&mut connection);
    test_biguint(&mut connection);
    test_raw_merkle_tree(&mut connection);
    test_tx(&mut connection);
    test_raw_specification(&mut connection);
}

fn test_address(connection: &mut PgConnection) {
    // zero address
    let value = "0x0000000000000000000000000000000000000000"
        .parse::<Address>()
        .unwrap();
    assert_eq!(
        diesel::select(value.into_sql::<Bytea>())
            .get_result::<Address>(connection)
            .unwrap(),
        value
    );

    // non-zero address
    let value = "0x0000000000000000000000000000000000000001"
        .parse::<Address>()
        .unwrap();
    assert_eq!(
        diesel::select(value.into_sql::<Bytea>())
            .get_result::<Address>(connection)
            .unwrap(),
        value
    );

    // no prefix address
    let value = "0000000000000000000000000000000000000000"
        .parse::<Address>()
        .unwrap();
    assert_eq!(
        diesel::select(value.into_sql::<Bytea>())
            .get_result::<Address>(connection)
            .unwrap(),
        value
    );
}

fn test_bigint(connection: &mut PgConnection) {
    // zero
    let value = "0".parse::<BigInt>().unwrap();
    assert_eq!(
        diesel::select(value.clone().into_sql::<Numeric>())
            .get_result::<BigInt>(connection)
            .unwrap(),
        value
    );

    // positive
    let value = "100000000000123".parse::<BigInt>().unwrap();
    assert_eq!(
        diesel::select(value.clone().into_sql::<Numeric>())
            .get_result::<BigInt>(connection)
            .unwrap(),
        value
    );

    // negative
    let value = "-100000000000123".parse::<BigInt>().unwrap();
    assert_eq!(
        diesel::select(value.clone().into_sql::<Numeric>())
            .get_result::<BigInt>(connection)
            .unwrap(),
        value
    );
}

fn test_biguint(connection: &mut PgConnection) {
    // zero
    let value = "0".parse::<BigUint>().unwrap();
    assert_eq!(
        diesel::select(value.clone().into_sql::<Numeric>())
            .get_result::<BigUint>(connection)
            .unwrap(),
        value
    );

    // non-zero
    let value = "100000000000123".parse::<BigUint>().unwrap();
    assert_eq!(
        diesel::select(value.clone().into_sql::<Numeric>())
            .get_result::<BigUint>(connection)
            .unwrap(),
        value
    );
}

fn test_raw_merkle_tree(connection: &mut PgConnection) {
    // no nodes
    let value = RawMerkleTree::from_nodes(vec![]);
    assert_eq!(
        diesel::select(value.clone().into_sql::<Bytea>())
            .get_result::<RawMerkleTree>(connection)
            .unwrap(),
        value
    );

    // non-zero
    let node0 = "0x0000000000000000000000000000000000000000000000000000000000000001"
        .parse::<Bytes32>()
        .unwrap();
    let node1 = "0x0000000000000000000000000000000000000000000000000000000000000002"
        .parse::<Bytes32>()
        .unwrap();
    let nodes = vec![node0, node1];
    let value = RawMerkleTree::from_nodes(nodes);
    let from_db = diesel::select(value.clone().into_sql::<Bytea>())
        .get_result::<RawMerkleTree>(connection)
        .unwrap();
    assert_eq!(from_db, value);
}

fn test_tx(connection: &mut PgConnection) {
    let tx = TransactionRequest {
        from: Some(AlloyAddress(Address::random().0)),
        to: Some(TxKind::Call(AlloyAddress(Address::random().0))),
        value: Some("1000000".parse::<U256>().unwrap()),
        ..Default::default()
    };

    let value = Tx(tx);
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<Tx>(connection)
            .unwrap(),
        value
    );
}

fn test_raw_specification(connection: &mut PgConnection) {
    // empty
    let value = RawSpecification {
        whitelist: None,
        blacklist: None,
        kpi: None,
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );

    // whitelist
    let value = RawSpecification {
        whitelist: Some(vec![Address::random()]),
        blacklist: None,
        kpi: None,
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );

    // blacklist
    let value = RawSpecification {
        whitelist: None,
        blacklist: Some(vec![Address::random()]),
        kpi: None,
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );

    // both lists
    let value = RawSpecification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        kpi: None,
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );

    // kpi, no minimum payout
    let value = RawSpecification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        kpi: Some(KpiSpecification {
            minimum_payout_percentage: None,
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        }),
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );

    // kpi, with minimum payout
    let value = RawSpecification {
        whitelist: Some(vec![Address::random()]),
        blacklist: Some(vec![Address::random()]),
        kpi: Some(KpiSpecification {
            minimum_payout_percentage: Some(90.0),
            goal: KpiGoal::RangePoolTvl {
                lower_usd_target: 0.0,
                upper_usd_target: 10000.0,
            },
        }),
    };
    assert_eq!(
        diesel::select(value.clone().into_sql::<Jsonb>())
            .get_result::<RawSpecification>(connection)
            .unwrap(),
        value
    );
}
