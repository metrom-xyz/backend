pub mod api_data;
pub mod assignments;
pub mod campaigns;
pub mod claims;
pub mod kpi_measurements;
pub mod projects;
pub mod protocols;

use metrom_commons::db::{self, DbConnectError};

use crate::types::config::DbConfig;

pub struct Db {
    metronome: deadpool_postgres::Pool,
    points_distributor: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        metronome: DbConfig,
        points_distributor: DbConfig,
    ) -> Result<Self, DbConnectError> {
        Ok(Self {
            metronome: db::connect(
                metronome.connection_string,
                metronome.ca_certificate_path,
                metronome.pool_size,
            )
            .await?,
            points_distributor: db::connect(
                points_distributor.connection_string,
                points_distributor.ca_certificate_path,
                points_distributor.pool_size,
            )
            .await?,
        })
    }
}
