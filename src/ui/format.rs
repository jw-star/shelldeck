//! Numbers and dates as people read them.

const UNITS: [&str; 6] = ["B", "K", "M", "G", "T", "P"];

pub fn bytes(value: u64) -> String {
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1000. && unit + 1 < UNITS.len() {
        size /= 1024.;
        unit += 1;
    }
    let digits = if unit == 0 || size >= 99.95 { 0 } else { 1 };
    format!("{size:.digits$} {}", UNITS[unit])
}

pub fn rate(bytes_per_second: f64) -> String {
    format!("{}/s", bytes(bytes_per_second.max(0.) as u64))
}

pub fn uptime(seconds: f64) -> String {
    let minutes = seconds.max(0.) as u64 / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("{hours} 小时 {minutes} 分")
    } else {
        format!("{minutes} 分钟")
    }
}

/// How long ago something was.
pub fn ago(seconds: u64) -> String {
    let minutes = seconds / 60;
    match (minutes / 1440, minutes / 60, minutes) {
        (0, 0, 0) => "刚刚".into(),
        (0, 0, minutes) => format!("{minutes} 分钟前"),
        (0, hours, _) => format!("{hours} 小时前"),
        (days, ..) => format!("{days} 天前"),
    }
}

pub fn permissions(mode: u32) -> String {
    let kind = match mode & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o060000 => 'b',
        0o020000 => 'c',
        0o010000 => 'p',
        0o140000 => 's',
        _ => '-',
    };
    let bits = (0..9).map(|bit| {
        if mode & (0o400 >> bit) != 0 { ['r', 'w', 'x'][bit % 3] } else { '-' }
    });
    std::iter::once(kind).chain(bits).collect()
}

/// Local time, to the minute.
pub fn date(unix_seconds: u32) -> String {
    let Ok(time) = jiff::Timestamp::from_second(unix_seconds.into()) else {
        return String::new();
    };
    time.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_past_is_told_in_one_unit() {
        let texts = [59, 60, 3_599, 3_600, 86_399, 86_400, 3_000_000].map(ago);
        assert_eq!(
            texts,
            ["刚刚", "1 分钟前", "59 分钟前", "1 小时前", "23 小时前", "1 天前", "34 天前"]
        );
    }

    #[test]
    fn sizes_keep_three_digits_at_most() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1000), "1.0 K");
        assert_eq!(bytes(1536), "1.5 K");
        assert_eq!(bytes(150 * 1024 * 1024), "150 M");
    }

    #[test]
    fn modes_read_like_ls() {
        assert_eq!(permissions(0o100644), "-rw-r--r--");
        assert_eq!(permissions(0o040755), "drwxr-xr-x");
        assert_eq!(permissions(0o120777), "lrwxrwxrwx");
    }

    #[test]
    fn uptime_uses_the_two_largest_units() {
        assert_eq!(uptime(59.), "0 分钟");
        assert_eq!(uptime(3_660.), "1 小时 1 分");
        assert_eq!(uptime(200_000.), "2 天 7 小时");
    }
}
