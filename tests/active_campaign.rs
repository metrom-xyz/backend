mod commons;

use std::time::UNIX_EPOCH;

use crate::commons::context::TestContext;
use anyhow::Context;
use diesel::prelude::*;
use ethers::{abi::Address, types::H256};
use metrom_backend::{
    db::{
        models::{self, Campaign},
        schema::campaigns,
        DbAddress,
    },
    subgraph::blocks_client::BlockNumberWithTimestamp,
};

#[test]
fn test_to_from_sql_specification() {
    let mut context = TestContext::new("campaign_to_from_sql_specification");

    let campaign = Campaign {
        address: DbAddress(Address::random()),
        chain_id: 100,
        from_ts: UNIX_EPOCH,
        to_ts: UNIX_EPOCH,
        amm: "foo".to_owned(),
        pool: DbAddress(Address::random()),
        last_update_block: None,
        last_epoch_block: None,
        epoch_tx_hash: None,
    };

    models::Campaign::create(
        &mut context.db_connection,
        campaign.address.0,
        campaign.chain_id,
        campaign.from_ts,
        campaign.to_ts,
        campaign.amm.clone(),
        campaign.pool.0,
    )
    .expect("could not save campaign to database");

    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get campaigns from database");
    assert_eq!(campaigns.len(), 1);
    assert_eq!(campaigns.into_iter().nth(0).unwrap(), campaign);
}

#[test]
fn test_epoch_tx_hash_update() {
    let mut context = TestContext::new("campaign_epoch_tx_hash_update");

    let mut campaign = models::Campaign::create(
        &mut context.db_connection,
        Address::random(),
        100,
        UNIX_EPOCH,
        UNIX_EPOCH,
        "foo".to_owned(),
        Address::random(),
    )
    .expect("could not save campaign to database");

    let campaigns = campaigns::table
        .filter(campaigns::dsl::epoch_tx_hash.is_null())
        .select(Campaign::as_select())
        .load(&mut context.db_connection)
        .expect("could not get campaign by null epoch tx hash from database");
    assert_eq!(campaigns.len(), 1);
    assert_eq!(campaigns.into_iter().nth(0).unwrap(), campaign);

    let hash = H256::random();
    campaign
        .update_epoch_tx_hash(&mut context.db_connection, hash)
        .context("could not update epoch tx hash")
        .unwrap();

    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get campaign from database");
    assert_eq!(campaigns.len(), 1);

    let campaign_from_db = campaigns.into_iter().nth(0).unwrap();
    assert_eq!(campaign_from_db, campaign);

    // check that there are no more campaigns with a null epoch tx hash
    assert_eq!(
        campaigns::table
            .filter(campaigns::dsl::epoch_tx_hash.is_null())
            .select(Campaign::as_select())
            .load(&mut context.db_connection)
            .expect("could not get campaign by null epoch tx hash from database")
            .len(),
        0
    );
}

#[test]
fn test_epoch_tx_hash_update_multiple_campaigns() {
    let mut context = TestContext::new("campaign_epoch_tx_hash_update_multiple");

    let mut campaign_1 = models::Campaign::create(
        &mut context.db_connection,
        Address::random(),
        100,
        UNIX_EPOCH,
        UNIX_EPOCH,
        "foo".to_owned(),
        Address::random(),
    )
    .expect("could not save campaign 1 to database");
    let campaign_2 = models::Campaign::create(
        &mut context.db_connection,
        Address::random(),
        100,
        UNIX_EPOCH,
        UNIX_EPOCH,
        "bar".to_owned(),
        Address::random(),
    )
    .expect("could not save campaign 2 to database");

    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign_1.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get active campaigns from database");
    assert_eq!(campaigns.len(), 2);
    assert_eq!(&campaigns[1], &campaign_2);
    assert_eq!(&campaigns[0], &campaign_1);

    // check that there are 2 campaigns with a null epoch tx hash nopw
    assert_eq!(
        campaigns::table
            .filter(campaigns::dsl::epoch_tx_hash.is_null())
            .select(Campaign::as_select())
            .load(&mut context.db_connection)
            .expect("could not get campaign by null epoch tx hash from database")
            .len(),
        2
    );

    let hash = H256::random();
    campaign_1
        .update_epoch_tx_hash(&mut context.db_connection, hash)
        .context("could not update campaign 1 epoch tx hash")
        .unwrap();

    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign_1.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get active campaigns from database");
    assert_eq!(campaigns.len(), 2);

    let campaign_1_from_db = &campaigns[1];
    assert_eq!(campaign_1_from_db, &campaign_1);

    let campaign_2_from_db = &campaigns[0];
    assert_eq!(campaign_2_from_db, &campaign_2);

    // check that there is only one campaign with a null epoch tx hash now
    assert_eq!(
        campaigns::table
            .filter(campaigns::dsl::epoch_tx_hash.is_null())
            .select(Campaign::as_select())
            .load(&mut context.db_connection)
            .expect("could not get campaign by null epoch tx hash from database")
            .len(),
        1
    );
}

#[test]
fn test_epoch_tx_hash_deletion() {
    let mut context = TestContext::new("campaign_epoch_tx_hash_deletion");

    // save initial campaign to db
    let campaign = Campaign {
        address: DbAddress(Address::random()),
        chain_id: 100,
        from_ts: UNIX_EPOCH,
        to_ts: UNIX_EPOCH,
        amm: "foo".to_owned(),
        pool: DbAddress(Address::random()),
        last_update_block: None,
        last_epoch_block: None,
        epoch_tx_hash: None,
    };
    diesel::insert_into(campaigns::table)
        .values(&campaign)
        .execute(&mut context.db_connection)
        .context("could not insert campaign into database")
        .expect("could not save campaign to database");

    // get it back and check that it's the same as the one we actually wanted to save
    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get active campaigns from database");
    assert_eq!(campaigns.len(), 1);
    let mut campaign_from_db = campaigns.into_iter().nth(0).unwrap();
    assert_eq!(campaign_from_db, campaign);

    // remove its tx hash
    campaign_from_db
        .delete_epoch_tx_hash(&mut context.db_connection)
        .expect("could not delete epoch tx hash");
    assert!(campaign_from_db.epoch_tx_hash.is_none());

    // get it once again from the database and verify that the tx hash is not there anymore
    let campaigns = models::Campaign::get_all_updatable_for_chain_id(
        &mut context.db_connection,
        campaign.chain_id as u64,
        BlockNumberWithTimestamp {
            number: 1,
            timestamp: 1,
        },
    )
    .expect("could not get active campaigns from database");
    assert_eq!(campaigns.len(), 1);
    let updated_campaign_from_db = campaigns.into_iter().nth(0).unwrap();
    assert_eq!(updated_campaign_from_db, campaign_from_db);
    assert!(updated_campaign_from_db.epoch_tx_hash.is_none());
}
