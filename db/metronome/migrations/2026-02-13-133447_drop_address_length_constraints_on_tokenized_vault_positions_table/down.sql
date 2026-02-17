ALTER TABLE tokenized_vault_positions
ADD CONSTRAINT owner_length CHECK (LENGTH("owner") = 20);