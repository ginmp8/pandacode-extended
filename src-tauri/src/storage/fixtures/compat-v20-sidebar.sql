-- Synthetic v20 compatibility shape; not the released stock-v20 schema.
-- Apply after stock-v19.sql. v20 adds title_origin; the canonical v21
-- pinned/sidebar_order columns are included to test that migration's guards.
ALTER TABLE sessions ADD COLUMN title_origin TEXT NOT NULL DEFAULT 'legacy' CHECK(title_origin IN ('legacy','auto','manual'));
ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0,1));
ALTER TABLE sessions ADD COLUMN sidebar_order INTEGER CHECK(sidebar_order >= 0);
