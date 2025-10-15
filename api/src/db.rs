pub mod api_data;
pub mod assignments;
pub mod campaigns;
pub mod claims;
pub mod kpi_measurements;

use metrom_commons::db::{self, DbConnectError};

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }
}
