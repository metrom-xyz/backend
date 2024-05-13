use diesel::{Connection, PgConnection, RunQueryDsl};
use testcontainers::{Container, RunnableImage};

use super::{image::pg, CI, DOCKER, DOCKER_NETWORK_NAME};

pub struct Db {
    name: String,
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
            port: pg.resolved_port(),
        }
    }

    pub fn connection_string(&self) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.port;
        let name = self.name.clone();
        format!("postgresql://{user}:{password}@localhost:{port}/{name}")
    }

    pub fn connection(&self) -> PgConnection {
        PgConnection::establish(&self.connection_string()).unwrap()
    }
}

pub struct Pg {
    container: Container<'static, pg::Image>,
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

    pub fn resolved_port(&self) -> u16 {
        if *CI {
            pg::PORT
        } else {
            self.container.get_host_port_ipv4(pg::PORT)
        }
    }

    fn connection_string(&self, db_name: String) -> String {
        let user = pg::USER;
        let password = pg::PASSWORD;
        let port = self.resolved_port();
        format!("postgresql://{user}:{password}@localhost:{port}/{db_name}")
    }
}
