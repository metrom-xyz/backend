ALTER TABLE bridged_weighted_positions DROP CONSTRAINT bridged_weighted_positions_pkey;
ALTER TABLE bridged_weighted_positions
ADD CONSTRAINT bridged_weighted_positions_pkey PRIMARY KEY (chain_type, chain_id, campaign_id, id);