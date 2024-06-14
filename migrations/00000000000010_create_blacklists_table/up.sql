CREATE TABLE blacklists (
    campaign_id BYTEA NOT NULL PRIMARY KEY,
    list BYTEA[] NOT NULL,

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT list_length CHECK (array_length(list, 1) <= 20),
    CONSTRAINT valid_list CHECK (validate_addresses_array(list))
);