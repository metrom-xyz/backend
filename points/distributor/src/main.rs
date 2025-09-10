#[tokio::main]
async fn main() {
    metrom_points_distributor::start().await;
}
