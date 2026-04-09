use std::sync::Arc;

use anchor_client::{Instruction, Program};
use anchor_lang::{
    InstructionData, ToAccountMetas,
    prelude::{Pubkey, system_program},
};
use anyhow::Context;
use metrom_chain_adapter_commons::{DistributeRewardsBundle, SetMinimumTokenRateBundle};
use solana_keypair::Keypair;

use crate::metrom::{
    self,
    client::{accounts, args},
};

pub struct TransactionsManager {
    metrom: Arc<Program<Arc<Keypair>>>,
    max_campaign_updates_per_transaction: usize,
}

impl TransactionsManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        metrom: Arc<Program<Arc<Keypair>>>,
        max_campaign_updates_per_transaction: usize,
    ) -> Self {
        Self {
            metrom,
            max_campaign_updates_per_transaction,
        }
    }

    pub async fn update_campaigns(
        &self,
        updates: Vec<DistributeRewardsBundle>,
    ) -> anyhow::Result<()> {
        for chunk in updates.chunks(self.max_campaign_updates_per_transaction) {
            let mut request = self.metrom.request();

            for distribution in chunk {
                request = request.instruction(Instruction {
                    program_id: self.metrom.id(),
                    accounts: accounts::DistributeRewards {
                        signer: self.metrom.payer(),
                        state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                        campaign: distribution.campaign_id.0.into(),
                    }
                    .to_account_metas(None),
                    data: args::DistributeRewards {
                        root: distribution.root.0,
                        data_hash: distribution.data.0,
                    }
                    .data(),
                });
            }

            request
                .send()
                .await
                .context("Could not update campaigns on-chain")?;
        }
        Ok(())
    }

    pub async fn update_token_rates(
        &self,
        reward_token_updates: Vec<SetMinimumTokenRateBundle>,
        fee_token_updates: Vec<SetMinimumTokenRateBundle>,
    ) -> anyhow::Result<()> {
        let mut request = self.metrom.request();

        for update in reward_token_updates {
            let mint: Pubkey = update
                .token_address
                .as_b256()
                .context("Inconsistent address type, expected 256 bits")?
                .0
                .0
                .into();

            request = request.instruction(Instruction {
                program_id: self.metrom.id(),
                accounts: accounts::SetMinimumRewardTokenRate {
                    signer: self.metrom.payer(),
                    state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                    mint,
                    minimum_reward_token_rate: Pubkey::find_program_address(
                        &[b"minimum_reward_token_rate", mint.as_ref()],
                        &metrom::ID,
                    )
                    .0,
                    system_program: system_program::ID,
                }
                .to_account_metas(None),
                data: args::SetMinimumRewardTokenRate {
                    minimum_rate: update.minimum_rate.try_into().with_context(|| {
                        format!(
                            "Invalid new minimum rate {}: should fit in 64 bits",
                            update.minimum_rate
                        )
                    })?,
                }
                .data(),
            });
        }

        for update in fee_token_updates {
            let mint: Pubkey = update
                .token_address
                .as_b256()
                .context("Inconsistent address type, expected 256 bits")?
                .0
                .0
                .into();

            request = request.instruction(Instruction {
                program_id: self.metrom.id(),
                accounts: accounts::SetMinimumRewardTokenRate {
                    signer: self.metrom.payer(),
                    state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                    mint,
                    minimum_reward_token_rate: Pubkey::find_program_address(
                        &[b"minimum_fee_token_rate", mint.as_ref()],
                        &metrom::ID,
                    )
                    .0,
                    system_program: system_program::ID,
                }
                .to_account_metas(None),
                data: args::SetMinimumRewardTokenRate {
                    minimum_rate: update.minimum_rate.try_into().with_context(|| {
                        format!(
                            "Invalid new minimum rate {}: should fit in 64 bits",
                            update.minimum_rate
                        )
                    })?,
                }
                .data(),
            });
        }

        request
            .send()
            .await
            .context("Could not update token rates")?;

        Ok(())
    }
}
