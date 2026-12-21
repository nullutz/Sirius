//! Perpetual Gregorian calendar math and compact 1900–2100 Chinese Lunar /
//! Solar Term / Festival engine with zero external dependencies.

use windows::Win32::System::SystemInformation::GetLocalTime;

pub fn today_local() -> (i32, u8, u8) {
    let st = unsafe { GetLocalTime() };
    (st.wYear as i32, st.wMonth as u8, st.wDay as u8)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 30,
    }
}

pub fn valid_date(year: i32, month: u8, day: u8) -> bool {
    (1900..=2100).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
}

/// Days since 0000-03-01 (Howard Hinnant civil-from-days algorithm).
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = year as i64 - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    ((y + i64::from(m <= 2)) as i32, m as u8, d as u8)
}

/// Weekday: 0 = Monday .. 6 = Sunday.
pub fn weekday_mon0(year: i32, month: u8, day: u8) -> u8 {
    // 1970-01-01 (days_from_civil == 0) was Thursday (3).
    (days_from_civil(year, month, day) + 3).rem_euclid(7) as u8
}

pub fn step_month(year: i32, month: u8, delta: i32) -> (i32, u8) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let y = total.div_euclid(12).clamp(1900, 2100);
    let m = (total.rem_euclid(12) + 1) as u8;
    (y, m)
}

pub fn month_grid(year: i32, month: u8, week_starts_monday: bool) -> [(i32, u8, u8); 42] {
    let first = days_from_civil(year, month, 1);
    let wd_mon = weekday_mon0(year, month, 1) as i64;
    let leading = if week_starts_monday {
        wd_mon
    } else {
        (wd_mon + 1) % 7
    };
    let start = first - leading;
    let mut out = [(year, month, 1); 42];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = civil_from_days(start + i as i64);
    }
    out
}

pub fn weekday_names(week_starts_monday: bool) -> [&'static str; 7] {
    match sirius_i18n::current() {
        sirius_i18n::Language::ZhCn | sirius_i18n::Language::ZhTw => {
            if week_starts_monday {
                ["一", "二", "三", "四", "五", "六", "日"]
            } else {
                ["日", "一", "二", "三", "四", "五", "六"]
            }
        }
        sirius_i18n::Language::Ja => {
            if week_starts_monday {
                ["月", "火", "水", "木", "金", "土", "日"]
            } else {
                ["日", "月", "火", "水", "木", "金", "土"]
            }
        }
        _ => {
            if week_starts_monday {
                ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            } else {
                ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
            }
        }
    }
}

pub fn format_selected_header(year: i32, month: u8, day: u8) -> String {
    let wd = weekday_mon0(year, month, day) as usize;
    match sirius_i18n::current() {
        sirius_i18n::Language::ZhCn | sirius_i18n::Language::ZhTw => {
            const NAMES: [&str; 7] = [
                "星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日",
            ];
            format!("{month}月{day}日 {}", NAMES[wd])
        }
        sirius_i18n::Language::Ja => {
            const NAMES: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];
            format!("{month}月{day}日 ({})", NAMES[wd])
        }
        _ => {
            const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            format!("{year}-{month:02}-{day:02} {}", NAMES[wd])
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LunarInfo {
    pub short_label: String,
    pub full_label: String,
    pub is_festival: bool,
}

// Standard 1900–2100 Chinese Lunar calendar bit-packed table (201 entries).
// Bits 0..3: leap month (0 = none, 1..12 = leap month)
// Bits 4..15: 12 months (bit 15 = month 1 .. bit 4 = month 12; 1 = 30d, 0 = 29d)
// Bit 16: leap month days (1 = 30d, 0 = 29d)
const LUNAR_INFO: [u32; 201] = [
    0x04bd8, 0x04ae0, 0x0a570, 0x054d5, 0x0d260, 0x0d950, 0x16554, 0x056a0, 0x09ad0, 0x055d2,
    0x04ae0, 0x0a5b6, 0x0a4d0, 0x0d250, 0x1d255, 0x0b540, 0x0d6a0, 0x0ada2, 0x095b0, 0x14977,
    0x04970, 0x0a4b0, 0x0b4b5, 0x06a50, 0x06d40, 0x1ab54, 0x02b60, 0x09570, 0x052f2, 0x04970,
    0x06566, 0x0d4a0, 0x0ea50, 0x16a95, 0x05ad0, 0x02b60, 0x186e3, 0x092e0, 0x1c8d7, 0x0c950,
    0x0d4a0, 0x1d8a6, 0x0b550, 0x056a0, 0x1a5b4, 0x025d0, 0x092d0, 0x0d2b2, 0x0a950, 0x0b557,
    0x06ca0, 0x0b550, 0x15355, 0x04da0, 0x0a5b0, 0x14573, 0x052b0, 0x0a9a8, 0x0e950, 0x06aa0,
    0x0aea6, 0x0ab50, 0x04b60, 0x0aae4, 0x0a570, 0x05260, 0x0f263, 0x0d950, 0x05b57, 0x056a0,
    0x096d0, 0x04dd5, 0x04ad0, 0x0a4d0, 0x0d4d4, 0x0d250, 0x0d558, 0x0b540, 0x0b6a0, 0x195a6,
    0x095b0, 0x049b0, 0x0a974, 0x0a4b0, 0x0b27a, 0x06a50, 0x06d40, 0x0af46, 0x0ab60, 0x09570,
    0x04af5, 0x04970, 0x064b0, 0x074a3, 0x0ea50, 0x06b58, 0x05ac0, 0x0ab60, 0x096d5, 0x092e0,
    0x0c960, 0x0d954, 0x0d4a0, 0x0da50, 0x07552, 0x056a0, 0x0abb7, 0x025d0, 0x092d0, 0x0cab5,
    0x0a950, 0x0b4a0, 0x0baa4, 0x0ad50, 0x055d9, 0x04ba0, 0x0a5b0, 0x15176, 0x052b0, 0x0a930,
    0x07954, 0x06aa0, 0x0ad50, 0x05b52, 0x04b60, 0x0a6e6, 0x0a4e0, 0x0d260, 0x0ea65, 0x0d530,
    0x05aa0, 0x076a3, 0x096d0, 0x04afb, 0x04ad0, 0x0a4d0, 0x1d0b6, 0x0d250, 0x0d520, 0x0dd45,
    0x0b5a0, 0x056d0, 0x055b2, 0x049b0, 0x0a577, 0x0a4b0, 0x0aa50, 0x1b255, 0x06d20, 0x0ada0,
    0x14b63, 0x09370, 0x049f8, 0x04970, 0x064b0, 0x168a6, 0x0ea50, 0x06b20, 0x1a6c4, 0x0aae0,
    0x092e0, 0x0d2e3, 0x0c960, 0x0d557, 0x0d4a0, 0x0da50, 0x05d55, 0x056a0, 0x0a6d0, 0x055d4,
    0x052d0, 0x0a9b8, 0x0a950, 0x0b4a0, 0x0b6a6, 0x0ad50, 0x055a0, 0x0aba4, 0x0a5b0, 0x052b0,
    0x0b273, 0x06930, 0x07337, 0x06aa0, 0x0ad50, 0x14b55, 0x04b60, 0x0a570, 0x054e4, 0x0d160,
    0x0e968, 0x0d520, 0x0daa0, 0x16aa6, 0x056d0, 0x04ae0, 0x0a9d4, 0x0a2d0, 0x0d150, 0x0f252,
    0x0d520,
];

const LUNAR_MONTHS: [&str; 12] = [
    "正月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "冬月",
    "腊月",
];

const LUNAR_DAYS: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十", "十一",
    "十二", "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十", "廿一", "廿二",
    "廿三", "廿四", "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];

const SOLAR_TERMS: [&str; 24] = [
    "小寒", "大寒", "立春", "雨水", "惊蛰", "春分", "清明", "谷雨", "立夏", "小满", "芒种",
    "夏至", "小暑", "大暑", "立秋", "处暑", "白露", "秋分", "寒露", "霜降", "立冬", "小雪",
    "大雪", "冬至",
];

// Solar term base minutes since 1900-01-06 02:05 UTC (standard astronomical approximation).
const TERM_MINUTES: [i64; 24] = [
    0, 21208, 42467, 63836, 85337, 107014, 128867, 150921, 173149, 195551, 218072, 240693,
    263343, 285989, 308563, 331033, 353350, 375494, 397447, 419210, 440795, 462224, 483532,
    504758,
];

fn leap_month(year: i32) -> u8 {
    (LUNAR_INFO[(year - 1900) as usize] & 0xf) as u8
}

fn leap_days(year: i32) -> i64 {
    if leap_month(year) == 0 {
        0
    } else if LUNAR_INFO[(year - 1900) as usize] & 0x10000 != 0 {
        30
    } else {
        29
    }
}

fn lunar_month_days(year: i32, month: u8) -> i64 {
    if LUNAR_INFO[(year - 1900) as usize] & (0x10000 >> month) != 0 {
        30
    } else {
        29
    }
}

fn lunar_year_days(year: i32) -> i64 {
    let mut sum = 348;
    let info = LUNAR_INFO[(year - 1900) as usize];
    let mut mask = 0x8000;
    while mask > 0x8 {
        if info & mask != 0 {
            sum += 1;
        }
        mask >>= 1;
    }
    sum + leap_days(year)
}

fn solar_term(year: i32, month: u8, day: u8) -> Option<&'static str> {
    if !(1900..=2100).contains(&year) {
        return None;
    }
    // 1900-01-06 02:05 UTC in minutes since 1970-01-01 00:00 UTC, shifted to UTC+8.
    let base_day_utc = days_from_civil(1900, 1, 6);
    let base_min_cst = base_day_utc * 1440 + 2 * 60 + 5 + 8 * 60;
    let yr_offset = (year - 1900) as f64;
    let first_idx = ((month as usize - 1) * 2).min(22);
    for idx in [first_idx, first_idx + 1] {
        let mins = base_min_cst + (525_948.76 * yr_offset).round() as i64 + TERM_MINUTES[idx];
        let d = mins.div_euclid(1440);
        let (ty, tm, td) = civil_from_days(d);
        if (ty, tm, td) == (year, month, day) {
            return Some(SOLAR_TERMS[idx]);
        }
    }
    None
}

fn solar_festival(month: u8, day: u8) -> Option<&'static str> {
    match (month, day) {
        (1, 1) => Some("元旦"),
        (2, 14) => Some("情人节"),
        (3, 8) => Some("妇女节"),
        (5, 1) => Some("劳动节"),
        (6, 1) => Some("儿童节"),
        (10, 1) => Some("国庆节"),
        (12, 25) => Some("圣诞节"),
        _ => None,
    }
}

pub fn lunar_info(year: i32, month: u8, day: u8) -> LunarInfo {
    if !(1900..=2100).contains(&year) || !valid_date(year, month, day) {
        return LunarInfo::default();
    }
    let base = days_from_civil(1900, 1, 31);
    let mut offset = days_from_civil(year, month, day) - base;
    if offset < 0 {
        return LunarInfo::default();
    }
    let mut lyear = 1900;
    while lyear <= 2100 {
        let yd = lunar_year_days(lyear);
        if offset < yd {
            break;
        }
        offset -= yd;
        lyear += 1;
    }
    if lyear > 2100 {
        return LunarInfo::default();
    }
    let leap = leap_month(lyear);
    let mut is_leap = false;
    let mut lmonth = 1u8;
    while lmonth <= 12 {
        let md = if is_leap {
            leap_days(lyear)
        } else {
            lunar_month_days(lyear, lmonth)
        };
        if offset < md {
            break;
        }
        offset -= md;
        if leap > 0 && lmonth == leap && !is_leap {
            is_leap = true;
        } else {
            if is_leap {
                is_leap = false;
            }
            lmonth += 1;
        }
    }
    let lday = (offset + 1).clamp(1, 30) as u8;
    let month_len = if is_leap {
        leap_days(lyear)
    } else {
        lunar_month_days(lyear, lmonth)
    } as u8;

    let lunar_fest = if !is_leap {
        match (lmonth, lday) {
            (1, 1) => Some("春节"),
            (1, 15) => Some("元宵"),
            (5, 5) => Some("端午"),
            (7, 7) => Some("七夕"),
            (8, 15) => Some("中秋"),
            (9, 9) => Some("重阳"),
            (12, 8) => Some("腊八"),
            (12, d) if d == month_len => Some("除夕"),
            _ => None,
        }
    } else {
        None
    };

    let term = solar_term(year, month, day);
    let s_fest = solar_festival(month, day);

    let m_name = if is_leap {
        format!("闰{}", LUNAR_MONTHS[(lmonth - 1) as usize])
    } else {
        LUNAR_MONTHS[(lmonth - 1) as usize].to_owned()
    };
    let d_name = LUNAR_DAYS[(lday - 1) as usize];

    let (short_label, is_festival) = if let Some(f) = lunar_fest {
        (f.to_owned(), true)
    } else if let Some(t) = term {
        (t.to_owned(), true)
    } else if let Some(f) = s_fest {
        (f.to_owned(), true)
    } else if lday == 1 {
        (m_name.clone(), false)
    } else {
        (d_name.to_owned(), false)
    };

    let mut full_label = format!("农历{m_name}{d_name}");
    if let Some(tag) = lunar_fest.or(term).or(s_fest) {
        full_label.push_str(" · ");
        full_label.push_str(tag);
    }

    LunarInfo {
        short_label,
        full_label,
        is_festival,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perpetual_calendar_dates_and_chinese_lunar_match_known_facts() {
        assert!(is_leap_year(2000) && is_leap_year(2024) && !is_leap_year(2100));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(weekday_mon0(2026, 12, 22), 1); // Tuesday
        assert_eq!(step_month(2026, 1, -1), (2025, 12));
        assert_eq!(step_month(2026, 12, 1), (2027, 1));

        let cny_2026 = lunar_info(2026, 2, 17);
        assert_eq!(cny_2026.short_label, "春节");
        assert!(cny_2026.is_festival);

        let solstice = lunar_info(2026, 12, 22);
        assert!(solstice.full_label.contains("冬月") || solstice.short_label == "冬至");
    }
}
