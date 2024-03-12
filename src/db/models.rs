use std::time::SystemTime;

use anyhow::Context;
use diesel::prelude::*;
use ethers::types::{Address, H256};

use super::{schema::campaigns, DbAddress, DbTxHash};

#[derive(Queryable, Selectable, Insertable, Debug, PartialEq)]
#[diesel(treat_none_as_null = true)]
#[diesel(table_name = campaigns)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub address: DbAddress,
    pub chain_id: i32,
    pub from_ts: SystemTime,
    pub to_ts: SystemTime,
    pub dex: String,
    pub pool: DbAddress,
    pub last_update_block: Option<i32>,
    pub last_epoch_block: Option<i32>,
    pub epoch_tx_hash: Option<DbTxHash>,
}

impl Campaign {
    pub fn create(
        connection: &mut PgConnection,
        address: Address,
        chain_id: i32,
        from: SystemTime,
        to: SystemTime,
        dex: String,
        pool: Address,
    ) -> anyhow::Result<Campaign> {
        let campaign = Campaign {
            address: DbAddress(address),
            chain_id: i32::try_from(chain_id).unwrap(), // this should never panic
            from_ts: from,
            to_ts: to,
            dex,
            pool: DbAddress(pool),
            last_update_block: None,
            last_epoch_block: None,
            epoch_tx_hash: None,
        };

        diesel::insert_into(campaigns::table)
            .values(&campaign)
            .execute(connection)
            .context("could not insert active campaign into database")?;

        Ok(campaign)
    }

    pub fn update_last_update_block(
        &mut self,
        connection: &mut PgConnection,
        block_number: i32,
    ) -> anyhow::Result<()> {
        diesel::update(campaigns::dsl::campaigns.find((self.address, self.chain_id)))
            .set(campaigns::dsl::last_update_block.eq(Some(block_number)))
            .execute(connection)
            .context(format!(
                "could not update active campaign {:#} last update block",
                self.address.0
            ))?;
        self.last_update_block = Some(block_number);
        Ok(())
    }

    pub fn update_last_epoch_block(
        &mut self,
        connection: &mut PgConnection,
        block_number: i32,
    ) -> anyhow::Result<()> {
        diesel::update(campaigns::dsl::campaigns.find((self.address, self.chain_id)))
            .set(campaigns::dsl::last_epoch_block.eq(Some(block_number)))
            .execute(connection)
            .context(format!(
                "could not update active campaign {:#} last epoch block",
                self.address.0
            ))?;
        self.last_epoch_block = Some(block_number);
        Ok(())
    }

    pub fn update_epoch_tx_hash(
        &mut self,
        connection: &mut PgConnection,
        tx_hash: H256,
    ) -> anyhow::Result<()> {
        diesel::update(campaigns::dsl::campaigns.find((self.address, self.chain_id)))
            .set(campaigns::dsl::epoch_tx_hash.eq(Some(DbTxHash(tx_hash))))
            .execute(connection)
            .context(format!(
                "could not update active campaign {:#} epoch tx hash",
                self.address.0
            ))?;
        self.epoch_tx_hash = Some(DbTxHash(tx_hash));
        Ok(())
    }

    pub fn delete_epoch_tx_hash(&mut self, connection: &mut PgConnection) -> anyhow::Result<()> {
        diesel::update(campaigns::dsl::campaigns.find((self.address, self.chain_id)))
            .set(campaigns::dsl::epoch_tx_hash.eq(None::<DbTxHash>))
            .execute(connection)
            .context(format!(
                "could not delete active campaign {:#} answer tx hash",
                self.address.0
            ))?;
        self.epoch_tx_hash = None;
        Ok(())
    }

    // by getting ownership of self instead of a reference to it, we know that the active
    // campaign model instance will be dropped at the end of the function after having been
    // deleted from the db
    pub fn delete(self, connection: &mut PgConnection) -> anyhow::Result<()> {
        diesel::delete(campaigns::dsl::campaigns.find((&self.address, &self.chain_id)))
            .execute(connection)
            .context(format!(
                "could not delete active campaign {:#} from database",
                self.address.0
            ))?;
        Ok(())
    }

    pub fn get_all_active_for_chain_id(
        connection: &mut PgConnection,
        chain_id: u64,
    ) -> anyhow::Result<Vec<Campaign>> {
        let chain_id = i32::try_from(chain_id).unwrap(); // this should never panic
        let now = SystemTime::now();
        Ok(campaigns::table
            .filter(
                campaigns::dsl::chain_id
                    .eq(chain_id)
                    .and(campaigns::dsl::from_ts.le(now)),
            )
            .select(Campaign::as_select())
            .load(connection)?)
    }
}
