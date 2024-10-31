CREATE TABLE kpi_measurements (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    "percentage" DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, "from", "to"),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
)