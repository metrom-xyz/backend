ALTER TABLE campaigns
ADD points NUMERIC;
---
ALTER TABLE campaigns
ADD CONSTRAINT positive_points CHECK(points > 0);