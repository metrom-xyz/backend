pub mod amm_pool_lp_tokens;
pub mod contract_addresses;
pub mod pools;
pub mod token_protocols;

use metrom_commons::db::DbConnectError;
pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, pool_size).await?,
        ))
    }

    #[cfg(test)]
    pub fn test_stub() -> Self {
        use deadpool_postgres::{Manager, ManagerConfig, RecyclingMethod};
        use tokio_postgres::NoTls;
        let config: tokio_postgres::Config = "host=localhost".parse().unwrap();
        let manager = Manager::from_config(
            config,
            NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = deadpool_postgres::Pool::builder(manager)
            .max_size(1)
            .build()
            .unwrap();
        Self(pool)
    }
}
