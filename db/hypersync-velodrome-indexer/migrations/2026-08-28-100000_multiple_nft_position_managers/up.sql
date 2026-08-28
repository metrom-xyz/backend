ALTER TABLE positions ADD COLUMN nft_position_manager BYTEA;

CREATE INDEX positions_nft_position_manager_idx
    ON positions (chain_id, nft_position_manager, id);
