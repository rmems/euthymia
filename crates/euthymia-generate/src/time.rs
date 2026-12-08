//! Calendar and timestamp helpers shared by deterministic artifacts and operational ledgers.

pub fn valid_calendar_date(date: &str) -> bool {
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        parts[0].parse::<u32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][(month - 1) as usize];
    (1..=days).contains(&day)
}

fn two_digits(bytes: &[u8], start: usize) -> Option<u32> {
    let text = std::str::from_utf8(bytes.get(start..start + 2)?).ok()?;
    text.parse().ok()
}

fn valid_clock_shape(bytes: &[u8]) -> bool {
    bytes.len() >= 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && [0, 1, 3, 4, 6, 7]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_clock_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 0).is_some_and(|hour| hour < 24)
        && two_digits(bytes, 3).is_some_and(|minute| minute < 60)
        && two_digits(bytes, 6).is_some_and(|second| second < 60)
}

fn valid_fraction(bytes: &[u8]) -> bool {
    bytes[8] == b'.' && bytes.len() > 9 && bytes[9..].iter().all(u8::is_ascii_digit)
}

fn valid_time_core(core: &str) -> bool {
    let bytes = core.as_bytes();
    if !valid_clock_shape(bytes) || !valid_clock_values(bytes) {
        return false;
    }
    if bytes.len() == 8 {
        return true;
    }
    valid_fraction(bytes)
}

fn valid_offset_shape(bytes: &[u8]) -> bool {
    bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_offset_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 1).is_some_and(|hour| hour <= 23)
        && two_digits(bytes, 4).is_some_and(|minute| minute < 60)
}

fn valid_timezone_offset(offset: &str) -> bool {
    let bytes = offset.as_bytes();
    valid_offset_shape(bytes) && valid_offset_values(bytes)
}

pub fn valid_timestamp(value: &str) -> bool {
    if !value.is_ascii() {
        return false;
    }
    let Some((date, time)) = value.split_once('T') else {
        return false;
    };
    if !valid_calendar_date(date) {
        return false;
    }
    if let Some(core) = time.strip_suffix('Z') {
        return valid_time_core(core);
    }
    if time.len() > 6 {
        let split = time.len() - 6;
        return valid_time_core(&time[..split]) && valid_timezone_offset(&time[split..]);
    }
    false
}

pub fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

/// Current UTC time as a timezone-aware RFC3339 timestamp for operational
/// ledger/audit entries. Generation artifacts instead use the owner-pinned
/// deterministic config timestamp so bytes remain reproducible.
pub fn utc_now_timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}
