CREATE TABLE bridged_weighted_positions (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    net_bridged NUMERIC NOT NULL,
    bridged_weight NUMERIC NOT NULL,
    base_weight NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT positive_bridged_weight CHECK(bridged_weight >= 0),
    CONSTRAINT positive_base_weight CHECK(base_weight >= 0)
);