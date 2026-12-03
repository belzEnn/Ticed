const DAY_SECONDS: i32 = 86_400;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub(super) fn day(seconds: i32) -> Option<i32> {
    (seconds > 0).then_some(seconds / DAY_SECONDS)
}

pub(super) fn clock(seconds: i32) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let minutes = seconds / 60;
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

pub(super) fn dialog_date(seconds: Option<i32>, now: i32) -> String {
    let Some(seconds) = seconds.filter(|&seconds| seconds > 0) else {
        return String::new();
    };
    let date = seconds / DAY_SECONDS;
    let today = now / DAY_SECONDS;
    match today - date {
        0 => clock(seconds),
        1..=6 => {
            const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
            WEEKDAYS[date.rem_euclid(7) as usize].to_owned()
        }
        _ => calendar_label(date, today),
    }
}

pub(super) fn history_date(date: i32, now: i32) -> String {
    let today = now / DAY_SECONDS;
    match today - date {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => calendar_label(date, today),
    }
}

fn calendar_label(date: i32, today: i32) -> String {
    let (year, month, day) = calendar_date(date);
    let month = MONTHS[month];
    if year == calendar_date(today).0 {
        format!("{month} {day}")
    } else {
        format!("{month} {day}, {year}")
    }
}

fn calendar_date(mut days: i32) -> (i32, usize, i32) {
    // TDLib dates are positive i32 Unix seconds, bounded to January 2038.
    let mut year = 1970;
    loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let year_days = if leap { 366 } else { 365 };
        if days < year_days {
            let month_days = [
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
            ];
            for (month, length) in month_days.into_iter().enumerate() {
                if days < length {
                    return (year, month, days + 1);
                }
                days -= length;
            }
        } else {
            days -= year_days;
            year += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_share_utc_day_boundaries_and_handle_leap_day() {
        let march_first = 1_709_251_200;
        assert_eq!(clock(march_first), "00:00");
        assert_eq!(dialog_date(Some(march_first - 1), march_first), "Thu");
        assert_eq!(
            history_date(day(march_first - 1).unwrap(), march_first),
            "Yesterday"
        );
        assert_eq!(
            history_date(day(march_first - 1).unwrap(), march_first + DAY_SECONDS),
            "Feb 29"
        );
        assert_eq!(dialog_date(Some(0), march_first), "");
    }
}
