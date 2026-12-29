use crate::{Result, direct::ENDPOINT};
use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;
pub(crate) fn agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(60)))
        .build();
    cfg.into()
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    length: usize,
    qrn: String,
}
fn decode(bytes: &[u8], n: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut packet: Response = serde_json::from_slice(bytes)
        .map_err(|_| "The quantum service returned an invalid response.")?;
    let text = Zeroizing::new(std::mem::take(&mut packet.qrn));
    if packet.length != n || text.len() != 2 * n {
        return Err("The response has the wrong length.".into());
    }
    let raw = hex::decode(text.as_bytes())
        .map_err(|_| "The quantum service returned invalid hexadecimal data.")?;
    Ok(Zeroizing::new(raw))
}
fn check_headers(
    code: u16,
    mime: &str,
    date: &str,
    age: Option<&str>,
    now: SystemTime,
) -> Result<u64> {
    if code != 200 || mime.split(';').next().unwrap_or("").trim() != "application/json" {
        return Err(format!("Quantum service request failed (HTTP {code})."));
    }
    if let Some(age) = age
        && age.parse::<u64>().ok() != Some(0)
    {
        return Err("Possible cached quantum response. Sampling stopped.".into());
    }
    let time =
        httpdate::parse_http_date(date).map_err(|_| "The quantum response has no valid date.")?;
    let gap = now.duration_since(time).unwrap_or_else(|e| e.duration());
    if gap > Duration::from_secs(180) {
        return Err(
            "The response time differs by over three minutes. Check the system clock.".into(),
        );
    }
    time.duration_since(UNIX_EPOCH)
        .map(|v| v.as_secs())
        .map_err(|_| "Invalid timestamp.".into())
}
pub(crate) fn receive(agent: &ureq::Agent, n: usize) -> Result<(Zeroizing<Vec<u8>>, u64)> {
    // A request discriminator prevents URL reuse. No settings, values, device
    // identifiers, sensor streams or local digests are sent to the provider.
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Invalid system time.")?
        .as_nanos();
    let url = format!("{ENDPOINT}?length={n}&format=HEX&request={nonce}");
    let mut response = agent
        .get(&url)
        .header("Cache-Control", "no-cache, no-store, max-age=0")
        .header("Accept", "application/json")
        .header("Pragma", "no-cache")
        .call()
        .map_err(|e| format!("Quantum service unavailable. No substitute was used. {e}"))?;
    let header = |k: &str| response.headers().get(k).and_then(|v| v.to_str().ok());
    let at = check_headers(
        response.status().as_u16(),
        header("content-type").unwrap_or(""),
        header("date").unwrap_or(""),
        header("age"),
        SystemTime::now(),
    )?;
    let mut body = Zeroizing::new(Vec::with_capacity(2 * n + 128));
    response
        .body_mut()
        .as_reader()
        .take((2 * n + 1025) as u64)
        .read_to_end(&mut body)
        .map_err(|_| "The response ended prematurely. Batch cancelled.")?;
    if body.len() > 2 * n + 1024 {
        return Err("The response exceeds the size limit.".into());
    }
    Ok((decode(&body, n)?, at))
}
