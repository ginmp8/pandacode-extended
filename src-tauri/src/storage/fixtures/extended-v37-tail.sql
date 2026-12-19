-- Frozen Extended v37 additive bot DDL from 89621f8a77def770bd3109d77a7b7461318129f0.
-- Apply to the identical stock v36 empty-schema prefix, before seeding.
-- The v37 migration repeats the common bot upgrade and adds these sidecars.
CREATE TABLE IF NOT EXISTS extended_bot_context(
            bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
            fresh_each_message INTEGER NOT NULL DEFAULT 0 CHECK(fresh_each_message IN (0,1))
        );
        CREATE TABLE IF NOT EXISTS extended_bot_channel_history(
            bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
            include_history INTEGER NOT NULL DEFAULT 1 CHECK(include_history IN (0,1))
        );
        CREATE TABLE IF NOT EXISTS extended_bot_channel_history_overrides(
            bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
            channel_id TEXT NOT NULL REFERENCES bot_shared_channels(id) ON DELETE CASCADE,
            mode TEXT NOT NULL CHECK(mode IN ('include','exclude')),
            PRIMARY KEY(bot_id,channel_id)
        );
CREATE TABLE IF NOT EXISTS extended_bot_channel_actions(
            message_id TEXT PRIMARY KEY,
            kind TEXT NOT NULL CHECK(kind IN ('post','assignment')),
            origin_bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
            origin_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            origin_channel_id TEXT NOT NULL,
            origin_external_id TEXT NOT NULL,
            recipients TEXT NOT NULL CHECK(json_valid(recipients)),
            parent_request_id TEXT,
            depth INTEGER NOT NULL CHECK(depth BETWEEN 0 AND 3),
            route TEXT NOT NULL CHECK(json_valid(route)),
            idempotency_key TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS extended_bot_channel_origin
            ON extended_bot_channel_actions(origin_session_id,created_at,message_id);
        CREATE TABLE IF NOT EXISTS extended_bot_channel_results(
            delivery_id TEXT PRIMARY KEY,
            result TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('sending','sent','failed')),
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS extended_bot_direct_routes(
            message_id TEXT PRIMARY KEY,
            source_delivery_id TEXT,
            parent_request_id TEXT,
            route TEXT NOT NULL CHECK(json_valid(route))
        );
DELETE FROM extended_bot_channel_results WHERE delivery_id NOT IN
           (SELECT id FROM bot_shared_channel_deliveries);
         DELETE FROM extended_bot_direct_routes WHERE message_id NOT IN
           (SELECT id FROM bot_messages);
         DELETE FROM extended_bot_channel_actions WHERE message_id NOT IN
           (SELECT id FROM bot_shared_channel_messages);
PRAGMA user_version=37;
