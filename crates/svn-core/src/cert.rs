//! Server certificates for https repositories.
//!
//! svn only reports *that* a certificate failed verification, so the
//! certificate itself is fetched with the system `openssl` to show the user
//! what they are being asked to trust. Trusting writes the certificate into
//! svn's own trust cache, exactly as `svn` does when you answer
//! "(p)ermanently": svn then accepts that certificate, and only that one,
//! for the listed failures.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use md5::{Digest, Md5};
use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::{CertFailure, Svn, SvnError};

const OPENSSL_CANDIDATES: &[&str] = &["/usr/bin/openssl", "/opt/homebrew/bin/openssl", "/usr/local/bin/openssl"];
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ServerCertificate {
    /// svn's realm for the server, e.g. `https://svn.example.com:443`.
    pub realm: String,
    pub subject: String,
    pub issuer: String,
    pub valid_from: String,
    pub valid_until: String,
    /// SHA-256 fingerprint, colon-separated hex.
    pub sha256_fingerprint: String,
    #[serde(skip)]
    der_base64: String,
}

/// `(host, port)` of an `https://` URL.
pub fn https_host_port(url: &str) -> Result<(String, u16), SvnError> {
    let invalid = |reason| SvnError::InvalidPath { path: url.to_owned(), reason };
    let rest = url.strip_prefix("https://").ok_or(invalid("not an https:// URL"))?;
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = match authority.strip_prefix('[') {
        // [ipv6]:port
        Some(v6) => {
            let (host, after) = v6.split_once(']').ok_or(invalid("bad IPv6 host"))?;
            (host.to_owned(), after.strip_prefix(':'))
        }
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_owned(), Some(p)),
            None => (authority.to_owned(), None),
        },
    };
    if host.is_empty() {
        return Err(invalid("missing host"));
    }
    let port = match port {
        Some(p) => p.parse().map_err(|_| invalid("bad port"))?,
        None => 443,
    };
    Ok((host, port))
}

fn realm_for(host: &str, port: u16) -> String {
    if host.contains(':') { format!("https://[{host}]:{port}") } else { format!("https://{host}:{port}") }
}

/// Fetches the certificate the server at `url` presents.
pub async fn fetch_server_certificate(url: &str) -> Result<ServerCertificate, SvnError> {
    let (host, port) = https_host_port(url)?;
    let openssl = locate_openssl()?;
    let connect = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };

    let out = run_with_timeout(
        Command::new(&openssl).args(["s_client", "-connect", &connect, "-servername", &host]),
        None,
    )
    .await?;
    let pem = first_pem_certificate(&out).ok_or_else(|| SvnError::Parse(format!("no certificate received from {connect}")))?;

    let details = run_with_timeout(
        Command::new(&openssl).args(["x509", "-noout", "-subject", "-issuer", "-startdate", "-enddate", "-fingerprint", "-sha256"]),
        Some(pem.as_bytes()),
    )
    .await?;
    let field = |name: &str| {
        details.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    };

    Ok(ServerCertificate {
        realm: realm_for(&host, port),
        subject: field("subject").unwrap_or_default(),
        issuer: field("issuer").unwrap_or_default(),
        valid_from: field("notBefore").unwrap_or_default(),
        valid_until: field("notAfter").unwrap_or_default(),
        sha256_fingerprint: field("sha256 Fingerprint").unwrap_or_default(),
        der_base64: pem_body(&pem),
    })
}

/// Trusts the certificate currently served at `url` for `failures`, but only
/// if it still has `expected_fingerprint` (the one the user approved).
pub async fn trust_server_certificate(
    svn: &Svn,
    url: &str,
    expected_fingerprint: &str,
    failures: &[CertFailure],
) -> Result<ServerCertificate, SvnError> {
    let cert = fetch_server_certificate(url).await?;
    if !cert.sha256_fingerprint.eq_ignore_ascii_case(expected_fingerprint) {
        return Err(SvnError::Parse("the server's certificate changed since it was shown; check it again".into()));
    }
    let config_dir = svn.config_dir().ok_or_else(|| SvnError::Parse("cannot locate svn's configuration folder".into()))?;
    write_trust_entry(&config_dir, &cert, failures).await?;
    Ok(cert)
}

async fn write_trust_entry(config_dir: &Path, cert: &ServerCertificate, failures: &[CertFailure]) -> Result<(), SvnError> {
    let dir = config_dir.join("auth").join("svn.ssl.server");
    tokio::fs::create_dir_all(&dir).await?;
    let bits: u32 = failures.iter().map(|f| f.svn_bit()).fold(0, |a, b| a | b);
    let content = svn_hash(&[("ascii_cert", &cert.der_base64), ("failures", &bits.to_string()), ("svn:realmstring", &cert.realm)]);
    // svn names cache files after the MD5 of the realm string.
    let name: String = Md5::digest(cert.realm.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    tokio::fs::write(dir.join(name), content).await?;
    Ok(())
}

/// svn's on-disk hash format (`K len / key / V len / value / … END`).
fn svn_hash(entries: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (k, v) in entries {
        out.push_str(&format!("K {}\n{k}\nV {}\n{v}\n", k.len(), v.len()));
    }
    out.push_str("END\n");
    out
}

fn first_pem_certificate(text: &str) -> Option<String> {
    let start = text.find("-----BEGIN CERTIFICATE-----")?;
    let end_marker = "-----END CERTIFICATE-----";
    let end = text[start..].find(end_marker)? + start + end_marker.len();
    Some(format!("{}\n", &text[start..end]))
}

fn pem_body(pem: &str) -> String {
    pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect()
}

fn locate_openssl() -> Result<PathBuf, SvnError> {
    OPENSSL_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or_else(|| SvnError::NotFound { searched: OPENSSL_CANDIDATES.iter().map(PathBuf::from).collect() })
}

async fn run_with_timeout(cmd: &mut Command, stdin: Option<&[u8]>) -> Result<String, SvnError> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let mut pipe = child.stdin.take().expect("stdin was piped");
    if let Some(input) = stdin {
        pipe.write_all(input).await?;
    }
    drop(pipe); // EOF also makes `s_client` exit after the handshake
    let output = tokio::time::timeout(FETCH_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| SvnError::Parse("timed out fetching the server certificate".into()))??;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_urls() {
        assert_eq!(https_host_port("https://svn.example.com/repo").unwrap(), ("svn.example.com".into(), 443));
        assert_eq!(https_host_port("https://user@127.0.0.1:8443/svn/demo").unwrap(), ("127.0.0.1".into(), 8443));
        assert_eq!(https_host_port("https://[::1]:8443/x").unwrap(), ("::1".into(), 8443));
        assert!(https_host_port("svn://host/repo").is_err());
        assert_eq!(realm_for("::1", 8443), "https://[::1]:8443");
    }

    #[test]
    fn writes_svn_hash_format() {
        assert_eq!(svn_hash(&[("failures", "12"), ("svn:realmstring", "https://h:1")]), "K 8\nfailures\nV 2\n12\nK 15\nsvn:realmstring\nV 11\nhttps://h:1\nEND\n");
    }

    #[test]
    fn extracts_certificate_from_s_client_output() {
        let out = "CONNECTED\n---\n-----BEGIN CERTIFICATE-----\nMIIB\nAAAA\n-----END CERTIFICATE-----\n subject=...\n-----BEGIN CERTIFICATE-----\nSECOND\n-----END CERTIFICATE-----\n";
        let pem = first_pem_certificate(out).unwrap();
        assert_eq!(pem_body(&pem), "MIIBAAAA");
    }
}
