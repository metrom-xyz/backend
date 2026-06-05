use std::time::Duration;

use reqwest_middleware::reqwest::Client;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const HEARTBEAT_QUERY: &str = r#"{"query":"{ _meta { block { number } } }"}"#;

pub async fn run(urls: Vec<String>, interval: Duration) {
    if urls.is_empty() {
        tracing::info!("No subgraph URLs registered, heartbeat disabled");
        return;
    }

    let client = match Client::builder().timeout(REQUEST_TIMEOUT).build() {
        Ok(client) => client,
        Err(err) => {
            tracing::error!(?err, "Could not build subgraph heartbeat HTTP client");
            return;
        }
    };

    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        for url in &urls {
            match client
                .post(url)
                .header("content-type", "application/json")
                .body(HEARTBEAT_QUERY)
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => {}
                Ok(response) => tracing::warn!(
                    url,
                    status = %response.status(),
                    "Subgraph heartbeat returned non-success status"
                ),
                Err(err) => tracing::warn!(url, ?err, "Subgraph heartbeat request failed"),
            }
        }

        tracing::info!("Heartbeat request sent to {} subgraphs", urls.len());
    }
}
