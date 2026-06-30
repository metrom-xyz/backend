-- amm_pool_lp_tokens is a resolver cache; existing rows predate the token
-- address columns and cannot be backfilled, so clear it before adding the
-- NOT NULL columns. The resolver repopulates on demand.
DELETE FROM amm_pool_lp_tokens;

ALTER TABLE amm_pool_lp_tokens
    ADD COLUMN base_token_address BYTEA NOT NULL,
    ADD COLUMN quote_token_address BYTEA NOT NULL;
