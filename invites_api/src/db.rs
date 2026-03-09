use alloy::primitives::B256;
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_commons::{
    db::{self, DbConnectError},
    types::address::Address,
};
use rand::Rng;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::DbConfig;

#[derive(Serialize, ToSchema)]
pub struct InviteCode {
    /// The code
    pub code: String,
    /// When the code was created
    pub created_at: NaiveDateTime,
    /// By who the code was used
    pub used_by: Option<Address>,
    /// When the code was used
    pub used_at: Option<NaiveDateTime>,
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(config: DbConfig) -> Result<Self, DbConnectError> {
        Ok(Self(
            db::connect(config.connection_string, config.ca_certificate_path, 2).await?,
        ))
    }

    pub async fn upsert_nonce(&self, address: Address) -> anyhow::Result<B256> {
        let nonce = B256::random();

        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO nonces(address, value)
                VALUES ($1, $2)
                ON CONFLICT (address)
                DO UPDATE SET value = EXCLUDED.value",
                &[&address, &nonce],
            )
            .await?;

        Ok(nonce)
    }

    pub async fn get_nonce(&self, address: Address) -> anyhow::Result<Option<B256>> {
        let row = self
            .0
            .get()
            .await?
            .query_opt("SELECT value FROM nonces WHERE address = $1", &[&address])
            .await?;

        Ok(if let Some(row) = row {
            row.try_get("value")?
        } else {
            None
        })
    }

    pub async fn delete_nonce(&self, address: Address) -> anyhow::Result<()> {
        self.0
            .get()
            .await?
            .execute("DELETE FROM nonces WHERE address = $1", &[&address])
            .await?;
        Ok(())
    }

    pub async fn get_invite_codes(&self, address: Address) -> anyhow::Result<Vec<InviteCode>> {
        let rows = self
            .0
            .get()
            .await?
            .query(
                "SELECT code, created_at, used_by, used_at FROM invite_codes WHERE created_by = $1",
                &[&address],
            )
            .await?;

        let mut codes = vec![];
        for row in rows {
            let code: Vec<u8> = row.try_get("code")?;

            codes.push(InviteCode {
                code: bs58::encode(code).into_string(),
                created_at: row.try_get("created_at")?,
                used_by: row.try_get("used_by")?,
                used_at: row.try_get("used_at")?,
            });
        }

        Ok(codes)
    }

    pub async fn get_invite_code(&self, code: String) -> anyhow::Result<Option<InviteCode>> {
        let decoded = bs58::decode(code.clone())
            .into_vec()
            .with_context(|| format!("Could not decode invite code {code}"))?;

        let row = self
            .0
            .get()
            .await?
            .query_opt(
                "SELECT created_at, used_by, used_at FROM invite_codes WHERE code = $1",
                &[&decoded],
            )
            .await?;

        if let Some(row) = row {
            Ok(Some(InviteCode {
                code,
                created_at: row.try_get("created_at")?,
                used_by: row.try_get("used_by")?,
                used_at: row.try_get("used_at")?,
            }))
        } else {
            Ok(None)
        }
    }

    pub async fn create_invite_code(&self, address: Address) -> anyhow::Result<String> {
        let mut code = [0u8; 10];
        // avoids async related issues by dropping the rng immediately after
        // generating the random value, without holding it across awaits
        {
            let mut rng = rand::rng();
            rng.fill_bytes(&mut code);
        }

        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO invite_codes(address, value)
                VALUES ($1, $2)",
                &[&address, &code.as_slice()],
            )
            .await?;

        Ok(bs58::encode(code).into_string())
    }

    pub async fn is_user_invited(&self, user: Address) -> anyhow::Result<bool> {
        let row = self
            .0
            .get()
            .await?
            .query_opt("SELECT 1 FROM invite_codes WHERE user_by = $1", &[&user])
            .await?;

        Ok(row.is_some())
    }

    pub async fn redeem_invite_code(&self, code: String, redeemer: Address) -> anyhow::Result<()> {
        let decoded = bs58::decode(code.clone())
            .into_vec()
            .with_context(|| format!("Could not decode invite code {code}"))?;

        let updated = self
            .0
            .get()
            .await?
            .execute(
                "UPDATE invite_codes
                SET used_by_address = $1, used_at = $2
                WHERE code = $3
                    AND used_by_address IS NULL
                    AND used_at IS NULL",
                &[&redeemer, &Utc::now(), &decoded],
            )
            .await?;

        if updated == 0 {
            anyhow::bail!(
                "No row was updated while redeeming invite code {code} for redeemer {redeemer}"
            )
        }

        Ok(())
    }
}
