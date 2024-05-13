mod image;
mod pg;

use lazy_static::lazy_static;
use testcontainers::clients::Cli;

lazy_static! {
    static ref CI: bool = std::env::var("CI").unwrap_or("false".to_owned()) == "true";
    static ref DOCKER: Cli = Cli::default();
}

pub use pg::Pg;
