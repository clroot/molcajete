-- Failed sign-ins shared by gateway replicas (GH-231, [auth.throttle]
-- store = "database"), PostgreSQL. Keep in sync with ../sqlite and ../mysql.

-- One failed sign-in: the client address (an IPv6 address as its /64)
-- and the username tried, trimmed and in lower case.
CREATE TABLE molcajete_signin_failure (
    failure_id VARCHAR(36)  NOT NULL PRIMARY KEY,
    address    VARCHAR(64),
    username   VARCHAR(255) NOT NULL,
    failed_at  BIGINT       NOT NULL
);

-- An address a user signed in from, exempt from the username limit for
-- known_address_days.
CREATE TABLE molcajete_signin_known (
    username VARCHAR(255) NOT NULL,
    address  VARCHAR(64)  NOT NULL,
    last_at  BIGINT       NOT NULL,
    PRIMARY KEY (username, address)
);

-- An address or username being refused, until when: tells which replica's
-- refusal started the lockout, recorded once.
CREATE TABLE molcajete_signin_lockout (
    lock_kind VARCHAR(16)  NOT NULL,
    lock_key  VARCHAR(255) NOT NULL,
    until_at  BIGINT       NOT NULL,
    PRIMARY KEY (lock_kind, lock_key)
);

CREATE INDEX molcajete_signin_failure_address ON molcajete_signin_failure (address, failed_at);
CREATE INDEX molcajete_signin_failure_username ON molcajete_signin_failure (username, failed_at);
CREATE INDEX molcajete_signin_failure_time ON molcajete_signin_failure (failed_at);
