use std::fs;

use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::{
    ActiveTheme, Disableable, TitleBar,
    button::{Button, ButtonVariants},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::client::{Course, School, Student};
use crate::cred;
use crate::paths;

struct AppView {
    username: Entity<InputState>,
    password: Entity<InputState>,
    status: SharedString,
    busy: bool,
    captcha: Option<SharedString>,
    captcha_path: Option<std::path::PathBuf>,
    session_student: Option<Student>,
    courses: Vec<Course>,
    page: Page,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Login,
    Elective,
}

impl AppView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let loaded = cred::load(&paths::cred_path()).ok();
        let username = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("用户名 (学号)");
            if let Some(cred) = &loaded {
                state = state.default_value(cred.username.clone());
            }
            state
        });
        let password = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("密码").masked(true);
            if let Some(cred) = &loaded {
                state = state.default_value(cred.password.clone());
            }
            state
        });
        let status = if loaded.is_some() {
            "已填入 Res/cred.env, 点击登录"
        } else {
            "没有读到 Res/cred.env"
        };
        Self {
            username,
            password,
            status: status.into(),
            busy: false,
            captcha: None,
            captcha_path: None,
            session_student: None,
            courses: Vec::new(),
            page: Page::Login,
        }
    }

    fn login(&mut self, cx: &mut Context<Self>) {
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
        self.busy = true;
        self.status = "正在识别验证码并登录...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let school = School::new()?;
                    school.login(username.trim(), &password)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(session) => {
                        this.status = format!(
                            "已登录 {}, 进入{}",
                            session.student.batch_name,
                            if session.student.can_select {
                                "选课"
                            } else {
                                "选课页"
                            }
                        )
                        .into();
                        this.courses = session.courses;
                        this.session_student = Some(session.student);
                        this.page = Page::Elective;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_captcha(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = "正在刷新验证码...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let school = School::new()?;
                    school.captcha()
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(captcha) => {
                        let path = paths::captcha_cache_path();
                        if let Some(parent) = path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        match fs::write(&path, &captcha.image) {
                            Ok(()) => {
                                this.captcha_path = Some(path);
                                this.captcha = Some(captcha.text.into());
                                this.status = "验证码已刷新, 登录时会重新识别".into();
                            }
                            Err(err) => this.status = format!("保存验证码失败: {err}").into(),
                        }
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn login_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let captcha = self.captcha_path.clone();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .child(Label::new("登录选课系统"))
            .child(div().w(px(320.)).child(Input::new(&self.username)))
            .child(
                div().w(px(320.)).child(
                    Input::new(&self.password)
                        .content_type(InputContentType::Password)
                        .mask_toggle(),
                ),
            )
            .when_some(captcha, |this, path| {
                this.child(img(path).id("captcha").w(px(140.)).h(px(48.)))
            })
            .when_some(self.captcha.clone(), |this, text| {
                this.child(Label::new(format!("预览识别: {text}")))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("login")
                            .primary()
                            .label(if self.busy { "请稍候" } else { "登录" })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.login(cx))),
                    )
                    .child(
                        Button::new("captcha")
                            .label("刷新验证码")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_captcha(cx))),
                    ),
            )
            .child(Label::new(self.status.clone()))
    }

    fn elective_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let student = self.session_student.clone();
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .p_4()
            .gap_2()
            .child(Label::new("选课"))
            .child(Label::new(self.status.clone()));
        if let Some(student) = student {
            column = column.child(Label::new(format!(
                "{}  {}  {} {}",
                student.name, student.number, student.college, student.department
            )));
            column = column.child(Label::new(format!(
                "{}  {}  {}",
                student.batch_name,
                student.strategy,
                if student.can_select {
                    "可选"
                } else {
                    "当前不可选"
                }
            )));
        }
        if self.courses.is_empty() {
            column = column.child(Label::new("已进入选课页, 课程列表稍后可继续加载"));
        } else {
            for course in &self.courses {
                column = column.child(Label::new(format!(
                    "{}  {}  {}",
                    course.name,
                    if course.teacher.is_empty() {
                        course.kind.as_str()
                    } else {
                        course.teacher.as_str()
                    },
                    course.place
                )));
            }
        }
        column.child(Button::new("back").label("返回登录").on_click(cx.listener(
            |this, _, _, cx| {
                this.page = Page::Login;
                cx.notify();
            },
        )))
    }
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.page {
            Page::Login => self.login_page(cx).into_any_element(),
            Page::Elective => self.elective_page(cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child(Label::new("选课助手")))
            .child(body)
    }
}

pub fn run() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(640.)), cx)),
            ..TitleBar::window_options()
        };
        open_window(options, cx, |window, cx| {
            cx.new(|cx| AppView::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}
