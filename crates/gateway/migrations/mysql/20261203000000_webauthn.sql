-- Passkeys and security keys (GH-229), MySQL / MariaDB. Keep in sync with ../sqlite and ../postgres.

-- A user's WebAuthn credential, usable on the site whose RP id (host) it
-- was registered for. `passkey` is webauthn-rs's record of it as JSON:
-- the public key and the signature counter, nothing secret.
CREATE TABLE molcajete_webauthn_credential (
    credential_id VARCHAR(255) NOT NULL PRIMARY KEY,
    user_id       VARCHAR(36)  NOT NULL,
    rp_id         VARCHAR(255) NOT NULL,
    name          VARCHAR(128) NOT NULL,
    passkey       TEXT         NOT NULL,
    created_at    BIGINT       NOT NULL,
    last_used_at  BIGINT,
    INDEX molcajete_webauthn_credential_user (user_id),
    FOREIGN KEY (user_id) REFERENCES molcajete_user (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

-- A registration or sign-in in progress, keyed by the SHA-256 of the id
-- given to the browser; used once. `state` is webauthn-rs's state as JSON.
CREATE TABLE molcajete_webauthn_ceremony (
    ceremony_hash VARCHAR(64)  NOT NULL PRIMARY KEY,
    user_id       VARCHAR(36),
    kind          VARCHAR(32)  NOT NULL,
    rp_id         VARCHAR(255) NOT NULL,
    state         TEXT         NOT NULL,
    created_at    BIGINT       NOT NULL,
    expires_at    BIGINT       NOT NULL,
    INDEX molcajete_webauthn_ceremony_expires (expires_at),
    FOREIGN KEY (user_id) REFERENCES molcajete_user (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
