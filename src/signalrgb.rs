use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

const LOCAL_API: &str = "http://127.0.0.1:16038/api/v1/";
const EFFECTS: &str = "lighting/effects";
const LAYOUTS: &str = "scenes/layouts";

#[derive(Deserialize)]
struct Listing<T> {
    data: Items<T>,
}

#[derive(Deserialize)]
struct Items<T> {
    items: Vec<T>,
}

#[derive(Deserialize)]
struct Layout {
    id: String,
}

#[derive(Deserialize, Serialize)]
struct Effect {
    id: String,
    attributes: EffectAttributes,
}

#[derive(Deserialize, Serialize)]
struct EffectAttributes {
    name: String,
}

#[derive(Serialize)]
struct Catalog {
    layouts: Vec<String>,
    effects: Vec<Effect>,
}

pub fn export(output: Option<&Path>) -> io::Result<()> {
    let catalog = read_catalog(LOCAL_API)?;
    let mut destination: Box<dyn Write> = match output {
        Some(path) => Box::new(File::options().write(true).create_new(true).open(path)?),
        None => Box::new(io::stdout().lock()),
    };
    serde_json::to_writer_pretty(&mut destination, &catalog)?;
    destination.write_all(b"\n")
}

fn read_catalog(base: &str) -> io::Result<Catalog> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .new_agent();
    let layouts: Vec<Layout> = list(&agent, base, LAYOUTS)?;
    let effects = list(&agent, base, EFFECTS)?;
    Ok(Catalog {
        layouts: layouts.into_iter().map(|item| item.id).collect(),
        effects,
    })
}

fn list<T: serde::de::DeserializeOwned>(
    agent: &ureq::Agent,
    base: &str,
    endpoint: &str,
) -> io::Result<Vec<T>> {
    let mut response = agent
        .get(format!("{base}{endpoint}"))
        .header("Accept", "application/json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(401 | 403) => io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("SignalRGB denied access to {endpoint}. Check sign-in and the account's API entitlement in SignalRGB."),
            ),
            _ => io::Error::other(format!("SignalRGB Local API request {endpoint} failed: {error}. Check that SignalRGB is running on this computer.")),
        })?;
    if !response.status().is_success() {
        return Err(io::Error::other(format!(
            "unexpected SignalRGB response for {endpoint}: {}",
            response.status()
        )));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .reader();
    let listing: Listing<T> = serde_json::from_reader(body).map_err(|error| {
        io::Error::other(format!(
            "invalid SignalRGB response for {endpoint}: {error}"
        ))
    })?;
    Ok(listing.data.items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    fn mock(
        responses: &[(&'static str, &'static str, &'static str)],
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/api/v1/", listener.local_addr().unwrap());
        let responses = responses.to_vec();
        let server = thread::spawn(move || {
            for (path, status, body) in responses {
                let (mut connection, _) = listener.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = BufReader::new(&mut connection);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), format!("GET /api/v1/{path} HTTP/1.1"));
                loop {
                    line.clear();
                    request.read_line(&mut line).unwrap();
                    if line.trim_end().is_empty() {
                        break;
                    }
                }
                write!(connection, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (address, server)
    }

    #[test]
    fn reads_only_the_catalog_fields_over_the_documented_endpoints() {
        let (base, server) = mock(&[
            (
                LAYOUTS,
                "200 OK",
                r#"{"api_version":"1.0","data":{"items":[{"id":"Desk","type":"layout"}]}}"#,
            ),
            (
                EFFECTS,
                "200 OK",
                r#"{"apiVersion":"1.0","data":{"items":[{"id":"example","attributes":{"name":"Example","unused":"ignored"},"links":{"apply":"unused"}}]}}"#,
            ),
        ]);
        let catalog = read_catalog(&base).unwrap();
        server.join().unwrap();
        assert_eq!(
            serde_json::to_value(catalog).unwrap(),
            serde_json::json!({"layouts":["Desk"],"effects":[{"id":"example","attributes":{"name":"Example"}}]})
        );
    }

    #[test]
    fn reports_the_account_gate_without_exporting_a_catalog() {
        let (base, server) = mock(&[(LAYOUTS, "403 Forbidden", "{}")]);
        let error = read_catalog(&base).err().unwrap();
        server.join().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains(LAYOUTS));
    }
}
