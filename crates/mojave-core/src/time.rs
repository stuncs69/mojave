use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub day_of_year: u32,
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub utc_offset: i32,
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

impl LocalTime {
    pub fn minute_of_day(&self) -> f64 {
        f64::from(self.hour * 60 + self.minute) + f64::from(self.second) / 60.0
    }

    pub fn with_minute_of_day(mut self, minutes: f64) -> Self {
        let m = minutes.rem_euclid(1440.0);
        let total = (m * 60.0) as u32;
        self.hour = total / 3600;
        self.minute = (total / 60) % 60;
        self.second = total % 60;
        self
    }

    pub fn weekday_name(&self) -> &'static str {
        WEEKDAYS[(self.weekday % 7) as usize]
    }

    pub fn month_name(&self) -> &'static str {
        MONTHS[(self.month.clamp(1, 12) - 1) as usize]
    }

    pub fn clock(&self, seconds: bool) -> String {
        if seconds {
            format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
        } else {
            format!("{:02}:{:02}", self.hour, self.minute)
        }
    }

    pub fn short_date(&self) -> String {
        format!("{} {:02} {}", self.weekday_name(), self.day, self.month_name())
    }

    pub fn long_date(&self) -> String {
        let weekday = WEEKDAY_NAMES[(self.weekday % 7) as usize];
        let month = MONTH_NAMES[(self.month.clamp(1, 12) - 1) as usize];
        format!("{weekday} {} {month}", self.day)
    }
}

impl Default for LocalTime {
    fn default() -> Self {
        Self { year: 2026, month: 1, day: 1, day_of_year: 1, weekday: 4, hour: 12, minute: 0, second: 0, utc_offset: 0 }
    }
}
