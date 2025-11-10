ALTER TABLE tokenized_vault_positions DROP CONSTRAINT tokenized_vault_positions_pkey;
---
ALTER TABLE tokenized_vault_positions
ADD CONSTRAINT tokenized_vault_positions_pkey PRIMARY KEY (
        chain_type,
        chain_id,
        campaign_id,
        owner,
        vault_id
    );