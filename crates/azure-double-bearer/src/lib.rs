//! Emulator-only resource-server bearer check using an authority's HTTP discovery and JWKS.
//!
//! A provider names its authority and accepted audiences. The check selects only a tenant the
//! operator already loaded, verifies the RS256 signature with a key from the authority's
//! `jwks_uri` on the same origin, then the issuer, audience and lifetime on the service clock.
//! The provider then applies its own caller rules to the verified claims. Microsoft Graph,
//! Resource Manager and Azure DevOps share this check, so a change to the token rules changes one
//! place.

use std::io::Write;
use std::sync::Arc;
use std::time::SystemTime;

use azure_double_ambient::ServiceClock;
use azure_double_directory::{Directory, Tenant};
use azure_double_provider::{Call, Host, Origins, http};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::Value;

/// A bearer token that passed [`verify`]: its tenant and its claims.
#[derive(Debug)]
pub struct Verified {
    /// The loaded tenant that the token's `tid` names.
    pub tenant: Arc<Tenant>,
    /// The token's verified claims.
    pub claims: Value,
}

/// A token whose signature, issuer and audience [`check`] verified, sorted by its lifetime.
#[derive(Debug)]
pub enum Checked {
    /// The token is within its lifetime on the service clock.
    Current(Verified),
    /// The token's `exp` is earlier than the service clock's `now`, both in Unix seconds.
    Expired {
        /// The token's `exp` claim.
        exp: u64,
        /// The service clock's time.
        now: u64,
    },
}

/// The audiences a provider on `host` accepts: `public`, and `host`'s local origin.
///
/// The local origin counts with and without its final `/`. A client that registers that origin as
/// the resource asks for `<origin>/.default`, and the authority writes the resource into `aud`
/// with or without the final `/`, as the client sent it.
#[must_use]
pub fn audiences<'a>(public: &[&'a str], origins: &'a Origins, host: Host) -> Vec<&'a str> {
    let mut audiences = public.to_vec();
    if let Some(local) = origins.get(host) {
        audiences.extend([local, local.trim_end_matches('/')]);
    }
    audiences
}

/// Verifies `call`'s bearer token for one of `audiences` within its lifetime on `clock`.
///
/// The token must name a tenant already loaded in `directory` and verify against the discovery
/// document and signing keys of the authority that `authority` names. `service` names the
/// caller in a failed metadata request's log line. The caller applies its own rules to the
/// claims.
#[must_use]
pub fn verify(
    call: &Call<'_>,
    directory: &Directory,
    clock: &ServiceClock,
    authority: impl FnOnce() -> Option<String>,
    audiences: &[&str],
    service: &str,
) -> Option<Verified> {
    match check(call, directory, clock, authority, audiences, service)? {
        Checked::Current(verified) => Some(verified),
        Checked::Expired { .. } => None,
    }
}

/// Makes [`verify`]'s checks, but tells an expired token apart from one that fails.
///
/// An expired token is valid except that its `exp` is earlier than now. A token whose `exp` is
/// now, or whose `nbf` is later than now, fails.
#[must_use]
pub fn check(
    call: &Call<'_>,
    directory: &Directory,
    clock: &ServiceClock,
    authority: impl FnOnce() -> Option<String>,
    audiences: &[&str],
    service: &str,
) -> Option<Checked> {
    let authorization = call
        .request
        .headers()
        .get(http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let (scheme, token) = authorization.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let mut parts = token.split('.');
    let header = parts.next()?;
    let payload = parts.next()?;
    let signature = URL_SAFE_NO_PAD.decode(parts.next()?).ok()?;
    if parts.next().is_some() {
        return None;
    }
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).ok()?).ok()?;
    if header["alg"] != "RS256" {
        return None;
    }
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let tid = claims["tid"].as_str()?;
    // Unverified claims can select only a tenant already loaded by the operator.
    let tenant = directory.tenant(tid)?;
    let authority = authority()?;
    let authority: http::Uri = authority.parse().ok()?;
    let version = claims["ver"].as_str().unwrap_or("2.0");
    let discovery_path = match version {
        "1.0" => format!("{}/.well-known/openid-configuration", tenant.id()),
        "2.0" => format!("{}/v2.0/.well-known/openid-configuration", tenant.id()),
        _ => return None,
    };
    let discovery = authority_json(
        call.origins,
        service,
        &format!(
            "{}/{}",
            authority.to_string().trim_end_matches('/'),
            discovery_path
        ),
    )?;
    let keys_url = discovery["jwks_uri"].as_str()?;
    let advertised: http::Uri = keys_url.parse().ok()?;
    if advertised.scheme() != authority.scheme() || advertised.authority() != authority.authority()
    {
        return None;
    }
    let keys = authority_json(call.origins, service, keys_url)?;
    let key = keys["keys"].as_array()?.iter().find(|key| {
        key["kid"].as_str().is_some()
            && key["kid"] == header["kid"]
            && key["kty"] == "RSA"
            && key.get("use").is_none_or(|value| value == "sig")
            && key.get("alg").is_none_or(|value| value == "RS256")
    })?;
    let n = URL_SAFE_NO_PAD.decode(key["n"].as_str()?).ok()?;
    let e = URL_SAFE_NO_PAD.decode(key["e"].as_str()?).ok()?;
    let signed = token.rsplit_once('.')?.0;
    RsaPublicKeyComponents { n: &n, e: &e }
        .verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
        .ok()?;
    let issuer = discovery["issuer"]
        .as_str()?
        .replace("{tenantid}", tenant.id());
    if claims["iss"].as_str()? != issuer || !audiences.contains(&claims["aud"].as_str()?) {
        return None;
    }
    let now = clock
        .now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let exp = claims["exp"].as_u64()?;
    if exp == now || claims["nbf"].as_u64()? > now {
        return None;
    }
    if exp < now {
        return Some(Checked::Expired { exp, now });
    }
    Some(Checked::Current(Verified { tenant, claims }))
}

/// Reads authority metadata through [`Origins::fetch_metadata`], the transport every provider
/// shares, so the check trusts what Azure Double trusts and nothing else.
fn authority_json(origins: &Origins, service: &str, url: &str) -> Option<Value> {
    match origins.fetch_metadata(url) {
        Ok(value) => Some(value),
        Err(error) => {
            let _ = writeln!(
                std::io::stderr(),
                "{service} authority metadata request failed: {error}"
            );
            None
        }
    }
}
