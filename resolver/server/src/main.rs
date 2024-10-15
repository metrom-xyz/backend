#[tokio::main]
async fn main() {
    resolver_server::start().await;
}
