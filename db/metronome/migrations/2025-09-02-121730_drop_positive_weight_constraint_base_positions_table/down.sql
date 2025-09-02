ALTER TABLE base_weighted_positions
ADD CONSTRAINT positive_weight CHECK (weight >= 0);