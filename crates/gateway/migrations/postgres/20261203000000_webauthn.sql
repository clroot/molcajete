-- Passkeys and security keys (GH-229), PostgreSQL. Keep in sync with ../sqlite and ../mysql.

-- A user's WebAuthn credential, usable on the site whose RP id (host) it
-- was registered for. `passkey` is webauthn-rs's record of it as JSON:
-- the public key and the signature counter, nothing secret.
CREATE TABLE molcajete_webauthn_credential (
    credential_id VARCHAR(255) NOT NULL PRIMARY KEY,
    user_id       VARCHAR(36)  NOT NULL REFERENCES molcajete_user (user_id) ON DELETE CASCADE,
    rp_id         VARCHAR(255) NOT NULL,
    name          VARCHAR(128) NOT NULL,
    passkey       TEXT         NOT NULL,
    created_at    BIGINT       NOT NULL,
    last_used_at  BIGINT
);

CREATE INDEX molcajete_webauthn_credential_user ON molcajete_webauthn_credential (user_id);

-- A registration or sign-in in progress, keyed by the SHA-256 of the id
-- given to the browser; used once. `state` is webauthn-rs's state as JSON.
CREATE TABLE molcajete_webauthn_ceremony (
    ceremony_hash VARCHAR(64)  NOT NULL PRIMARY KEY,
    user_id       VARCHAR(36)  REFERENCES molcajete_user (user_id) ON DELETE CASCADE,
    kind          VARCHAR(32)  NOT NULL,
    rp_id         VARCHAR(255) NOT NULL,
    state         TEXT         NOT NULL,
    created_at    BIGINT       NOT NULL,
    expires_at    BIGINT       NOT NULL
);

CREATE INDEX molcajete_webauthn_ceremony_expires ON molcajete_webauthn_ceremony (expires_at);
