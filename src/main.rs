#[tokio::main]
async fn main() {
    metrom_backend::start().await;
}
