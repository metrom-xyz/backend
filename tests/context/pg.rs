use diesel::{Connection, PgConnection, RunQueryDsl};
use testcontainers::{Container, RunnableImage};

use super::{image::pg, DOCKER, DOCKER_NETWORK_NAME};

pub struct Db {
    name: String,
    hostname: String,
    port: u16,
}

impl Db {
    fn new(pg: &Pg, name: String) -> Self {
        let mut admin_connection =
            PgConnection::establish(&pg.connection_string("postgres".into())).unwrap();
        diesel::sql_query(format!("CREATE DATABASE \"{name}\""))
            .execute(&mut admin_connection)
            .unwrap();

        Self {
            name,
            hostname: pg.container.get_bridge_ip_address().to_string(),
            port: pg.container.get_host_port_ipv4(pg::PORT),
        }
    }

    pub fn host_connection_string(&self) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.port;
        let name = self.name.clone();
        format!("postgresql://{user}:{password}@127.0.0.1:{port}/{name}")
    }

    pub fn docker_connection_string(&self) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let hostname = self.hostname.clone();
        let port = self.port;
        let name = self.name.clone();
        format!("postgresql://{user}:{password}@{hostname}:{port}/{name}")
    }

    pub fn host_connection(&self) -> PgConnection {
        PgConnection::establish(&self.host_connection_string()).unwrap()
    }

    pub fn docker_connection(&self) -> PgConnection {
        PgConnection::establish(&self.docker_connection_string()).unwrap()
    }
}

pub struct Pg {
    pub container: Container<'static, pg::Image>,
}

impl Pg {
    pub fn new() -> Self {
        let runnable_image =
            RunnableImage::from(pg::Image::new()).with_network(DOCKER_NETWORK_NAME);
        let container = DOCKER.run(runnable_image);
        container.start();

        Self { container }
    }

    pub fn create_database(&self, name: String) -> Db {
        Db::new(self, name)
    }

    fn connection_string(&self, db_name: String) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.container.get_host_port_ipv4(pg::PORT);
        format!("postgresql://{user}:{password}@127.0.0.1:{port}/{db_name}")
    }
}
