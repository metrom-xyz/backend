use anyhow::{Context, Result};
use reqwest::Client;
use serde_json::{Value, json};

pub struct SuiRpc {
    http: Client,
    url: String,
}

impl SuiRpc {
    pub fn new(url: impl Into<String>) -> Result<Self> {
        Ok(Self {
            http: Client::builder()
                .build()
                .context("Could not build Sui RPC HTTP client")?,
            url: url.into(),
        })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let response: Value = self
            .http
            .post(&self.url)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("Sui RPC {method} request failed"))?
            .json()
            .await
            .with_context(|| format!("Could not decode Sui RPC {method} response"))?;
        if let Some(error) = response.get("error") {
            anyhow::bail!("Sui RPC {method} error: {error}");
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    pub async fn latest_checkpoint(&self) -> Result<u64> {
        let result = self
            .call("sui_getLatestCheckpointSequenceNumber", json!([]))
            .await?;
        result
            .as_str()
            .and_then(|value| value.parse().ok())
            .or_else(|| result.as_u64())
            .context("Unexpected getLatestCheckpointSequenceNumber result")
    }

    pub async fn get_object(&self, id: &str, options: Value) -> Result<Value> {
        self.call("sui_getObject", json!([id, options])).await
    }

    pub async fn get_dynamic_fields(
        &self,
        parent: &str,
        cursor: Option<&str>,
        limit: Option<u64>,
    ) -> Result<Value> {
        self.call("suix_getDynamicFields", json!([parent, cursor, limit]))
            .await
    }
}
