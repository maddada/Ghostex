-- CDXC:Coordinators 2026-12-13 WHY:
-- GitHub #1604: stable role addresses for coordinators, Chiefs and GBots (`role_addresses`),
-- resumable handoff receipts and retry deduplication (`role_handoffs`, `handoff_imported_items`),
-- persisted compaction counters (`role_compaction_counters`), and owner-granted scoped archive
-- grants (`cleanup_scope_grants`). Purely additive new tables and indexes on those new tables so
-- older gxserver builds and v11.2.1+ phones continue working unchanged on rollback.

CREATE TABLE IF NOT EXISTS role_addresses (
    roleId TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    scopeId TEXT NOT NULL,
    slug TEXT NOT NULL,
    displayName TEXT NOT NULL,
    roleKind TEXT NOT NULL,
    targetServerId TEXT NOT NULL,
    targetProjectId TEXT NOT NULL,
    targetSessionId TEXT NOT NULL,
    targetGlobalRef TEXT NOT NULL,
    previousTargetsJson TEXT NOT NULL DEFAULT '[]',
    policyJson TEXT NOT NULL DEFAULT '{}',
    version INTEGER NOT NULL DEFAULT 1,
    createdBy TEXT,
    createdAt TEXT NOT NULL,
    updatedAt TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_role_addresses_scope_slug
    ON role_addresses(scope, scopeId, slug);

CREATE INDEX IF NOT EXISTS idx_role_addresses_target
    ON role_addresses(targetProjectId, targetSessionId);

CREATE TABLE IF NOT EXISTS role_handoffs (
    handoffId TEXT PRIMARY KEY,
    roleId TEXT,
    roleKind TEXT NOT NULL,
    sourceServerId TEXT NOT NULL,
    sourceProjectId TEXT NOT NULL,
    sourceSessionId TEXT NOT NULL,
    sourceGlobalRef TEXT NOT NULL,
    targetServerId TEXT,
    targetProjectId TEXT,
    targetSessionId TEXT,
    targetGlobalRef TEXT,
    state TEXT NOT NULL,
    optionsJson TEXT NOT NULL DEFAULT '{}',
    receiptJson TEXT NOT NULL DEFAULT '{}',
    unresolvedCount INTEGER NOT NULL DEFAULT 0,
    acknowledgedAt TEXT,
    acknowledgedBy TEXT,
    committedAt TEXT,
    createdBy TEXT,
    createdAt TEXT NOT NULL,
    updatedAt TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_role_handoffs_source
    ON role_handoffs(sourceProjectId, sourceSessionId, updatedAt DESC);

CREATE INDEX IF NOT EXISTS idx_role_handoffs_target
    ON role_handoffs(targetProjectId, targetSessionId, updatedAt DESC);

CREATE TABLE IF NOT EXISTS handoff_imported_items (
    sourceProjectId TEXT NOT NULL,
    sourceSessionId TEXT NOT NULL,
    targetProjectId TEXT NOT NULL,
    targetSessionId TEXT NOT NULL,
    itemKind TEXT NOT NULL,
    sourceFingerprint TEXT NOT NULL,
    targetRef TEXT NOT NULL,
    handoffId TEXT,
    importedAt TEXT NOT NULL,
    PRIMARY KEY (sourceProjectId, sourceSessionId, targetProjectId, targetSessionId, itemKind, sourceFingerprint)
);

CREATE TABLE IF NOT EXISTS role_compaction_counters (
    projectId TEXT NOT NULL,
    sessionId TEXT NOT NULL,
    compactionCount INTEGER NOT NULL DEFAULT 0,
    lastCompactionId TEXT,
    lastCompactedAt TEXT,
    maxCompactionsPolicy INTEGER,
    suggestedAt TEXT,
    updatedAt TEXT NOT NULL,
    PRIMARY KEY (projectId, sessionId)
);

CREATE TABLE IF NOT EXISTS cleanup_scope_grants (
    grantId TEXT PRIMARY KEY,
    granteeRole TEXT NOT NULL,
    scopeKind TEXT NOT NULL,
    scopeTarget TEXT NOT NULL,
    actionsJson TEXT NOT NULL DEFAULT '["archive"]',
    grantedBy TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    expiresAt TEXT,
    revokedAt TEXT,
    createdAt TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_cleanup_scope_grants_active
    ON cleanup_scope_grants(granteeRole, scopeKind, revokedAt);

PRAGMA user_version = 104;
