use std::collections::HashMap;

use testcontainers::core::WaitFor;

pub const USER: &str = "user";
pub const PASSWORD: &str = "password";
pub const PORT: u16 = 5432;

pub struct Image {
    envs: HashMap<String, String>,
}

impl Image {
    pub fn new() -> Self {
        let mut envs = HashMap::new();
        envs.insert("POSTGRES_USER".to_owned(), USER.into());
        envs.insert("POSTGRES_PASSWORD".to_owned(), PASSWORD.into());
        envs.insert(
            "POSTGRES_INITDB_ARGS".to_owned(),
            "-E UTF8 --locale=C".into(),
        );

        Self { envs }
    }

    pub fn port() -> u16 {
        PORT
    }
}

impl testcontainers::Image for Image {
    type Args = ();

    fn name(&self) -> String {
        "postgres".into()
    }

    fn tag(&self) -> String {
        "latest".into()
    }

    fn env_vars(&self) -> Box<dyn Iterator<Item = (&String, &String)> + '_> {
        Box::new(self.envs.iter())
    }

    fn ready_conditions(&self) -> Vec<testcontainers::core::WaitFor> {
        vec![WaitFor::message_on_stdout(
            "database system is ready to accept connections",
        )]
    }
}
