use std::collections::HashMap;

use testcontainers::core::{ContainerPort, WaitFor};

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

        Self { envs }
    }
}

impl testcontainers::Image for Image {
    fn name(&self) -> &str {
        "postgres"
    }

    fn tag(&self) -> &str {
        "16".into()
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<
        Item = (
            impl Into<std::borrow::Cow<'_, str>>,
            impl Into<std::borrow::Cow<'_, str>>,
        ),
    > {
        Box::new(self.envs.iter())
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[ContainerPort::Tcp(PORT)]
    }

    fn ready_conditions(&self) -> Vec<testcontainers::core::WaitFor> {
        vec![WaitFor::message_on_stdout(
            "database system is ready to accept connections",
        )]
    }
}
