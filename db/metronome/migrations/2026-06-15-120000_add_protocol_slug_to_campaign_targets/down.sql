DROP INDEX IF EXISTS campaign_targets_protocol_slug_idx;

ALTER TABLE campaign_targets
    DROP COLUMN IF EXISTS protocol_resolved,
    DROP COLUMN IF EXISTS protocol_slug;
