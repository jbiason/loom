//! Encryption, and which server certificates are trusted: the ones the
//! system does, or only the one the user accepted, such as that of a program
//! on this computer (Proton Mail Bridge), which signs its own.

use std::{
    fmt,
    str::FromStr,
    sync::{Arc, Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self, CertificateError, ClientConfig, DigitallySignedStruct, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
        pki_types::{CertificateDer, ServerName, UnixTime},
    },
};

/// A certificate's SHA-256, written as `openssl` does: "3F:9A:...".
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// The fingerprint of a certificate.
    fn of(certificate: &CertificateDer<'_>) -> Self {
        Self(Sha256::digest(certificate).into())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, byte) in self.0.iter().enumerate() {
            let separator = if index == 0 { "" } else { ":" };
            write!(f, "{separator}{byte:02X}")?;
        }
        Ok(())
    }
}

/// Reads it in any case, with or without the colons.
impl FromStr for Fingerprint {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let error = || format!("{text:?} isn't a certificate's SHA-256");
        let digits: Vec<_> = text
            .chars()
            .filter(|c| *c != ':')
            .map(|c| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok()))
            .collect::<Option<_>>()
            .ok_or_else(error)?;
        if digits.len() != 64 {
            return Err(error());
        }
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
            *byte = pair[0] << 4 | pair[1];
        }
        Ok(Self(bytes))
    }
}

impl TryFrom<String> for Fingerprint {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> Self {
        fingerprint.to_string()
    }
}

/// A certificate that wasn't trusted.
#[derive(Clone, Debug)]
pub struct Rejected {
    pub fingerprint: Fingerprint,
    pub reason: String,
}

/// Decides whether to trust a server, and keeps the certificate it rejects,
/// since the error of a failed connection doesn't have it.
#[derive(Debug)]
pub struct Verifier {
    /// The only certificate to trust, if the user accepted one. The system
    /// isn't asked then.
    trusted: Option<Fingerprint>,
    provider: Arc<CryptoProvider>,
    rejected: Mutex<Option<Rejected>>,
}

impl Verifier {
    /// The certificate it rejected, if it did.
    pub fn rejected(&self) -> Option<Rejected> {
        self.rejected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Why the system doesn't trust a certificate, for the usual reasons.
fn reason(error: &rustls::Error) -> String {
    let rustls::Error::InvalidCertificate(reason) = error else {
        return error.to_string();
    };
    match reason {
        CertificateError::UnknownIssuer => "it isn't signed by an authority the system knows",
        CertificateError::Expired | CertificateError::ExpiredContext { .. } => "it expired",
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            "it's for a server with another name"
        }
        // It has no variant of its own.
        CertificateError::Other(other) if other.to_string().contains("CaUsedAsEndEntity") => {
            "it's signed by itself"
        }
        _ => return error.to_string(),
    }
    .to_owned()
}

/// What starts encrypted connections, trusting only the certificate
/// `trusted`, if there's one, or else the ones the system does. It comes with
/// its verifier, to ask about a rejected certificate.
pub fn connector(trusted: Option<Fingerprint>) -> (TlsConnector, Arc<Verifier>) {
    // Deprecated for lacking post-quantum key exchange. See
    // `loom_client::http_client`, which has the same.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Verifier {
        trusted,
        provider: Arc::clone(&provider),
        rejected: Mutex::new(None),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring has what TLS 1.2 and 1.3 need")
        .dangerous()
        .with_custom_certificate_verifier(Arc::clone(&verifier) as _)
        .with_no_client_auth();
    (TlsConnector::from(Arc::new(config)), verifier)
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fingerprint = Fingerprint::of(end_entity);
        let error = match self.trusted {
            Some(trusted) if trusted == fingerprint => return Ok(ServerCertVerified::assertion()),
            Some(_) => CertificateError::ApplicationVerificationFailure.into(),
            None => {
                let checked = rustls_platform_verifier::Verifier::new(Arc::clone(&self.provider))
                    .and_then(|system| {
                        system.verify_server_cert(
                            end_entity,
                            intermediates,
                            server_name,
                            ocsp_response,
                            now,
                        )
                    });
                match checked {
                    Ok(verified) => return Ok(verified),
                    Err(error) => error,
                }
            }
        };
        let reason = match self.trusted {
            Some(_) => "it isn't the one in the configuration".to_owned(),
            None => reason(&error),
        };
        *self.rejected.lock().unwrap_or_else(PoisonError::into_inner) = Some(Rejected {
            fingerprint,
            reason,
        });
        Err(error)
    }

    // The two below check that the server has the certificate's key, which is
    // needed for an accepted one too: anyone can send a copy of it.

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the verifier accepts the certificate.
    fn verify(verifier: &Verifier, certificate: &[u8]) -> bool {
        verifier
            .verify_server_cert(
                &CertificateDer::from(certificate),
                &[],
                &ServerName::try_from("127.0.0.1").unwrap(),
                &[],
                UnixTime::now(),
            )
            .is_ok()
    }

    #[test]
    fn reads_and_writes_fingerprints() {
        let fingerprint = Fingerprint::of(&CertificateDer::from(&b"abc"[..]));
        let text = fingerprint.to_string();
        assert!(text.starts_with("BA:78:16:BF:"), "{text}");
        assert_eq!(text.parse(), Ok(fingerprint));
        let plain = text.replace(':', "").to_lowercase();
        assert_eq!(plain.parse(), Ok(fingerprint));
        for wrong in ["", "BA:78", &format!("{text}:00"), &text.replace('B', "x")] {
            assert!(wrong.parse::<Fingerprint>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn trusts_only_the_accepted_certificate() {
        let accepted = Fingerprint::of(&CertificateDer::from(&b"mine"[..]));
        let (_, verifier) = connector(Some(accepted));
        assert!(verify(&verifier, b"mine"));
        assert!(verifier.rejected().is_none());

        assert!(!verify(&verifier, b"other"));
        let rejected = verifier.rejected().unwrap();
        assert_ne!(rejected.fingerprint, accepted);
    }
}
