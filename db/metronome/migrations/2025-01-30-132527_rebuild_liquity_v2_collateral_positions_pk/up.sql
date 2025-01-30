ALTER TABLE liquity_v2_collateral_positions DROP CONSTRAINT liquity_v2_collateral_positions_pkey;
ALTER TABLE liquity_v2_collateral_positions
ADD PRIMARY KEY (chain_id, campaign_id, id, token_address);