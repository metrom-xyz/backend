ALTER TABLE campaign_targets
    ADD COLUMN protocol_slug TEXT,
    ADD COLUMN protocol_resolved BOOLEAN NOT NULL DEFAULT FALSE;

CREATE INDEX campaign_targets_protocol_slug_idx
    ON campaign_targets (protocol_slug)
    WHERE protocol_slug IS NOT NULL;
