-- Two-step sign-in with TOTP (GH-223), MySQL / MariaDB. Keep in sync with ../sqlite and ../postgres.

-- The TOTP secret, encrypted with the [secrets] key; NULL without TOTP.
-- `totp_pending_secret` holds a secret being set up until a first code
-- confirms it. `totp_last_step` is the time step of the last accepted
-- code, so a code is accepted once. `totp_failures` counts wrong codes
-- in a row; too many set `totp_locked_until`.
ALTER TABLE molcajete_user ADD COLUMN totp_secret TEXT;
ALTER TABLE molcajete_user ADD COLUMN totp_pending_secret TEXT;
ALTER TABLE molcajete_user ADD COLUMN totp_last_step BIGINT;
ALTER TABLE molcajete_user ADD COLUMN totp_failures BIGINT NOT NULL DEFAULT 0;
ALTER TABLE molcajete_user ADD COLUMN totp_locked_until BIGINT;

-- Members of the group must use two-step sign-in.
ALTER TABLE molcajete_group ADD COLUMN mfa_required BIGINT NOT NULL DEFAULT 0;

-- Single-use recovery codes, kept as SHA-256 hashes.
CREATE TABLE molcajete_recovery_code (
    user_id    VARCHAR(36) NOT NULL,
    code_hash  VARCHAR(64) NOT NULL,
    created_at BIGINT      NOT NULL,
    PRIMARY KEY (user_id, code_hash),
    FOREIGN KEY (user_id) REFERENCES molcajete_user (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

-- Password sign-ins waiting for a code, keyed by the SHA-256 of the token
-- in their cookie. `attempts` counts the codes tried.
CREATE TABLE molcajete_mfa_login (
    token_hash VARCHAR(64) NOT NULL PRIMARY KEY,
    user_id    VARCHAR(36) NOT NULL,
    attempts   BIGINT      NOT NULL DEFAULT 0,
    created_at BIGINT      NOT NULL,
    expires_at BIGINT      NOT NULL,
    INDEX molcajete_mfa_login_expires (expires_at),
    FOREIGN KEY (user_id) REFERENCES molcajete_user (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
