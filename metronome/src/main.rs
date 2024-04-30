#[cfg(not(feature = "cli"))]
#[tokio::main]
async fn main() {
    metrom_backend::start().await;
}

#[cfg(feature = "cli")]
mod cli;

#[cfg(feature = "cli")]
#[tokio::main]
async fn main() {
    cli::run().await;
}
