pub mod contract_addresses;
pub mod pools;

use metrom_commons::db::DbConnectError;
pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }
}
