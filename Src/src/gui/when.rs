use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::time_field::{HourCycle, TimePrecision};
use gpui_kit::component::{Disableable as _, Selectable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::civil;
use jiff::tz::TimeZone;

use super::app::{HINT, LINE, TEXT};
use crate::store;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimeChoice {
    Open,
    Drop,
    Custom,
}

pub struct TimePickView {
    choice: TimeChoice,
    open_stamp: Option<i64>,
    open_label: String,
    picker: Entity<DatePickerState>,
}

impl TimePickView {
    pub fn new(begin_time: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let open_stamp = parse_local_stamp(begin_time);
        let open_label = begin_time.trim().to_string();
        let seed = open_stamp.unwrap_or_else(drop_stamp);
        let picker = cx.new(|cx| {
            let mut state = DatePickerState::new(window, cx)
                .time_precision(TimePrecision::Second)
                .hour_cycle(HourCycle::H23)
                .date_format("%Y-%m-%d %H:%M:%S");
            if let Ok(zone) = TimeZone::get("Asia/Shanghai") {
                state = state.time_zone(zone);
            }
            if let Some(value) = civil_from_stamp(seed) {
                state.set_date_time(value, window, cx);
            }
            state
        });
        cx.subscribe(&picker, |this, _, event: &DatePickerEvent, cx| {
            if let DatePickerEvent::Change(_) = event {
                this.choice = TimeChoice::Custom;
                cx.notify();
            }
        })
        .detach();
        Self {
            choice: if open_stamp.is_some() {
                TimeChoice::Open
            } else {
                TimeChoice::Drop
            },
            open_stamp,
            open_label,
            picker,
        }
    }

    pub fn open_at(&self, cx: &App) -> Result<i64, String> {
        match self.choice {
            TimeChoice::Open => self
                .open_stamp
                .ok_or_else(|| "尚未读到本轮开放时间, 请先登录或改用其他时间".to_string()),
            TimeChoice::Drop => Ok(drop_stamp()),
            TimeChoice::Custom => custom_stamp(self.picker.read(cx).date_time()),
        }
    }

    fn summary(&self, cx: &App) -> String {
        match self.open_at(cx) {
            Ok(stamp) => {
                let label = format_local_stamp(stamp);
                if stamp <= store::now_secs() {
                    format!("执行时刻: {label}  已过, 启动后立即执行")
                } else {
                    format!("执行时刻: {label}")
                }
            }
            Err(err) => err,
        }
    }

    fn pick_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choice = TimeChoice::Custom;
        if self.picker.read(cx).date_time().start().is_none() {
            let seed = self.open_stamp.unwrap_or_else(drop_stamp);
            if let Some(value) = civil_from_stamp(seed) {
                self.picker.update(cx, |state, cx| {
                    state.set_date_time(value, window, cx);
                });
            }
        }
        cx.notify();
    }
}

impl Render for TimePickView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open_selected = self.choice == TimeChoice::Open;
        let drop_selected = self.choice == TimeChoice::Drop;
        let custom_selected = self.choice == TimeChoice::Custom;
        let open_disabled = self.open_stamp.is_none();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .child(div().text_color(rgb(TEXT)).child("执行时间"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(choice_button(
                        "when-open",
                        "开放时间",
                        open_selected,
                        open_disabled,
                        cx,
                        |this, _, cx| {
                            if this.open_stamp.is_some() {
                                this.choice = TimeChoice::Open;
                                cx.notify();
                            }
                        },
                    ))
                    .child(choice_button(
                        "when-drop",
                        "放课时间",
                        drop_selected,
                        false,
                        cx,
                        |this, _, cx| {
                            this.choice = TimeChoice::Drop;
                            cx.notify();
                        },
                    ))
                    .child(choice_button(
                        "when-custom",
                        "自定义",
                        custom_selected,
                        false,
                        cx,
                        |this, window, cx| this.pick_custom(window, cx),
                    )),
            )
            .child(div().text_color(rgb(HINT)).child(if open_disabled {
                "开放时间: 登录后读取本轮选课开始时刻".to_string()
            } else {
                format!("开放时间: 本轮选课开始  {}", self.open_label)
            }))
            .child(
                div()
                    .text_color(rgb(HINT))
                    .child("放课时间: 当天下午 17:00"),
            )
            .when(custom_selected, |this| {
                this.child(
                    div()
                        .w(px(280.))
                        .child(DatePicker::new(&self.picker).placeholder("选择日期和时间")),
                )
            })
            .child(div().text_color(rgb(HINT)).child(self.summary(cx)))
    }
}

fn choice_button(
    id: &'static str,
    label: &'static str,
    selected: bool,
    disabled: bool,
    cx: &mut Context<TimePickView>,
    on_click: fn(&mut TimePickView, &mut Window, &mut Context<TimePickView>),
) -> Button {
    let mut button = Button::new(id)
        .label(label)
        .selected(selected)
        .disabled(disabled)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)));
    if selected {
        button = button.primary();
    }
    button
}

fn custom_stamp(value: DateTime) -> Result<i64, String> {
    let Some(datetime) = value.start() else {
        return Err("请选择自定义日期和时间".to_string());
    };
    Ok(stamp_from_civil(datetime))
}

fn drop_stamp() -> i64 {
    let now = store::now_secs();
    let local = now + 8 * 3600;
    let day = local.div_euclid(86400);
    day * 86400 + 17 * 3600 - 8 * 3600
}

fn parse_local_stamp(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (date, time) = value.split_once(' ')?;
    let mut date_parts = date.split('-');
    let year = date_parts.next()?.parse::<i32>().ok()?;
    let month = date_parts.next()?.parse::<u32>().ok()?;
    let day = date_parts.next()?.parse::<u32>().ok()?;
    let mut time_parts = time.split(':');
    let hour = time_parts.next()?.parse::<i64>().ok()?;
    let minute = time_parts.next()?.parse::<i64>().ok()?;
    let second = time_parts
        .next()
        .map(|part| part.parse::<i64>().ok())
        .unwrap_or(Some(0))?;
    if date_parts.next().is_some() || time_parts.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=59).contains(&second) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second - 8 * 3600)
}

fn format_local_stamp(stamp: i64) -> String {
    let local = stamp + 8 * 3600;
    let days = local.div_euclid(86400);
    let tod = local.rem_euclid(86400);
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let second = tod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

fn civil_from_stamp(stamp: i64) -> Option<civil::DateTime> {
    let local = stamp + 8 * 3600;
    let days = local.div_euclid(86400);
    let tod = local.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    civil::DateTime::new(
        year as i16,
        month as i8,
        day as i8,
        (tod / 3600) as i8,
        ((tod % 3600) / 60) as i8,
        (tod % 60) as i8,
        0,
    )
    .ok()
}

fn stamp_from_civil(datetime: civil::DateTime) -> i64 {
    days_from_civil(
        datetime.year() as i32,
        datetime.month() as u32,
        datetime.day() as u32,
    ) * 86400
        + datetime.hour() as i64 * 3600
        + datetime.minute() as i64 * 60
        + datetime.second() as i64
        - 8 * 3600
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let mut year = year as i64;
    let month = month as i64;
    if month <= 2 {
        year -= 1;
    }
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
