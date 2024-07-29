#[tokio::main]
async fn main() {
    kpi_tracker::start().await;
}
