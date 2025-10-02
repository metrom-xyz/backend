ALTER TABLE checkpoints
    RENAME COLUMN last_success_timestamp TO last_transaction_timestamp;