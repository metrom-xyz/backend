use std::collections::HashSet;

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, campaign_target::AmmPoolLiquidityTarget};
use serde::Deserialize;

use crate::types::campaigns::{CampaignProcessor, ProcessCampaignContext, ProcessedBundle};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct WrappedAddress {
    address: Address,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Receiving {
    token: WrappedAddress,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct DataItem {
    to_address: Address,
    receiving: Receiving,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Response {
    data: Vec<DataItem>,
    next: Option<String>,
}

pub struct JumperWhitelistedAmmPoolLiquidityAction {}

#[async_trait::async_trait]
impl CampaignProcessor<JumperWhitelistedAmmPoolLiquidityAction> for AmmPoolLiquidityTarget {
    async fn process(
        self,
        _: JumperWhitelistedAmmPoolLiquidityAction,
        mut context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            campaign,
            distribution_period,
            resolver_client,
            ..
        } = context;

        let amm_pool = resolver_client
            .clone()
            .resolve_amm_pool_without_tvl(chain_type, chain_id, self.pool)
            .await
            .with_context(|| {
                format!("Could not fetch information for pool with id {}", self.pool)
            })?;
        let amm_pool_tokens: Vec<Address> = amm_pool
            .tokens
            .into_iter()
            .map(|token| token.address)
            .collect();

        let mut whitelist = db
            .get_campaign_additional_whitelist(chain_type, chain_id, campaign.id)
            .await
            .with_context(|| {
                format!(
                    "Could not fetch additional whitelist for campaign with id {}",
                    campaign.id
                )
            })?;

        whitelist.extend(
            fetch_jumper_bridged_accounts(
                chain_id,
                distribution_period.from,
                distribution_period.to,
                amm_pool_tokens
            )
                .await
                .with_context(|| format!(
                    "Could not fetch bridged accounts with Jumper from {} to {} for campaign with id {}",
                    distribution_period.from,
                    distribution_period.to,
                    campaign.id
                )
            )?
        );

        context.additional_whitelist = Some(whitelist);

        let campaign_id = campaign.id;
        self.process((), ProcessCampaignContext {
            db,
            campaign,
            resolver_client,
            ..context
        })
            .await
            .with_context(|| format!(
                "Could not process base AMM pool liquidity campaign with Jumper bridge whitelist addresses with id {campaign_id}",
            ))
    }
}

pub async fn fetch_jumper_bridged_accounts(
    chain_id: i32,
    from: NaiveDateTime,
    to: NaiveDateTime,
    allowed_tokens: Vec<Address>,
) -> anyhow::Result<Vec<Address>> {
    let from = from.and_utc().timestamp();
    let to = to.and_utc().timestamp();

    let mut url = reqwest_middleware::reqwest::Url::parse_with_params(
        "https://li.quest/v2/analytics/transfers",
        &[
            ("integrator", "jumper.exchange"),
            ("status", "DONE"),
            ("toChain", &chain_id.to_string()),
            ("fromTimestamp", &from.to_string()),
            ("toTimestamp", &to.to_string()),
            ("limit", "20"),
        ],
    )
    .context("Could not parse URL with params")?;

    let mut out = HashSet::new();

    loop {
        let response: Response = reqwest_middleware::reqwest::get(url.clone())
            .await
            .context("Could not fetch Jumper bridgings through Li.fi API")?
            .json()
            .await
            .context("Could not deserialize Li.fi API response")?;

        out.extend(response.data.into_iter().filter_map(|data| {
            if allowed_tokens.contains(&data.receiving.token.address) {
                Some(data.to_address)
            } else {
                None
            }
        }));

        if let Some(next) = response.next {
            let mut pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(k, _)| k != "next")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            pairs.push(("next".into(), next));

            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in pairs {
                ser.append_pair(&k, &v);
            }
            url.set_query(Some(&ser.finish()));
        } else {
            break;
        }
    }

    Ok(out.into_iter().collect())
}

#[cfg(test)]
mod test {
    use chrono::DateTime;

    use super::*;

    #[tokio::test]
    async fn test_fetch_bridged_accounts_from_api() {
        // Mon Sep 22 2025 07:00:00 UTC
        let from = DateTime::from_timestamp(1758524400, 0).unwrap().naive_utc();

        // Mon Sep 22 2025 07:15:00 UTC
        let to = DateTime::from_timestamp(1758525300, 0).unwrap().naive_utc();

        let mut accounts = fetch_jumper_bridged_accounts(
            167000,
            from,
            to,
            // ETH
            vec![
                "0x0000000000000000000000000000000000000000"
                    .parse()
                    .unwrap(),
            ],
        )
        .await
        .unwrap();

        assert_eq!(accounts.len(), 1);
        assert_eq!(
            accounts.pop().unwrap(),
            "0xe4a7a9cbfae39348d252b5906cc11782d5d44565"
                .parse::<Address>()
                .unwrap()
        );
    }
}
