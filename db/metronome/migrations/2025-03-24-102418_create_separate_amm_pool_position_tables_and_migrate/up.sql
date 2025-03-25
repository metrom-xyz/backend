ALTER TABLE amm_pool_liquidity_positions
    RENAME TO concentrated_amm_pool_liquidity_positions;
CREATE TABLE full_range_amm_pool_liquidity_positions (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, owner),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT positive_liquidity CHECK(liquidity >= 0)
);
WITH moved_rows AS (
    DELETE FROM concentrated_amm_pool_liquidity_positions
    WHERE lower_tick IS NULL
    RETURNING chain_id,
        campaign_id,
        owner,
        liquidity
)
INSERT INTO full_range_amm_pool_liquidity_positions (chain_id, campaign_id, owner, liquidity)
SELECT *
FROM moved_rows;