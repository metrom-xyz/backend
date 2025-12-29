ALTER TABLE pool_versions
ADD COLUMN "timestamp" TIMESTAMP(0);
ALTER TABLE tick_versions
ADD COLUMN "timestamp" TIMESTAMP(0);
ALTER TABLE position_versions
ADD COLUMN "timestamp" TIMESTAMP(0);