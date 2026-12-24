use gpui_kit::component::TitleBar;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::app::{AppView, BG, HINT, LINE, TEXT};
use super::graph::sanitize_id;
use super::when::TimePickView;
use crate::api::{School, Session};
use crate::kernel::{self, WatchSpec};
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
    add_id: Entity<InputState>,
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
            drop_id: cx.new(|cx| InputState::new(window, cx).placeholder("退课教学班编号")),
            add_id: cx.new(|cx| InputState::new(window, cx).placeholder("选课教学班编号")),
            when: cx.new(|cx| TimePickView::new(&begin_time, window, cx)),
            watch_capacity: true,
            watch_conflict: true,
            status: "勾选要执行的操作, 填入教学班编号后确认入队".into(),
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
        let drop_id = if self.drop_on {
            sanitize_id(self.drop_id.read(cx).value().as_ref())
        } else {
            String::new()
        };
        let add_id = if self.add_on {
            sanitize_id(self.add_id.read(cx).value().as_ref())
        } else {
            String::new()
        };
        if self.drop_on && drop_id.is_empty() {
            self.status = "已勾选退课, 请填写教学班编号".into();
            cx.notify();
            return;
        }
        if self.add_on && add_id.is_empty() {
            self.status = "已勾选选课, 请填写教学班编号".into();
            cx.notify();
            return;
        }
        let name = match (self.drop_on, self.add_on) {
            (true, true) => format!("快速  退 {drop_id}  选 {add_id}"),
            (true, false) => format!("快速  退 {drop_id}"),
            (false, true) => format!("快速  选 {add_id}"),
            (false, false) => "快速任务".to_string(),
        };
        let plan = kernel::simple_plan(
            &name,
            self.drop_on.then_some(drop_id.as_str()),
            self.add_on.then_some(add_id.as_str()),
        );
        if !plan.success {
            self.status = plan.error.into();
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
                        "支持仅单选课, 仅单退课, 或先单退课再单选课. 确认后加入列队, 取消不入队",
                    ))
                    .child(self.op_row(
                        "quick-drop",
                        "退课",
                        self.drop_on,
                        &self.drop_id,
                        cx,
                        |this, checked| this.drop_on = checked,
                    ))
                    .child(self.op_row(
                        "quick-add",
                        "选课",
                        self.add_on,
                        &self.add_id,
                        cx,
                        |this, checked| this.add_on = checked,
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
        label: &'static str,
        checked: bool,
        input: &Entity<InputState>,
        cx: &mut Context<Self>,
        set: fn(&mut Self, bool),
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .child(
                Checkbox::new(id)
                    .label(label)
                    .checked(checked)
                    .on_click(cx.listener(move |this, value: &bool, _, cx| {
                        set(this, *value);
                        cx.notify();
                    })),
            )
            .child(div().flex_1().child(Input::new(input)))
    }
}
