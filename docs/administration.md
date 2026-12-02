# Administration

Who can sign in, what they can open, who is connected now, what is recorded, and who changed what. Everything here is done in the gateway's web UI (*Connections*, *Users*, *Groups*, *Active sessions*, *Connection history*, *Recordings*, *Audit log*, *API tokens*) or its JSON API, and stored in the gateway's database. The settings in `gateway.toml` that these features read are listed in the [configuration reference](deployment.md#configuration-reference).

## Users and passwords

Like Guacamole's JDBC authentication, the gateway keeps users, groups, connections, folders and grants in a database (PostgreSQL, MySQL/MariaDB or SQLite; see [`[database]`](deployment.md#database)). The schema is created and migrated when the gateway starts.

### The first administrator

- With no user in the database, the gateway creates an `admin` account with a random password and writes the password to its log (`created the first administrator; sign in and change this password`).
- `[[users]]` entries in `gateway.toml` are created as administrators when no user of that name exists yet. Afterwards the file is not read for them again: passwords and roles changed in the web UI stay as they are.

```toml
[[users]]
username = "admin"
password = "change-me"
```

### Managing users

Administrators manage users under *Users*: username, password, role, groups, direct grants (see [connections and who can open them](#connections-and-who-can-open-them)) and *Disabled*.

- Passwords need at least 8 characters. They are stored as Argon2id hashes.
- Setting a new password, or disabling a user, signs that user out of every browser. Disabling or deleting a user also ends their open remote desktop sessions ([Sessions that end by themselves](#sessions-that-end-by-themselves)). A disabled user cannot sign in, whichever way they try.
- Everyone with a password can change it with *Change password* in the side menu; this signs them out everywhere too. Users without a password do not see the item.
- Administrators cannot remove their own administrator role, disable themselves or delete their own account, and at least one enabled administrator always remains: a change that would leave none is refused.
- With [single sign-on](#single-sign-on-openid-connect) or a [directory](#directory-sign-in-ldap) configured, a user can be created without a password, or have theirs removed (*Remove password*); such a user signs in only through those.

A login session lasts 12 hours (`[auth] session_ttl_hours`). The session cookie is `HttpOnly` and `SameSite=Strict`, and `Secure` when the browser reached the gateway over HTTPS.

### Repeated failed sign-ins

The gateway counts failed password sign-ins and, past a limit, refuses further attempts for a while with `429 Too Many Requests` and a `Retry-After` header. The login page shows *Too many failed sign-ins. Try again in 5 minutes.* Refused attempts are turned away before the password is checked, and do not count as failures themselves.

- **Per address.** 10 failures from one client address within 5 minutes, whatever usernames were tried, and that address is refused for any username until the oldest of them is 5 minutes old. Other addresses are not affected. An IPv6 address counts as its /64.
- **Per username.** 20 failures for one username within 15 minutes, from any number of addresses, and that username is refused, which stops a guess spread over many addresses. Unknown usernames are counted and answered in the same way, so the answer does not tell whether a user exists.
- **The user's own addresses stay open.** An address the user signed in from within the last 30 days is exempt from the username limit (not from the address limit), so someone guessing a user's password from elsewhere cannot lock them out of their usual places. From a new address the user waits like anyone else, or signs in through [single sign-on](#single-sign-on-openid-connect), which is not throttled: the identity provider checks the password and throttles its own form.
- **A successful sign-in** forgets that address's failures for that username only. Signing in to one's own account does not clear guesses at another account from the same address.
- **Password checks run a few at a time** (as many as the server has CPUs), so a burst of sign-ins cannot take the CPU from open sessions. A sign-in that waits more than 10 seconds for its turn gets `503` and can be retried.

By default the counters are kept in memory, per gateway replica, and a restart clears them. With several replicas each one counts on its own, so an attacker gets that many times the attempts; `[auth.throttle] store = "database"` keeps the failures, the lockouts and the addresses users signed in from in the database instead, shared by every replica and kept over restarts. Each lockout is recorded once in the audit log as `login.throttled` and counted in `molcajete_gateway_logins_throttled_total` ([observability.md](observability.md#gateway)); the limits are set in [`[auth.throttle]`](deployment.md#auth).

**Lifting a lockout early.** *Sign-in lockouts* under *Users* lists who is locked out (a username or an address) and until when, and unlocks one or everyone; *Unlock sign-in* in a user's settings forgets that user's failed sign-ins. In memory, this sees and clears only the lockouts of the gateway replica that answers; with the database, all of them. From the server, [`clear-throttle`](#recovering-access) does the same with the database store. Each unlock is recorded as `login.unlock`.

Behind a reverse proxy, the client's address is only known when the proxy is listed in [`[server] trusted_proxies`](deployment.md#reverse-proxy). Otherwise every user has the proxy's address and they share the per-address limit: a few typing mistakes anywhere would lock everyone out for five minutes.

### Two-step sign-in

A user can ask for a code from an authenticator app (Google Authenticator, Microsoft Authenticator, 1Password, Aegis, …) after their password: *Two-step sign-in* in the side menu shows a QR code to scan, and the first code from the app turns it on. The codes are the usual six digits that change every 30 seconds (TOTP, RFC 6238); one from the 30 seconds before or after is accepted too, for phones whose clock is a little off, and each code works once.

- **Recovery codes.** Turning it on shows ten recovery codes, once. Each can stand in for a code from the app one time, for a lost or broken phone. *Two-step sign-in* shows how many are left and makes a new set, which replaces the old one.
- **Turning it off** takes a code from the app or a recovery code, and is not offered when it is required.
- **Requiring it.** `[auth.mfa] required = true` ([configuration](deployment.md#auth)) requires it of every user; *Require two-step sign-in* on a [user group](#user-groups) requires it of the group's members. A user who must use it and has not set it up does so at their next sign-in, after the password and before reaching the gateway. A change does not end sessions that are already open.
- **Only password sign-ins** ask for a code. [Single sign-on](#single-sign-on-openid-connect) leaves the second factor to the identity provider: require it there. This also holds for a user who has a password here and is linked to an identity at the provider. [API tokens](#api-tokens) and [one-time session links](#one-time-session-links) are not asked for one either; creating a token needs a signed-in session, which asked for a code. A token cannot turn two-step sign-in on or off, or reset it for someone.
- **Guessing.** A wrong code counts as a failed sign-in in the [limits above](#repeated-failed-sign-ins). The code step of a sign-in lasts five minutes and takes five codes, after which the user signs in again from the password; ten wrong codes in a row refuse every code for that user for fifteen minutes. These two limits are kept in the database, so they hold across gateway replicas.
- **Lost phone and recovery codes.** An administrator turns two-step sign-in off for a user with *Reset two-step sign-in* under *Users*; when it is required, the user sets it up again at their next sign-in. Without an administrator who can sign in, use [`reset-mfa`](#recovering-access) on the server.

The secret of each user is encrypted in the database with the key of the [stored credentials](#stored-credentials) and goes with it: back the key up with the database, and [`rotate-key`](deployment.md#rotating-the-key) re-encrypts the secrets too. The *Users* list shows who has it on.

### Passkeys and security keys

Instead of, or besides, an authenticator app, a user can add passkeys (kept by the phone, the computer or a password manager such as iCloud Keychain, Google Password Manager or 1Password) and security keys (YubiKey and the like) under *Two-step sign-in*. They cannot be phished: the browser lets a passkey sign only for the site it was made for, so a fake page gets nothing it can use.

- **As the second step.** After the password, a user with a passkey is offered it first; the authenticator app or a recovery code is still there for when the passkey is not at hand.
- **Alone.** *Sign in with a passkey* on the login page signs a user in without their username or password: the passkey proves they hold the device and unlocked it (fingerprint, face or PIN), two factors at once. This works for users with a password here. Users from a [directory](#directory-sign-in-ldap) use passkeys only after their directory password, so that a person removed or disabled in the directory cannot keep signing in; users of single sign-on and of an [authenticating proxy](#sign-in-through-an-authenticating-proxy) sign in there and add no passkeys.
- **Two-step sign-in is on** when the user has an authenticator app or at least one passkey, and a user who must use it chooses either when they set it up. The ten recovery codes come with the first of the two and serve both. Removing the last passkey of someone without an authenticator app takes a recovery code, as turning the app off does, and is refused when two-step sign-in is required.
- **Which address.** A passkey works only at the address it was added at. `[auth.webauthn] origins` lists the addresses that allow passkeys, by default `[server] public_url`; elsewhere (an internal address, say) the user signs in with the authenticator app or a recovery code. Passkeys need HTTPS, except at `localhost`.
- **Administrators** see each user's passkeys under *Users*, remove one (for a lost key), and *Reset two-step sign-in* removes them all along with the authenticator app and the recovery codes.

Passkeys add no secret to the database: it keeps each passkey's public key and signature counter.

### Recovering access

`set-password` sets a user's password from standard input and makes the account an enabled administrator, creating it if it does not exist. It works directly on the database, so the gateway does not need to be running:

```sh
echo 'new-password' | molcajete-gateway --config gateway.toml set-password admin
```

In a container, run it in the gateway container with the same configuration (and `MOLCAJETE_DATABASE_URL` or `MOLCAJETE_DATA_DIR`, if set).

`clear-throttle` lifts a lockout from [failed sign-ins](#repeated-failed-sign-ins) for a username, an address or everyone, with `[auth.throttle] store = "database"` (in memory, the running gateway holds them: use the web UI or restart it):

```sh
molcajete-gateway --config gateway.toml clear-throttle --username admin
molcajete-gateway --config gateway.toml clear-throttle --address 203.0.113.9
molcajete-gateway --config gateway.toml clear-throttle --all
```

`reset-mfa` turns [two-step sign-in](#two-step-sign-in) off for a user, the same way, for an administrator who lost both their phone and their recovery codes:

```sh
molcajete-gateway --config gateway.toml reset-mfa admin
```

## Roles

Each user and each user group has one of three roles. A user's effective role, the one the gateway checks, is the highest of their own and their groups' roles.

| Role | In the API | Can |
| --- | --- | --- |
| User | `user` | Open the connections granted to them. |
| Connection manager | `connection_manager` | Also open every connection; create, edit, move and delete connections and folders; grant them to users and groups. Cannot manage users, groups, roles or recordings. |
| Administrator | `admin` | Everything, including users, groups, roles and recordings. |

Connection managers see the parameters of every connection except [stored credentials](#stored-credentials), which nobody can read back, administrators included. They can turn recording on or off for a connection, but only administrators can open the recordings.

## User groups

Administrators manage groups under *Groups*. A group has a name, a role, members, and grants of its own.

- Members share the group's grants: grant a folder to a group once instead of to each person.
- Members get the group's role when it is higher than their own. A group with the `admin` role makes all its members administrators.
- Removing someone from a group takes away what the group gave them and leaves their own grants. Deleting a group does the same for every member.
- With single sign-on, group memberships can follow the identity provider's groups ([`sync_groups`](#roles-and-groups-from-the-provider)).

## Connections and who can open them

### Connections

Connection managers and administrators create and edit connections under *Connections*. A connection has:

- an **id**, used in the session's address (`#/connect/<id>`); 1–64 letters, digits, `-`, `_` or `.`, fixed once created;
- a **name** shown in the list;
- a **protocol**: VNC, RDP, SSH, Telnet or Kubernetes;
- the **parameters** sent to the daemon in Guacamole's `connect` instruction. The form has fields for the common ones (host name, port, credentials; for RDP also the domain, security mode, keyboard layout, resizing the desktop to the window and display scale; for SSH a private key and font size; for Kubernetes namespace, pod and container). Any other Guacamole parameter can be added under *Advanced* as a name and value. Empty values are not stored;
- for RDP, **visual effects**, which the connection otherwise asks the server to turn off: *Show the desktop wallpaper* (`enable-wallpaper`), *Window themes* (`enable-theming`), *Font smoothing (ClearType)* (`enable-font-smoothing`), *Show window contents while dragging* (`enable-full-window-drag`), *Desktop composition (transparency, shadows)* (`enable-desktop-composition`) and *Menu animations* (`enable-menu-animations`). A switch that is on stores `true`, one that is off stores nothing, and values set under *Advanced* show on the switches. Each effect sends more over the network, and a host's group policy can still turn it off;
- optionally a **daemon** of its own (*Advanced → guacd host / port*) instead of the gateway's default `[guacd]`: this is how a connection is served by molcajeted while others use stock guacd, or the other way round. molcajeted serves VNC, SSH and RDP; Telnet and Kubernetes need stock guacd. *Advanced → Handshake timeout* gives the connection its own wait for the daemon to reach the remote desktop instead of `[guacd] handshake_timeout`, whichever daemon it uses;
- optionally **SSH jump hosts** to reach the server through ([below](#ssh-jump-hosts));
- **clipboard and input** restrictions for every protocol, the usual controls against data leaving through a session: *Read-only* (`read-only`: keys, clicks, touches and the browser's clipboard are not sent), *Block copying from the remote side* (`disable-copy`) and *Block pasting into the remote side* (`disable-paste`). The daemon enforces them; the session shows a *Read-only* badge, and the session menu leaves out what is blocked (no clipboard field at all when both directions are). For RDP, the clipboard's line breaks become CRLF on the remote side and LF in the browser; under *Advanced*, `normalize-clipboard` set to `unix` gives LF on both sides, and `preserve` (guacd's default) passes text unchanged. For desktop protocols (VNC, RDP), *Show key bar by default* (`desktop-key-bar`) shows the bottom bar with Cmd, Ctrl, Alt, Shift, Esc, Tab, arrows, navigation keys and Del by default; users can still toggle *Show key bar* for their current session from the session menu. On iPadOS, adding molcajete to the Home Screen launches it as a standalone web app without Safari's tab bar so shortcuts such as Cmd+T and Cmd+N reach the session, while tapping *Cmd* in the key bar sends shortcuts that iPadOS or Safari still intercepts (such as Cmd+W);
- for SSH and RDP, **file transfer** ([below](#file-transfer));
- for RDP, the **client** sessions open with ([below](#ironrdps-web-client));
- **recording** settings ([session recordings](#session-recordings));
- the **folder** it is in.

Deleting a connection takes it away from everyone. Sessions that are open keep running until they disconnect; recordings of the connection are kept.

Connections can also be written in `gateway.toml`. They are imported once, when no connection with that id exists yet; afterwards the web UI is where they are changed:

```toml
[[connections]]
id = "office-pc"
name = "Office PC"
protocol = "rdp"
guacd = { host = "127.0.0.1", port = 4823 }    # optional: this connection's daemon
attributes = { record-sessions = "true" }      # optional: molcajete's own settings
[connections.parameters]
hostname = "10.0.0.5"
port = "3389"
security = "any"
ignore-cert = "true"
```

The attributes are the recording switches below, `record-sessions`, `record-on-demand`, `record-exclude-mouse`, `record-keys` and `record-molcajete-formats`, the RDP client switches, `ironrdp-default` and `ironrdp-switch`, and the desktop key bar default, `desktop-key-bar`; each is `"true"` when on. Unlike parameters they are never sent to the daemon.

A password written in `[connections.parameters]` is encrypted in the database like one typed in the form, but it stays readable in `gateway.toml`. Remove it from the file once the connection is imported, or leave it out and type it in the form.

### SSH jump hosts

A server that only a bastion can reach is opened through SSH jump hosts, set in the *SSH jump hosts* section of the connection form for any protocol. Only molcajeted connects through them: it logs in to the first jump host, from there to the next one, and has the last open the connection to the server. Stock guacd ignores these parameters and connects directly.

- **Jump hosts** (`jump-hosts`): one per line (or separated by commas), in the order they are passed through, as `user@host` or `user@host:port`; the port defaults to 22 and IPv6 addresses go in brackets (`[2001:db8::1]:22`). Up to four.
- **Username, password, private key, key passphrase** (`jump-host-username`, `jump-host-password`, `jump-host-private-key`, `jump-host-passphrase`): used for every jump host. The username is for hosts listed without one.
- **Host key** (`jump-host-host-key`): the jump hosts must present this key, or the connection is refused. It takes a known_hosts line, a public key (`ssh-ed25519 AAAA…`) or a SHA-256 fingerprint (`SHA256:…`, as `ssh-keygen -lf` prints it), one per line. Without it any key is accepted. `ssh-keyscan -t ed25519 bastion.example.com` prints a host's key; check it against the host itself before pinning it.
- **One jump host differs from the others**: add its own values under *Advanced → Other parameters*, named after its position in the list: `jump-host-2-password`, `jump-host-2-private-key`, `jump-host-2-passphrase`, `jump-host-2-host-key` for the second. Its own password or key replaces the shared password and key.

The jump hosts must allow TCP forwarding (OpenSSH: `AllowTcpForwarding yes`, the default). When a password is left out, the browser asks for it when the session starts (*Jump host password*, or *Jump host 2 password* with several hops). Errors name the jump host they come from, for example `jump host 1 (admin@bastion:22) presented a host key that does not match its configured host key`.

In `gateway.toml` the parameters go with the others:

```toml
[connections.parameters]
hostname = "10.20.0.5"        # as the last jump host sees it
jump-hosts = "admin@bastion.example.com"
jump-host-private-key = """
-----BEGIN OPENSSH PRIVATE KEY-----
...
-----END OPENSSH PRIVATE KEY-----
"""
jump-host-host-key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIF8z..."
```

The host name and port of the connection are resolved and reached by the last jump host, not by molcajeted. Each session opens its own SSH connections to the jump hosts.

### File transfer

SSH and RDP connections can move files between the browser and the remote side; the *File transfer* section of the connection form turns it on. Both daemons take the same parameters, which are guacd's, except the size limit.

- **SSH: SFTP** (*Transfer files over SFTP*, `enable-sftp`). Files are reached over SFTP on the terminal's own SSH connection, with the same login, so the server's permissions decide what can be read and written. The *Root folder* (`sftp-root-directory`, default `/`) is where browsing starts; it is not a boundary, as anything the user can reach in the terminal they can reach anyway. The server must offer the `sftp` subsystem (OpenSSH does by default).
- **RDP: a shared drive** (*Share a drive*, `enable-drive`). A folder on the host where molcajeted (or guacd) runs, *Folder on the molcajeted host* (`drive-path`), shows up in the remote session as a drive called *Drive name* (`drive-name`, default `molcajete`): under *This PC* and as `\\tsclient\<name>` on Windows, in `~/thinclient_drives` on xrdp (which needs FUSE on the server). Files uploaded in the browser land in that folder and the remote side can open them at once (Explorer on a Windows server shows them after F5); files saved to the drive remotely can be downloaded. *Create the folder if it is missing* (`create-drive-path`) creates its last component, readable by molcajeted's user only. Every user of the connection shares the folder, so give each connection a folder of its own, and keep in mind that the files stay there until someone deletes them; see [deployment](deployment.md#molcajeted) for where to put it. A browser cannot share a folder of the user's own computer; the drive is always on the daemon's host.
- **Blocking a direction.** *Block downloads* and *Block uploads* (`sftp-disable-download`, `sftp-disable-upload` for SSH; `disable-download`, `disable-upload` for RDP) refuse that direction in the browser. Browsing still works. For RDP they apply to the browser only; the remote session keeps reading and writing the drive.
- **Size limit.** *Largest file (MiB)* (`max-file-size`) refuses larger files in both directions. Only molcajeted enforces it; an upload that goes over it is stopped and its partial file deleted.

In a session, press Ctrl+Alt+Shift and choose **Files**: the panel lists the folders, downloads a file with the button next to it, and uploads into the folder shown. Files dropped anywhere on the session are uploaded too, into the user's home folder (SSH, when it lies below the root folder) or the top of the drive (RDP). Transfers show their progress in the panel, or in a corner while it is closed, and can be cancelled; a cancelled upload leaves what was sent so far on the remote side.

Large files are fine in both directions: uploads are read from disk piece by piece, and in Chrome and Edge a download is written to the file the user picks as it arrives. Firefox and Safari cannot write a download to disk as it arrives, so they keep it in memory until it is complete and the panel warns before downloading a file over 1 GiB. The session stays responsive during a transfer; on a slow link file data shares the bandwidth with the screen.

Only the user who opened the session transfers files: users who [joined it](#sharing-a-session) get no file panel, as with guacd. Neither files nor folder listings end up in [session recordings](#session-recordings).

### IronRDP's web client

An RDP connection can open its sessions with [IronRDP](https://github.com/Devolutions/IronRDP)'s web client instead of molcajete's. IronRDP runs RDP in the browser, and molcajeted only passes the connection through: it does not decode, redraw or encode the screen, so a session reacts faster (on one Windows 11 host at 1920×1080, the Start menu opened in about 69 ms with a direct IronRDP client and in about 175 ms through molcajete). The *Client* section of the connection form sets it up:

- **Open sessions with**: *molcajete* (the default) or *IronRDP* (`ironrdp-default`).
- **Allow switching in the session menu** (`ironrdp-switch`): the session menu offers *Reconnect with IronRDP* or *Reconnect with molcajete*. Switching ends the session and connects again with the other client; Windows keeps the desktop as it was.

The connection's stored password never reaches the browser. The page gets a one-time user name and password for each session, which molcajeted accepts in place of the real ones; molcajeted then signs in to the server with the stored credentials, through NLA when the server asks for it and in the logon information otherwise. A connection without a stored password shows the server's sign-in screen, unless the server requires NLA, in which case the session fails: there is nowhere to ask for the password.

What an IronRDP session does not have:

- **Recording.** The gateway records molcajete's own stream, so a connection with *Record sessions* cannot choose IronRDP (the form disables the section while it is on), and the session menu has no recording item.
- **Sharing and watching** a session, the **file panel** and the **performance stats**. The session menu has *Ctrl+Alt+Del*, *Disconnect* and, where allowed, *Reconnect with molcajete*; keyboard, mouse and clipboard are IronRDP's own. On a touch screen a finger dragged scrolls, a tap clicks, a finger resting for half a second presses the left button and drags with it, and a two-finger tap right-clicks.
- **Standard RDP Security** (`security=rdp`), which neither client supports. The connection's `security` still chooses between NLA and TLS.
- **The graphics pipeline.** IronRDP's web client gets the screen as bitmap updates. Its graphics pipeline offers no H.264, and a Windows 11 host left that offer unanswered, so it is turned off.

The remote desktop takes the window's size in the screen's own pixels and the connection's remote scale, as with molcajete's client, so text is as sharp on a high-density screen (an iPad, a Retina display). The session needs molcajeted as the connection's daemon; stock guacd refuses it. The first IronRDP session in a browser tab downloads the client, about 2.2 MB compressed.

### Stored credentials

The credentials of a connection are the parameters whose name contains `password`, `passphrase`, `private-key` or `secret` (`password`, `sftp-password`, `gateway-password` for an RDP gateway, `jump-host-2-private-key`, …), and `client-key` (Kubernetes) and `token`, whether typed in a form field or added under *Advanced*. Patterns such as telnet's `password-regex` are not credentials, nor are host keys (`jump-host-host-key`), which are public.

- **They are write-only.** Once saved, nobody can read them back, administrators included: the form shows a stored one as an empty field saying *Saved — type to replace*. Typing a new value replaces it, saving without touching it keeps it, and the trash button next to it removes it when you save.
- **They are encrypted in the database** with a key the database does not hold, and decrypted only to open a session. Someone with a copy of the database, or a backup of it, does not get them without the key. Keeping that key and backing it up is described in [deployment](deployment.md#secrets).
- **They don't have to be stored at all.** Leave the password (or username) empty and the remote server asks for it: the browser shows a *Credentials required* dialog when the session starts, and what is typed there goes to the daemon for that session only. SSH and Telnet ask in the terminal instead.

### Folders

Connections live in a tree of folders.

- A grant on a folder covers every connection below it, in subfolders too.
- Moving a connection or folder (*Move to…*) into or out of a folder therefore changes who can open it: users granted the new folder gain it, grants on the folders it left stop applying. A folder moves with everything in it.
- Deleting a folder moves what it holds, connections and folders, up one level, and removes the grants on it, so people may lose access to the connections that were in it.

Users who are not connection managers see only the folders that lead to a connection they can open.

### Grants

A user can open the union of:

- the connections granted to them,
- the connections granted to any of their groups,
- every connection below a folder granted to them or to any of their groups.

Connection managers and administrators can open every connection. The tunnel refuses any other connection as unknown.

Grants are set in two places: from a user's or group's drawer (*Folders*, *Connections*), or from a connection's or folder's *Access…* action (*Users*, *Groups*).

## Single sign-on (OpenID Connect)

With an `[oidc]` section in `gateway.toml`, the login page offers *Sign in with &lt;display_name&gt;* next to the password form, or instead of it. The gateway runs the authorization code flow with PKCE against any OpenID Connect provider (Keycloak, Authentik, Entra ID, Okta, Google Workspace, …) and then opens the same kind of login session as a password sign-in. Every key and its default is in the [configuration reference](deployment.md#oidc).

```toml
[oidc]
issuer = "https://sso.example.com/realms/example"   # exactly the ID token's iss
client_id = "molcajete"
client_secret_file = "/run/secrets/oidc-client-secret"
redirect_url = "https://molcajete.example.com/api/auth/oidc/callback"
display_name = "Example SSO"
admin_groups = ["molcajete-admins"]
post_logout_redirect_url = "https://molcajete.example.com/"
```

### Setting it up

1. Register a client at the provider with the standard (authorization code) flow. Its redirect URL is the browser-visible address of `/api/auth/oidc/callback` on the gateway, the same as `redirect_url`. Register `post_logout_redirect_url` too if you set it.
2. Give the gateway the client secret: `client_secret`, `client_secret_file` or the `MOLCAJETE_OIDC_CLIENT_SECRET` environment variable, which wins. Without any, the gateway is a public client and relies on PKCE alone.
3. Set `issuer` to exactly the `iss` of the provider's ID tokens (trailing slashes matter); the gateway reads `<issuer>/.well-known/openid-configuration`.
4. If roles or groups should follow the provider, make the provider put group names in the ID token or userinfo (claim `groups` by default, `groups_claim` to change it, dotted paths such as `realm_access.roles` for nested claims) and add the scope that releases them to `scopes` if the provider needs one.
5. Restart the gateway and sign in with the button on the login page.

### Users

- On their first sign-in, people are created as users with the `user` role, no password and no connections (`auto_create_users = false` lets in only users an administrator created first, matched by username).
- An existing user with the same username is linked to the identity on its first sign-in, unless that user is already linked to someone else at the provider. Use a username claim (`username_claim`, `preferred_username` by default) that people cannot change themselves at the provider: whoever arrives with the name `admin` is linked to the local `admin` account.
- Users are then recognised by the provider's issuer and subject, not by name. A user renamed at the provider keeps their account, and the local username follows when the new one is free.
- Users created on sign-in cannot use the password form, and the side menu does not offer them *Change password*; an administrator may still set them a password.
- Disabled users are refused, whichever way they sign in.
- Signing out of a session opened through the provider also signs out there, when the provider supports RP-initiated logout (`end_session_endpoint`).

### Roles and groups from the provider

On every sign-in:

- **Role.** `admin_groups` and `connection_manager_groups` list provider groups. Members of any of `admin_groups` get the `admin` role, members of any of `connection_manager_groups` (and none of `admin_groups`) get `connection_manager`, everyone else `user`. With `sync_role = true` (the default) that is the user's own role on every sign-in, so leaving the groups lowers it again; with `false` it only ever raises it. With neither list, roles are left to the administrators.
- **Groups.** With `sync_groups = true`, the user is made a member of exactly the molcajete user groups whose names appear in the groups claim (names compared exactly). Memberships in other groups are removed, including ones an administrator added by hand: the provider decides every membership. `group_prefix` limits this to provider groups whose names start with it (the names are kept as they are). A name with no molcajete group is skipped, or, with `create_groups = true`, a group of that name is created with the `user` role and no grants. Give the groups their role, folders and connections in *Groups*.
- A user's effective role is still the highest of their own and their groups' roles, so with `sync_groups` a molcajete group with the `admin` role is another way to make administrators.
- Neither may leave no enabled administrator. When a sign-in would, that change is skipped with a warning in the log and the user still signs in. Demote the last administrator by hand after making someone else one.

### Turning the password form off

`password_login = false` hides the password form and refuses password sign-in (`POST /api/auth/login`), so everyone signs in through the provider. Keep a way back in:

**Break-glass.** If the provider is unavailable or nobody can sign in as an administrator: set `password_login = true` (or remove the line), restart the gateway, run [`set-password`](#recovering-access) for an account and sign in with that password. Turn it off again afterwards.

### When sign-in fails

The browser returns to the login page with a short message (`?login_error=<code>`); the reason is in the gateway log as `single sign-on failed`:

| Code | Meaning |
| --- | --- |
| `expired` | The sign-in took more than ten minutes, or was finished in another browser than the one that started it. |
| `cancelled` | The user cancelled at the provider. |
| `unavailable` | The gateway cannot reach the provider. |
| `no_username` | The ID token and userinfo have no usable `username_claim`. |
| `disabled` | The account is disabled. |
| `not_allowed` | No such user and `auto_create_users` is off. |
| `username_taken` | The username belongs to another identity at the provider. |
| `failed` | Anything else (token checks, provider errors, database errors). |

How the flow is secured: the ID token's signature, issuer, audience, expiry, nonce and access token hash are checked, and claims missing from it are read from the userinfo endpoint. A sign-in in progress is kept in the database for at most ten minutes and used once, and its `state` also in a cookie, so a callback is accepted once and only in the browser that started it. Several gateway replicas can share the work as long as they share the database. Discovery and signing keys are cached for ten minutes and fetched again when a signature does not verify.

### Provider notes

- **Keycloak.** Issuer `https://<host>/realms/<realm>`. Create a confidential OpenID Connect client with the standard flow, the redirect URL and *Valid post logout redirect URIs*. For groups add a *Group Membership* mapper with token claim name `groups`, *Full group path* off and *Add to ID token* on. `docker/keycloak/compose.yml` starts a test realm with this set up (users `alice`, in `molcajete-admins`, and `bob`); `docker/keycloak/gateway.keycloak.toml` runs a gateway against it on `http://localhost:18083`.
- **Authentik.** Create an OAuth2/OpenID provider and an application. The issuer is `https://<host>/application/o/<application-slug>/`, including the trailing slash. The default `profile` scope mapping includes `groups` and `preferred_username`.
- **Entra ID.** Register an application with a web redirect URI and a client secret. The issuer is `https://login.microsoftonline.com/<tenant-id>/v2.0`, and `preferred_username` is the user principal name (`user@domain`). For groups, add a groups claim under *Token configuration*. Entra sends group object ids unless the groups come from on-premises AD, so list those ids in `admin_groups` and `connection_manager_groups` (and expect them as group names with `sync_groups`).

## Directory sign-in (LDAP)

With an `[ldap]` section in `gateway.toml`, users of an LDAP directory (Active Directory, OpenLDAP, FreeIPA, …) sign in on the usual password form with their directory username and password. There is no extra button. Every key and its default is in the [configuration reference](deployment.md#ldap).

```toml
[ldap]
urls = ["ldaps://dc1.example.com", "ldaps://dc2.example.com"]
ca_file = "/etc/molcajete/directory-ca.pem"
bind_dn = "molcajete@example.com"
bind_password_file = "/run/secrets/ldap-bind-password"
user_base_dn = "OU=Staff,DC=example,DC=com"
user_filter = "(&(objectClass=user)(sAMAccountName={username}))"
username_attribute = "sAMAccountName"
id_attribute = "objectGUID"
group_base_dn = "OU=Groups,DC=example,DC=com"
group_filter = "(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={dn}))"
admin_groups = ["molcajete-admins"]
```

### Which password is checked

- **Users with a password here** are checked here only, never against the directory. Keep a local administrator with a password: it still gets in when the directory is down.
- **Users without a password here** (created from the directory, created by an administrator without a password, or not known yet) are checked against the directory.
- To move an existing user to the directory, tick *Remove password* in their settings under *Users* (or send `"removePassword": true`). This signs them out; their next sign-in uses the directory and links them to their entry.
- With `[oidc] password_login = false` the password form is gone, and with it directory sign-in.

### How a sign-in works

1. The gateway connects to the first of `urls` that answers. Connections are encrypted: `ldaps://`, or `ldap://` with `start_tls = true`. The directory's certificate must be valid for the host name in the URL and signed by a CA the system trusts or one in `ca_file`. Plain `ldap://` needs `allow_insecure = true`, and passwords then cross the network in clear.
2. It finds the user's entry. With a search account (`bind_dn` and its password), it searches `user_base_dn` with `user_filter`, where `{username}` is the name typed (escaped, so that it cannot change the filter). Exactly one entry must match. Without a search account, `user_dn_template` gives the entry's DN directly, such as `uid={username},ou=people,dc=example,dc=org`.
3. It reads the entry's groups: a search of `group_base_dn` with `group_filter`, where `{dn}` is the user's DN and `{username}` their name, done with the search account when there is one and as the user otherwise.
4. It binds as the entry with the password typed: this is the actual check. An empty password is refused before anything is sent, because a bind with no password is an anonymous bind that directories accept.

A user disabled, locked or expired in Active Directory cannot bind and is refused like a wrong password.

### Users and groups

The rules are those of [single sign-on](#users):

- A user is created on their first sign-in, with the `user` role and no password (`auto_create_users = false` admits only users an administrator created first, matched by username).
- The entry is linked to its user by `id_attribute` (`entryUUID` by default; `objectGUID` on Active Directory), so a renamed or moved entry keeps its account, and the molcajete username follows `username_attribute` when the new one is free.
- `admin_groups`, `connection_manager_groups`, `sync_role`, `sync_groups`, `create_groups` and `group_prefix` apply the directory's groups, by the value of `group_name_attribute` (`cn`), as they apply the provider's groups ([Roles and groups from the provider](#roles-and-groups-from-the-provider)).
- Changes are checked at each sign-in only. Someone removed or disabled in the directory cannot sign in again, but their open login session lasts until it expires (`[auth] session_ttl_hours`); disable them here too to end it at once.
- [Two-step sign-in](#two-step-sign-in) and the [limits on failed sign-ins](#repeated-failed-sign-ins) apply as for local passwords. A directory that cannot be reached answers *The directory cannot be reached* (`503`) and is not counted as a failed sign-in.

### Directory notes

- **Active Directory.** `user_filter = "(&(objectClass=user)(sAMAccountName={username}))"`, `username_attribute = "sAMAccountName"`, `id_attribute = "objectGUID"`. The search account can be a user principal name (`molcajete@example.com`) and needs only read access. For nested groups use `group_filter = "(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={dn}))"`, which finds the groups the user is in directly or through other groups. Domain controllers that require LDAP signing (and Samba by default) refuse simple binds over plain `ldap://`, and passwords would cross the network in clear anyway; use `ldaps://` (port 636) and the domain's CA in `ca_file`.
- **OpenLDAP.** The defaults fit `inetOrgPerson` entries in `groupOfNames` groups. For `posixGroup` use `group_filter = "(memberUid={username})"`.
- `docker/ldap/compose.yml` starts an OpenLDAP and a Samba Active Directory domain controller with test users and groups; `docker/ldap/gateway.openldap.toml` and `gateway.ad.toml` run a gateway against each on `http://localhost:18084`.

### When directory sign-in fails

The login page says *Incorrect username or password.*; the reason is in the audit log (`login.failure` with `source` `ldap`) and, for errors of the directory, in the gateway log as `directory sign-in failed`:

| `reason` | Meaning |
| --- | --- |
| `unknown_user`, `wrong_password` | No entry for the name, or the directory refused the password (also for a disabled or locked account). |
| `not_allowed` | The password was right, but there is no user with that name here and `auto_create_users` is off. |
| `username_taken` | The username belongs to a user linked to another directory entry. |
| `disabled` | The user is disabled here. |
| `invalid_username` | The directory's `username_attribute` is not a valid molcajete username. |
| `directory_unavailable` | No URL answered, or TLS failed (an untrusted or wrong certificate). |
| `directory_error` | The directory answered something else: the search account was refused, a search failed, or the entry has no `username_attribute` or `id_attribute`. |

## Sign-in through an authenticating proxy

When an authenticating reverse proxy such as oauth2-proxy, Authelia, Authentik's proxy outpost, Pomerium or Cloudflare Access sits in front of the gateway, signs users in and forwards each request saying who the user is, the gateway can take that user as signed in. Nobody sees molcajete's login page. The proxy says it in a plain header, believed only from the proxies listed, or in a JWT it signs ([below](#a-signed-jwt-cloudflare-access-pomerium)), checked wherever it comes from. Every key and its default is in the [configuration reference](deployment.md#header_auth).

```toml
[header_auth]
trusted_proxies = ["10.42.0.15"]        # the proxy's address, as the gateway sees it
user_header = "Remote-User"
groups_header = "Remote-Groups"
logout_url = "https://auth.example.com/logout"
admin_groups = ["molcajete-admins"]
```

### Which requests are believed

Anyone can put `Remote-User: admin` in a request, so the header is believed only from the proxies in `trusted_proxies`: the TCP peer of the request, the machine that opened the connection to the gateway, must be one of them. From anywhere else the header is ignored and the request needs a session cookie as usual.

- List exactly the authenticating proxy, not a wider range. `[server] trusted_proxies` is a different list: it says whose `X-Forwarded-For` to believe, and may include proxies that authenticate nobody.
- If something else sits between the authenticating proxy and the gateway (an ingress controller, a load balancer), that is the peer the gateway sees. List it only if every request it forwards has passed the authenticating proxy, and make sure it does not let clients' own `Remote-User` headers through. The gateway's port must not be reachable around the proxy.
- The proxy must replace a `Remote-User` header the client sent with its own, and send none for requests it did not authenticate. Check this for your setup, for instance by sending the header yourself from outside: with nginx's `auth_request`, `proxy_set_header Remote-User $user;` replaces the client's header.

### A signed JWT (Cloudflare Access, Pomerium)

Some proxies also send a JWT they sign. With `[header_auth.jwt]`, the gateway takes the user from that token instead of a plain header, and checks its signature against the proxy's published keys, its issuer, its audience and its expiry. A forged or replayed-elsewhere token does not pass, so `trusted_proxies` is not needed; when given, it still applies.

```toml
[header_auth]
logout_url = "https://molcajete.example.com/cdn-cgi/access/logout"
admin_groups = ["molcajete-admins"]

[header_auth.jwt]
# header = "Cf-Access-Jwt-Assertion"       # the default
jwks_url = "https://example.cloudflareaccess.com/cdn-cgi/access/certs"
issuer = "https://example.cloudflareaccess.com"
audience = "<the application's Application Audience (AUD) tag>"
# username_claim = "email"                 # the default
groups_claim = "custom.groups"
```

- **Cloudflare Access.** The team domain is `https://<team>.cloudflareaccess.com`; the audience is the *Application Audience (AUD) Tag* of the Access application in front of the gateway. Users are named by their email address. For `logout_url`, `/cdn-cgi/access/logout` on the gateway's own domain removes Cloudflare's cookie for it at once. Groups are in the token only when the identity provider's groups are passed on as a custom OIDC claim or SAML attribute named `groups`, and Cloudflare drops them when there are too many (the `custom` claim is cut at about 1 KB). Service tokens are not users and are refused. Run `cloudflared` so that the gateway is reachable only through it.
- **Pomerium.** `header = "X-Pomerium-Jwt-Assertion"`, `jwks_url = "https://<the gateway's domain>/.well-known/pomerium/jwks.json"`, and `issuer` and `audience` set to the gateway's domain (the route's host name), `groups_claim = "groups"`.
- Users are recognised by the token's issuer and subject (`sub`), so a user whose address changes keeps their account and the username follows.
- The keys are fetched when first needed, again every hour, and when a token names a key the gateway does not know, at most once a minute. If they cannot be fetched, sign-ins answer *Sign-in cannot be checked right now* (`503`) while the keys already fetched keep working.

### How it behaves

- **Every request** from the proxy carrying the header is that user, for pages, the API and remote desktop sessions, without a molcajete session cookie. The header wins over a cookie; API tokens still win over the header.
- **Signing out** at the proxy signs out here at once. *Sign out* in molcajete sends the browser to `logout_url`; without one it cannot sign anyone out, since the next request names the user again.
- **Users** are created on their first request (`auto_create_users = false` admits only users an administrator created). They are matched by username: a user here with the same name, with or without a password, is that user, since the proxy vouched for them. Groups from `groups_header` (separated by `groups_separator`) set roles and memberships with the keys of [single sign-on](#roles-and-groups-from-the-provider). This happens on a user's first request, again after `sync_interval_secs`, and at once when their groups header changes.
- **Two-step sign-in** is not asked for: the proxy is responsible for the second factor, as the identity provider is for single sign-on.
- **Refused users** (disabled here, unknown with `auto_create_users = false`, or a name that is not a valid username) get *There is no account for you here* or *Your account is disabled* (`403`); a JWT that does not check out gets `401`. All are counted in `molcajete_gateway_header_auth_refusals_total`.
- **Audit log**: `login.success` with `source` `header` when a user is first seen, and again after a session lifetime (`[auth] session_ttl_hours`), not for every request; `header.user.*` for what the proxy changed.

## Session recordings

The gateway can write every session of a connection to a file, whichever daemon serves it, stock guacd or molcajeted, or let the user of a session record parts of it from the session menu. Administrators play the recordings back in the browser, download them, or turn them into video with Guacamole's `guacenc`.

### Recording a connection

Turn on *Record sessions* in the connection's *Recording* settings. Recording must also be enabled in the gateway (`[recordings] enabled`, on by default); when it is off, the form says so and nothing is recorded. The directory, the retention limits and the rest are in the [configuration reference](deployment.md#recordings).

Below *Record sessions*:

- **Record the mouse** (on by default) records where the pointer was and what was clicked.
- **Record key presses** (off by default) records every key typed. That includes passwords typed during the session, which every administrator can then read from the recording. The form warns about it, and the recordings list marks such recordings *Includes key presses*.
- **Keep molcajete's image and video formats** (off by default): see [compatibility](#compatibility-with-guacamoles-tools).

File transfer is not recorded: the files uploaded and downloaded and the folder listings stay out of the recording, as with guacd, whose recordings leave them out as well.

A session that is to be recorded never runs unrecorded: if its file cannot be created, the session is refused with a server error. A write error during a session is logged, and the rest of that session is not recorded.

Connections that use guacd's own recording parameters (`recording-path` and the like) keep working: those parameters go to stock guacd unchanged and guacd writes its own files on its host. molcajeted does not implement them; use *Record sessions* instead.

### Recording from the session menu

With *Allow recording from the session menu* on (`record-on-demand`, off by default; the form offers it while *Record sessions* is off), the user who opened a session can start and stop recording it under *Recording* in the session menu (Ctrl+Alt+Shift). Each start-to-stop span is a recording of its own, listed under *Recordings* like any other: for a reproduction, a walkthrough or a risky change, without recording every other session of the connection. Stopping is not needed: a recording also stops when the session ends.

- A recording started in the middle of a session begins with the screen as it was, not black: the gateway joins the session with a read-only connection of its own to the same daemon, which sends a joining user the whole display first. It plays in molcajete's player and in `guacenc` and the stock player.
- *Record the mouse*, *Record key presses* and *Keep molcajete's image and video formats* apply as for *Record sessions*. The recording's connection announces the stock formats unless the connection keeps molcajete's, whatever the user's own tunnel uses, so the user's session keeps molcajete's faster formats while it is recorded.
- While recording, the session shows a *Recording* badge and the menu item reads *Stop recording*. Users who joined the session see the badge too, and are told once when they join a session being recorded or when recording starts while they are connected.
- The user who started a recording can list, play and download it under *Recordings*, which appears in their menu while the gateway records. Recordings made by *Record sessions* stay for administrators only, even those of the user's own sessions. Only administrators delete recordings.
- With *Record sessions* on, every session is recorded from start to end and the menu cannot stop it; it says so instead. With recording off in the gateway (`[recordings] enabled = false`) the menu has no recording item and starting one is refused.
- Starting and stopping are in the [audit log](#actions) (`recording.start`, `recording.stop`).
- The recording's connection costs the daemon what another user joining the session costs: molcajeted builds frames for each joined user, and with molcajete's video formats kept it runs one more video encoder.

The API is `POST /api/my-sessions/{page}/recording` to start (201 with `recordingId`; 403 when the connection or the gateway does not allow it, 409 when the session is recorded already) and `DELETE` to stop (204 once the recording is complete; 404 when nothing is recorded, 409 for *Record sessions*); `GET /api/my-sessions/{page}` reports the state under `recording`.

### Compatibility with Guacamole's tools

A recording is what guacd writes for `recording-path`: the instructions the browser received, as Guacamole protocol text, with the user's mouse and, if chosen, keys in between. The stock player (`guacamole-common-js`'s `SessionRecording`) and `guacenc` read it, as does molcajete's player:

```sh
guacenc -s 1280x800 -f 20261125-093012_office-pc_<id>.guac   # writes an .m4v next to it
```

`guacenc` is not in the `guacamole/guacd` image; build guacamole-server with `--enable-guacenc`.

molcajeted's zstd images and video streams are unknown to those tools; a session recorded with them is mostly black there. So a recorded session does not use them: molcajeted sends PNG and JPEG images, as it does to the stock client. That costs the bandwidth and browser time those formats save, for recorded connections only. Stock guacd never sends them, so nothing changes for it.

*Keep molcajete's image and video formats* lifts that for one connection. Its sessions get the same formats as unrecorded ones, and its recordings are smaller and seek faster, but only molcajete's player can play them.

### Playing recordings back

*Recordings* lists every recording, newest first, with the connection, the user, the protocol, the length (or *Recording* while the session is still going), the size and whether key presses are included. Each one can be played, downloaded as a `.guac` file, or deleted once the session has ended. Connection and user names are copied into the recording when it starts, so a recording outlives a renamed or deleted connection or user.

The player plays in the browser at 1×, 2×, 4× or 8×, pauses, and seeks anywhere with the position slider. Audio is not played back. Seeking backwards replays from the start. Seeking to the end of an hour of a screen that changed 20 times a second for the whole hour took 2.8 s with molcajete's formats, 5.0 s with the PNG images of an ordinary recorded molcajeted session and 16.2 s for a stock guacd recording; ordinary desktop sessions change much less and seek proportionally faster ([architecture](architecture.md) has the measurements).

Administrators list, play, download and delete every recording. Other users list, play and download only the ones they started from the session menu; any other recording answers 404, and deleting answers 403. Downloads and deletions go into the [audit log](#audit-log).

### Retention

Recordings are kept until an administrator deletes them, unless `[recordings]` sets limits:

- `max_age_days` deletes recordings that ended longer ago than that;
- `max_total_size` deletes the oldest recordings once all of them together take more than that.

Retention runs when the gateway starts and every ten minutes. Sessions still being recorded are never deleted. Files are named `YYYYMMDD-HHMMSS_<connection>_<id>.guac` (UTC start time) in the recordings directory; keep that directory on persistent storage, see the [configuration reference](deployment.md#recordings).

## Active sessions and connection history

The gateway knows every session it relays. Administrators see the open ones under *Active sessions* and the closed ones under *Connection history*, and can end any open session.

### Active sessions

*Active sessions* lists every open session: the user and the address they connect from, the connection and its protocol, when it started and for how long it has run, the bytes received and sent so far, the latest round trip the user's page measured (only with [client reports](observability.md#browser-reports) on) and links to its recordings, with *Recording* while it is being recorded. The list refreshes every three seconds while the page is open. A session appears once its remote desktop has answered (after the handshake) and disappears when its tunnel closes.

Sessions are kept in the gateway's memory, not in the database: a restarted gateway has none (their tunnels were closed with it). With more than one gateway replica, each lists and ends only its own sessions.

### Ending sessions

*End* on a row ends that session after a confirmation; *End all* ends every open session except the administrator's own. The tunnel closes at once with the Guacamole status `SESSION_CLOSED` (523), and the user's page says **Ended by an administrator**. They can connect again; to keep someone out, disable the user or take the connection away (below).

### Sessions that end by themselves

A session runs only as long as its user may open its connection. After every change that can take a connection away, the gateway checks each open session again, the way it checked when the session opened, and ends those that would no longer open:

- a user disabled or deleted;
- grants changed on a user or a group, a user removed from a group, a role lowered (a connection manager or administrator opens every connection);
- who is granted a connection or folder changed, a connection or folder moved or deleted;
- groups or role changed by the [identity provider](#roles-and-groups-from-the-provider) when the user signs in again.

These sessions close with `CLIENT_FORBIDDEN` (771), and the user's page says **Access removed**. Every session ended, by an administrator or by these rules, is in the [audit log](#actions) as `session.end` with a `reason`: `admin`, `user_disabled`, `user_deleted` or `access_revoked`, and the administrator whose action ended it as the actor.

### Sessions that outlive their tunnel

With molcajeted, a session does not end when its tunnel drops without either side asking: a page reload, a closed tab, a short network outage, a restart or redeployment of the gateway. molcajeted keeps it running for a grace period, 120 seconds for RDP and VNC and 300 for SSH by default ([`--resume-timeout`](deployment.md#molcajeted)), and the page reconnects by itself, showing *Reconnecting…*. The same user opening the same connection in the same browser within that time gets the running session back: the same desktop or shell, the whole screen sent again, no new logon on the host and no new prompts for credentials. Sound and what was drawn during the gap are lost; file transfers in progress are aborted, and keys and buttons held down are released on the remote side.

- A held session keeps most of the memory it had while open, about 260–330 MB for an RDP desktop at 3840×2160, so molcajeted holds at most 16 at once ([`--resume-max-detached`](deployment.md#molcajeted)); a tunnel that drops beyond that ends its session. While nobody is attached, an RDP or VNC server is asked to stop sending its screen, so a held session costs no CPU even with a video playing; it sends the whole screen again when the session is resumed.
- A session meant to end still ends at once: *Disconnect* in the session menu, *End* here, access being removed, the remote host ending it, an error.
- A closed tab cannot be told from a reload: its session stays for the grace period and then ends, unless the connection is opened again in that browser first, in any tab or window. Signing out forgets the browser's ids, so nobody can resume its sessions.
- A session belongs to one tab at a time. A second tab on the same connection, also one the browser duplicated, opens a session of its own while the first is open; a tab opened after one was closed gets the session of the tab closed last. Another browser, a private window or another user opens a new session. Browsers without the Web Locks API (before Safari 15.4) resume only within the same tab.
- A connection whose parameters or stored credentials changed opens a new session. The parameter `resume-timeout` (seconds, under *Advanced*) gives a connection its own grace period; `0` turns resuming off for it.
- A resumed session is a new tunnel here: a row of its own in *Active sessions* and in the history, a recording of its own that plays on its own, and `session.resume` in the [audit log](#actions). Users who had joined it through a share link are disconnected when its tunnel drops, as when it ends.
- Stock guacd ends a session with its tunnel, as before; so do one-time session links and IronRDP's web client.

### Connection history

Every session is stored in the database (`molcajete_connection_history`) when it closes: the user and the connection as they were named then, the protocol, the user's address, when it started and ended, the status it closed with, who ended it and why (when someone did), the bytes relayed each way and its recordings: the one of *Record sessions*, and every recording started from its session menu. Sessions whose handshake failed never started and are not in it; the gateway's log and `molcajete_gateway_handshake_failures_total` have those.

*Connection history* lists sessions most recently started first, with their duration and how they ended: *Closed*, an error (such as *Remote desktop error (515)*), or ended by an administrator, because the user was disabled or deleted, or because their access was removed, with the administrator's name. Filter by user (username or id), connection (name or id) and start date. *Export CSV* downloads every session that matches (up to 100 000) with the columns `started_at` and `ended_at` (UTC), `duration_seconds`, `user`, `user_id`, `connection`, `connection_id`, `protocol`, `peer_address`, `outcome` (`closed`, `admin`, `user_disabled`, `user_deleted`, `access_revoked` or the error's name such as `UPSTREAM_ERROR`), `status` (the numeric Guacamole status), `ended_by`, `bytes_to_browser`, `bytes_to_guacd`, `recording_id` (the recording of *Record sessions*) and `recording_ids` (every recording of the session, separated by spaces).

Both pages and their API are for administrators only.

### Retention

Sessions that ended more than `[history] retention_days` ago (365 by default) are deleted when the gateway starts and every hour after that; `0` keeps them forever. The history is kept apart from the audit log's retention because it grows with every session rather than with administration. See the [configuration reference](deployment.md#history).

## Sharing a session

Users can let others into a session they have open, and administrators can watch any open session. Both work with molcajeted and with stock guacd, for every protocol.

### Share links

In the session menu (Ctrl+Alt+Shift), *Sharing* creates a link to the session: choose whether people with the link *Can watch* or *Can watch and control*, and when the link expires (at most `[sharing] max_link_minutes`, 24 hours by default). The link (`…/#/join/<token>`) is copied to the clipboard; send it to whoever should join.

- **Who can open it.** Anyone who can sign in to the gateway, whatever their role. The link is the permission, to that one session: the person needs no grant of the connection, and does not get one. Someone who is not signed in is asked to sign in first.
- **What they get.** The same screen as the owner, at the owner's size (their window only scales it). With a watch-only link their mouse and keys are dropped by the daemon; with a control link their mouse, keys and clipboard reach the remote desktop together with the owner's. They hear no sound and get nothing from the remote clipboard.
- **How long it works.** A link stops working when it expires, when the owner revokes it in the menu, and when the owner's session ends. Revoking a link also disconnects everyone who joined through it (their page says **Access removed**); the owner leaving disconnects everyone who joined (**The session has ended**). Expiry only stops new joins. The token is stored only as a hash and shown once, so a link can be copied again only from the page that created it.
- **Sessions opened by a [one-time session link](#one-time-session-links)** cannot be shared from the page: it has no signed-in user to manage the links.
- **Who is connected.** The menu lists everyone connected to the session and how, and the owner's screen shows a notice while anyone else is connected, naming any administrator who is watching. The owner also gets a message when someone joins or leaves.

Links live in the gateway's memory with their session: a restarted gateway has none. With more than one gateway replica, a link works only on the replica that serves the session (as for [ending sessions](#active-sessions)), so sharing needs the replicas behind sticky sessions or a single replica.

### Watching a session (shadowing)

*Watch* on a row of *Active sessions* opens the session for the administrator, watch-only: they see the screen and cannot type or click. The owner sees **…(administrator) is watching** on their screen for as long as they watch. Watching does not count against the session and ends when the owner's session ends.

### Joined sessions elsewhere

Everyone who joined has a row of their own in *Active sessions*, saying whose session they watch or control and how; *End* on it disconnects only them, while ending the owner's session disconnects everyone. Joined sessions are not stored in the connection history; the [audit log](#actions) records each join (`session.join`, `session.shadow`) and each link created and revoked (`session.share`, `session.unshare`). A joined session's user who is disabled or deleted is disconnected like any other; an administrator who is no longer one stops watching.

`[sharing] links = false` turns share links off (the menu section disappears and existing tokens are refused), `[sharing] shadowing = false` turns watching off. See the [configuration reference](deployment.md#sharing).

## Audit log

The gateway keeps a record of every administrative change and every sign-in in its database (`molcajete_audit_log`): who did it, from which address, what they did, to what, and which fields changed. It answers questions such as "who changed the password of connection X last week" or "who made user Y an administrator". Administrators read it under *Audit log*.

### What an entry holds

| Field | |
| --- | --- |
| Time | When it happened. |
| Actor | The user who did it: their id and their username at the time. A failed sign-in has the username that was typed, and no id when no such user exists. Changes made from the configuration file, at first start or with `set-password` have no actor; the page shows them as *Gateway*. |
| Source address | The browser's address as the gateway logs it: behind a [trusted proxy](deployment.md#reverse-proxy) the address the proxy reports, followed by the proxy (`203.0.113.9 (via 10.0.0.2)`), otherwise the TCP peer; `configuration file`, `first start` or `command line` for changes not made in a browser. Changes made with an API token name it: `198.51.100.4 (API token "inventory sync")`. |
| Action | What happened; see below. |
| Target | The user, group, connection, folder, recording, session or API token, with its id and its name at the time. |
| Changes | Each changed field with its value before and after; lists (groups, members, grants) as what was added and removed. Details such as why a sign-in failed are here too. |

**Secrets are never stored.** Passwords, private keys, passphrases and secrets show only that they were set or changed, as `[redacted]`, never their value. This covers the user's password and the connection parameters `password`, `passphrase`, `private-key`, `client-key` and their variants (`sftp-password`, `gateway-password`, `sftp-private-key`, ...). Grants, members and folders are shown by name rather than id, as they were named at the time.

### Actions

| Action | When |
| --- | --- |
| `login.success`, `login.failure` | Password sign-in. With [two-step sign-in](#two-step-sign-in), `login.success` is recorded once the code is accepted and carries `secondFactor` (`totp`, `recovery_code` or `passkey`); a sign-in with a [passkey alone](#passkeys-and-security-keys) has `source` `passkey`. A [directory sign-in](#directory-sign-in-ldap) carries `source` `ldap` and its own [reasons](#when-directory-sign-in-fails); a user [named by an authenticating proxy](#sign-in-through-an-authenticating-proxy) has `login.success` with `source` `header` once per session lifetime. Failures carry `reason`: `unknown_user`, `wrong_password`, `disabled`, `no_password` (a single sign-on account), `wrong_code` or `wrong_passkey`. |
| `login.throttled` | Too many failed sign-ins: attempts are refused for a while ([Repeated failed sign-ins](#repeated-failed-sign-ins)). Recorded once when the lockout starts, with the username typed in that attempt, `reason` (`address`, `username`, or `code` for ten wrong codes in a row) and `retryAfterSecs`. |
| `login.unlock` | Failed sign-ins forgotten so that someone can sign in at once ([Lifting a lockout early](#repeated-failed-sign-ins)): `kind` (`username`, `address` or `all`), `key` and how many `failures`. The actor is the administrator; from `clear-throttle`, no actor and source `command line`. |
| `logout` | Signing out. Sessions that expire are not recorded. |
| `user.password` | A user changed their own password. |
| `mfa.enable`, `mfa.disable` | A user turned two-step sign-in on (`duringSignIn` when it was required at sign-in) or off. |
| `mfa.recovery_codes`, `mfa.recovery_use` | A user made a new set of recovery codes, or signed in with one (`left`: how many remain). |
| `mfa.passkey.add`, `mfa.passkey.remove` | A user added a [passkey](#passkeys-and-security-keys) (`name`, `rpId`: the address, `duringSignIn` when required at sign-in) or removed one; an administrator removing one is the actor, and the user the target. |
| `mfa.reset` | Two-step sign-in turned off for a user by an administrator, or with `reset-mfa` (no actor, source `command line`). The target is the user. |
| `oidc.login.success`, `oidc.login.failure` | Single sign-on. Failures carry the `reason` the browser sees (`expired`, `cancelled`, `not_allowed`, ...) and the `error` the gateway logged. |
| `oidc.user.create`, `oidc.user.link`, `oidc.user.rename`, `oidc.user.groups`, `oidc.user.role` | What the provider changed at sign-in: a user created on their first sign-in or linked to their identity, renamed after the provider, groups or role set from the provider's groups. The actor is the user signing in. |
| `ldap.user.create`, `ldap.user.link`, `ldap.user.rename`, `ldap.user.groups`, `ldap.user.role` | The same for [directory sign-in](#directory-sign-in-ldap); the link has `issuer` `ldap` and the entry's id as `subject`. |
| `header.user.create`, `header.user.link`, `header.user.rename`, `header.user.groups`, `header.user.role` | The same for [users named by an authenticating proxy](#sign-in-through-an-authenticating-proxy); the link has `issuer` `header` and the username as `subject`, or the JWT's `iss` and `sub`. |
| `user.create`, `user.update`, `user.delete` | Users, including their role, disabled state, groups and grants. A password set by an administrator shows as a changed `password`. |
| `group.create`, `group.update`, `group.delete` | Groups, including their role, members and grants. |
| `connection.create`, `connection.update`, `connection.delete`, `connection.move` | Connections and their parameters and settings. A [stored credential](#stored-credentials) shows only as set, replaced (any value typed again, even the same one) or removed, never its value. |
| `connection.access`, `folder.access` | Who is granted a connection or folder (users and groups added and removed). |
| `folder.create`, `folder.rename`, `folder.move`, `folder.delete` | Folders. |
| `recording.download`, `recording.delete` | Recordings downloaded (playing one back in the page is not recorded) or deleted. |
| `recording.start`, `recording.stop` | The user of a session started or stopped recording it from the session menu. The target is the recording; `session` (its tunnel id) is in the changes, `connection` for a start, and `reason` for a stop: `stopped` by the user (the actor), or with no actor `session_ended`, `daemon_closed` or `error`. |
| `secrets.encrypt`, `secrets.rotate` | Stored credentials encrypted at start because they were in plain text (`count`), and re-encrypted by `rotate-key` (`count`, `keyId`). No actor. |
| `session.share`, `session.unshare` | A user created a share link of their session (`linkId`, `readOnly`, `expiresAt`) or revoked one (`linkId`). The target is the session. |
| `session.join` | A user joined a session through a share link (`linkId`, `readOnly`, `owner`, `connection`). The target is the session joined. |
| `session.shadow` | An administrator started watching a session (`owner`, `connection`). The target is the session watched. |
| `session.resume` | A tunnel got back a session molcajeted had held since the browser's previous tunnel dropped (`connection`, `guacdId`). The target is the new tunnel's session. |
| `session.end` | An open session was ended, by an administrator or because its user was disabled, deleted or lost access ([Sessions that end by themselves](#sessions-that-end-by-themselves)). The target is the session (its tunnel id, named after the connection); `reason`, `user`, `connection` and `startedAt` are in the changes. |
| `token.create`, `token.revoke` | [API tokens](#api-tokens) created (with their expiry and allowed addresses) or revoked; a token an administrator revoked for someone else carries its `owner`. |
| `token.use` | An API token was used: the first time, from an address it was not last used from, and the first time after an hour without use. Not every request; the token's *Last used* shows the latest. |
| `ticket.create`, `ticket.use` | A [one-time session link](#one-time-session-links) was made for a connection, and opened it. The actor is the user the session runs as; `ticket.use` has the browser's address. |

The names are stable, so filters and alert rules can rely on them; `GET /api/audit/actions` lists them.

### Reading it

*Audit log* lists entries newest first. Filter by who did it (username or user id), by action (one action, or any action of a kind such as every `user` action), by target (name or id) and by dates; open an entry to see what changed. *Export CSV* downloads every entry that matches the filters (up to 100 000) with the columns `time` (UTC), `action`, `actor`, `actor_id`, `source_address`, `target_type`, `target_id`, `target_name` and `changes` (JSON). Values a spreadsheet would read as a formula start with `'`.

Only administrators read the audit log; connection managers' changes are in it, but they cannot see it.

Each entry is also written to the gateway's log as one line with the target `audit`, for a SIEM or log store ([observability.md](observability.md#sign-ins-and-changes)). The entry is stored right after the change succeeds. If storing it fails, the change still stands, the log line is still written, and the gateway logs an error and counts it in `molcajete_gateway_audit_write_failures_total`.

### Retention

Entries older than `[audit] retention_days` (365 by default) are deleted when the gateway starts and every hour after that; `0` keeps them forever. See the [configuration reference](deployment.md#audit).

## Automation

Scripts and other applications use the [JSON API](#json-api) with an API token instead of a password, and hand people one-time links to sessions instead of molcajete accounts.

### API tokens

Every user can create tokens for themselves under *API tokens* in the account menu: a name, how long it is valid (required; at most `[api_tokens] max_lifetime_days`, 365 days by default) and, optionally, the addresses it may be used from (IP addresses or CIDR ranges such as `10.0.0.0/8`). The token, `mlc_` followed by 64 hex digits, is shown once; the gateway keeps only its SHA-256 and its first characters, to recognise it in the list. Send it as `Authorization: Bearer mlc_…`:

```sh
TOKEN=mlc_…
curl -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"id": "office-pc", "name": "Office PC", "protocol": "rdp", "parameters": {"hostname": "10.0.0.7"}}' \
  https://molcajete.example.com/api/connections
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"users": ["<user id>"], "groups": []}' https://molcajete.example.com/api/connections/office-pc/access
```

- A token acts as its owner, with the owner's role and grants as they are when it is used: demoting the owner limits it, and disabling or deleting the owner stops it. Give automation its own user with the least role it needs (a connection manager to create and grant connections); an administrator's token can do everything an administrator can, including creating users.
- It replaces the session cookie (a cookie sent with it is ignored) and is not subject to the same-origin check.
- Revoked, expired or unknown tokens and tokens of disabled users get `401`; a request from an address outside the token's list gets `403`. The address is the one the gateway logs: behind a proxy listed in [`[server] trusted_proxies`](deployment.md#reverse-proxy) the address the proxy reports, otherwise the TCP peer. Behind a proxy that is not listed every request has the proxy's address, so set `trusted_proxies` before relying on an allowlist.
- Some requests need a person and are refused (`403`) with a token: creating tokens (so a leaked token cannot outlive its revocation or expiry through new ones), changing the password (`PUT /api/auth/password`), and changing or deleting the token's own user (`PUT`/`DELETE /api/users/{owner}`).
- Users see and revoke their own tokens; administrators can switch the page to everyone's tokens and revoke any. Revoking a token also cancels the unused session links it made.
- Creation, revocation and use are in the [audit log](#actions), and so is everything done with a token: its source address names the token.

### One-time session links

`POST /api/connections/{id}/tickets` makes a link that opens that connection once, as the caller, without a molcajete login. The caller (with a token or a session) must be able to open the connection; `404` otherwise.

```sh
curl -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d '{}' \
  https://molcajete.example.com/api/connections/office-pc/tickets
# {"url": "https://molcajete.example.com/#/ticket/3f9c…", "ticket": "3f9c…", "expiresAt": 1795700000000}
```

- The link works once and only for `[api_tokens] ticket_ttl_seconds` (60 by default): opening the session uses it up, on whichever gateway replica the browser reaches. Reloading the page, reconnecting or opening the link again fails; ask for a new link instead.
- The session runs as the user who made the link, with their rights when it opens, and is like any session of theirs: recorded, audited (`ticket.create`, `ticket.use`), listed under *Active sessions* where an administrator can end it, kept in the *Connection history*, and ended when the user loses access to the connection.
- The body may set display parameters for the session, only those a browser may set for itself: `{"parameters": {"dpi": "120", "resize-method": "display-update"}}`. Credentials cannot be passed; the connection's own are used, or the session asks for them.
- `url` uses `[server] public_url`, or the request's host when it is not set; behind a proxy that rewrites the host, set `public_url`. To run the client in your own page, use `ticket` (see [embedding](../README.md#embedding)).
- The page a link opens has no menus that need a sign-in: no connection list and no reconnecting.

## JSON API

The web UI uses a JSON API under `/api`, which scripts can use as well, with an [API token](#api-tokens) or a session cookie. For a session, sign in with `POST /api/auth/login` and send the `molcajete_session` cookie with the following requests. Request bodies are JSON (`Content-Type: application/json`), and a request with a cookie that changes something is refused when it carries an `Origin` header that does not match the gateway's host.

```sh
curl -c cookies -H 'Content-Type: application/json' \
  -d '{"username": "admin", "password": "…"}' https://molcajete.example.com/api/auth/login
curl -b cookies https://molcajete.example.com/api/recordings
curl -b cookies -OJ 'https://molcajete.example.com/api/recordings/<id>/file?download=true'
```

For an account with [two-step sign-in](#two-step-sign-in), the login answers `{"mfa": "verify"}` (or `"enroll"`) and sets a `molcajete_mfa` cookie instead of the session's; `POST /api/auth/login/totp` with `{"code": "…"}` and that cookie opens the session. Scripts are better off with an API token, which needs no code.

| Route | Methods | Who |
| --- | --- | --- |
| `/api/auth/login`, `/api/auth/logout` | `POST` | anyone |
| `/api/auth/me` | `GET` (the user, with `hasPassword`) | signed-in users |
| `/api/auth/password` | `PUT` (`{"currentPassword": …, "newPassword": …}`; `409` for a user without a password) | signed-in users |
| `/api/connections`, `/api/folders` | `GET` | signed-in users (what they can open) |
| `/api/connections`, `/api/connections/{id}` | `POST`, `GET`, `PUT`, `DELETE` | connection managers |
| `/api/connections/{id}/parent`, `/api/folders/{id}/parent` | `PUT` (move; `{"parentId": null}` for the top level) | connection managers |
| `/api/connections/{id}/access`, `/api/folders/{id}/access` | `GET`, `PUT` (`{"users": […], "groups": […]}`) | connection managers |
| `/api/folders`, `/api/folders/{id}` | `POST`, `PUT` (rename), `DELETE` | connection managers |
| `/api/users`, `/api/groups` | `GET` (lists) | connection managers |
| `/api/users`, `/api/users/{id}`, `/api/groups`, `/api/groups/{id}` | `POST`, `GET`, `PUT`, `DELETE` | administrators |
| `/api/recordings`, `/api/recordings/{id}` | `GET`, `DELETE` | administrators |
| `/api/recordings/{id}/file` | `GET` (range requests; `?download=true` to save) | administrators |
| `/api/audit` | `GET` (filters below; `?format=csv` for a CSV download) | administrators |
| `/api/audit/actions` | `GET` (every action name) | administrators |
| `/api/sessions` | `GET` (open sessions), `DELETE` (end all but your own; `?user=<username or id>` ends all of that user's) | administrators |
| `/api/sessions/{id}` | `DELETE` (end the session) | administrators |
| `/api/history` | `GET` (filters below; `?format=csv` for a CSV download) | administrators |
| `/api/tokens` | `GET` (the caller's tokens; `?scope=all` for everyone's, administrators only) | signed-in users |
| `/api/tokens` | `POST` (`{"name": …, "expiresAt": <Unix ms>, "allowedIps": […]}`; returns the token once) | signed-in users, not with a token |
| `/api/tokens/{id}` | `DELETE` (revoke) | the owner, administrators |
| `/api/connections/{id}/tickets` | `POST` (`{}` or `{"parameters": {…}}`; returns `{url, ticket, expiresAt}`) | users who can open the connection |
| `/api/tickets/{ticket}` | `GET` (what the link opens, without using it up) | anyone with the ticket |
| `/api/my-sessions/{page}` | `GET` (who joined your session and its links) | the session's user |
| `/api/my-sessions/{page}/links`, `/api/my-sessions/{page}/links/{id}` | `POST` (`{"readOnly": true, "expiresInMinutes": 60}`), `DELETE` (revoke) | the session's user |
| `/api/join/{token}` | `GET` (what a share link opens) | signed-in users |

`GET /api/audit` returns `{"entries": […], "hasMore": true|false}`, newest first. Its query parameters, all optional: `actor` (username or user id), `action` (an action, or a prefix of whole parts such as `user` or `oidc.user`), `targetType` (`user`, `group`, `connection`, `folder`, `recording`, `session`, `token`), `target` (id or name), `from` and `to` (Unix milliseconds; `to` excluded), `limit` (default 100, at most 1000) and `offset`.

```sh
curl -b cookies 'https://molcajete.example.com/api/audit?action=login.failure&limit=20'
curl -b cookies -OJ 'https://molcajete.example.com/api/audit?target=office-pc&format=csv'
```

A connection read from `/api/connections/{id}` leaves its [credentials](#stored-credentials) out of `parameters` and names the stored ones in `storedSecrets`. Sending a connection back without a credential keeps the stored value, so a script can read, change and write a connection without knowing its password; a new value in `parameters` replaces it, and `"clearSecrets": ["password"]` removes it.

`GET /api/sessions` returns the open sessions, oldest first, each with `id` (the tunnel id), `userId`, `username`, `connectionId`, `connectionName`, `protocol`, `peer`, `startedAt` (Unix milliseconds), `bytesToBrowser`, `bytesToGuacd`, `rttMs` (or `null`), `recordingId` (or `null`), `guacdId` (the daemon's id of the connection), and for a session that [joined another](#sharing-a-session) `joinedTo` (that session's id), `joinKind` (`link` or `shadow`) and `readOnly`. `DELETE /api/sessions` returns `{"ended": n}`.

`{page}` in `/api/my-sessions` is the id the page gave its tunnel (`page=` in the tunnel URL). A tunnel joins a session with `join=<token>` (a share link) or `shadow=<session id>` (administrators) in place of `connection=`. Creating a link returns its `token` once; the link opens at `<gateway>/#/join/<token>`.

`GET /api/history` returns `{"entries": […], "hasMore": true|false}`, most recently started first. Its query parameters, all optional: `user` (username or user id), `connection` (id or name), `from` and `to` (start time in Unix milliseconds; `to` excluded), `limit` (default 100, at most 1000) and `offset`. An entry has `id`, `userId`, `username`, `connectionId`, `connectionName`, `protocol`, `peerAddress`, `startedAt`, `endedAt`, `endStatus` (Guacamole status; 0 when it closed normally), `endReason` and `endedBy` (`null` unless someone else ended it), `bytesToBrowser`, `bytesToGuacd` and `recordingId`.

```sh
curl -b cookies https://molcajete.example.com/api/sessions
curl -b cookies -X DELETE 'https://molcajete.example.com/api/sessions?user=bob'
curl -b cookies -OJ 'https://molcajete.example.com/api/history?connection=office-pc&format=csv'
```

Users carry `role` and, for scripts written before roles, `isAdmin` (true for an effective role of administrator). Requests that create or change a user accept either; `role` wins when both are given. Leaving a field out of a `PUT` keeps its current value, including lists of members, groups and grants.
