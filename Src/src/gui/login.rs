use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::{Disableable, TitleBar};
use gpui_kit::*;

use super::app::{AppView, BG, HINT, TEXT};
use crate::auth;
use crate::link;
use crate::rush;

pub struct LoginView {
    host: WeakEntity<AppView>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    remember_password: bool,
    auto_login: bool,
    status: SharedString,
    busy: bool,
    close_after: bool,
}

impl LoginView {
    pub fn new(host: WeakEntity<AppView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = auth::store::load();
        let username = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("学号");
            if !saved.username.is_empty() {
                state = state.default_value(saved.username.clone());
            }
            state
        });
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("密码").masked(true));
        let fresh =
            saved.username.is_empty() && saved.password.is_empty() && saved.token.is_empty();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let logged_in = this
                    .update(cx, |this, cx| {
                        this.host
                            .upgrade()
                            .is_some_and(|host| host.read(cx).server_health.logged_in)
                    })
                    .ok()
                    .unwrap_or(true);
                if logged_in {
                    this.update(cx, |this, cx| {
                        this.close_after = true;
                        cx.notify();
                    })
                    .ok();
                    break;
                }
            }
        })
        .detach();
        Self {
            host,
            username,
            password,
            remember_password: if fresh { true } else { saved.remember_password },
            auto_login: if fresh { true } else { saved.auto_login },
            status: "自动登录失败, 请输入学号和密码".into(),
            busy: false,
            close_after: false,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let username = self.username.read(cx).value().to_string();
        let password = self.password.read(cx).value().to_string();
        if username.trim().is_empty() || password.is_empty() {
            self.status = "请填写学号和密码".into();
            cx.notify();
            return;
        }
        let remember_password = self.remember_password;
        let auto_login = self.auto_login;
        self.busy = true;
        self.status = "正在识别验证码并登录...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let started = std::time::Instant::now();
                    rush::start_daemon()?;
                    let snapshot =
                        link::login(username.trim(), &password, remember_password, auto_login)?;
                    Ok::<_, String>((snapshot, started.elapsed().as_millis()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((snapshot, latency)) => {
                        let host = this.host.clone();
                        let _ = host.update(cx, |host, cx| {
                            host.finish_login(snapshot, latency, cx);
                        });
                        this.close_after = true;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.close_after {
            window.remove_window();
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(TitleBar::new().child(div().child("登录")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .p_5()
                    .gap_3()
                    .child(div().text_color(rgb(HINT)).child(self.status.clone()))
                    .child(Input::new(&self.username))
                    .child(
                        Input::new(&self.password)
                            .content_type(InputContentType::Password)
                            .mask_toggle(),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(
                                Checkbox::new("login-remember-password")
                                    .label("记住密码")
                                    .checked(self.remember_password)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.remember_password = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("login-auto-login")
                                    .label("自动登录")
                                    .checked(self.auto_login)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.auto_login = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Button::new("login-submit")
                            .primary()
                            .label(if self.busy { "请稍候" } else { "登录" })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
