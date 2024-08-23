CREATE TABLE blacklists (
    chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    list BYTEA [] NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT list_length CHECK (array_length(list, 1) <= 20),
    CONSTRAINT valid_list CHECK (validate_addresses_array(list))
);