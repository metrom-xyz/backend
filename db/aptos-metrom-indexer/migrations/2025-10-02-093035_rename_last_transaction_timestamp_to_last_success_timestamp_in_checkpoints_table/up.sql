ALTER TABLE checkpoints
    RENAME COLUMN last_transaction_timestamp TO last_success_timestamp;