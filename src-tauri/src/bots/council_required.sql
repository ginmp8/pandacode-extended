-- Opt-in is negative authority only: a marker blocks ordinary delivery but
-- never substitutes for an original request, pinned cycle or native verdict.
CREATE TABLE IF NOT EXISTS extended_channel_council_required_posts(
    message_id TEXT PRIMARY KEY REFERENCES bot_shared_channel_messages(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS extended_channel_council_required_deliveries(
    delivery_id TEXT PRIMARY KEY REFERENCES bot_shared_channel_deliveries(id) ON DELETE CASCADE
);

-- Existing v45 databases may retain only one source of evidence. Use the
-- exact isolated Desktop thread identity; a prefix alone is not a match.
INSERT OR IGNORE INTO extended_channel_council_required_posts(message_id)
SELECT message_id FROM extended_channel_council_requests
UNION
SELECT d.message_id
FROM bot_shared_channel_deliveries d
JOIN extended_channel_council_deliveries c ON c.delivery_id=d.id
UNION
SELECT d.message_id
FROM bot_shared_channel_deliveries d
JOIN extended_channel_council_acceptances a ON a.delivery_id=d.id
UNION
SELECT d.message_id
FROM bot_shared_channel_deliveries d
JOIN extended_channel_council_followups f ON f.delivery_id=d.id
UNION
SELECT d.message_id
FROM bot_shared_channel_deliveries d
JOIN bot_threads t
    ON t.session_id=d.session_id AND t.bot_id=d.bot_id
    AND t.channel_id='desktop' AND t.external_id='channel-council:' || d.id;

INSERT OR IGNORE INTO extended_channel_council_required_deliveries(delivery_id)
SELECT d.id
FROM bot_shared_channel_deliveries d
JOIN extended_channel_council_required_posts p ON p.message_id=d.message_id;

CREATE TRIGGER IF NOT EXISTS extended_channel_council_required_request_insert
AFTER INSERT ON extended_channel_council_requests
BEGIN
    INSERT OR IGNORE INTO extended_channel_council_required_posts(message_id)
    VALUES(NEW.message_id);
    INSERT OR IGNORE INTO extended_channel_council_required_deliveries(delivery_id)
    SELECT id FROM bot_shared_channel_deliveries WHERE message_id=NEW.message_id;
END;

CREATE TRIGGER IF NOT EXISTS extended_channel_council_required_link_insert
AFTER INSERT ON extended_channel_council_deliveries
BEGIN
    INSERT OR IGNORE INTO extended_channel_council_required_posts(message_id)
    SELECT message_id FROM bot_shared_channel_deliveries WHERE id=NEW.delivery_id;
    INSERT OR IGNORE INTO extended_channel_council_required_deliveries(delivery_id)
    SELECT sibling.id
    FROM bot_shared_channel_deliveries linked
    JOIN bot_shared_channel_deliveries sibling ON sibling.message_id=linked.message_id
    WHERE linked.id=NEW.delivery_id;
END;

CREATE TRIGGER IF NOT EXISTS extended_channel_council_required_delivery_insert
AFTER INSERT ON bot_shared_channel_deliveries
WHEN EXISTS(SELECT 1 FROM extended_channel_council_required_posts WHERE message_id=NEW.message_id)
BEGIN
    INSERT OR IGNORE INTO extended_channel_council_required_deliveries(delivery_id)
    VALUES(NEW.id);
END;
