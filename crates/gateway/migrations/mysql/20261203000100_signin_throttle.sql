-- Failed sign-ins shared by gateway replicas (GH-231, [auth.throttle]
-- store = "database"), MySQL / MariaDB. Keep in sync with ../sqlite and ../postgres.

-- One failed sign-in: the client address (an IPv6 address as its /64)
-- and the username tried, trimmed and in lower case.
CREATE TABLE molcajete_signin_failure (
    failure_id VARCHAR(36)  NOT NULL PRIMARY KEY,
    address    VARCHAR(64),
    username   VARCHAR(255) NOT NULL,
    failed_at  BIGINT       NOT NULL,
    INDEX molcajete_signin_failure_address (address, failed_at),
    INDEX molcajete_signin_failure_username (username, failed_at),
    INDEX molcajete_signin_failure_time (failed_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

-- An address a user signed in from, exempt from the username limit for
-- known_address_days.
CREATE TABLE molcajete_signin_known (
    username VARCHAR(255) NOT NULL,
    address  VARCHAR(64)  NOT NULL,
    last_at  BIGINT       NOT NULL,
    PRIMARY KEY (username, address)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;

-- An address or username being refused, until when: tells which replica's
-- refusal started the lockout, recorded once.
CREATE TABLE molcajete_signin_lockout (
    lock_kind VARCHAR(16)  NOT NULL,
    lock_key  VARCHAR(255) NOT NULL,
    until_at  BIGINT       NOT NULL,
    PRIMARY KEY (lock_kind, lock_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
