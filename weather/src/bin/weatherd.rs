use std::io::ErrorKind;
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::time::Duration;
use weather::daemon::{Daemon, Fetcher, Timing};
use weather::forecast::{Forecast, Place};
use weather::{clock, nominatim, openmeteo, proto};

/// The widget's socket gives up after 45 s: search + forecast + AQI must fit.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(20);
const AQI_TIMEOUT: Duration = Duration::from_secs(5);

struct HttpFetcher {
    client: reqwest::blocking::Client,
}

impl HttpFetcher {
    fn new() -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!(
                "weatherd/",
                env!("CARGO_PKG_VERSION"),
                " (desktop weather daemon)"
            ))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client })
    }

    fn get(
        &self,
        url: &str,
        params: &[(&'static str, String)],
        timeout: Duration,
    ) -> Result<String, String> {
        self.client
            .get(url)
            .query(params)
            .timeout(timeout)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
            .map_err(|e| e.to_string())
    }
}

impl Fetcher for HttpFetcher {
    fn search(&self, q: &str) -> Result<Vec<Place>, String> {
        let body = self.get(nominatim::URL, &nominatim::query(q), SEARCH_TIMEOUT)?;
        nominatim::parse(&body)
    }

    fn forecast(&self, p: &Place) -> Result<Forecast, String> {
        let body = self.get(
            openmeteo::FORECAST_URL,
            &openmeteo::forecast_query(p),
            TIMEOUT,
        )?;
        let mut f = openmeteo::parse_forecast(&body, p.clone(), clock::unix_now())?;
        match self
            .get(openmeteo::AQI_URL, &openmeteo::aqi_query(p), AQI_TIMEOUT)
            .and_then(|b| openmeteo::parse_aqi(&b))
        {
            Ok((aqi, hourly)) => (f.aqi, f.aqi_hourly) = (aqi, hourly),
            Err(e) => eprintln!("aqi {}: {e}", p.name),
        }
        Ok(f)
    }

    fn notify(&self, text: &str) {
        use std::process::{Command, Stdio};
        if let Err(e) = Command::new("notify-send")
            .args(["-a", "Weather", text])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            eprintln!("notify-send: {e}");
        }
    }
}

fn run() -> Result<(), String> {
    let sock = proto::socket_path();
    let lock_path = sock.with_file_name("weatherd.lock");
    let _lock = match rustop_common::lock::acquire(&lock_path).map_err(|e| format!("lock: {e}"))? {
        Some(f) => f,
        None => return Ok(()),
    };
    match std::fs::remove_file(&sock) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(format!("remove socket: {e}")),
        _ => {}
    }
    let listener =
        UnixListener::bind(&sock).map_err(|e| format!("bind {}: {e}", sock.display()))?;
    let fetcher = Arc::new(HttpFetcher::new().map_err(|e| format!("http client: {e}"))?);
    let daemon = Daemon::new(fetcher, proto::state_file(), Timing::default());
    daemon.start();
    eprintln!("weatherd: listening on {}", sock.display());
    daemon.serve(listener);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("weatherd: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs network"]
    fn live_seattle() {
        let f = HttpFetcher::new().unwrap();
        let seattle = f.search("seattle wa").unwrap().remove(0);
        assert_eq!(seattle.osm, "relation/237385");
        assert_eq!(seattle.label(), "Seattle, Washington, US");
        std::thread::sleep(Duration::from_millis(1100)); // Nominatim: at most 1 request/s
        assert_eq!(f.search("sequim wa").unwrap()[0].name, "Sequim");
        let fc = f.forecast(&seattle).unwrap();
        assert_eq!(fc.hourly.len(), 192); // past_days=1 adds a day
        assert_eq!(fc.daily.len(), 8);
    }
}
