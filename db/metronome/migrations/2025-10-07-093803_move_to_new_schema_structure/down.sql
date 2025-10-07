DROP TABLE distributables;
DROP TABLE assignments;
ALTER TABLE claims
    RENAME COLUMN asset TO token_address;
DROP TABLE campaign_targets;