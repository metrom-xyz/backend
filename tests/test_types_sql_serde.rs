mod context;

use diesel::{
    sql_types::{Bytea, Numeric},
    IntoSql, PgConnection, RunQueryDsl,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use metrom_backend::types::{Address, BigInt, BigUint};

use context::Pg;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./migrations");

#[tokio::test]
async fn test_types_sql_serde() {
    let pg = Pg::new();
    let db = pg.create_database("types_sql_serde".into());
    let mut connection = db.host_connection();

    connection.run_pending_migrations(MIGRATIONS).unwrap();

    test_address(&mut connection);
    test_bigint(&mut connection);
    test_biguint(&mut connection);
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
