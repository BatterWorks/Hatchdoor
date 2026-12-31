//! Exercise the real outbound clients without contacting any external service.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;

use openssl::asn1::{Asn1Integer, Asn1Time};
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::rsa::Rsa;
use openssl::ssl::{SslAcceptor, SslMethod};
use openssl::x509::{X509, X509Name, extension::SubjectAlternativeName};

use crate::embed::{Embedder, ExternalEmbedder, ExternalSearchModel};
use crate::usage_report::{ReportRequest, collector};

fn serve_https(ip: &str) -> (String, Vec<u8>) {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509Name::builder().unwrap();
    name.append_entry_by_text("CN", "test server").unwrap();
    let name = name.build();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    cert.set_serial_number(&Asn1Integer::from_bn(&BigNum::from_u32(1).unwrap()).unwrap())
        .unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_subject_name(&name).unwrap();
    cert.set_pubkey(&key).unwrap();
    cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    cert.set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    let san = SubjectAlternativeName::new()
        .ip(ip)
        .build(&cert.x509v3_context(None, None))
        .unwrap();
    cert.append_extension(san).unwrap();
    cert.sign(&key, MessageDigest::sha256()).unwrap();
    let cert = cert.build();

    let mut tls = SslAcceptor::mozilla_intermediate(SslMethod::tls()).unwrap();
    tls.set_certificate(&cert).unwrap();
    tls.set_private_key(&key).unwrap();
    let tls = tls.build();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let its_url = url.clone();
    // The child exits as soon as its clients finish, taking the listener with it.
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut stream) = tls.accept(socket.unwrap()) else {
                continue;
            };
            // Drain the request before closing, even if the body arrived in a separate TLS record.
            let mut reader = BufReader::new(&mut stream);
            let mut size = 0;
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    size = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; size]).unwrap();
            let body = format!(
                r#"{{"tag_name":"v1.0.0","data":[{{"embedding":[1,0]}}],"issuer":"{its_url}",
                "authorization_endpoint":"{its_url}/a","token_endpoint":"{its_url}/t",
                "jwks_uri":"{its_url}/k"}}"#
            );
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    (url, cert.to_pem().unwrap())
}

#[test]
fn outbound_https_trust() {
    // OpenSSL discovers roots once per process. Never change the test runner's environment.
    let Ok(case) = std::env::var("HATCHDOOR_TEST_TLS_CASE") else {
        for scenario in ["unknown", "wrong-host", "trusted"] {
            let directory = tempfile::tempdir().unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::outbound_https_trust"])
                .env_clear()
                .env("HATCHDOOR_TEST_TLS_CASE", scenario)
                .env("SSL_CERT_FILE", directory.path().join("roots.pem"))
                .status()
                .unwrap();
            assert!(status.success(), "{scenario}");
        }
        return;
    };
    let ip = if case == "wrong-host" {
        "127.0.0.2"
    } else {
        "127.0.0.1"
    };
    let (url, pem) = serve_https(ip);
    if case != "unknown" {
        std::fs::File::create_new(std::env::var_os("SSL_CERT_FILE").unwrap())
            .unwrap()
            .write_all(&pem)
            .unwrap();
    }
    let url: &'static str = url.leak();
    let model = ExternalSearchModel::new(url, "test", None, "", "");
    let probe = ExternalEmbedder::connect(model.clone()).map(|_| ());
    let batch = ExternalEmbedder::with_dimension(model, 2)
        .embed(&["note".into()])
        .map(|_| ());
    let update = crate::update_check::latest_release_at(url)().map(|_| ());
    let report = collector()(&ReportRequest {
        url,
        user_agent: "test",
        body: "{}".into(),
    });
    let service = crate::people::reach_a_sign_in_service(url);
    let results = [probe, batch, update, report, service];

    for result in results {
        if case == "trusted" {
            result.unwrap();
        } else {
            let error = result.unwrap_err();
            let reason = if case == "wrong-host" {
                "IP address mismatch"
            } else {
                "self-signed certificate"
            };
            assert!(error.contains(reason), "{case}: {error}");
        }
    }
}
