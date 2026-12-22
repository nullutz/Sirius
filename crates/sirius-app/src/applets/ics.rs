//! Pure-Rust RFC 5545 iCalendar (.ics) parser and recurrence expander for
//! Outlook, Google Calendar, Apple iCloud, and local .ics imports.
use super::lunar::{civil_from_days, days_from_civil, days_in_month, valid_date, weekday_mon0};
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::SYSTEMTIME,
    System::Time::SystemTimeToTzSpecificLocalTime,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedIcsEvent {
    pub uid: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub category_hint: String,
    pub start_date: (i32, u8, u8),
    pub end_date: (i32, u8, u8),
    pub start_min: Option<u16>,
    pub end_min: Option<u16>,
    pub rrule: Option<IcsRRule>,
    pub exdates: Vec<(i32, u8, u8)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IcsRRule {
    pub freq: IcsFreq,
    pub interval: u16,
    pub count: Option<u32>,
    pub until: Option<(i32, u8, u8)>,
    pub byday: Vec<u8>, // 0=Mon..6=Sun
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IcsFreq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

fn unfold_lines(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in raw.replace("\r\n", "\n").split('\n') {
        let line = line.trim_end_matches('\r');
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().unwrap().push_str(&line[1..]);
        } else {
            out.push(line.to_owned());
        }
    }
    out
}

fn unescape_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn utc_to_local(year: i32, month: u8, day: u8, hour: u8, min: u8) -> ((i32, u8, u8), u16) {
    let utc = SYSTEMTIME {
        wYear: year.clamp(1601, 30827) as u16,
        wMonth: month as u16,
        wDay: day as u16,
        wHour: hour as u16,
        wMinute: min as u16,
        wSecond: 0,
        wMilliseconds: 0,
        wDayOfWeek: 0,
    };
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_ok() {
        (
            (local.wYear as i32, local.wMonth as u8, local.wDay as u8),
            local.wHour * 60 + local.wMinute,
        )
    } else {
        ((year, month, day), hour as u16 * 60 + min as u16)
    }
}

fn parse_dt(params: &str, value: &str) -> Option<((i32, u8, u8), Option<u16>)> {
    let v = value.trim();
    if v.len() < 8 {
        return None;
    }
    let y: i32 = v[0..4].parse().ok()?;
    let m: u8 = v[4..6].parse().ok()?;
    let d: u8 = v[6..8].parse().ok()?;
    if !valid_date(y, m, d) {
        return None;
    }
    let is_date_only = params.to_ascii_uppercase().contains("VALUE=DATE")
        && !params.to_ascii_uppercase().contains("VALUE=DATE-TIME");
    if is_date_only || v.len() < 13 || !v[8..].starts_with('T') {
        return Some(((y, m, d), None));
    }
    let hh: u8 = v[9..11].parse().ok()?;
    let mm: u8 = v[11..13].parse().ok()?;
    if hh > 23 || mm > 59 {
        return Some(((y, m, d), None));
    }
    if v.ends_with('Z') {
        let (ldate, lmin) = utc_to_local(y, m, d, hh, mm);
        Some((ldate, Some(lmin)))
    } else {
        Some(((y, m, d), Some(hh as u16 * 60 + mm as u16)))
    }
}

fn parse_rrule(value: &str) -> Option<IcsRRule> {
    let mut freq = None;
    let mut interval = 1u16;
    let mut count = None;
    let mut until = None;
    let mut byday = Vec::new();
    for part in value.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = match v.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Some(IcsFreq::Daily),
                    "WEEKLY" => Some(IcsFreq::Weekly),
                    "MONTHLY" => Some(IcsFreq::Monthly),
                    "YEARLY" => Some(IcsFreq::Yearly),
                    _ => None,
                };
            }
            "INTERVAL" => {
                if let Ok(n) = v.trim().parse::<u16>() {
                    interval = n.max(1);
                }
            }
            "COUNT" => count = v.trim().parse::<u32>().ok(),
            "UNTIL" => until = parse_dt("", v.trim()).map(|(d, _)| d),
            "BYDAY" => {
                for tok in v.split(',') {
                    let s = tok.trim();
                    let code = if s.len() >= 2 { &s[s.len() - 2..] } else { s };
                    let day = match code.to_ascii_uppercase().as_str() {
                        "MO" => Some(0),
                        "TU" => Some(1),
                        "WE" => Some(2),
                        "TH" => Some(3),
                        "FR" => Some(4),
                        "SA" => Some(5),
                        "SU" => Some(6),
                        _ => None,
                    };
                    if let Some(d) = day
                        && !byday.contains(&d)
                    {
                        byday.push(d);
                    }
                }
            }
            _ => {}
        }
    }
    Some(IcsRRule {
        freq: freq?,
        interval,
        count,
        until,
        byday,
    })
}

pub fn parse_ics(raw: &str) -> Vec<ParsedIcsEvent> {
    let mut events = Vec::new();
    let mut in_event = false;
    let mut cancelled = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut description = String::new();
    let mut location = String::new();
    let mut category_hint = String::new();
    let mut start: Option<((i32, u8, u8), Option<u16>)> = None;
    let mut end: Option<((i32, u8, u8), Option<u16>)> = None;
    let mut rrule = None;
    let mut exdates = Vec::new();

    for line in unfold_lines(raw) {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            cancelled = false;
            uid.clear();
            summary.clear();
            description.clear();
            location.clear();
            category_hint.clear();
            start = None;
            end = None;
            rrule = None;
            exdates.clear();
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event
                && !cancelled
                && let Some((sdate, smin)) = start
                && !summary.is_empty()
            {
                let (edate, emin) = match end {
                    Some((ed, em)) => {
                        // RFC 5545 all-day DTEND is exclusive (next day).
                        let adj = if smin.is_none() && em.is_none() {
                            let sd = days_from_civil(sdate.0, sdate.1, sdate.2);
                            let ed_num = days_from_civil(ed.0, ed.1, ed.2);
                            if ed_num > sd {
                                civil_from_days(ed_num - 1)
                            } else {
                                sdate
                            }
                        } else {
                            ed
                        };
                        (adj, em)
                    }
                    None => (sdate, None),
                };
                events.push(ParsedIcsEvent {
                    uid: if uid.is_empty() {
                        format!("{}-{}-{}-{}", sdate.0, sdate.1, sdate.2, summary)
                    } else {
                        uid.clone()
                    },
                    summary: summary.clone(),
                    description: description.clone(),
                    location: location.clone(),
                    category_hint: category_hint.clone(),
                    start_date: sdate,
                    end_date: edate,
                    start_min: smin,
                    end_min: emin,
                    rrule: rrule.clone(),
                    exdates: exdates.clone(),
                });
                if events.len() >= 4000 {
                    break;
                }
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }
        let Some((lhs, val)) = line.split_once(':') else {
            continue;
        };
        let (prop, params) = lhs.split_once(';').unwrap_or((lhs, ""));
        match prop.trim().to_ascii_uppercase().as_str() {
            "UID" => uid = val.trim().to_owned(),
            "SUMMARY" => summary = unescape_text(val),
            "DESCRIPTION" => description = unescape_text(val),
            "LOCATION" => location = unescape_text(val),
            "CATEGORIES" => category_hint = unescape_text(val),
            "STATUS" if val.trim().eq_ignore_ascii_case("CANCELLED") => cancelled = true,
            "DTSTART" => start = parse_dt(params, val),
            "DTEND" => end = parse_dt(params, val),
            "RRULE" => rrule = parse_rrule(val),
            "EXDATE" => {
                for item in val.split(',') {
                    if let Some((d, _)) = parse_dt(params, item) {
                        exdates.push(d);
                    }
                }
            }
            _ => {}
        }
    }
    events
}

impl ParsedIcsEvent {
    /// Returns true if this event occurs on the given civil date (including
    /// multi-day spans and RRULE recurrences).
    pub fn occurs_on(&self, date: (i32, u8, u8)) -> bool {
        if self.exdates.contains(&date) {
            return false;
        }
        let target = days_from_civil(date.0, date.1, date.2);
        let start = days_from_civil(self.start_date.0, self.start_date.1, self.start_date.2);
        let end = days_from_civil(self.end_date.0, self.end_date.1, self.end_date.2).max(start);
        if target < start {
            return false;
        }
        let span = (end - start).min(60);
        if target <= start + span {
            return true;
        }
        let Some(rule) = &self.rrule else {
            return false;
        };
        if let Some(until) = rule.until {
            let until_day = days_from_civil(until.0, until.1, until.2);
            if target > until_day + span {
                return false;
            }
        }
        let interval = i64::from(rule.interval.max(1));
        match rule.freq {
            IcsFreq::Daily => {
                let diff = target - start;
                let occ = diff / interval;
                let rem = diff % interval;
                rem <= span && rule.count.is_none_or(|c| occ < i64::from(c))
            }
            IcsFreq::Weekly => {
                let target_wd = weekday_mon0(date.0, date.1, date.2);
                let start_wd = weekday_mon0(self.start_date.0, self.start_date.1, self.start_date.2);
                let days_list = if rule.byday.is_empty() {
                    std::slice::from_ref(&start_wd)
                } else {
                    rule.byday.as_slice()
                };
                if !days_list.contains(&target_wd) {
                    return false;
                }
                let start_week = (start - i64::from(start_wd)) / 7;
                let target_week = (target - i64::from(target_wd)) / 7;
                let week_diff = target_week - start_week;
                if week_diff < 0 || week_diff % interval != 0 {
                    return false;
                }
                if let Some(c) = rule.count {
                    let approx = (week_diff / interval) * days_list.len() as i64;
                    if approx >= i64::from(c) {
                        return false;
                    }
                }
                true
            }
            IcsFreq::Monthly => {
                let months = (date.0 - self.start_date.0) * 12
                    + (date.1 as i32 - self.start_date.1 as i32);
                if months < 0 || i64::from(months) % interval != 0 {
                    return false;
                }
                let occ = i64::from(months) / interval;
                if rule.count.is_some_and(|c| occ >= i64::from(c)) {
                    return false;
                }
                let expected_day = self.start_date.2.min(days_in_month(date.0, date.1));
                date.2 == expected_day
            }
            IcsFreq::Yearly => {
                let years = date.0 - self.start_date.0;
                if years < 0 || i64::from(years) % interval != 0 {
                    return false;
                }
                let occ = i64::from(years) / interval;
                if rule.count.is_some_and(|c| occ >= i64::from(c)) {
                    return false;
                }
                date.1 == self.start_date.1
                    && date.2 == self.start_date.2.min(days_in_month(date.0, date.1))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_outlook_and_google_ics_with_folding_all_day_and_rrule() {
        let sample = concat!(
            "BEGIN:VCALENDAR\r\n",
            "VERSION:2.0\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:evt-1@google.com\r\n",
            "SUMMARY:Weekly Architecture \r\n",
            " Sync\r\n",
            "DTSTART:20261201T093000\r\n",
            "DTEND:20261201T103000\r\n",
            "CATEGORIES:Meeting\r\n",
            "RRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=TU,TH;COUNT=6\r\n",
            "END:VEVENT\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:evt-2@outlook.com\r\n",
            "SUMMARY:Company Offsite\r\n",
            "DTSTART;VALUE=DATE:20261222\r\n",
            "DTEND;VALUE=DATE:20261224\r\n",
            "END:VEVENT\r\n",
            "BEGIN:VEVENT\r\n",
            "UID:evt-cancel\r\n",
            "STATUS:CANCELLED\r\n",
            "SUMMARY:Canceled\r\n",
            "DTSTART;VALUE=DATE:20261222\r\n",
            "END:VEVENT\r\n",
            "END:VCALENDAR\r\n",
        );

        let events = parse_ics(sample);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].summary, "Weekly Architecture Sync");
        assert_eq!(events[0].start_min, Some(9 * 60 + 30));
        assert!(events[0].occurs_on((2026, 12, 1))); // Tue
        assert!(events[0].occurs_on((2026, 12, 3))); // Thu
        assert!(!events[0].occurs_on((2026, 12, 2))); // Wed

        // All-day DTEND 20261224 is exclusive -> covers Dec 22 & Dec 23 only.
        assert!(events[1].occurs_on((2026, 12, 22)));
        assert!(events[1].occurs_on((2026, 12, 23)));
        assert!(!events[1].occurs_on((2026, 12, 24)));
    }
}
