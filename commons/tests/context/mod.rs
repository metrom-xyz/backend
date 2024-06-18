mod image;
mod pg;

use lazy_static::lazy_static;

lazy_static! {
    static ref CI: bool = std::env::var("CI").unwrap_or("false".to_owned()) == "true";
}

pub use pg::Pg;
