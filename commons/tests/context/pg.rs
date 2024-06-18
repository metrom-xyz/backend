use diesel::{Connection, PgConnection, RunQueryDsl};
use testcontainers::{runners::AsyncRunner, ContainerAsync};

use super::{image::pg, CI};

pub struct Db {
    name: String,
    port: u16,
}

impl Db {
    async fn new(pg: &Pg, name: String) -> Self {
        let mut admin_connection =
            PgConnection::establish(&pg.connection_string("postgres".into()).await).unwrap();
        diesel::sql_query(format!("CREATE DATABASE \"{name}\""))
            .execute(&mut admin_connection)
            .unwrap();

        Self {
            name,
            port: pg.resolved_port().await,
        }
    }

    pub fn connection_string(&self) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.port;
        let name = self.name.clone();
        format!("postgresql://{user}:{password}@127.0.0.1:{port}/{name}")
    }

    pub fn connection(&self) -> PgConnection {
        PgConnection::establish(&self.connection_string()).unwrap()
    }
}

pub struct Pg {
    container: ContainerAsync<pg::Image>,
}

impl Pg {
    pub async fn new() -> Self {
        Self {
            container: pg::Image::new().start().await.unwrap(),
        }
    }

    pub async fn create_database(&self, name: String) -> Db {
        Db::new(self, name).await
    }

    pub async fn resolved_port(&self) -> u16 {
        if *CI {
            pg::PORT
        } else {
            self.container.get_host_port_ipv4(pg::PORT).await.unwrap()
        }
    }

    async fn connection_string(&self, db_name: String) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.resolved_port().await;
        format!("postgresql://{user}:{password}@127.0.0.1:{port}/{db_name}")
    }
}
