#[tokio::main]
async fn main() -> anyhow::Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    tracing::info!("hypersync_fungible_assets_indexer stub; indexer logic lands with M3");
    Ok(())
}
