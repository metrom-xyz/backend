use alloy::{
    primitives::{Address, TxKind, U256},
    rpc::types::TransactionRequest,
};
use metrom_evm_chain_adapter::types::transactions::Tx;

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

    test_tx(&client).await;
}

async fn test_tx(client: &tokio_postgres::Client) {
    let tx = TransactionRequest {
        from: Some(Address::random()),
        to: Some(TxKind::Call(Address::random())),
        value: Some(U256::from(1_000_000)),
        ..Default::default()
    };

    let value = Tx(tx);
    let from_db: Tx = client
        .query_one("SELECT $1::JSONB as value", &[&value])
        .await
        .unwrap()
        .try_get("value")
        .unwrap();
    assert_eq!(from_db, value);
}
