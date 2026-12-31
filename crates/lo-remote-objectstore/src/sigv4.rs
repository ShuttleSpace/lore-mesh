// AWS Signature Version 4 for S3 requests.
//
// Implemented directly on top of `sha2` so the peer keeps a small dependency
// surface and stays free of any async runtime.

use sha2::{Digest, Sha256};

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&sha256(bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((byte & 0x0f) as u32, 16).unwrap_or('0'));
    }
    out
}

// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; 64];
    let mut outer_pad = [0x5cu8; 64];
    for index in 0..64 {
        inner_pad[index] ^= block[index];
        outer_pad[index] ^= block[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner);
    outer.finalize().into()
}

// A UTC timestamp in the two formats SigV4 needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp {
    // `YYYYMMDDTHHMMSSZ`
    pub amz_date: String,
    // `YYYYMMDD`
    pub date_stamp: String,
}

impl Timestamp {
    pub fn from_epoch_seconds(epoch_seconds: u64) -> Self {
        let days = (epoch_seconds / 86_400) as i64;
        let seconds_of_day = epoch_seconds % 86_400;
        let (year, month, day) = civil_from_days(days);
        let hour = seconds_of_day / 3600;
        let minute = (seconds_of_day % 3600) / 60;
        let second = seconds_of_day % 60;
        Self {
            amz_date: format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z"),
            date_stamp: format!("{year:04}{month:02}{day:02}"),
        }
    }

    pub fn now() -> Self {
        Self::from_epoch_seconds(now_epoch_seconds())
    }
}

pub(crate) fn now_epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Parse an S3/SigV4 UTC timestamp (`YYYYMMDDTHHMMSSZ`).
pub(crate) fn parse_amz_date(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.len() != 16 || &value[8..9] != "T" || &value[15..16] != "Z" {
        return None;
    }
    if !value[..8].bytes().all(|b| b.is_ascii_digit())
        || !value[9..15].bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let year = value[0..4].parse::<i64>().ok()?;
    let month = value[4..6].parse::<u32>().ok()?;
    let day = value[6..8].parse::<u32>().ok()?;
    let hour = value[9..11].parse::<u64>().ok()?;
    let minute = value[11..13].parse::<u64>().ok()?;
    let second = value[13..15].parse::<u64>().ok()?;
    epoch_from_parts(year, month, day, hour, minute, second)
}

/// Parse an RFC 7231 IMF-fixdate (`Wed, 21 Oct 2015 07:28:00 GMT`).
pub(crate) fn parse_http_date(value: &str) -> Option<u64> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.len() != 6 || parts[5] != "GMT" {
        return None;
    }
    let day = parts[1].parse::<u32>().ok()?;
    let month = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year = parts[3].parse::<i64>().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() != 3 {
        return None;
    }
    let hour = time[0].parse::<u64>().ok()?;
    let minute = time[1].parse::<u64>().ok()?;
    let second = time[2].parse::<u64>().ok()?;
    epoch_from_parts(year, month, day, hour, minute, second)
}

/// Parse the extended UTC timestamp used in S3 error bodies such as
/// `<ServerTime>2019-03-14T19:05:00Z</ServerTime>`.
pub(crate) fn parse_rfc3339_utc(value: &str) -> Option<u64> {
    let value = value.trim();
    let value = value.strip_suffix('Z')?;
    if value.len() < 19 {
        return None;
    }
    let bytes = value.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let date = value[..10].replace('-', "");
    let time = value[11..19].replace(':', "");
    let fraction = &value[19..];
    if !fraction.is_empty()
        && (!fraction.starts_with('.') || !fraction[1..].bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if !date.bytes().all(|b| b.is_ascii_digit()) || !time.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    parse_amz_date(&format!("{date}T{time}Z"))
}

fn epoch_from_parts(
    year: i64,
    month: u32,
    day: u32,
    hour: u64,
    minute: u64,
    second: u64,
) -> Option<u64> {
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour >= 24
        || minute >= 60
        || second >= 60
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let epoch = days.checked_mul(86_400)?
        + i64::try_from(hour * 3600 + minute * 60 + second).ok()?;
    u64::try_from(epoch).ok()
}

// Days since the Unix epoch to a proleptic Gregorian calendar date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = if month > 2 {
        i64::from(month) - 3
    } else {
        i64::from(month) + 9
    };
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// RFC 3986 percent-encoding as used by AWS SigV4.
pub fn uri_encode(value: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b'/' if !encode_slash => out.push('/'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

// Percent-encode an object key, keeping `/` separators intact.
pub fn encode_key_path(key: &str) -> String {
    key.split('/')
        .map(|segment| uri_encode(segment, true))
        .collect::<Vec<_>>()
        .join("/")
}

// Build a canonical query string from raw (unencoded) pairs.
pub fn canonical_query(pairs: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (uri_encode(name, true), uri_encode(value, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

// A request ready to be signed.
pub struct SignableRequest {
    pub method: String,
    pub canonical_uri: String,
    pub canonical_query: String,
    // Header name/value pairs; names must already be lowercase.
    pub headers: Vec<(String, String)>,
    pub payload_hash: String,
}

// The canonical request plus the signed header list.
pub fn canonical_request(request: &SignableRequest) -> (String, String) {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), collapse_spaces(value)))
        .collect();
    headers.sort_by(|left, right| left.0.cmp(&right.0));
    let canonical_headers = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect::<String>();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        request.canonical_uri,
        request.canonical_query,
        canonical_headers,
        signed_headers,
        request.payload_hash
    );
    (canonical, signed_headers)
}

fn collapse_spaces(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for ch in value.trim().chars() {
        if ch == ' ' {
            pending_space = true;
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

// The SigV4 credential scope, for example `20230524/us-east-1/s3/aws4_request`.
pub fn credential_scope(timestamp: &Timestamp, region: &str, service: &str) -> String {
    format!(
        "{}/{}/{}/aws4_request",
        timestamp.date_stamp, region, service
    )
}

pub fn string_to_sign(
    timestamp: &Timestamp,
    region: &str,
    service: &str,
    canonical_request: &str,
) -> String {
    let scope = credential_scope(timestamp, region, service);
    format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        timestamp.amz_date,
        scope,
        sha256_hex(canonical_request.as_bytes())
    )
}

// Derive the SigV4 signing key.
pub fn signing_key(
    secret_access_key: &str,
    timestamp: &Timestamp,
    region: &str,
    service: &str,
) -> [u8; 32] {
    let date_key = hmac_sha256(
        format!("AWS4{secret_access_key}").as_bytes(),
        timestamp.date_stamp.as_bytes(),
    );
    let region_key = hmac_sha256(&date_key, region.as_bytes());
    let service_key = hmac_sha256(&region_key, service.as_bytes());
    hmac_sha256(&service_key, b"aws4_request")
}

// Produce the `Authorization` header value for a signed request.
pub fn authorization_header(
    access_key_id: &str,
    secret_access_key: &str,
    timestamp: &Timestamp,
    region: &str,
    service: &str,
    request: &SignableRequest,
) -> String {
    let (canonical, signed_headers) = canonical_request(request);
    let scope = credential_scope(timestamp, region, service);
    let string_to_sign = string_to_sign(timestamp, region, service, &canonical);
    let key = signing_key(secret_access_key, timestamp, region, service);
    let signature = hex(&hmac_sha256(&key, string_to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case_one() {
        let key = [0x0bu8; 20];
        let digest = hmac_sha256(&key, b"Hi There");
        assert_eq!(
            hex(&digest),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn hmac_matches_rfc4231_case_two() {
        let digest = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&digest),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn timestamp_formats_the_two_sigv4_shapes() {
        let timestamp = Timestamp::from_epoch_seconds(1_684_886_400);
        assert_eq!(timestamp.date_stamp, "20230524");
        assert_eq!(timestamp.amz_date, "20230524T000000Z");
    }

    #[test]
    fn parses_amz_and_http_dates() {
        let epoch = 1_445_412_480; // Wed, 21 Oct 2015 07:28:00 GMT
        assert_eq!(parse_amz_date("20151021T072800Z"), Some(epoch));
        assert_eq!(parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT"), Some(epoch));
        assert_eq!(parse_amz_date("20151021T072800"), None);
        assert_eq!(parse_http_date("Wed, 21 Foo 2015 07:28:00 GMT"), None);
    }

    #[test]
    fn canonical_request_follows_the_documented_aws_example() {
        // AWS "Example: GET Object" from the Signature Version 4 documentation.
        let request = SignableRequest {
            method: "GET".to_string(),
            canonical_uri: "/test.txt".to_string(),
            canonical_query: String::new(),
            headers: vec![
                (
                    "host".to_string(),
                    "examplebucket.s3.amazonaws.com".to_string(),
                ),
                ("range".to_string(), "bytes=0-9".to_string()),
                (
                    "x-amz-content-sha256".to_string(),
                    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
                ),
                ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
            ],
            payload_hash: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .to_string(),
        };
        let (canonical, signed_headers) = canonical_request(&request);
        assert_eq!(signed_headers, "host;range;x-amz-content-sha256;x-amz-date");
        assert_eq!(
            canonical,
            "GET\n/test.txt\n\nhost:examplebucket.s3.amazonaws.com\nrange:bytes=0-9\nx-amz-content-sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\nx-amz-date:20130524T000000Z\n\nhost;range;x-amz-content-sha256;x-amz-date\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn signing_key_is_stable_for_a_fixed_timestamp() {
        let timestamp = Timestamp::from_epoch_seconds(1_368_374_400);
        let key = signing_key("secret", &timestamp, "us-east-1", "s3");
        assert_eq!(key.len(), 32);
        assert_eq!(
            hex(&key),
            hex(&signing_key("secret", &timestamp, "us-east-1", "s3"))
        );
        assert_ne!(
            hex(&key),
            hex(&signing_key("secret", &timestamp, "eu-west-1", "s3"))
        );
    }

    #[test]
    fn uri_encoding_keeps_unreserved_characters() {
        assert_eq!(uri_encode("a b/c", true), "a%20b%2Fc");
        assert_eq!(uri_encode("a b/c", false), "a%20b/c");
        assert_eq!(encode_key_path("lore/mesh v1"), "lore/mesh%20v1");
    }
}
