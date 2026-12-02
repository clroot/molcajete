# Authentication

molcajete supports local username/password sign-in, failed sign-in throttling, TOTP two-step verification, WebAuthn passkeys and security keys, OpenID Connect (OIDC) single sign-on, LDAP and Active Directory authentication, and authenticating reverse proxies (trusted headers or signed JWTs). Every configuration key and default is listed in [Configuration Reference](configuration.md).

## Local users and passwords

Users, groups, connections, folders, and grants are stored in the gateway database (SQLite, PostgreSQL, or MySQL/MariaDB).

- **Initial administrator**: if the database has no users at startup and `[[users]]` is empty, the gateway creates `admin` with a random password and writes it to the log (`created the first administrator; sign in and change this password`). `[[users]]` entries in `gateway.toml` are seeded once as `admin` when no user with that name exists; later changes in the web UI are never overwritten by the config file.
- **Password rules**: minimum 8 characters, stored as Argon2id hashes. Changing a user's password, removing it, or disabling the user revokes all of their browser login sessions; disabling or deleting a user also terminates their open remote desktop tunnels.
- **Session cookies**: sign-in sets `molcajete_session` (`HttpOnly`, `SameSite=Strict`, and `Secure` when reached over HTTPS) for `[auth] session_ttl_hours` (12 hours by default).
- **Administrator safeguards**: administrators cannot remove their own `admin` role, disable themselves, or delete their own account, and the database refuses any change that would leave zero enabled administrators.
- **Passwordless local accounts**: when `[oidc]` or `[ldap]` (or `[header_auth]`) is configured, administrators can create users without a local password or click *Remove password* (`removePassword: true`) so those accounts authenticate only through the external provider.

## Repeated failed sign-ins (throttling)

`[auth.throttle]` limits failed password sign-ins and returns `429 Too Many Requests` with `Retry-After` once exceeded. Refused attempts are rejected before checking Argon2id and do not extend the lockout.

- **Per address**: 10 failures from one client IP (IPv6 counted per `/64`) within 5 minutes blocks all usernames from that address.
- **Per username**: 20 failures for one username across any addresses within 15 minutes blocks that username (unknown usernames are counted and answered identically so existence is not leaked).
- **Known-address exemption**: an IP from which the user signed in successfully within the last 30 days (`known_address_days`) is exempt from the per-username limit (though still subject to the per-address limit).
- **Success cleanup**: a successful sign-in clears only that address's failures for that username.
- **Argon2 concurrency limit**: password checks run on a semaphore sized to CPU count (`max_concurrent_verifications`); requests waiting longer than `verification_wait_secs` (10 s) receive `503`.
- **Single vs. multi-replica store**:
  - `store = "memory"` (default): counters live in each gateway replica's memory and reset on restart.
  - `store = "database"`: failures, lockouts, and known addresses are stored in `molcajete_signin_*` tables, shared across all gateway replicas and preserved across restarts.
- **Lifting lockouts**: administrators can view and clear active lockouts under *Users → Sign-in lockouts* (or *Unlock sign-in* on a user), or run [`clear-throttle`](#recovering-access) on the server when `store = "database"`. Each lockout audits `login.throttled`; each unlock audits `login.unlock`.

> [!IMPORTANT]
> Behind a reverse proxy, list the proxy in [`[server] trusted_proxies`](configuration.md#server). Otherwise every user appears to come from the proxy's IP and shares a single per-address limit.

## Two-step sign-in (TOTP)

Users can enable TOTP (RFC 6238: 6 digits, 30-second step, ±1 step clock skew tolerance) under *Two-step sign-in* in the account menu:

- **Recovery codes**: enabling the first second factor generates ten single-use recovery codes shown once. Users can view the remaining count and regenerate a fresh set.
- **Enforcement**: `[auth.mfa] required = true` requires two-step sign-in globally; *Require two-step sign-in* on a [user group](administration.md#user-groups) enforces it per group. Users without a second factor enroll on their next password sign-in before entering the gateway.
- **Scope**: applies to local password and LDAP sign-ins. OIDC and authenticating proxies delegate second-factor checks to the identity provider; API tokens and one-time session links do not prompt for TOTP and cannot modify two-step settings.
- **Rate limits across replicas**: pending MFA logins (`molcajete_mfa` cookie, `molcajete_mfa_login` table) last 5 minutes and allow 5 attempts (expired or exhausted sessions return `410 Gone`). Ten consecutive wrong codes lock TOTP for 15 minutes across all replicas (`login.throttled` with `reason: "code"`).
- **Secret storage**: TOTP secrets are encrypted with the same AES-256-GCM key as stored connection credentials and re-encrypted by `rotate-key`.
- **Resetting**: administrators can reset a user's MFA under *Users → Reset two-step sign-in* (or via [`reset-mfa`](#recovering-access)). **Note:** resetting MFA clears TOTP, recovery codes, *and* all registered passkeys.

## Passkeys and security keys (WebAuthn)

Users can register FIDO2/WebAuthn passkeys (iCloud Keychain, Google Password Manager, 1Password, Windows Hello) and hardware security keys (YubiKey, etc.) under *Two-step sign-in*:

- **As a second factor**: after entering a password, users with a passkey are prompted for it first, with TOTP or a recovery code available as fallback.
- **Passwordless sign-in**: *Sign in with a passkey* on the login page authenticates without typing a username or password (`residentKey: "preferred"`). **Only users with a local password** can use passwordless passkey sign-in; LDAP directory users must enter their directory password first so disabled directory accounts cannot bypass the directory, and OIDC / `[header_auth]` users cannot add passkeys.
- **Two-step status and recovery codes**: having either TOTP or at least one passkey counts as having two-step sign-in enabled. The ten recovery codes are shared between both and generated when the first method is added. Removing the last passkey when no TOTP app is enrolled requires a recovery code (and is refused if MFA is required).
- **Allowed origins (`[auth.webauthn]`)**: passkeys bind to the host they were registered on (`rp_id`). Allowed origins come from `[auth.webauthn] origins`, defaulting to `[server] public_url`. HTTPS is required everywhere except `localhost`. Setting `origins = []` (or omitting both `origins` and `public_url`) disables passkeys.
- **Administrator actions**: administrators can inspect and remove individual passkeys under *Users*, or clear everything with *Reset two-step sign-in*.

## Single sign-on (OpenID Connect)

Adding an `[oidc]` section adds *Sign in with &lt;display_name&gt;* to the login page using Authorization Code Flow with PKCE (`S256`).

### Setup checklist

1. Create an OpenID Connect client in your provider with Authorization Code flow and redirect URI `<gateway-url>/api/auth/oidc/callback` (plus `post_logout_redirect_url` if configured).
2. Provide the client secret via `MOLCAJETE_OIDC_CLIENT_SECRET`, `client_secret_file`, or `client_secret` (omit all three for a public PKCE-only client).
3. Set `issuer` to match the ID token's `iss` claim byte-for-byte (including trailing slashes). Discovery reads `<issuer>/.well-known/openid-configuration`.
4. Ensure your username claim (`username_claim`, default `preferred_username`) cannot be self-edited by users if linking to existing local accounts, and include any scope needed for group claims (`scopes`, default `["profile", "email"]`).

### Account lifecycle and role/group mapping

- **First sign-in**: links to an existing local user with the same username (unless already linked to a different subject at that issuer) or creates a new passwordless user (`auto_create_users = false` restricts access to pre-created users).
- **Stable identity**: subsequent sign-ins match `(issuer, subject)` in `molcajete_user_identity`, so upstream username changes automatically rename the local user if free.
- **Roles**: `admin_groups` and `connection_manager_groups` map provider groups to `admin` and `connection_manager`. With `sync_role = true` (default), leaving those groups lowers the user's own role back to `user`; `sync_role = false` only promotes.
- **Groups**: with `sync_groups = true`, the user's molcajete group memberships are replaced with matching provider groups on every sign-in (`group_prefix` filters which groups match; `create_groups = true` creates missing groups with the `user` role). Changes that would leave zero enabled administrators are skipped with a warning.
- **RP-initiated logout**: signing out redirects to the provider's `end_session_endpoint` when supported.

### Disabling password sign-in and break-glass recovery

Setting `[oidc] password_login = false` hides the password form and rejects `POST /api/auth/login` and passwordless passkey login.

If the OIDC provider is unreachable and no administrator can sign in: temporarily set `password_login = true` (or remove the line), restart the gateway, run `set-password`, sign in, and restore `password_login = false` afterward.

### Sign-in error codes

On failure, the browser returns to `/?login_error=<code>` and the gateway logs details under `single sign-on failed`:

| Code | Meaning |
| --- | --- |
| `expired` | Flow exceeded 10 minutes or finished in a different browser than it started in. |
| `cancelled` | User cancelled at the provider. |
| `unavailable` | Gateway could not reach the OIDC provider. |
| `no_username` | Neither the ID token nor the userinfo endpoint provided `username_claim`. |
| `disabled` | Local account is disabled. |
| `not_allowed` | Account does not exist and `auto_create_users = false`. |
| `username_taken` | Username is already linked to a different subject at this provider. |
| `failed` | Signature/claim validation failure, provider error, or database error. |

### Provider notes

- **Keycloak**: issuer `https://<host>/realms/<realm>`. Add a *Group Membership* mapper with token claim name `groups`, *Full group path* off, and *Add to ID token* on. See `docker/keycloak/` for a working local realm.
- **Authentik**: issuer `https://<host>/application/o/<slug>/` (trailing slash required). The default `profile` scope includes `groups` and `preferred_username`.
- **Microsoft Entra ID**: issuer `https://login.microsoftonline.com/<tenant-id>/v2.0`, `preferred_username` is the UPN. Entra emits group object IDs (unless synced from on-prem AD), so list object IDs in `admin_groups` / `connection_manager_groups`.

## Directory sign-in (LDAP)

With `[ldap]` configured, users enter their directory username and password in the standard login form:

- **Precedence**: accounts that have a local password are verified **only locally**, keeping a local break-glass administrator working when the directory is offline. Users without a local password (or unknown locally when `auto_create_users = true`) authenticate against LDAP. Use *Remove password* on an existing user to migrate them to LDAP.
- **How a bind works**:
  1. Connects to the first reachable URL in `urls` using `ldaps://`, `ldap://` with `start_tls = true`, or plain `ldap://` only if `allow_insecure = true`. Extra CAs go in `ca_file`.
  2. Searches `user_base_dn` with `user_filter` (RFC 4515 escaped `{username}`) using `bind_dn` (requiring a single match), or builds the DN directly from `user_dn_template` (RFC 4514 escaped).
  3. Reads groups from `group_base_dn` using `group_filter` (`{dn}` and `{username}`).
  4. Rejects empty passwords immediately (preventing anonymous binds), then binds as the user's DN with the supplied password.
- **Linking and sync**: tracks directory entries by `id_attribute` (`entryUUID` default, `objectGUID` for Active Directory) under issuer `ldap`, supports `admin_groups`, `connection_manager_groups`, `sync_role`, `sync_groups`, `create_groups`, and `group_prefix`, and enforces [two-step sign-in](#two-step-sign-in-totp) and [throttling](#repeated-failed-sign-ins-throttling). Unreachable directories return `503` without counting toward throttle limits.
- **Active Directory & OpenLDAP examples**:
  - Active Directory: `user_filter = "(&(objectClass=user)(sAMAccountName={username}))"`, `username_attribute = "sAMAccountName"`, `id_attribute = "objectGUID"`, nested groups `group_filter = "(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={dn}))"`. Use `ldaps://` and `ca_file`.
  - OpenLDAP: defaults match `inetOrgPerson` + `groupOfNames`; for `posixGroup` use `group_filter = "(memberUid={username})"`. See `docker/ldap/` for local test containers.

### Directory failure reasons

Login fails in the UI as *Incorrect username or password.*; the audit log (`login.failure`, `source: "ldap"`) and gateway logs (`directory sign-in failed`) record the exact reason:

| Reason | Meaning |
| --- | --- |
| `unknown_user`, `wrong_password` | Entry missing, multiple entries matched, or directory rejected credentials (including disabled/locked/expired AD accounts). |
| `not_allowed` | Credentials valid, but user does not exist locally and `auto_create_users = false`. |
| `username_taken` | Username is already linked to a different directory entry. |
| `disabled` | Local molcajete account is disabled. |
| `invalid_username` | Value of `username_attribute` violates molcajete username rules. |
| `directory_unavailable` | No URL answered or TLS verification failed (`503`). |
| `directory_error` | Bind/search failed or entry lacked `username_attribute` / `id_attribute` (`503`). |

## Authenticating reverse proxy (`[header_auth]`)

When an authenticating reverse proxy (oauth2-proxy, Authelia, Authentik Proxy, Pomerium, Cloudflare Access) authenticates users upstream, `[header_auth]` accepts identity directly from requests (skipping molcajete's login form and MFA):

### Plain header mode

Requires `[header_auth] trusted_proxies` listing the exact IP/CIDR of the proxy whose TCP connection reaches the gateway (separate from `[server] trusted_proxies`). Requests from any other TCP peer ignore `user_header` and `groups_header`. Ensure the proxy strips/overwrites any client-supplied `Remote-User` header and exposes no bypass route directly to the gateway port.

### Signed JWT mode (`[header_auth.jwt]`)

Reads a proxy-signed JWT (`Cf-Access-Jwt-Assertion` for Cloudflare Access, `X-Pomerium-Jwt-Assertion` for Pomerium) and validates:
- Public-key signature (`RS*`, `PS*`, `ES*`, `EdDSA` only) against JWKS fetched from `jwks_url` (cached 1 h, refreshed on unknown `kid` at most once per 60 s).
- `iss`, `aud`, `exp`, `nbf` (60 s leeway), and non-empty `sub` (refusing service tokens without a user subject).
- `trusted_proxies` may be omitted when using JWTs, or still set to restrict peers.

### Behavior

- **Precedence**: API tokens (`Authorization: Bearer`) override `[header_auth]`, and `[header_auth]` overrides session cookies.
- **Caching**: group/role sync runs on first sight, whenever `username` or groups change, and periodically after `sync_interval_secs` (300 s default); `login.success` (`source: "header"`) is audited once per `session_ttl_hours`.
- **Sign-out**: *Sign out* redirects to `logout_url`; without it, the next proxied request immediately re-authenticates the user.

## Recovering access

All recovery commands operate directly on the configured database (stopped or running) using the same `--config`, `--database-url`, or `--data-dir`:

```sh
# Create or promote an enabled admin and set password (min 8 chars) from stdin
echo 'new-password' | molcajete-gateway --config gateway.toml set-password admin

# Disable TOTP, clear recovery codes, and remove all passkeys for a user
molcajete-gateway --config gateway.toml reset-mfa admin

# Clear lockouts when [auth.throttle] store = "database"
molcajete-gateway --config gateway.toml clear-throttle --username admin
molcajete-gateway --config gateway.toml clear-throttle --address 203.0.113.9
molcajete-gateway --config gateway.toml clear-throttle --all
```
