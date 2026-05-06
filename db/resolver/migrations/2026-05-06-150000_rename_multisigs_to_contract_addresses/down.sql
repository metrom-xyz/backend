DELETE FROM contract_addresses WHERE is_multisig = FALSE;

ALTER TABLE contract_addresses DROP COLUMN is_multisig;

ALTER TABLE contract_addresses RENAME TO multisigs;
