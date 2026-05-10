use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use std::str::FromStr;
use tokio_postgres::types::{FromSql, ToSql};

#[derive(Debug, Clone)]
pub struct Transaction {
    pub signature: Signature,
    pub body: Tx,
    pub last_valid_block_height: u64,
    pub broadcasted_at: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub struct UpdatedTransaction {
    pub old_signature: Signature,
    pub new_signature: Signature,
    pub new_body: Tx,
    pub new_last_valid_block_height: u64,
    pub new_broadcasted_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tx(pub TxBody);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxBody {
    pub payer: String,
    pub instructions: Vec<StoredInstruction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredInstruction {
    pub program_id: String,
    pub accounts: Vec<StoredAccountMeta>,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAccountMeta {
    pub pubkey: String,
    pub is_signer: bool,
    pub is_writable: bool,
}

impl Tx {
    pub fn from_instructions(payer: Pubkey, instructions: &[Instruction]) -> Self {
        let stored = instructions
            .iter()
            .map(|ix| StoredInstruction {
                program_id: ix.program_id.to_string(),
                accounts: ix
                    .accounts
                    .iter()
                    .map(|a| StoredAccountMeta {
                        pubkey: a.pubkey.to_string(),
                        is_signer: a.is_signer,
                        is_writable: a.is_writable,
                    })
                    .collect(),
                data: BASE64.encode(&ix.data),
            })
            .collect();
        Tx(TxBody {
            payer: payer.to_string(),
            instructions: stored,
        })
    }

    pub fn payer(&self) -> anyhow::Result<Pubkey> {
        Pubkey::from_str(&self.0.payer).context("Could not decode payer pubkey")
    }

    pub fn to_instructions(&self) -> anyhow::Result<Vec<Instruction>> {
        self.0
            .instructions
            .iter()
            .map(|stored| {
                Ok(Instruction {
                    program_id: Pubkey::from_str(&stored.program_id)
                        .context("Could not decode instruction program id")?,
                    accounts: stored
                        .accounts
                        .iter()
                        .map(|a| {
                            Ok(AccountMeta {
                                pubkey: Pubkey::from_str(&a.pubkey)
                                    .context("Could not decode account meta pubkey")?,
                                is_signer: a.is_signer,
                                is_writable: a.is_writable,
                            })
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?,
                    data: BASE64
                        .decode(&stored.data)
                        .context("Could not decode instruction data")?,
                })
            })
            .collect()
    }
}

impl<'a> FromSql<'a> for Tx {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(serde_json::from_value::<Self>(
            <serde_json::Value as FromSql>::from_sql(ty, raw)?,
        )?)
    }

    tokio_postgres::types::accepts!(JSONB);
}

impl ToSql for Tx {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut tokio_postgres::types::private::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        serde_json::to_value(self)?.to_sql(ty, out)
    }

    tokio_postgres::types::accepts!(JSONB);

    tokio_postgres::types::to_sql_checked!();
}
