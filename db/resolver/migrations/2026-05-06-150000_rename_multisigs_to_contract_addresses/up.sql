-- Row presence in `contract_addresses` means "we have classified this address
-- as a smart contract on-chain". `is_multisig` adds the further classification
-- so we don't have to re-query the multisig data sources on every request.
--
-- EOAs are intentionally not cached: they can flip to contracts via CREATE2
-- (counterfactual Safes, ERC-4337 smart accounts, etc.), so caching a
-- `false` would silently rot. Re-checking EOAs against the chain adapter on
-- every run is cheap (batched `eth_getCode`).
ALTER TABLE multisigs RENAME TO contract_addresses;

ALTER TABLE contract_addresses
    ADD COLUMN is_multisig BOOLEAN NOT NULL DEFAULT TRUE;

ALTER TABLE contract_addresses
    ALTER COLUMN is_multisig DROP DEFAULT;
