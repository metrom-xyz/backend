pub mod assignments;
pub mod campaigns;
pub mod claims;
pub mod kpi_measurements;

use metrom_commons::db::{self, DbConnectError};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] tokio_postgres::Error),
}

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
