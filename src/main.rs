use dotenvy::dotenv;
use tracing::{error, info, warn};

use hatchdoor::config::{init_logging, init_logging_beside_the_answer, version_string};
use hatchdoor::embed::FastembedEmbedder;
use hatchdoor::server::{SETUP_LINK_FLAG, fresh_setup_link, run_server};

enum RunMode {
    Serve,
    PrefetchEmbedder,
    FetchModel,
    Healthcheck,
    SetupLink,
    Unknown(String),
}

fn parse_run_mode(args: &[String]) -> RunMode {
    match args.get(1).map(String::as_str) {
        None => RunMode::Serve,
        Some("--prefetch-embedder") => RunMode::PrefetchEmbedder,
        Some(hatchdoor::model_setup::FETCH_MODEL_FLAG) => RunMode::FetchModel,
        Some("--healthcheck") => RunMode::Healthcheck,
        Some(SETUP_LINK_FLAG) => RunMode::SetupLink,
        Some(other) => RunMode::Unknown(other.to_string()),
    }
}

fn run_prefetch() {
    info!("Pre-fetching Nomic Embed Text v1.5 weights and tokenizer");
    match FastembedEmbedder::nomic_v1_5() {
        Ok(_) => info!("Pre-fetch complete"),
        Err(e) => {
            error!("Pre-fetch failed: {e}");
            std::process::exit(1);
        }
    }
}

fn main() {
    dotenv().ok();
    // FastEmbed reads its model cache from `HF_HOME` ahead of the folder
    // Hatchdoor gives it, which split the download, the digest check and the
    // load across two caches (#643). Hatchdoor keeps its models in its own
    // models folder, so the variable is dropped here, while this is still the
    // only thread and changing the environment is sound.
    let ignored_hf_home = std::env::var_os("HF_HOME");
    if ignored_hf_home.is_some() {
        // SAFETY: no other thread exists yet: the Tokio runtime is built
        // below, and neither `dotenv` nor anything before it starts one.
        unsafe { std::env::remove_var("HF_HOME") };
    }
    let args: Vec<String> = std::env::args().collect();
    let mode = parse_run_mode(&args);
    match mode {
        RunMode::SetupLink => init_logging_beside_the_answer(),
        _ => init_logging(),
    }
    if let Some(path) = ignored_hf_home {
        warn!(
            hf_home = %path.to_string_lossy(),
            "HF_HOME is set and ignored: Hatchdoor keeps its search models in its own models folder"
        );
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("start the Tokio runtime")
        .block_on(run(mode, &args))
}

async fn run(mode: RunMode, args: &[String]) {
    match mode {
        RunMode::Serve => {
            info!("Hatchdoor {}", version_string());
            run_server().await
        }
        RunMode::PrefetchEmbedder => run_prefetch(),
        // The model download the server runs and watches during setup
        // (#642), never started by hand.
        RunMode::FetchModel => std::process::exit(hatchdoor::model_setup::run_fetch_child(
            &args[2..],
            std::io::stdout(),
        )),
        RunMode::Healthcheck => run_healthcheck(),
        RunMode::SetupLink => run_setup_link(),
        RunMode::Unknown(flag) => {
            error!("Unknown flag: {flag}");
            std::process::exit(2);
        }
    }
}

/// Print a fresh setup link, alone on standard output so that a script can
/// read it, with what to know about it on standard error.
fn run_setup_link() {
    match fresh_setup_link(&std::env::vars().collect()) {
        Ok(link) => {
            eprintln!(
                "Open this link in a browser within 24 hours to set up Hatchdoor. It works once, \
                 and the link before it no longer works. If you open Hatchdoor at another \
                 address, put that address in place of the part before /setup."
            );
            println!("{link}");
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

/// Container health probe: hit the local `/health` endpoint over a raw socket
/// (the distroless runtime has no shell or curl) and exit non-zero on failure.
fn run_healthcheck() {
    let port = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(42824);
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let addr = hatchdoor::config::healthcheck_socket_addr(&host, port).unwrap_or_else(|error| {
        eprintln!("healthcheck: {error}");
        std::process::exit(1);
    });

    match probe_healthcheck(addr) {
        Ok(true) => std::process::exit(0),
        Ok(false) => {
            eprintln!("healthcheck: endpoint did not report healthy");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("healthcheck: {error}");
            std::process::exit(1);
        }
    }
}

fn probe_healthcheck(addr: std::net::SocketAddr) -> std::io::Result<bool> {
    use std::io::{Read, Write};

    let mut stream = std::net::TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(4)))?;
    stream.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response
        .lines()
        .next()
        .map(|line| line.contains(" 200"))
        .unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_recognises_prefetch_embedder_flag() {
        let args = vec!["hatchdoor".to_string(), "--prefetch-embedder".to_string()];
        assert!(matches!(parse_run_mode(&args), RunMode::PrefetchEmbedder));
    }

    #[test]
    fn cli_recognises_fetch_model_flag() {
        let args = vec![
            "hatchdoor".to_string(),
            "--fetch-model".to_string(),
            "nomic".to_string(),
        ];
        assert!(matches!(parse_run_mode(&args), RunMode::FetchModel));
    }

    #[test]
    fn cli_recognises_the_setup_link_flag() {
        let args = vec!["hatchdoor".to_string(), "--setup-link".to_string()];
        assert!(matches!(parse_run_mode(&args), RunMode::SetupLink));
    }

    #[test]
    fn cli_defaults_to_serve_mode() {
        let args = vec!["hatchdoor".to_string()];
        assert!(matches!(parse_run_mode(&args), RunMode::Serve));
    }

    #[test]
    fn cli_rejects_unknown_flags() {
        let args = vec!["hatchdoor".to_string(), "--bogus".to_string()];
        assert!(matches!(parse_run_mode(&args), RunMode::Unknown(_)));
    }

    #[test]
    fn health_probe_reaches_a_matching_ipv4_loopback_listener() {
        assert_health_probe_reaches_listener("127.0.0.1").expect("IPv4 loopback listener");
    }

    #[test]
    fn health_probe_reaches_an_ipv6_loopback_listener_when_available() {
        if let Err(error) = assert_health_probe_reaches_listener("::1") {
            // A host without IPv6 answers in one of three ways; a kernel
            // built or booted without it reports the address family itself
            // as unsupported, which Rust has no `ErrorKind` for.
            if matches!(
                error.kind(),
                std::io::ErrorKind::AddrNotAvailable | std::io::ErrorKind::Unsupported
            ) || error.raw_os_error() == Some(libc::EAFNOSUPPORT)
            {
                return;
            }
            panic!("IPv6 loopback listener failed unexpectedly: {error}");
        }
    }

    fn assert_health_probe_reaches_listener(host: &str) -> std::io::Result<()> {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind(
            hatchdoor::config::healthcheck_socket_addr(host, 0).expect("loopback listener"),
        )?;
        let probe_addr =
            hatchdoor::config::healthcheck_socket_addr(host, listener.local_addr()?.port())
                .expect("matching probe address");
        let responder = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut stream, _) = listener.accept()?;
            let mut request = [0; 256];
            let _ = stream.read(&mut request)?;
            stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok")?;
            Ok(())
        });

        assert!(probe_healthcheck(probe_addr)?);
        responder.join().expect("health responder completed")
    }
}
