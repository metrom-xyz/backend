mod context;

use diesel::{
    sql_types::{Bytea, Numeric},
    IntoSql, PgConnection, RunQueryDsl,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use metrom_commons::types::{Address, BigInt, BigUint, Bytes32, RawMerkleTree};

use context::Pg;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../migrations");

#[tokio::test]
async fn test_types_sql_serde() {
    let pg = Pg::new().await;
    let db = pg.create_database("types_sql_serde".into()).await;
    let mut connection = db.connection();

    connection.run_pending_migrations(MIGRATIONS).unwrap();

    test_address(&mut connection);
    test_bigint(&mut connection);
    test_biguint(&mut connection);
    test_raw_merkle_tree(&mut connection);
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
