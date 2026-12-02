//! Accounts that come from elsewhere: an OpenID Connect provider
//! ([`crate::oidc`]), an LDAP directory ([`crate::ldap`]) or an
//! authenticating reverse proxy ([`crate::header_auth`]).
//!
//! Each source says who signed in (a stable subject, a username and group
//! names). [`sign_in`] finds the user linked to that subject in
//! `molcajete_user_identity`, or links the user with that username, or
//! creates one; follows a renamed username; and applies the groups to the
//! user's group memberships and role as the source's configuration asks.

use serde_json::json;
use tracing::warn;

use crate::audit::{self, Entry, action};
use crate::auth::{self, ClientAddress};
use crate::db::{Database, DbError, NewUser, Role, User, UserUpdate};

/// Who the source says signed in.
#[derive(Debug, Clone, Copy)]
pub struct Account<'a> {
    /// The source: an OpenID Connect issuer, or `ldap`.
    pub issuer: &'a str,
    /// The stable id of the account there.
    pub subject: &'a str,
    pub username: &'a str,
    pub groups: &'a [String],
}

/// What the source's configuration says to do with its accounts: the keys
/// `[oidc]` and `[ldap]` share.
#[derive(Debug, Clone, Copy)]
pub struct Mapping<'a> {
    /// Create users that sign in for the first time; otherwise only users
    /// an administrator created (matched by username) are let in.
    pub auto_create_users: bool,
    /// Members of any of these groups get the `admin` role.
    pub admin_groups: &'a [String],
    /// Members of any of these (and none of `admin_groups`) get the
    /// `connection_manager` role.
    pub connection_manager_groups: &'a [String],
    /// Set the role from those groups on every sign-in, lowering it too;
    /// `false` only ever raises it.
    pub sync_role: bool,
    /// Make the user a member of exactly the molcajete groups named.
    pub sync_groups: bool,
    /// With `sync_groups`, create missing molcajete groups.
    pub create_groups: bool,
    /// With `sync_groups`, only names starting with this.
    pub group_prefix: Option<&'a str>,
}

/// The audit actions of one source.
#[derive(Debug)]
pub struct Actions {
    pub create: &'static str,
    pub link: &'static str,
    pub rename: &'static str,
    pub groups: &'static str,
    pub role: &'static str,
}

pub const OIDC: Actions = Actions {
    create: action::OIDC_USER_CREATE,
    link: action::OIDC_USER_LINK,
    rename: action::OIDC_USER_RENAME,
    groups: action::OIDC_USER_GROUPS,
    role: action::OIDC_USER_ROLE,
};

pub const LDAP: Actions = Actions {
    create: action::LDAP_USER_CREATE,
    link: action::LDAP_USER_LINK,
    rename: action::LDAP_USER_RENAME,
    groups: action::LDAP_USER_GROUPS,
    role: action::LDAP_USER_ROLE,
};

pub const HEADER: Actions = Actions {
    create: action::HEADER_USER_CREATE,
    link: action::HEADER_USER_LINK,
    rename: action::HEADER_USER_RENAME,
    groups: action::HEADER_USER_GROUPS,
    role: action::HEADER_USER_ROLE,
};

/// Why an account from elsewhere was not let in.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    #[error("the account is disabled")]
    Disabled,
    #[error("no account for {0:?} and auto_create_users is off")]
    NotAllowed(String),
    #[error("the username {0:?} belongs to another identity at the same source")]
    UsernameTaken(String),
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Finds, links or creates the user for an account and applies what the
/// source says about them.
///
/// What it changes is recorded in the audit log as done by the user, from
/// `address`.
pub async fn sign_in(
    db: &Database,
    mapping: &Mapping<'_>,
    actions: &Actions,
    account: &Account<'_>,
    address: &ClientAddress,
) -> Result<User, SignInError> {
    let user = match db.user_by_identity(account.issuer, account.subject).await {
        Ok(user) => user,
        Err(DbError::NotFound) => link_or_create(db, mapping, actions, account, address).await?,
        Err(err) => return Err(err.into()),
    };
    if user.disabled {
        return Err(SignInError::Disabled);
    }
    let user = follow_username(db, actions, user, account.username, address).await?;
    sync_groups_and_role(db, mapping, actions, user, account.groups, address).await
}

/// An audit entry about `user` done by themselves through the source.
fn source_entry(action: &'static str, user: &User, address: &ClientAddress) -> Entry {
    Entry::new(action)
        .by(user)
        .from(address)
        .target(audit::target::USER, &user.id, &user.username)
}

/// First sign-in of an account: link the user with that username (when it
/// is not linked to another account at this source), or create one.
async fn link_or_create(
    db: &Database,
    mapping: &Mapping<'_>,
    actions: &Actions,
    account: &Account<'_>,
    address: &ClientAddress,
) -> Result<User, SignInError> {
    let username = account.username;
    let (user, action) = match db.user_credentials(username).await {
        Ok((user, _)) => {
            if db.has_identity(&user.id, account.issuer).await? {
                return Err(SignInError::UsernameTaken(username.to_owned()));
            }
            (user, actions.link)
        }
        Err(DbError::NotFound) if mapping.auto_create_users => {
            let user = db
                .create_user(NewUser {
                    username,
                    password_hash: auth::NO_PASSWORD,
                    role: Role::User,
                    disabled: false,
                })
                .await
                .map_err(|err| match err {
                    DbError::Conflict => SignInError::UsernameTaken(username.to_owned()),
                    err => err.into(),
                })?;
            (user, actions.create)
        }
        Err(DbError::NotFound) => return Err(SignInError::NotAllowed(username.to_owned())),
        Err(err) => return Err(err.into()),
    };
    db.link_identity(account.issuer, account.subject, &user.id)
        .await?;
    let entry = source_entry(action, &user, address)
        .detail("issuer", account.issuer)
        .detail("subject", account.subject);
    audit::record(db, entry).await;
    Ok(user)
}

/// Renames the user when the source's username changed and the new one is
/// free here.
async fn follow_username(
    db: &Database,
    actions: &Actions,
    user: User,
    username: &str,
    address: &ClientAddress,
) -> Result<User, SignInError> {
    if user.username == username {
        return Ok(user);
    }
    let update = UserUpdate {
        username: Some(username),
        ..Default::default()
    };
    match db.update_user(&user.id, update).await {
        Ok(renamed) => {
            let entry = source_entry(actions.rename, &renamed, address).changes(audit::diff(
                &json!({ "username": user.username }),
                &json!({ "username": renamed.username }),
            ));
            audit::record(db, entry).await;
            Ok(renamed)
        }
        Err(DbError::Conflict) => {
            warn!(
                username = %user.username,
                wanted = %username,
                "the provider's username is taken here; keeping the old one"
            );
            Ok(user)
        }
        Err(err) => Err(err.into()),
    }
}

/// Applies the source's groups on every sign-in: memberships in molcajete
/// user groups (`sync_groups`) and the user's own role (`admin_groups`,
/// `connection_manager_groups`).
///
/// A change that would leave no enabled administrator is skipped with a
/// warning and the user still signs in: the source cannot lock everyone
/// out of administration.
async fn sync_groups_and_role(
    db: &Database,
    mapping: &Mapping<'_>,
    actions: &Actions,
    user: User,
    groups: &[String],
    address: &ClientAddress,
) -> Result<User, SignInError> {
    if mapping.sync_groups {
        let names: Vec<String> = groups
            .iter()
            .filter(|g| {
                mapping
                    .group_prefix
                    .is_none_or(|prefix| g.starts_with(prefix))
            })
            .cloned()
            .collect();
        let before = group_names(db, &user.id).await?;
        match db
            .sync_user_groups_by_name(&user.id, &names, mapping.create_groups)
            .await
        {
            Ok(joined) => {
                let after: Vec<&str> = joined.iter().map(|g| g.name.as_str()).collect();
                let changes =
                    audit::diff(&json!({ "groups": before }), &json!({ "groups": after }));
                if changes.as_object().is_some_and(|c| !c.is_empty()) {
                    let entry = source_entry(actions.groups, &user, address).changes(changes);
                    audit::record(db, entry).await;
                }
            }
            Err(DbError::LastAdmin) => warn!(
                username = %user.username,
                "the provider's groups would remove the last administrator; \
                 keeping the user's groups"
            ),
            Err(err) => return Err(err.into()),
        }
    }

    if let Some(mapped) = mapped_role(mapping, groups) {
        let role = if mapping.sync_role {
            mapped
        } else {
            user.role.max(mapped)
        };
        if role != user.role {
            let update = UserUpdate {
                role: Some(role),
                ..Default::default()
            };
            match db.update_user(&user.id, update).await {
                Ok(_) => {
                    let entry = source_entry(actions.role, &user, address).changes(audit::diff(
                        &json!({ "role": user.role }),
                        &json!({ "role": role }),
                    ));
                    audit::record(db, entry).await;
                }
                Err(DbError::LastAdmin) => warn!(
                    username = %user.username,
                    "left the provider's administrator groups but is the last administrator; \
                     keeping the administrator role"
                ),
                Err(err) => return Err(err.into()),
            }
        }
    }
    // Group memberships change the effective role too.
    Ok(db.user(&user.id).await?)
}

/// Names of the user's groups.
async fn group_names(db: &Database, user_id: &str) -> Result<Vec<String>, DbError> {
    let ids = db.user_group_ids(user_id).await?;
    Ok(db
        .list_groups()
        .await?
        .into_iter()
        .filter(|g| ids.contains(&g.id))
        .map(|g| g.name)
        .collect())
}

/// The role `admin_groups` and `connection_manager_groups` give someone in
/// `groups`; `None` when neither is configured.
fn mapped_role(mapping: &Mapping<'_>, groups: &[String]) -> Option<Role> {
    if mapping.admin_groups.is_empty() && mapping.connection_manager_groups.is_empty() {
        return None;
    }
    let member_of = |list: &[String]| groups.iter().any(|g| list.contains(g));
    Some(if member_of(mapping.admin_groups) {
        Role::Admin
    } else if member_of(mapping.connection_manager_groups) {
        Role::ConnectionManager
    } else {
        Role::User
    })
}
