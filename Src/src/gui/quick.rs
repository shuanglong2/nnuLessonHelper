use gpui_kit::component::TitleBar;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, BG, HINT, LINE, TEXT};
use super::clip::{kind_from_text, parse_class_clip};
use super::graph::sanitize_id;
use super::when::TimePickView;
use crate::api::{CourseKind, School, Session};
use crate::kernel::{self, QuickClass, WatchSpec};
use crate::phase::SelectPhase;
use crate::rush;
use crate::store::JobKind;
use crate::watch;

pub struct QuickView {
    kind: JobKind,
    host: WeakEntity<AppView>,
    school: Option<School>,
    session: Option<Session>,
    drop_on: bool,
    add_on: bool,
    drop_id: Entity<InputState>,
    drop_course: Entity<InputState>,
    drop_kind: Entity<InputState>,
    add_id: Entity<InputState>,
    add_course: Entity<InputState>,
    add_kind: Entity<InputState>,
    when: Entity<TimePickView>,
    watch_capacity: bool,
    watch_conflict: bool,
    status: SharedString,
    busy: bool,
}

impl QuickView {
    pub fn new(
        kind: JobKind,
        host: WeakEntity<AppView>,
        school: Option<School>,
        session: Option<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let begin_time = session
            .as_ref()
            .map(|session| session.student.begin_time.clone())
            .unwrap_or_default();
        Self {
            kind,
            host,
            school,
            session,
            drop_on: false,
            add_on: true,
            drop_id: input(window, cx, "退课教学班编号"),
            drop_course: input(window, cx, "退课课程编号"),
            drop_kind: input(window, cx, "退课课程类型"),
            add_id: input(window, cx, "选课教学班编号"),
            add_course: input(window, cx, "选课课程编号"),
            add_kind: input(window, cx, "选课课程类型, 如博雅或XGXK"),
            when: cx.new(|cx| TimePickView::new(&begin_time, window, cx)),
            watch_capacity: true,
            watch_conflict: true,
            status: "可粘贴课程页复制的信息, 也可手动改各框. 确认后入队".into(),
            busy: false,
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.drop_on && !self.add_on {
            self.status = "请至少勾选退课或选课".into();
            cx.notify();
            return;
        }
        let drop = if self.drop_on {
            match self.read_class(true, cx) {
                Ok(item) => Some(item),
                Err(err) => {
                    self.status = err.into();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let add = if self.add_on {
            match self.read_class(false, cx) {
                Ok(item) => Some(item),
                Err(err) => {
                    self.status = err.into();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let drop_id = drop
            .as_ref()
            .map(|item| item.teaching_class_id.clone())
            .unwrap_or_default();
        let add_id = add
            .as_ref()
            .map(|item| item.teaching_class_id.clone())
            .unwrap_or_default();
        let name = match (self.drop_on, self.add_on) {
            (true, true) => format!("快速  退 {drop_id}  选 {add_id}"),
            (true, false) => format!("快速  退 {drop_id}"),
            (false, true) => format!("快速  选 {add_id}"),
            (false, false) => "快速任务".to_string(),
        };
        let plan = kernel::simple_plan(&name, drop, add);
        if !plan.success {
            self.status = plan.error.into();
            cx.notify();
            return;
        }
        let mut plan = plan;
        if let Err(err) = kernel::bind_plan_kinds(&mut plan) {
            self.status = err.into();
            cx.notify();
            return;
        }
        let open_at = match self.when.read(cx).open_at(cx) {
            Ok(stamp) => Some(stamp),
            Err(err) => {
                self.status = err.into();
                cx.notify();
                return;
            }
        };
        let watch = (self.kind == JobKind::Watch).then_some(WatchSpec {
            require_capacity: self.watch_capacity,
            require_conflict: self.watch_conflict,
            interval_ms: 2000,
        });
        let need_capacity = self.kind == JobKind::Rush
            && self.add_on
            && self
                .session
                .as_ref()
                .is_some_and(|session| SelectPhase::of(&session.student) == SelectPhase::Direct);
        if need_capacity {
            let Some(school) = self.school.clone() else {
                self.finish_enqueue(plan, watch, open_at, window, cx);
                return;
            };
            let Some(session) = self.session.clone() else {
                self.finish_enqueue(plan, watch, open_at, window, cx);
                return;
            };
            self.busy = true;
            self.status = "正在检查余量...".into();
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                let add_id = add_id.clone();
                let check_id = add_id.clone();
                let free = cx
                    .background_spawn(async move {
                        school.class_free(&session.student, &session.token, &check_id)
                    })
                    .await;
                this.update_in(cx, |this, window, cx| {
                    this.busy = false;
                    match free {
                        Ok(true) => this.finish_enqueue(plan, watch, open_at, window, cx),
                        Ok(false) => {
                            this.status = format!("{add_id} 当前已满, 不能选").into();
                            cx.notify();
                        }
                        Err(err) => {
                            this.status = err.into();
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        self.finish_enqueue(plan, watch, open_at, window, cx);
    }

    fn read_class(&self, drop: bool, cx: &App) -> Result<QuickClass, String> {
        let (id_input, course_input, kind_input, role) = if drop {
            (&self.drop_id, &self.drop_course, &self.drop_kind, "退课")
        } else {
            (&self.add_id, &self.add_course, &self.add_kind, "选课")
        };
        let teaching_class_id = sanitize_id(id_input.read(cx).value().as_ref());
        if teaching_class_id.is_empty() {
            return Err(format!("已勾选{role}, 请填写教学班编号"));
        }
        let course_number = course_input.read(cx).value().trim().to_string();
        if !drop && course_number.is_empty() {
            return Err("已勾选选课, 请填写课程编号".to_string());
        }
        let kind_text = kind_input.read(cx).value().to_string();
        let kind = kind_from_text(&kind_text);
        if !drop {
            let Some(kind) = kind else {
                return Err("请填写选课课程类型, 如博雅或XGXK".to_string());
            };
            if !kind.can_add() {
                return Err("全校查询不能用于选课, 请改成推荐或博雅等类型".to_string());
            }
            return Ok(QuickClass {
                teaching_class_id,
                course_number,
                kind,
                kind_resolved: true,
            });
        }
        Ok(QuickClass {
            teaching_class_id,
            course_number,
            kind: kind.unwrap_or(CourseKind::Recommend),
            kind_resolved: kind.is_some_and(CourseKind::can_add),
        })
    }

    fn paste_clip(&mut self, drop: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.status = "剪贴板是空的".into();
            cx.notify();
            return;
        };
        let Some(text) = item.text() else {
            self.status = "剪贴板里没有文本".into();
            cx.notify();
            return;
        };
        let clip = parse_class_clip(&text);
        if clip.teaching_class_id.is_empty()
            && clip.course_number.is_empty()
            && clip.kind.is_none()
        {
            self.status = "剪贴板里没有可粘贴的课程信息".into();
            cx.notify();
            return;
        }
        let (id_input, course_input, kind_input) = if drop {
            (&self.drop_id, &self.drop_course, &self.drop_kind)
        } else {
            (&self.add_id, &self.add_course, &self.add_kind)
        };
        if !clip.teaching_class_id.is_empty() {
            id_input.update(cx, |state, cx| {
                state.set_value(clip.teaching_class_id.clone(), window, cx);
            });
        }
        if !clip.course_number.is_empty() {
            course_input.update(cx, |state, cx| {
                state.set_value(clip.course_number.clone(), window, cx);
            });
        }
        if let Some(kind) = clip.kind {
            kind_input.update(cx, |state, cx| {
                state.set_value(kind.short_label().to_string(), window, cx);
            });
        }
        if drop {
            self.drop_on = true;
        } else {
            self.add_on = true;
        }
        self.status = "已粘贴课程信息, 可再手动调整".into();
        cx.notify();
    }

    fn finish_enqueue(
        &mut self,
        plan: crate::kernel::Plan,
        watch: Option<WatchSpec>,
        open_at: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.kind {
            JobKind::Rush => {
                rush::enqueue(plan, open_at);
            }
            JobKind::Watch => {
                watch::enqueue(plan, watch.unwrap_or_default(), open_at);
            }
        }
        if let Some(host) = self.host.upgrade() {
            host.update(cx, |this, cx| {
                this.refresh_mission();
                this.status = "快速任务已入队, 请在列队中启动".into();
                cx.notify();
            });
        }
        window.remove_window();
    }
}

impl Render for QuickView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(TitleBar::new().child(format!("{}  快速任务", self.kind.label())))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .p_5()
                    .gap_4()
                    .child(div().text_color(rgb(HINT)).child(
                        "支持仅单选课, 仅单退课, 或先单退课再单选课. 粘贴后仍可改各框. 确认后加入列队",
                    ))
                    .child(self.op_row(
                        "quick-drop",
                        "quick-drop-paste",
                        "退课",
                        self.drop_on,
                        true,
                        cx,
                    ))
                    .child(self.op_row(
                        "quick-add",
                        "quick-add-paste",
                        "选课",
                        self.add_on,
                        false,
                        cx,
                    ))
                    .child(self.when.clone())
                    .when(self.kind == JobKind::Watch, |this| {
                        this.child(
                            div()
                                .flex()
                                .gap_3()
                                .child(
                                    Checkbox::new("quick-watch-capacity")
                                        .label("监视余量")
                                        .checked(self.watch_capacity)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.watch_capacity = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("quick-watch-conflict")
                                        .label("监视冲突")
                                        .checked(self.watch_conflict)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.watch_conflict = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(div().text_color(rgb(HINT)).child(self.status.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("quick-cancel")
                                    .label("取消")
                                    .on_click(cx.listener(|_, _, window, _| {
                                        window.remove_window();
                                    })),
                            )
                            .child(Button::new("quick-ok").primary().label("确认").on_click(
                                cx.listener(|this, _, window, cx| this.confirm(window, cx)),
                            )),
                    ),
            )
    }
}

impl QuickView {
    fn op_row(
        &self,
        id: &'static str,
        paste_id: &'static str,
        label: &'static str,
        checked: bool,
        drop: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (id_input, course_input, kind_input) = if drop {
            (&self.drop_id, &self.drop_course, &self.drop_kind)
        } else {
            (&self.add_id, &self.add_course, &self.add_kind)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Checkbox::new(id)
                            .label(label)
                            .checked(checked)
                            .on_click(cx.listener(move |this, value: &bool, _, cx| {
                                if drop {
                                    this.drop_on = *value;
                                } else {
                                    this.add_on = *value;
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().child(Input::new(id_input)))
                    .child(
                        Button::new(paste_id)
                            .label("粘贴")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.paste_clip(drop, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(course_input)))
                    .child(div().flex_1().child(Input::new(kind_input))),
            )
    }
}

fn input(
    window: &mut Window,
    cx: &mut Context<QuickView>,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}
