use diesel::Connection;
use diesel_async::{
    async_connection_wrapper::AsyncConnectionWrapper, pg::AsyncPgConnection, AsyncConnection,
    RunQueryDsl,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use futures::executor::block_on;

pub const BASE_DB_URL: &str = "postgres://user:password@localhost:5432";
pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./migrations");

pub struct TestContext {
    pub maintenance_db_connection: AsyncPgConnection,
    pub db_connection: AsyncPgConnection,
    pub db_name: String,
}

impl TestContext {
    pub async fn new(db_name: &str) -> Self {
        // connect to maintenance db
        let mut maintenance_db_connection =
            AsyncPgConnection::establish(format!("{BASE_DB_URL}/postgres").as_str())
                .await
                .expect("could not establish connection to maintenance database");

        // create test db
        diesel::sql_query(format!("CREATE DATABASE {}", db_name).as_str())
            .execute(&mut maintenance_db_connection)
            .await
            .expect(format!("could not create test database {}", db_name).as_str());

        // connect to test db
        let db_connection =
            AsyncPgConnection::establish(format!("{BASE_DB_URL}/{}", db_name.clone()).as_str())
                .await
                .expect("could not establish connection to database");

        let cloned_db_name = db_name.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut async_wrapper: AsyncConnectionWrapper<AsyncPgConnection> =
                AsyncConnectionWrapper::establish(
                    format!("{BASE_DB_URL}/{cloned_db_name}").as_ref(),
                )
                .expect("Could not get migration-runnable connection to the database");
            async_wrapper.run_pending_migrations(MIGRATIONS).unwrap();
        })
        .await
        .expect("could not apply pending migrations to test database");

        Self {
            maintenance_db_connection,
            db_connection,
            db_name: db_name.to_string(),
        }
    }
}

impl Drop for TestContext {
    fn drop(&mut self) {
        block_on(async {
            diesel::sql_query(
                format!(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}';",
                    self.db_name
                )
                .as_str(),
            )
            .execute(&mut self.maintenance_db_connection)
            .await
            .expect("could not terminate backend for database");

            let query = diesel::sql_query(format!("DROP DATABASE {}", self.db_name).as_str());
            query
                .execute(&mut self.maintenance_db_connection)
                .await
                .expect("couldn't drop database");
        });
    }
}
