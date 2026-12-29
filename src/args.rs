// SPDX-License-Identifier: GPL-2.0-only
//! Command-line arguments.

use anyhow::Result;
use clap::Parser;
use std::net::SocketAddr;

#[derive(Parser, Debug)]
#[command(
    name = "icecc-mon",
    version,
    about = "TUI monitor for icecc distributed compilation"
)]
pub struct Args {
    #[arg(short, long)]
    pub scheduler: Option<String>,
    #[arg(short, long, default_value = "ICECREAM")]
    pub netname: String,
    /// Anonymize job filenames (for demos)
    #[arg(long)]
    pub anonymize: bool,
}

/// Parse a `--scheduler` value into a `SocketAddr`.
///
/// Values containing `:` are parsed directly, so `[::1]:8765` works.
/// A bare IPv6 address such as `::1` (which `SocketAddr` parsing rejects
/// without a port) gets `:DEFAULT_PORT` appended in bracketed form.
/// Other values get `:DEFAULT_PORT` appended.
pub fn parse_scheduler_arg(s: &str) -> Result<Option<SocketAddr>> {
    if s.contains(':') {
        if let Ok(addr) = s.parse::<SocketAddr>() {
            return Ok(Some(addr));
        }
        if s.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_ipv6()) {
            return Ok(Some(
                format!("[{s}]:{}", icecc_protocol::DEFAULT_PORT).parse()?,
            ));
        }
        // Surface the original parse error.
        return Ok(Some(s.parse()?));
    }
    Ok(Some(
        format!("{s}:{}", icecc_protocol::DEFAULT_PORT).parse()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(s: &str) -> SocketAddr {
        parse_scheduler_arg(s).unwrap().expect("Some address")
    }

    #[test]
    fn test_parse_scheduler_arg_host_without_port() {
        assert_eq!(
            parsed("127.0.0.1"),
            "127.0.0.1:8765".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn test_parse_scheduler_arg_host_with_port() {
        assert_eq!(
            parsed("127.0.0.1:9999"),
            "127.0.0.1:9999".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn test_parse_scheduler_arg_bare_ipv6() {
        assert_eq!(parsed("::1"), "[::1]:8765".parse::<SocketAddr>().unwrap());
    }

    #[test]
    fn test_parse_scheduler_arg_bracketed_ipv6_with_port() {
        assert_eq!(
            parsed("[::1]:9999"),
            "[::1]:9999".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn test_parse_scheduler_arg_invalid_port() {
        assert!(parse_scheduler_arg("127.0.0.1:99999").is_err());
        assert!(parse_scheduler_arg("127.0.0.1:notaport").is_err());
    }
}
