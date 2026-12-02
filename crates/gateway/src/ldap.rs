//! Password sign-in against an LDAP directory (`[ldap]`): OpenLDAP,
//! Active Directory and others.
//!
//! The password form checks a user who has no password here (one created
//! from the directory, or unknown) against the directory; users with a
//! local password are checked locally only (`api::login`). A sign-in:
//!
//! 1. connects to the first of `urls` that answers, over `ldaps://` or
//!    StartTLS (plain `ldap://` only with `allow_insecure`);
//! 2. finds the entry: binds as `bind_dn` and searches `user_base_dn` with
//!    `user_filter`, or, without a search account, takes the DN from
//!    `user_dn_template`;
//! 3. reads the entry's groups (`group_base_dn`, `group_filter`), with the
//!    search account when there is one;
//! 4. binds as the entry with the password typed: that is the check.
//!
//! The typed name is escaped into filters (RFC 4515) and DNs (RFC 4514).
//! An empty password is refused before anything is sent: a simple bind
//! with a DN and no password is an unauthenticated bind, which servers
//! accept. The entry's `id_attribute` (`entryUUID`, or `objectGUID` on
//! Active Directory) links it to its molcajete user, so a renamed entry
//! keeps its account ([`crate::directory`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use ldap3::{LdapConnAsync, LdapConnSettings, Scope, SearchEntry, dn_escape, ldap_escape};
use tracing::warn;

use crate::config::LdapConfig;

/// The issuer of directory accounts in `molcajete_user_identity`.
pub const ISSUER: &str = "ldap";

/// LDAP result code for a refused bind.
const INVALID_CREDENTIALS: u32 = 49;
/// LDAP result code for a DN that does not exist.
const NO_SUCH_OBJECT: u32 = 32;

/// An entry whose password was right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The value of `id_attribute`.
    pub subject: String,
    /// The value of `username_attribute`.
    pub username: String,
    /// Names of the entry's groups.
    pub groups: Vec<String>,
}

/// The answer to a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Accepted(Found),
    /// No entry for the name typed.
    UnknownUser,
    /// The directory refused the password.
    WrongPassword,
}

#[derive(Debug, thiserror::Error)]
pub enum DirectoryError {
    /// No URL answered.
    #[error("the directory cannot be reached: {0:#}")]
    Unavailable(anyhow::Error),
    /// The directory answered something unusable.
    #[error("{0:#}")]
    Failed(anyhow::Error),
}

impl DirectoryError {
    /// The `outcome` label of `molcajete_gateway_ldap_requests_total`, and
    /// the `reason` of a refused sign-in.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => "directory_unavailable",
            Self::Failed(_) => "directory_error",
        }
    }
}

fn failed(err: impl Into<anyhow::Error>) -> DirectoryError {
    DirectoryError::Failed(err.into())
}

/// Where sign-ins are checked: the directory, or a stand-in for tests.
pub enum Directory {
    Ldap(Ldap),
    #[cfg(test)]
    Fake(fake::Fake),
}

impl Directory {
    pub fn config(&self) -> &LdapConfig {
        match self {
            Self::Ldap(ldap) => &ldap.config,
            #[cfg(test)]
            Self::Fake(fake) => &fake.config,
        }
    }

    /// Checks `password` for the entry named `username`; counted in
    /// `molcajete_gateway_ldap_requests_total` and timed in
    /// `molcajete_gateway_ldap_request_seconds`.
    pub async fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Outcome, DirectoryError> {
        if username.is_empty() || password.is_empty() {
            return Ok(Outcome::WrongPassword);
        }
        let started = Instant::now();
        let result = match self {
            Self::Ldap(ldap) => ldap.authenticate(username, password).await,
            #[cfg(test)]
            Self::Fake(fake) => fake.authenticate(username, password),
        };
        let outcome = match &result {
            Ok(Outcome::Accepted(_)) => "accepted",
            Ok(Outcome::UnknownUser) => "unknown_user",
            Ok(Outcome::WrongPassword) => "wrong_password",
            Err(err) => err.reason(),
        };
        metrics::counter!("molcajete_gateway_ldap_requests_total", "outcome" => outcome)
            .increment(1);
        metrics::histogram!("molcajete_gateway_ldap_request_seconds")
            .record(started.elapsed().as_secs_f64());
        result
    }
}

/// A configured directory.
pub struct Ldap {
    config: LdapConfig,
    bind_password: Option<String>,
    tls: Arc<rustls::ClientConfig>,
}

impl Ldap {
    pub fn new(config: LdapConfig) -> anyhow::Result<Self> {
        let bind_password = config.resolve_bind_password()?;
        if config.bind_dn.is_some() && bind_password.as_deref().is_none_or(str::is_empty) {
            bail!(
                "ldap: bind_dn needs a password (bind_password, bind_password_file or MOLCAJETE_LDAP_BIND_PASSWORD)"
            );
        }
        if config.bind_dn.is_none() && config.user_dn_template.is_none() {
            bail!("ldap: searching user_base_dn needs bind_dn; without one, set user_dn_template");
        }
        if config.urls.iter().any(|u| u.starts_with("ldap://")) && !config.start_tls {
            warn!(
                "ldap: plain ldap:// without StartTLS (allow_insecure): passwords cross the network in clear"
            );
        }
        let tls = Arc::new(tls_config(&config)?);
        Ok(Self {
            config,
            bind_password,
            tls,
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(self.config.timeout_secs)
    }

    /// A connection to the first URL that answers.
    async fn connect(&self) -> Result<ldap3::Ldap, DirectoryError> {
        let mut last = None;
        for url in &self.config.urls {
            let settings = LdapConnSettings::new()
                .set_conn_timeout(self.timeout())
                .set_starttls(self.config.start_tls && url.starts_with("ldap://"))
                .set_config(self.tls.clone());
            match LdapConnAsync::with_settings(settings, url).await {
                Ok((conn, mut ldap)) => {
                    ldap3::drive!(conn);
                    ldap.with_timeout(self.timeout());
                    return Ok(ldap);
                }
                Err(err) => {
                    warn!(url, error = %err, "ldap: cannot connect; trying the next URL");
                    last = Some(anyhow::Error::new(err).context(url.clone()));
                }
            }
        }
        Err(DirectoryError::Unavailable(
            last.unwrap_or_else(|| anyhow!("no URL")),
        ))
    }

    async fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Outcome, DirectoryError> {
        let mut ldap = self.connect().await?;
        let outcome = self.authenticate_on(&mut ldap, username, password).await;
        let _ = ldap.unbind().await;
        outcome
    }

    async fn authenticate_on(
        &self,
        ldap: &mut ldap3::Ldap,
        username: &str,
        password: &str,
    ) -> Result<Outcome, DirectoryError> {
        let config = &self.config;
        let attrs = [
            config.username_attribute.as_str(),
            config.id_attribute.as_str(),
        ];
        if let (Some(bind_dn), Some(base)) = (&config.bind_dn, &config.user_base_dn) {
            // Search with the service account, then check the password.
            let bind_password = self.bind_password.as_deref().unwrap_or_default();
            let bound = ldap
                .simple_bind(bind_dn, bind_password)
                .await
                .map_err(failed)?;
            if bound.rc != 0 {
                return Err(failed(anyhow!(
                    "the search account {bind_dn:?} was refused (result {}: {})",
                    bound.rc,
                    bound.text
                )));
            }
            let filter = config
                .user_filter
                .replace("{username}", &ldap_escape(username));
            let entries = search(ldap, base, Scope::Subtree, &filter, &attrs).await?;
            let entry = match entries.len() {
                0 => return Ok(Outcome::UnknownUser),
                1 => entries.into_iter().next().expect("one entry"),
                n => {
                    warn!(
                        username,
                        n, "ldap: several entries match; refusing the sign-in"
                    );
                    return Ok(Outcome::UnknownUser);
                }
            };
            let groups = self.groups(ldap, &entry.dn, username).await?;
            let user = ldap
                .simple_bind(&entry.dn, password)
                .await
                .map_err(failed)?;
            match user.rc {
                0 => {}
                INVALID_CREDENTIALS => return Ok(Outcome::WrongPassword),
                rc => {
                    return Err(failed(anyhow!(
                        "binding as {:?}: result {rc}: {}",
                        entry.dn,
                        user.text
                    )));
                }
            }
            return Ok(Outcome::Accepted(self.found(&entry, groups)?));
        }

        // No search account: bind as the DN from the template, then read
        // the entry and its groups as the user.
        let template = config
            .user_dn_template
            .as_deref()
            .context("ldap: no user_dn_template")
            .map_err(failed)?;
        let dn = template.replace("{username}", &dn_escape(username));
        let user = ldap.simple_bind(&dn, password).await.map_err(failed)?;
        match user.rc {
            0 => {}
            INVALID_CREDENTIALS => return Ok(Outcome::WrongPassword),
            NO_SUCH_OBJECT => return Ok(Outcome::UnknownUser),
            rc => {
                return Err(failed(anyhow!(
                    "binding as {dn:?}: result {rc}: {}",
                    user.text
                )));
            }
        }
        let entries = search(ldap, &dn, Scope::Base, "(objectClass=*)", &attrs).await?;
        let Some(entry) = entries.into_iter().next() else {
            return Err(failed(anyhow!("{dn:?} cannot read its own entry")));
        };
        let groups = self.groups(ldap, &entry.dn, username).await?;
        Ok(Outcome::Accepted(self.found(&entry, groups)?))
    }

    /// Names of the groups of the entry `dn`.
    async fn groups(
        &self,
        ldap: &mut ldap3::Ldap,
        dn: &str,
        username: &str,
    ) -> Result<Vec<String>, DirectoryError> {
        let config = &self.config;
        let Some(base) = &config.group_base_dn else {
            return Ok(Vec::new());
        };
        let filter = group_filter(&config.group_filter, dn, username);
        let name = config.group_name_attribute.as_str();
        let entries = search(ldap, base, Scope::Subtree, &filter, &[name]).await?;
        let mut groups: Vec<String> = entries
            .iter()
            .filter_map(|entry| text_attribute(entry, name))
            .collect();
        groups.sort();
        groups.dedup();
        Ok(groups)
    }

    fn found(&self, entry: &SearchEntry, groups: Vec<String>) -> Result<Found, DirectoryError> {
        let config = &self.config;
        let username = text_attribute(entry, &config.username_attribute).ok_or_else(|| {
            failed(anyhow!(
                "{:?} has no {}",
                entry.dn,
                config.username_attribute
            ))
        })?;
        let subject = id_attribute(entry, &config.id_attribute)
            .ok_or_else(|| failed(anyhow!("{:?} has no {}", entry.dn, config.id_attribute)))?;
        Ok(Found {
            subject,
            username,
            groups,
        })
    }
}

/// The entries a search finds, without referrals.
async fn search(
    ldap: &mut ldap3::Ldap,
    base: &str,
    scope: Scope,
    filter: &str,
    attrs: &[&str],
) -> Result<Vec<SearchEntry>, DirectoryError> {
    let (entries, result) = ldap
        .search(base, scope, filter, attrs.to_vec())
        .await
        .map_err(failed)?
        .non_error()
        .map_err(|err| failed(anyhow::Error::new(err).context(format!("searching {base:?}"))))?;
    if result.rc != 0 {
        warn!(base, rc = result.rc, text = %result.text, "ldap: search ended early");
    }
    Ok(entries
        .into_iter()
        .filter(|e| !e.is_ref() && !e.is_intermediate())
        .map(SearchEntry::construct)
        .collect())
}

/// `group_filter` for the entry `dn` named `username`.
fn group_filter(filter: &str, dn: &str, username: &str) -> String {
    filter
        .replace("{dn}", &ldap_escape(dn))
        .replace("{username}", &ldap_escape(username))
}

/// The first value of a text attribute; attribute names are not case
/// sensitive.
fn text_attribute(entry: &SearchEntry, name: &str) -> Option<String> {
    entry
        .attrs
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, values)| values.first())
        .filter(|value| !value.is_empty())
        .cloned()
}

/// The entry's id: a text attribute such as `entryUUID`, or a binary one
/// such as Active Directory's `objectGUID`, written as a GUID.
fn id_attribute(entry: &SearchEntry, name: &str) -> Option<String> {
    if let Some(text) = text_attribute(entry, name) {
        return Some(text);
    }
    let bytes = entry
        .bin_attrs
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, values)| values.first())?;
    Some(match <[u8; 16]>::try_from(bytes.as_slice()) {
        Ok(guid) => guid_string(&guid),
        Err(_) => hex::encode(bytes),
    })
}

/// A Microsoft GUID in its usual text form: the first three fields are
/// stored little-endian.
fn guid_string(b: &[u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[3],
        b[2],
        b[1],
        b[0],
        b[5],
        b[4],
        b[7],
        b[6],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// TLS with the system's CAs and those of `ca_file`, on the `ring`
/// provider (not the process default, which another dependency may make
/// ambiguous).
fn tls_config(config: &LdapConfig) -> anyhow::Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let _ = roots.add(cert);
    }
    if let Some(path) = &config.ca_file {
        use rustls::pki_types::CertificateDer;
        use rustls::pki_types::pem::PemObject as _;
        let mut added = 0;
        for cert in CertificateDer::pem_file_iter(path)
            .with_context(|| format!("reading ldap.ca_file {}", path.display()))?
        {
            let cert = cert.with_context(|| format!("parsing ldap.ca_file {}", path.display()))?;
            roots
                .add(cert)
                .with_context(|| format!("adding a CA of ldap.ca_file {}", path.display()))?;
            added += 1;
        }
        if added == 0 {
            bail!("ldap.ca_file {} has no certificate", path.display());
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("TLS versions")?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

#[cfg(test)]
pub mod fake {
    //! A directory in memory, for tests of the sign-in flows.

    use super::*;

    pub struct Entry {
        pub username: String,
        pub password: String,
        pub found: Found,
    }

    pub struct Fake {
        pub config: LdapConfig,
        pub entries: std::sync::Mutex<Vec<Entry>>,
        pub unavailable: std::sync::atomic::AtomicBool,
    }

    impl Fake {
        pub fn authenticate(
            &self,
            username: &str,
            password: &str,
        ) -> Result<Outcome, DirectoryError> {
            if self.unavailable.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(DirectoryError::Unavailable(anyhow!("down")));
            }
            let entries = self.entries.lock().unwrap();
            Ok(
                match entries
                    .iter()
                    .find(|e| e.username.eq_ignore_ascii_case(username))
                {
                    None => Outcome::UnknownUser,
                    Some(e) if e.password != password => Outcome::WrongPassword,
                    Some(e) => Outcome::Accepted(e.found.clone()),
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_read_as_active_directory_writes_them() {
        // objectGUID bytes of {0102 0304-0506-0708-090a-0b0c0d0e0f10}.
        let bytes = [4, 3, 2, 1, 6, 5, 8, 7, 9, 10, 11, 12, 13, 14, 15, 16];
        assert_eq!(guid_string(&bytes), "01020304-0506-0708-090a-0b0c0d0e0f10");
    }

    #[test]
    fn names_are_escaped_into_filters() {
        assert_eq!(
            group_filter("(member={dn})", "uid=a*b (c),ou=people", "a*b (c)"),
            r"(member=uid=a\2ab \28c\29,ou=people)"
        );
        assert_eq!(
            group_filter("(memberUid={username})", "uid=x", r"x)(uid=*"),
            r"(memberUid=x\29\28uid=\2a)"
        );
    }

    #[test]
    fn attributes_are_read_whatever_their_case() {
        let entry = SearchEntry {
            dn: "cn=x".into(),
            attrs: [("sAMAccountName".to_owned(), vec!["alice".to_owned()])].into(),
            bin_attrs: [("objectGUID".to_owned(), vec![vec![0u8; 16]])].into(),
        };
        assert_eq!(
            text_attribute(&entry, "samaccountname").as_deref(),
            Some("alice")
        );
        assert_eq!(
            id_attribute(&entry, "objectguid").as_deref(),
            Some("00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(text_attribute(&entry, "uid"), None);
    }
}
