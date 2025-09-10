#[tokio::main]
async fn main() {
    metrom_resolver_server::start().await;
}
