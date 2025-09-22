#[tokio::main]
async fn main() {
    metrom_metrics_api::start().await;
}
