CREATE TABLE kpi_reward_distributions (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    distributed_at TIMESTAMP(0) NOT NULL,
    distributed NUMERIC NOT NULL,
    reimbursed NUMERIC NOT NULL,
    PRIMARY KEY (
        chain_id,
        campaign_id,
        token_address,
        distributed_at
    ),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT fk_reward FOREIGN KEY (chain_id, campaign_id, token_address) REFERENCES rewards(chain_id, campaign_id, token_address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT token_address_length CHECK (LENGTH(token_address) = 20),
    CONSTRAINT positive_distributed CHECK (distributed >= 0),
    CONSTRAINT positive_reimbursed CHECK (reimbursed >= 0)
)