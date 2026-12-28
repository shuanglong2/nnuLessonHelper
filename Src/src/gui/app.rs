use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputContentType, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::sidebar::{
    Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable, IconName, IndexPath, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::theme;
use crate::analyse;
use crate::api::{
    CascadeCatalog, CascadeOption, Course, CourseKind, CoursePage, CourseQuery, MajorOption,
    School, Session, TeachingClass, TimetableSlot, UnsuccessfulItem, VolunteerItem, course_matches,
};
use crate::auth::{self, ocr};
use crate::kernel;
use crate::paths;
use crate::phase::{self, SelectPhase};
use crate::rush;
use crate::store;
use crate::watch;

pub(crate) const BG: u32 = 0x282a36;
pub(crate) const LINE: u32 = 0x44475a;
pub(crate) const TEXT: u32 = 0xf8f8f2;
pub(crate) const HINT: u32 = 0x8be9fd;
pub(crate) const PURPLE: u32 = 0xbd93f9;
pub(crate) const CYAN: u32 = 0x8be9fd;
pub(crate) const GREEN: u32 = 0x50fa7b;
pub(crate) const ORANGE: u32 = 0xffb86c;
pub(crate) const RED: u32 = 0xff5555;

pub(crate) type FilterSelect = Entity<SelectState<SearchableVec<FilterOption>>>;

#[derive(Clone, PartialEq)]
pub(crate) struct FilterOption {
    pub(crate) code: String,
    pub(crate) label: String,
}

impl SelectItem for FilterOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone().into()
    }

    fn value(&self) -> &Self::Value {
        &self.code
    }
}

#[derive(Clone, Copy)]
enum FilterField {
    Capacity,
    Conflict,
    Nature,
    Category,
    PublicCategory,
    Grade,
    College,
    Major,
    RetakeType,
    Department,
}

pub(crate) struct AppView {
    username: Entity<InputState>,
    password: Entity<InputState>,
    search: Entity<InputState>,
    query_name: Entity<InputState>,
    query_teacher: Entity<InputState>,
    capacity: FilterSelect,
    conflict: FilterSelect,
    nature: FilterSelect,
    category: FilterSelect,
    public_category: FilterSelect,
    grade: FilterSelect,
    college: FilterSelect,
    major: FilterSelect,
    retake_type: FilterSelect,
    department: FilterSelect,
    unprogram_cascade: CascadeCatalog,
    minor_cascade: CascadeCatalog,
    micro_cascade: CascadeCatalog,
    cascade_loading: bool,
    filters_dirty: bool,
    pending_reload: bool,
    pub(crate) status: SharedString,
    busy: bool,
    loading_more: bool,
    remember_password: bool,
    auto_login: bool,
    boot_progress: f32,
    pending_size: Option<Size<Pixels>>,
    pub(crate) school: Option<School>,
    pub(crate) session: Option<Session>,
    page: Page,
    nav: Nav,
    kind: CourseKind,
    query: CourseQuery,
    course_page: CoursePage,
    course_scroll: ScrollHandle,
    expanded: Option<usize>,
    pub(crate) selected: Vec<VolunteerItem>,
    unsuccessful: Vec<UnsuccessfulItem>,
    test_choices: Vec<TeachingClass>,
    pub(crate) timetable: Vec<TimetableSlot>,
    unarranged: Vec<TimetableSlot>,
    timetable_week: u32,
    selected_slot: Option<usize>,
    confirm: Option<ConfirmAction>,
    latency_ms: Option<u128>,
    online_users: String,
    pub(crate) mission: super::mission::MissionUi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Boot,
    Login,
    Shell,
}

enum BootEvent {
    Progress(f32, String),
    LoggedIn {
        school: School,
        session: Session,
        selected: Vec<VolunteerItem>,
        online: String,
    },
    NeedLogin(String),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nav {
    Home,
    Manual(CourseKind),
    Query(QueryPage),
    Personal(PersonalPage),
    Rush,
    Watch,
    Analyse(AnalysePage),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryPage {
    Name,
    Teacher,
    Time,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PersonalPage {
    Selected,
    Unsuccessful,
    Timetable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnalysePage {
    Timetable,
    Preselect,
    Plan,
    Study,
}

#[derive(Clone)]
enum ConfirmAction {
    Add {
        class_id: String,
        title: String,
        test_id: String,
    },
    Delete { class_id: String, title: String },
}

impl QueryPage {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "名称查询",
            Self::Teacher => "老师查询",
            Self::Time => "时间查询",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "输入课程名称",
            Self::Teacher => "输入老师姓名",
            Self::Time => "输入上课时间",
        }
    }
}

impl PersonalPage {
    fn label(self) -> &'static str {
        match self {
            Self::Selected => "已选",
            Self::Unsuccessful => "落选",
            Self::Timetable => "课表",
        }
    }
}

impl AnalysePage {
    fn label(self) -> &'static str {
        match self {
            Self::Timetable => "课表分析",
            Self::Preselect => "预选分析",
            Self::Plan => "方案分析",
            Self::Study => "学业分析",
        }
    }
}

impl AppView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = auth::store::load();
        let username = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("学号");
            if !saved.username.is_empty() {
                state = state.default_value(saved.username.clone());
            }
            state
        });
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("密码").masked(true));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("请输入关键字"));
        let query_name = cx.new(|cx| InputState::new(window, cx).placeholder("课程名称或课号"));
        let query_teacher = cx.new(|cx| InputState::new(window, cx).placeholder("老师姓名"));
        let capacity = filter_select(capacity_options(), "2", false, window, cx);
        let conflict = filter_select(conflict_options(), "2", false, window, cx);
        let nature = filter_select(nature_options(), "", false, window, cx);
        let category = filter_select(category_options(), "", true, window, cx);
        let public_category = filter_select(public_category_options(), "", true, window, cx);
        let grade = filter_select(all_option("全部"), "", true, window, cx);
        let college = filter_select(all_option("全部"), "", true, window, cx);
        let major = filter_select(all_option("全部"), "", true, window, cx);
        let retake_type = filter_select(retake_options(), "", false, window, cx);
        let department = filter_select(department_options(), "", true, window, cx);
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && matches!(this.nav, Nav::Manual(_))
            {
                this.reload_courses(cx);
            }
        })
        .detach();
        subscribe_filter(cx, &capacity, FilterField::Capacity);
        subscribe_filter(cx, &conflict, FilterField::Conflict);
        subscribe_filter(cx, &nature, FilterField::Nature);
        subscribe_filter(cx, &category, FilterField::Category);
        subscribe_filter(cx, &public_category, FilterField::PublicCategory);
        subscribe_filter(cx, &grade, FilterField::Grade);
        subscribe_filter(cx, &college, FilterField::College);
        subscribe_filter(cx, &major, FilterField::Major);
        subscribe_filter(cx, &retake_type, FilterField::RetakeType);
        subscribe_filter(cx, &department, FilterField::Department);
        Self {
            username,
            password,
            search,
            query_name,
            query_teacher,
            capacity,
            conflict,
            nature,
            category,
            public_category,
            grade,
            college,
            major,
            retake_type,
            department,
            unprogram_cascade: CascadeCatalog::default(),
            minor_cascade: CascadeCatalog::default(),
            micro_cascade: CascadeCatalog::default(),
            cascade_loading: false,
            filters_dirty: true,
            pending_reload: false,
            status: "正在初始化".into(),
            busy: false,
            loading_more: false,
            remember_password: saved.remember_password,
            auto_login: saved.auto_login,
            boot_progress: 0.0,
            pending_size: None,
            school: None,
            session: None,
            page: Page::Boot,
            nav: Nav::Home,
            kind: CourseKind::Recommend,
            query: CourseQuery {
                kind: CourseKind::Recommend,
                conflict: "2".to_string(),
                capacity: "2".to_string(),
                ..CourseQuery::default()
            },
            course_page: CoursePage {
                total: 0,
                page: 0,
                courses: Vec::new(),
            },
            course_scroll: ScrollHandle::new(),
            expanded: None,
            selected: Vec::new(),
            unsuccessful: Vec::new(),
            test_choices: Vec::new(),
            timetable: Vec::new(),
            unarranged: Vec::new(),
            timetable_week: 0,
            selected_slot: None,
            confirm: None,
            latency_ms: None,
            online_users: "--".to_string(),
            mission: super::mission::MissionUi::new(window, cx),
        }
    }

    pub(crate) fn phase(&self) -> SelectPhase {
        self.session
            .as_ref()
            .map(|session| SelectPhase::of(&session.student))
            .unwrap_or(SelectPhase::Preselect)
    }

    fn start_boot(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.page = Page::Boot;
        self.boot_progress = 8.0;
        self.status = "正在初始化".into();
        cx.notify();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let progress = tx.clone();
            if let Err(err) = ocr::warmup(|value, text| {
                let _ = progress.send(BootEvent::Progress(12.0 + value * 0.5, text.to_string()));
            }) {
                let _ = tx.send(BootEvent::Failed(err));
                return;
            }
            let _ = tx.send(BootEvent::Progress(68.0, "读取本地登录凭据".to_string()));
            let saved = auth::store::load();
            if saved.has_session() {
                let _ = tx.send(BootEvent::Progress(
                    78.0,
                    "正在用已保存的会话登录".to_string(),
                ));
            } else if saved.has_password() {
                let _ = tx.send(BootEvent::Progress(
                    78.0,
                    "正在用已保存的账号登录".to_string(),
                ));
            } else {
                let _ = tx.send(BootEvent::Progress(90.0, "需要手动登录".to_string()));
            }
            match auth::resume() {
                Ok((school, session)) => {
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    let online = school.online_users().unwrap_or_else(|_| "--".to_string());
                    let _ = tx.send(BootEvent::Progress(100.0, "登录成功".to_string()));
                    let _ = tx.send(BootEvent::LoggedIn {
                        school,
                        session,
                        selected,
                        online,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BootEvent::NeedLogin(err));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                let mut done = false;
                while let Ok(event) = rx.try_recv() {
                    match event {
                        BootEvent::Progress(value, text) => {
                            this.update(cx, |this, cx| {
                                this.boot_progress = value;
                                this.status = text.into();
                                cx.notify();
                            })
                            .ok();
                        }
                        BootEvent::LoggedIn {
                            school,
                            session,
                            selected,
                            online,
                        } => {
                            this.update(cx, |this, cx| {
                                this.busy = false;
                                this.boot_progress = 100.0;
                                this.accept_session(school, session, selected, online, 0);
                                cx.notify();
                            })
                            .ok();
                            done = true;
                        }
                        BootEvent::NeedLogin(err) | BootEvent::Failed(err) => {
                            this.update(cx, |this, cx| {
                                this.busy = false;
                                this.boot_progress = 100.0;
                                this.status = if err == "请登录" {
                                    "请登录".into()
                                } else {
                                    err.into()
                                };
                                this.page = Page::Login;
                                this.pending_size = Some(size(px(460.), px(520.)));
                                cx.notify();
                            })
                            .ok();
                            done = true;
                        }
                    }
                }
                if done {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }

    fn accept_session(
        &mut self,
        school: School,
        session: Session,
        selected: Vec<VolunteerItem>,
        online: String,
        latency: u128,
    ) {
        let phase = SelectPhase::of(&session.student);
        self.status = format!("已登录 {}  {}", session.student.batch_name, phase.label()).into();
        self.school = Some(school);
        self.session = Some(session);
        self.selected = selected;
        self.online_users = online;
        self.latency_ms = Some(latency);
        self.nav = Nav::Home;
        self.page = Page::Shell;
        self.pending_size = Some(size(px(1480.), px(900.)));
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
        let remember_password = self.remember_password;
        let auto_login = self.auto_login;
        self.busy = true;
        self.status = "正在识别验证码并登录...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let started = Instant::now();
                    let school = auth::connect()?;
                    let session = auth::login(&school, username.trim(), &password)?;
                    auth::store::persist_login(
                        username.trim(),
                        &password,
                        remember_password,
                        auto_login,
                        &school,
                        &session,
                    )?;
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    let online = school.online_users().unwrap_or_else(|_| "--".to_string());
                    Ok::<_, String>((
                        school,
                        session,
                        selected,
                        online,
                        started.elapsed().as_millis(),
                    ))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((school, session, selected, online, latency)) => {
                        this.accept_session(school, session, selected, online, latency);
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_nav(&mut self, nav: Nav, cx: &mut Context<Self>) {
        self.nav = nav;
        self.confirm = None;
        match nav {
            Nav::Manual(kind) => {
                if self.kind != kind {
                    self.reset_manual_filters();
                }
                self.kind = kind;
                self.query.kind = kind;
                self.query.page = 0;
                self.filters_dirty = true;
                self.ensure_cascade(cx);
                self.reload_courses(cx);
            }
            Nav::Query(page) => {
                self.kind = CourseKind::School;
                self.query.kind = CourseKind::School;
                self.query.page = 0;
                self.reset_manual_filters();
                self.apply_query_mode(page, cx);
                self.reload_courses(cx);
            }
            Nav::Personal(PersonalPage::Unsuccessful) => {
                self.load_unsuccessful(cx);
                cx.notify();
            }
            Nav::Personal(PersonalPage::Selected) => {
                self.reload_selected(cx);
            }
            Nav::Personal(PersonalPage::Timetable) => {
                self.load_timetable(cx);
            }
            Nav::Rush | Nav::Watch => {
                self.refresh_mission();
                self.reload_selected(cx);
                self.load_timetable(cx);
            }
            _ => cx.notify(),
        }
    }

    fn reload_courses(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy || self.loading_more {
            self.pending_reload = true;
            return;
        }
        self.pending_reload = false;
        if matches!(self.nav, Nav::Manual(_)) {
            self.query.keyword = self.search.read(cx).value().to_string();
            self.query.teacher.clear();
            self.query.week = 0;
            self.query.weekday.clear();
            self.query.section.clear();
        }
        self.query.kind = self.kind;
        self.query.page = 0;
        let query = self.query.clone();
        let cache_key =
            course_cache_key(&session.student.number, &session.student.batch_code, &query);
        if let Some(cached) = store::get_json::<CoursePage>(&cache_key) {
            self.course_page = cached;
            self.status = format!(
                "{}  共 {} 门  已用缓存",
                self.kind.label(),
                self.course_page.total
            )
            .into();
        }
        self.busy = true;
        self.loading_more = false;
        if self.course_page.courses.is_empty() {
            self.status = "正在加载课程...".into();
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let started = Instant::now();
                    let mut courses = school.courses(&session.student, &session.token, &query)?;
                    courses
                        .courses
                        .retain(|course| course_matches(course, &query));
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    store::put_json(&cache_key, &courses);
                    store::put_json(
                        &format!(
                            "selected:{}:{}",
                            session.student.number, session.student.batch_code
                        ),
                        &selected,
                    );
                    Ok::<_, String>((courses, selected, started.elapsed().as_millis()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((courses, selected, latency)) => {
                        let keep = this.expanded.and_then(|index| {
                            this.course_page
                                .courses
                                .get(index)
                                .map(|course| course.number.clone())
                        });
                        this.status =
                            format!("{}  共 {} 门", this.kind.label(), courses.total).into();
                        this.course_page = courses;
                        this.selected = selected;
                        this.latency_ms = Some(latency);
                        this.expanded = keep
                            .and_then(|number| {
                                this.course_page
                                    .courses
                                    .iter()
                                    .position(|course| course.number == number)
                            })
                            .or_else(|| {
                                if this.course_page.courses.is_empty() {
                                    None
                                } else {
                                    Some(0)
                                }
                            });
                        if !this.pending_reload
                            && this.course_page.courses.len() < 8
                            && ((this.course_page.page + 1) * 10) < this.course_page.total
                        {
                            this.load_more_courses(cx);
                        }
                    }
                    Err(err) => this.status = err.into(),
                }
                if this.pending_reload {
                    this.reload_courses(cx);
                } else {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn load_more_courses(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading_more {
            return;
        }
        let loaded = ((self.course_page.page + 1) * 10) as usize;
        if loaded >= self.course_page.total as usize {
            return;
        }
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let mut query = self.query.clone();
        query.page = self.course_page.page + 1;
        self.loading_more = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut page = school.courses(&session.student, &session.token, &query)?;
                    page.courses.retain(|course| course_matches(course, &query));
                    Ok::<_, String>(page)
                })
                .await;
            this.update(cx, |this, cx| {
                this.loading_more = false;
                if let Ok(page) = result {
                    this.course_page.page = page.page;
                    this.course_page.total = page.total;
                    this.course_page.courses.extend(page.courses);
                    this.status = format!(
                        "{}  已显示 {} / {}",
                        this.kind.label(),
                        this.course_page.courses.len(),
                        this.course_page.total
                    )
                    .into();
                    if !this.pending_reload
                        && this.course_page.courses.len() < 8
                        && ((this.course_page.page + 1) * 10) < this.course_page.total
                    {
                        this.load_more_courses(cx);
                    }
                }
                if this.pending_reload {
                    this.reload_courses(cx);
                } else {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn load_more_if_near_bottom(&mut self, cx: &mut Context<Self>) {
        let remain = self.course_scroll.max_offset().y + self.course_scroll.offset().y;
        if remain <= px(240.) {
            self.load_more_courses(cx);
        }
    }

    fn apply_query_mode(&mut self, page: QueryPage, cx: &mut Context<Self>) {
        self.query.keyword.clear();
        self.query.teacher.clear();
        match page {
            QueryPage::Name => {
                self.query.weekday.clear();
                self.query.section.clear();
                self.query.week = 0;
                self.query.keyword = self.query_name.read(cx).value().to_string();
            }
            QueryPage::Teacher => {
                self.query.weekday.clear();
                self.query.section.clear();
                self.query.week = 0;
                self.query.teacher = self.query_teacher.read(cx).value().to_string();
            }
            QueryPage::Time => {}
        }
    }

    fn run_time_query(&mut self, cx: &mut Context<Self>) {
        self.apply_query_mode(QueryPage::Time, cx);
        self.reload_courses(cx);
    }

    fn load_timetable(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let cache_key = format!(
            "timetable:{}:{}",
            session.student.number, session.student.batch_code
        );
        if let Some(cached) = store::get_json::<Vec<TimetableSlot>>(&cache_key) {
            self.timetable = cached;
        }
        self.busy = true;
        self.status = "正在加载课表...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut slots = school.timetable(&session.student, &session.token)?;
                    let unarranged = school
                        .unarranged(&session.student, &session.token)
                        .unwrap_or_default();
                    let selected = phase::selected(&school, &session.student, &session.token)
                        .unwrap_or_default();
                    fill_slot_details(&mut slots, &selected);
                    store::put_json(&cache_key, &slots);
                    Ok::<_, String>((slots, unarranged, selected))
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((slots, unarranged, selected)) => {
                        this.timetable = slots;
                        this.unarranged = unarranged;
                        this.selected = selected;
                        this.status = format!("课表  {} 门次", this.timetable.len()).into();
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reload_selected(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        if let Some(cached) = store::get_json::<Vec<VolunteerItem>>(&format!(
            "selected:{}:{}",
            session.student.number, session.student.batch_code
        )) {
            self.selected = cached;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    phase::selected(&school, &session.student, &session.token)
                })
                .await;
            this.update(cx, |this, cx| {
                if let Ok(items) = result {
                    this.selected = items;
                    if let Some(session) = &this.session {
                        store::put_json(
                            &format!(
                                "selected:{}:{}",
                                session.student.number, session.student.batch_code
                            ),
                            &this.selected,
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn load_unsuccessful(&mut self, cx: &mut Context<Self>) {
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let cache_key = format!(
            "unsuccessful:{}:{}",
            session.student.number, session.student.batch_code
        );
        if let Some(cached) = store::get_json::<Vec<UnsuccessfulItem>>(&cache_key) {
            self.unsuccessful = cached;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { school.unsuccessful(&session.student, &session.token) },
                )
                .await;
            this.update(cx, |this, cx| {
                if let Ok(items) = result {
                    this.unsuccessful = items;
                    if let Some(session) = &this.session {
                        store::put_json(
                            &format!(
                                "unsuccessful:{}:{}",
                                session.student.number, session.student.batch_code
                            ),
                            &this.unsuccessful,
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let kind = self.kind;
        if let ConfirmAction::Add { test_id, .. } = &action {
            if self.phase() == SelectPhase::Direct
                && !self.test_choices.is_empty()
                && test_id.is_empty()
            {
                self.status = "请先选择实验班".into();
                cx.notify();
                return;
            }
        }
        self.confirm = None;
        self.test_choices.clear();
        self.busy = true;
        self.status = "正在提交...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    match action {
                        ConfirmAction::Add {
                            class_id, test_id, ..
                        } => phase::choose(
                            &school,
                            &session.student,
                            &session.token,
                            kind,
                            &class_id,
                            "1",
                            if test_id.is_empty() {
                                None
                            } else {
                                Some(test_id.as_str())
                            },
                        ),
                        ConfirmAction::Delete { class_id, .. } => {
                            phase::drop_course(&school, &session.student, &session.token, &class_id)
                        }
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(message) => this.status = message.into(),
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
                this.reload_courses(cx);
            })
            .ok();
        })
        .detach();
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        if let (Some(school), Some(session)) = (self.school.clone(), self.session.clone()) {
            let _ = school.logout(&session.token);
        }
        self.school = None;
        self.session = None;
        self.course_page.courses.clear();
        self.selected.clear();
        self.unsuccessful.clear();
        self.page = Page::Login;
        self.nav = Nav::Home;
        self.status = "已退出".into();
        self.pending_size = Some(size(px(460.), px(520.)));
        cx.notify();
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = "已复制到剪贴板".into();
        cx.notify();
    }

    fn boot_page(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .bg(rgb(BG))
            .child(
                div()
                    .w(px(360.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_color(rgb(TEXT)).child("正在初始化"))
                    .child(div().text_color(rgb(HINT)).child(self.status.clone()))
                    .child(Progress::new("boot-progress").value(self.boot_progress))
                    .child(
                        div()
                            .text_color(rgb(HINT))
                            .child(format!("{}%", self.boot_progress.round() as i32)),
                    ),
            )
    }

    fn login_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .bg(rgb(BG))
            .child(
                GroupBox::new().fill().w(px(380.)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().text_color(rgb(TEXT)).child("登录"))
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
                                    Checkbox::new("remember-password")
                                        .label("记住密码")
                                        .checked(self.remember_password)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.remember_password = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("auto-login")
                                        .label("自动登录")
                                        .checked(self.auto_login)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.auto_login = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            Button::new("login")
                                .primary()
                                .label(if self.busy { "请稍候" } else { "登录" })
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.login(cx))),
                        )
                        .child(div().text_color(rgb(HINT)).child(self.status.clone())),
                ),
            )
    }

    fn shell(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(BG))
            .child(self.nav_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.main_page(cx)),
            )
            .when_some(self.confirm.clone(), |this, action| {
                this.child(self.confirm_bar(action, cx))
            })
    }

    fn nav_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let student = self
            .session
            .as_ref()
            .map(|session| format!("{}  {}", session.student.name, session.student.number))
            .unwrap_or_else(|| "未登录".to_string());
        Sidebar::new("nav")
            .w(px(248.))
            .collapsible(false)
            .header(SidebarHeader::new().child("选课助手"))
            .child(
                SidebarGroup::new("导航").child(
                    SidebarMenu::new()
                        .child(self.leaf_item(
                            "home",
                            "主页",
                            IconName::LayoutDashboard,
                            self.nav == Nav::Home,
                            Nav::Home,
                            entity.clone(),
                        ))
                        .child(
                            SidebarMenuItem::new("手动")
                                .id("manual")
                                .icon(IconName::BookOpen)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Manual(_)))
                                .children(
                                    CourseKind::ALL
                                        .into_iter()
                                        .filter(|kind| {
                                            *kind != CourseKind::School
                                                && self.session.as_ref().is_none_or(|session| {
                                                    kind.visible(&session.student)
                                                })
                                        })
                                        .map(|kind| {
                                            self.leaf_item(
                                                kind.code(),
                                                kind.short_label(),
                                                IconName::BookOpen,
                                                self.nav == Nav::Manual(kind),
                                                Nav::Manual(kind),
                                                entity.clone(),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("查询")
                                .id("query")
                                .icon(IconName::Search)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Query(_)))
                                .children(
                                    [QueryPage::Name, QueryPage::Teacher, QueryPage::Time].map(
                                        |page| {
                                            self.leaf_item(
                                                page.label(),
                                                page.label(),
                                                IconName::Search,
                                                self.nav == Nav::Query(page),
                                                Nav::Query(page),
                                                entity.clone(),
                                            )
                                        },
                                    ),
                                ),
                        )
                        .child(
                            SidebarMenuItem::new("个人")
                                .id("personal")
                                .icon(IconName::User)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Personal(_)))
                                .children(
                                    [
                                        PersonalPage::Selected,
                                        PersonalPage::Unsuccessful,
                                        PersonalPage::Timetable,
                                    ]
                                    .map(|page| {
                                        self.leaf_item(
                                            page.label(),
                                            page.label(),
                                            IconName::CircleUser,
                                            self.nav == Nav::Personal(page),
                                            Nav::Personal(page),
                                            entity.clone(),
                                        )
                                    }),
                                ),
                        )
                        .child(self.leaf_item(
                            "rush",
                            "抢课",
                            IconName::Play,
                            self.nav == Nav::Rush,
                            Nav::Rush,
                            entity.clone(),
                        ))
                        .child(self.leaf_item(
                            "watch",
                            "监视",
                            IconName::Eye,
                            self.nav == Nav::Watch,
                            Nav::Watch,
                            entity.clone(),
                        ))
                        .child(
                            SidebarMenuItem::new("分析")
                                .id("analyse")
                                .icon(IconName::ChartPie)
                                .default_open(true)
                                .active(matches!(self.nav, Nav::Analyse(_)))
                                .children(
                                    [
                                        AnalysePage::Timetable,
                                        AnalysePage::Preselect,
                                        AnalysePage::Plan,
                                        AnalysePage::Study,
                                    ]
                                    .map(|page| {
                                        self.leaf_item(
                                            page.label(),
                                            page.label(),
                                            IconName::ChartPie,
                                            self.nav == Nav::Analyse(page),
                                            Nav::Analyse(page),
                                            entity.clone(),
                                        )
                                    }),
                                ),
                        )
                        .child(self.leaf_item(
                            "settings",
                            "高级",
                            IconName::Settings,
                            self.nav == Nav::Settings,
                            Nav::Settings,
                            entity,
                        )),
                ),
            )
            .footer(
                SidebarFooter::new().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_color(rgb(HINT)).child(student))
                        .child(
                            Button::new("logout")
                                .ghost()
                                .small()
                                .label("退出登录")
                                .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
                        ),
                ),
            )
    }

    fn leaf_item(
        &self,
        id: &str,
        label: &str,
        icon: IconName,
        active: bool,
        nav: Nav,
        entity: Entity<Self>,
    ) -> SidebarMenuItem {
        SidebarMenuItem::new(label.to_string())
            .id(id.to_string())
            .icon(icon)
            .active(active)
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| this.open_nav(nav, cx));
            })
    }

    fn main_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        match self.nav {
            Nav::Home => self.home_page(cx).into_any_element(),
            Nav::Manual(_) => self.course_board(cx, true).into_any_element(),
            Nav::Query(page) => self.query_page(page, cx).into_any_element(),
            Nav::Personal(PersonalPage::Selected) => self.selected_page(cx).into_any_element(),
            Nav::Personal(PersonalPage::Unsuccessful) => {
                self.unsuccessful_page().into_any_element()
            }
            Nav::Personal(PersonalPage::Timetable) => self.timetable_page(cx).into_any_element(),
            Nav::Rush => self.queue_page(store::JobKind::Rush, cx).into_any_element(),
            Nav::Watch => self
                .queue_page(store::JobKind::Watch, cx)
                .into_any_element(),
            Nav::Analyse(page) => self
                .placeholder_page("分析", page.label(), analyse::note())
                .into_any_element(),
            Nav::Settings => self.settings_page(cx).into_any_element(),
        }
    }

    fn home_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_mission();
        let latency = self
            .latency_ms
            .map(|value| format!("{value} ms"))
            .unwrap_or_else(|| "--".to_string());
        let queue = store::active_job_count().to_string();
        let paused = self
            .mission
            .jobs
            .iter()
            .filter(|job| job.status == store::JobStatus::Paused)
            .count()
            .to_string();
        let daemon_running = self.mission.daemon_running;
        let mut page = div()
            .id("home-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_4()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(metric_card("执行列队", &queue, PURPLE))
                    .child(metric_card("待启动", &paused, ORANGE))
                    .child(metric_card("延迟", &latency, CYAN))
                    .child(metric_card("时间", &clock_label(), ORANGE))
                    .child(metric_card("人数", &self.online_users, GREEN)),
            );
        if let Some(session) = &self.session {
            let student = &session.student;
            let phase = SelectPhase::of(student);
            page = page.child(
                GroupBox::new().fill().title("当前轮次").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(format!("{}  {}", student.name, student.number))
                        .child(student.college.clone())
                        .child(student.department.clone())
                        .child(student.batch_name.clone())
                        .when(!student.begin_time.is_empty(), |this| {
                            this.child(format!("开放 {}", student.begin_time))
                        })
                        .when(!student.end_time.is_empty(), |this| {
                            this.child(format!("结束 {}", student.end_time))
                        })
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(Tag::primary().child(phase.label()))
                                .child(if phase::batch_started(student) {
                                    Tag::success().child("已开放")
                                } else if student.can_select {
                                    Tag::warning().child("未到开放时间")
                                } else {
                                    Tag::warning().child("不可选")
                                }),
                        )
                        .child(div().text_color(rgb(HINT)).child(phase.hint()))
                        .child(format!(
                            "{}  {}",
                            phase.selected_label(),
                            phase::selected_count(&self.selected)
                        )),
                ),
            );
        }
        page.child(
            GroupBox::new().fill().title("后台 Daemon").child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(if daemon_running {
                                Tag::success().child("正在运行")
                            } else {
                                Tag::warning().child("未运行")
                            })
                            .child(
                                div().text_color(rgb(HINT)).child(
                                    "Daemon 不会随入队或启动任务自动打开, 只在这里启动和关闭",
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("home-daemon-start")
                                    .primary()
                                    .label("启动 Daemon")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match rush::start_daemon() {
                                            Ok(()) => this.status = "已请求启动 Daemon".into(),
                                            Err(err) => this.status = err.into(),
                                        }
                                        this.refresh_mission();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("home-daemon-stop")
                                    .label("关闭 Daemon")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        rush::stop_daemon();
                                        this.status = "已请求关闭 Daemon".into();
                                        this.refresh_mission();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(div().text_color(rgb(HINT)).child(kernel::note()))
                    .child(div().text_color(rgb(HINT)).child(rush::note()))
                    .child(div().text_color(rgb(HINT)).child(watch::note())),
            ),
        )
        .child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn query_page(&self, page: QueryPage, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.query_bar(page, cx))
            .child(self.course_board_body(cx, false))
    }

    fn query_bar(&self, page: QueryPage, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .px_5()
            .py_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2();
        match page {
            QueryPage::Name => {
                bar = bar
                    .child(div().w(px(280.)).child(Input::new(&self.query_name)))
                    .child(
                        Button::new("query-name")
                            .primary()
                            .label("按名称查询")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_query_mode(QueryPage::Name, cx);
                                this.reload_courses(cx);
                            })),
                    );
            }
            QueryPage::Teacher => {
                bar = bar
                    .child(div().w(px(280.)).child(Input::new(&self.query_teacher)))
                    .child(
                        Button::new("query-teacher")
                            .primary()
                            .label("按老师查询")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_query_mode(QueryPage::Teacher, cx);
                                this.reload_courses(cx);
                            })),
                    );
            }
            QueryPage::Time => {
                bar = bar.child(self.time_filters(cx));
            }
        }
        bar
    }

    fn time_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let term = self
            .session
            .as_ref()
            .map(|session| session.student.term_label.clone())
            .unwrap_or_else(|| "当前学期".to_string());
        let summary = time_summary(&self.query);
        let mut weeks = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.time_chip(
                "time-week-all",
                "全部",
                self.query.week == 0,
                cx,
                |this, cx| {
                    this.query.week = 0;
                    this.run_time_query(cx);
                },
            ));
        for week in 1..=18 {
            weeks = weeks.child(self.time_chip(
                SharedString::from(format!("time-week-{week}")),
                format!("{week}"),
                self.query.week == week,
                cx,
                move |this, cx| {
                    this.query.week = week;
                    this.run_time_query(cx);
                },
            ));
        }
        let mut days = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.time_chip(
                "time-day-all",
                "全部",
                self.query.weekday.is_empty(),
                cx,
                |this, cx| {
                    this.query.weekday.clear();
                    this.run_time_query(cx);
                },
            ));
        for (index, day) in [
            "星期一",
            "星期二",
            "星期三",
            "星期四",
            "星期五",
            "星期六",
            "星期日",
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.query.weekday == day;
            days = days.child(self.time_chip(
                SharedString::from(format!("time-day-{index}")),
                day,
                selected,
                cx,
                move |this, cx| {
                    this.query.weekday = if this.query.weekday == day {
                        String::new()
                    } else {
                        day.to_string()
                    };
                    this.run_time_query(cx);
                },
            ));
        }
        let mut sections = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.time_chip(
                "time-section-all",
                "全部",
                self.query.section.is_empty(),
                cx,
                |this, cx| {
                    this.query.section.clear();
                    this.run_time_query(cx);
                },
            ));
        for section in 1..=12 {
            let value = section.to_string();
            let selected = self.query.section == value;
            sections = sections.child(self.time_chip(
                SharedString::from(format!("time-section-{section}")),
                format!("{section}"),
                selected,
                cx,
                move |this, cx| {
                    this.query.section = if this.query.section == value {
                        String::new()
                    } else {
                        value.clone()
                    };
                    this.run_time_query(cx);
                },
            ));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(Tag::info().child(term))
                    .child(div().text_color(rgb(HINT)).child(summary)),
            )
            .child(filter_row("上课周", weeks))
            .child(filter_row("星期", days))
            .child(filter_row("节次", sections))
    }

    fn time_chip(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let id = id.into();
        let label = label.into();
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(if active { PURPLE } else { LINE }))
            .text_color(rgb(if active { BG } else { TEXT }))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                change(this, cx);
            }))
    }

    fn selected_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("selected-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll();
        if self.selected.is_empty() {
            list = list.child(empty_card("暂无已选课程"));
        } else {
            for item in &self.selected {
                let class_id = item.teaching_class_id.clone();
                list =
                    list.child(
                        GroupBox::new().fill().child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_color(rgb(TEXT)).child(format!(
                                    "[{}] {}",
                                    item.course_number, item.course_name
                                )))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .when(!item.course_index.is_empty(), |this| {
                                            this.child(
                                                Tag::secondary()
                                                    .child(format!("课序号 {}", item.course_index)),
                                            )
                                        })
                                        .when(
                                            self.phase() == SelectPhase::Preselect
                                                && !item.volunteer.is_empty(),
                                            |this| {
                                                this.child(
                                                    Tag::info().child(format!(
                                                        "第 {} 志愿",
                                                        item.volunteer
                                                    )),
                                                )
                                            },
                                        )
                                        .when(item.is_test, |this| {
                                            this.child(Tag::secondary().child("实验班"))
                                        })
                                        .when(!item.category.is_empty(), |this| {
                                            this.child(
                                                Tag::info().outline().child(item.category.clone()),
                                            )
                                        })
                                        .when(!item.nature.is_empty(), |this| {
                                            this.child(
                                                Tag::warning().outline().child(item.nature.clone()),
                                            )
                                        })
                                        .when(!item.credit.is_empty(), |this| {
                                            this.child(
                                                Tag::secondary()
                                                    .child(format!("学分 {}", item.credit)),
                                            )
                                        }),
                                )
                                .child(div().text_color(rgb(TEXT)).child(format!(
                                    "{}  {}",
                                    empty_dash(&item.teacher),
                                    empty_dash(&item.department)
                                )))
                                .child(div().text_color(rgb(TEXT)).child(empty_dash(&item.place)))
                                .when(!item.capacity.is_empty(), |this| {
                                    this.child(div().text_color(rgb(HINT)).child(
                                        if self.phase() == SelectPhase::Direct {
                                            format!("课容量 {}", empty_dash(&item.capacity))
                                        } else {
                                            format!(
                                                "课容量 {}    第一志愿 {}",
                                                empty_dash(&item.capacity),
                                                empty_dash(&item.first_volunteer)
                                            )
                                        },
                                    ))
                                })
                                .child(
                                    div()
                                        .text_color(rgb(HINT))
                                        .child(format!("教学班编号 {}", empty_dash(&class_id))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "copy-{}",
                                                item.teaching_class_id
                                            )))
                                            .ghost()
                                            .small()
                                            .label("复制编号")
                                            .on_click(cx.listener({
                                                let class_id = class_id.clone();
                                                move |this, _, _, cx| {
                                                    this.copy_text(class_id.clone(), cx)
                                                }
                                            })),
                                        )
                                        .when(!class_id.is_empty() && !item.is_test, |this| {
                                            this.child(
                                                Button::new(SharedString::from(format!(
                                                    "drop-{}",
                                                    class_id
                                                )))
                                                .label(self.phase().drop_label())
                                                .disabled(self.busy)
                                                .on_click(cx.listener({
                                                    let class_id = class_id.clone();
                                                    let title = item.course_name.clone();
                                                    move |this, _, _, cx| {
                                                        this.confirm =
                                                            Some(ConfirmAction::Delete {
                                                                class_id: class_id.clone(),
                                                                title: title.clone(),
                                                            });
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                        }),
                                ),
                        ),
                    );
            }
        }
        list
    }

    fn unsuccessful_page(&self) -> impl IntoElement {
        let mut list = div()
            .id("unsuccessful-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll();
        if self.unsuccessful.is_empty() {
            list = list.child(empty_card("无落选课程"));
        } else {
            for item in &self.unsuccessful {
                list = list.child(
                    GroupBox::new().outline().child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_color(rgb(TEXT)).child(
                                if item.course_index.is_empty() {
                                    item.course_name.clone()
                                } else {
                                    format!("{}  [{}]", item.course_name, item.course_index)
                                },
                            ))
                            .child(div().text_color(rgb(TEXT)).child(empty_dash(&item.teacher)))
                            .when(!item.date.is_empty(), |this| {
                                this.child(div().text_color(rgb(HINT)).child(item.date.clone()))
                            })
                            .when(!item.result.is_empty(), |this| {
                                this.child(div().text_color(rgb(ORANGE)).child(item.result.clone()))
                            })
                            .when(!item.teaching_class_id.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_color(rgb(HINT))
                                        .child(format!("教学班编号 {}", item.teaching_class_id)),
                                )
                            }),
                    ),
                );
            }
        }
        list
    }

    fn timetable_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let max_section = self
            .timetable
            .iter()
            .map(|slot| slot.end_section)
            .max()
            .unwrap_or(12)
            .max(12);
        let days = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
        let mut weeks = div().flex().flex_wrap().gap_2().child(self.time_chip(
            "table-week-all",
            "全部周",
            self.timetable_week == 0,
            cx,
            |this, cx| {
                this.timetable_week = 0;
                cx.notify();
            },
        ));
        for week in 1..=18 {
            weeks = weeks.child(self.time_chip(
                SharedString::from(format!("table-week-{week}")),
                format!("{week}周"),
                self.timetable_week == week,
                cx,
                move |this, cx| {
                    this.timetable_week = week;
                    cx.notify();
                },
            ));
        }
        let mut grid = div().flex().gap_2().child(
            div()
                .w(px(56.))
                .flex()
                .flex_col()
                .gap_1()
                .child(div().h(px(28.)).child("节次"))
                .children((1..=max_section).map(|section| {
                    div()
                        .h(px(54.))
                        .text_color(rgb(HINT))
                        .child(format!("{section}"))
                })),
        );
        for (day_index, day) in days.iter().enumerate() {
            let day_no = (day_index + 1) as u32;
            let mut col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().h(px(28.)).text_color(rgb(TEXT)).child(*day));
            let mut section = 1;
            while section <= max_section {
                if let Some((slot_index, slot)) = self.slot_at(day_no, section) {
                    let span =
                        (slot.end_section.max(slot.begin_section) - slot.begin_section + 1).max(1);
                    let color = slot_color(slot_index);
                    col = col.child(
                        div()
                            .id(SharedString::from(format!("slot-{slot_index}")))
                            .h(px(54. * span as f32 + 4. * (span.saturating_sub(1)) as f32))
                            .p_1()
                            .rounded_md()
                            .bg(rgb(LINE))
                            .border_l_2()
                            .border_color(rgb(color))
                            .cursor_pointer()
                            .overflow_hidden()
                            .child(div().text_color(rgb(TEXT)).child(slot.course_name.clone()))
                            .child(div().text_color(rgb(HINT)).child(empty_dash(&slot.place)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_slot = Some(slot_index);
                                cx.notify();
                            })),
                    );
                    section += span;
                } else {
                    col = col.child(div().h(px(54.)).rounded_md().bg(rgb(0x21222c)));
                    section += 1;
                }
            }
            grid = grid.child(col);
        }
        let mut page = div()
            .id("timetable-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll()
            .child(
                div().text_color(rgb(HINT)).child(
                    self.session
                        .as_ref()
                        .map(|session| session.student.term_label.clone())
                        .unwrap_or_else(|| "课表".to_string()),
                ),
            )
            .child(weeks)
            .child(grid);
        if let Some(index) = self.selected_slot {
            if let Some(slot) = self.timetable.get(index) {
                page = page.child(slot_detail(slot));
            }
        }
        if !self.unarranged.is_empty() {
            page = page.child(div().text_color(rgb(HINT)).child("未安排时间课程"));
            for slot in &self.unarranged {
                page = page.child(slot_detail(slot));
            }
        } else if self.timetable.is_empty() && !self.busy {
            page = page.child(empty_card("暂无课表数据"));
        }
        page.child(div().text_color(rgb(HINT)).child(self.status.clone()))
    }

    fn slot_at(&self, day: u32, section: u32) -> Option<(usize, &TimetableSlot)> {
        self.timetable.iter().enumerate().find(|(_, slot)| {
            slot.day == day
                && slot.begin_section == section
                && slot_has_week(slot, self.timetable_week)
        })
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-page")
            .flex()
            .flex_col()
            .flex_1()
            .p_5()
            .gap_3()
            .child(
                GroupBox::new().fill().title("高级").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child("GUI 负责管理和手动操作, Daemon 负责后台任务")
                        .child(format!("凭据: {}", paths::cred_path().display()))
                        .child(format!("缓存: {}", store::db_path().display()))
                        .child(store::note())
                        .child(kernel::note())
                        .child(if rush::daemon_running() {
                            "Daemon 正在运行"
                        } else {
                            "Daemon 未运行"
                        })
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("settings-daemon-start")
                                        .primary()
                                        .label("启动 Daemon")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            match rush::start_daemon() {
                                                Ok(()) => this.status = "已请求启动 Daemon".into(),
                                                Err(err) => this.status = err.into(),
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("settings-daemon-stop")
                                        .label("停止 Daemon")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            rush::stop_daemon();
                                            this.status = "已请求停止 Daemon".into();
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
            )
    }

    fn placeholder_page(
        &self,
        group: &'static str,
        title: &'static str,
        note: &'static str,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("placeholder-{group}-{title}")))
            .flex()
            .flex_col()
            .flex_1()
            .p_5()
            .child(
                GroupBox::new()
                    .fill()
                    .title(format!("{group}  {title}"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(note)
                            .child(div().text_color(rgb(HINT)).child("这一页先留着占位")),
                    ),
            )
    }

    fn course_board(&self, cx: &mut Context<Self>, operable: bool) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.filter_bar(cx))
            .child(self.course_board_body(cx, operable))
    }

    fn course_board_body(&self, cx: &mut Context<Self>, operable: bool) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .px_4()
                            .border_r_1()
                            .border_color(rgb(LINE))
                            .child(self.course_list(cx)),
                    )
                    .child(
                        div()
                            .id("class-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .px_4()
                            .gap_1()
                            .overflow_y_scroll()
                            .child(self.class_panel(cx, operable)),
                    ),
            )
            .child(
                div()
                    .px_5()
                    .py_3()
                    .child(div().text_color(rgb(HINT)).child(self.status.clone())),
            )
    }

    fn reset_manual_filters(&mut self) {
        self.query.conflict = "2".to_string();
        self.query.capacity = "2".to_string();
        self.query.nature.clear();
        self.query.category.clear();
        self.query.public_category.clear();
        self.query.grade.clear();
        self.query.college.clear();
        self.query.major.clear();
        self.query.retake_type.clear();
        self.query.department.clear();
        self.filters_dirty = true;
    }

    fn apply_filter(&mut self, field: FilterField, code: String, cx: &mut Context<Self>) {
        match field {
            FilterField::Capacity => self.query.capacity = code,
            FilterField::Conflict => self.query.conflict = code,
            FilterField::Nature => self.query.nature = code,
            FilterField::Category => self.query.category = code,
            FilterField::PublicCategory => self.query.public_category = code,
            FilterField::Grade => {
                self.query.grade = code;
                self.query.major.clear();
                self.filters_dirty = true;
            }
            FilterField::College => {
                self.query.college = code;
                self.query.major.clear();
                self.filters_dirty = true;
            }
            FilterField::Major => self.query.major = code,
            FilterField::RetakeType => self.query.retake_type = code,
            FilterField::Department => self.query.department = code,
        }
        if matches!(self.nav, Nav::Manual(_)) {
            self.query.page = 0;
            self.reload_courses(cx);
        }
    }

    fn ensure_cascade(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.kind,
            CourseKind::Minor | CourseKind::Micro | CourseKind::UnProgram
        ) {
            return;
        }
        let kind = self.kind;
        let ready = match kind {
            CourseKind::Minor => !self.minor_cascade.grades.is_empty(),
            CourseKind::Micro => !self.micro_cascade.grades.is_empty(),
            _ => !self.unprogram_cascade.grades.is_empty(),
        };
        if ready || self.cascade_loading {
            return;
        }
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        self.cascade_loading = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { school.cascade(&session.token, kind) })
                .await;
            this.update(cx, |this, cx| {
                this.cascade_loading = false;
                match result {
                    Ok(catalog) => {
                        match kind {
                            CourseKind::Minor => this.minor_cascade = catalog,
                            CourseKind::Micro => this.micro_cascade = catalog,
                            _ => this.unprogram_cascade = catalog,
                        }
                        this.filters_dirty = true;
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sync_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.nav, Nav::Manual(_)) {
            self.ensure_cascade(cx);
        }
        if !self.filters_dirty {
            return;
        }
        self.filters_dirty = false;
        let catalog = match self.kind {
            CourseKind::Minor => self.minor_cascade.clone(),
            CourseKind::Micro => self.micro_cascade.clone(),
            _ => self.unprogram_cascade.clone(),
        };
        let grades = cascade_options(&catalog.grades);
        let colleges = cascade_options(&catalog.colleges);
        let majors = major_options(&catalog.majors, &self.query.grade, &self.query.college);
        if !majors.iter().any(|item| item.code == self.query.major) {
            self.query.major.clear();
        }
        set_filter_items(&self.grade, grades, &self.query.grade, window, cx);
        set_filter_items(&self.college, colleges, &self.query.college, window, cx);
        set_filter_items(&self.major, majors, &self.query.major, window, cx);
        set_filter_value(&self.capacity, &self.query.capacity, window, cx);
        set_filter_value(&self.conflict, &self.query.conflict, window, cx);
        set_filter_value(&self.nature, &self.query.nature, window, cx);
        set_filter_value(&self.category, &self.query.category, window, cx);
        set_filter_value(
            &self.public_category,
            &self.query.public_category,
            window,
            cx,
        );
        set_filter_value(&self.retake_type, &self.query.retake_type, window, cx);
        set_filter_value(&self.department, &self.query.department, window, cx);
    }

    fn filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .px_5()
            .py_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2();
        if self.phase() == SelectPhase::Direct && self.kind != CourseKind::School {
            bar = bar.child(filter_box(&self.capacity, "是否已满: ", 168.));
        }
        match self.kind {
            CourseKind::Recommend | CourseKind::Program | CourseKind::Sport => {
                bar = bar
                    .child(filter_box(&self.conflict, "冲突: ", 148.))
                    .child(filter_box(&self.nature, "性质: ", 148.))
                    .child(filter_box(&self.category, "类别: ", 196.));
            }
            CourseKind::UnProgram | CourseKind::Minor | CourseKind::Micro => {
                bar = bar
                    .child(filter_box(&self.conflict, "冲突: ", 148.))
                    .child(filter_box(&self.nature, "性质: ", 148.))
                    .child(filter_box(&self.category, "类别: ", 196.))
                    .child(filter_box(&self.grade, "年级: ", 140.))
                    .child(filter_box(&self.college, "院系: ", 220.))
                    .child(filter_box(&self.major, "专业: ", 220.));
            }
            CourseKind::Public => {
                bar = bar
                    .child(filter_box(&self.conflict, "冲突: ", 148.))
                    .child(filter_box(&self.public_category, "类别: ", 240.));
            }
            CourseKind::Retake => {
                bar = bar
                    .child(filter_box(&self.conflict, "冲突: ", 148.))
                    .child(filter_box(&self.nature, "性质: ", 148.))
                    .child(filter_box(&self.category, "类别: ", 196.))
                    .child(filter_box(&self.retake_type, "选课类型: ", 168.));
            }
            CourseKind::School => {
                bar = bar
                    .child(filter_box(&self.department, "开课单位: ", 240.))
                    .child(filter_box(&self.public_category, "类别: ", 240.));
            }
        }
        bar.child(div().w(px(240.)).child(Input::new(&self.search)))
            .child(
                Button::new("search")
                    .primary()
                    .label("搜索")
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.query.page = 0;
                        this.reload_courses(cx);
                    })),
            )
    }

    fn course_list(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.course_page.courses.is_empty() {
            return empty_card(if self.busy {
                "正在加载课程..."
            } else {
                "没有数据"
            })
            .into_any_element();
        }
        let mut list = div()
            .id("course-scroll")
            .flex()
            .flex_col()
            .gap(px(6.))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.course_scroll)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                this.load_more_if_near_bottom(cx);
            }));
        for index in 0..self.course_page.courses.len() {
            let course = self.course_page.courses[index].clone();
            list = list.child(self.course_card(index, &course, cx));
        }
        list.into_any_element()
    }

    fn course_card(
        &self,
        index: usize,
        course: &Course,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.expanded == Some(index);
        div()
            .id(SharedString::from(format!("course-{index}")))
            .w_full()
            .cursor_pointer()
            .rounded_lg()
            .when(active, |this| this.border_2().border_color(rgb(PURPLE)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.expanded = Some(index);
                cx.notify();
            }))
            .child(
                GroupBox::new()
                    .fill()
                    .content_style(StyleRefinement::default().px_3().py_2())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(rgb(TEXT))
                                    .child(format!("[{}] {}", course.number, course.name)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .when(!course.category.is_empty(), |this| {
                                        this.child(
                                            Tag::info().outline().child(course.category.clone()),
                                        )
                                    })
                                    .when(!course.nature.is_empty(), |this| {
                                        this.child(
                                            Tag::warning().outline().child(course.nature.clone()),
                                        )
                                    })
                                    .when(!course.department.is_empty(), |this| {
                                        this.child(
                                            Tag::secondary().child(course.department.clone()),
                                        )
                                    })
                                    .when(!course.credit.is_empty(), |this| {
                                        this.child(
                                            Tag::secondary()
                                                .outline()
                                                .child(format!("学分 {}", course.credit)),
                                        )
                                    })
                                    .when(!course.class_count.is_empty(), |this| {
                                        this.child(
                                            Tag::secondary()
                                                .outline()
                                                .child(format!("班级 {}", course.class_count)),
                                        )
                                    })
                                    .when(course.selected, |this| {
                                        this.child(Tag::success().child("已选"))
                                    }),
                            )
                            .when(!course.classes.is_empty(), |this| {
                                let class = &course.classes[0];
                                this.child(div().text_color(rgb(TEXT)).child(format!(
                                    "{}  {}",
                                    empty_dash(&class.teacher),
                                    empty_dash(&class.place)
                                )))
                            }),
                    ),
            )
    }

    fn class_panel(&self, cx: &mut Context<Self>, operable: bool) -> impl IntoElement {
        let Some(index) = self.expanded else {
            return empty_card("请选择左侧课程").into_any_element();
        };
        let Some(course) = self.course_page.courses.get(index) else {
            return empty_card("请选择左侧课程").into_any_element();
        };
        let mut panel = div().flex().flex_col().gap(px(6.)).child(
            GroupBox::new()
                .fill()
                .content_style(StyleRefinement::default().px_3().py_2())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_color(rgb(TEXT)).child(course.name.clone()))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(Tag::secondary().child(course.number.clone()))
                                .when(!course.department.is_empty(), |this| {
                                    this.child(Tag::info().child(course.department.clone()))
                                })
                                .child(
                                    Tag::warning()
                                        .outline()
                                        .child(format!("学分 {}", course.credit)),
                                ),
                        )
                        .when(
                            !course.category.is_empty() || !course.nature.is_empty(),
                            |this| {
                                this.child(
                                    div()
                                        .text_color(rgb(TEXT))
                                        .child(format!("{}  {}", course.category, course.nature)),
                                )
                            },
                        )
                        .child(
                            div()
                                .text_color(rgb(HINT))
                                .child(format!("共 {} 个教学班", course.classes.len())),
                        ),
                ),
        );
        if course.classes.is_empty() {
            panel = panel.child(empty_card("这门课没有教学班"));
        } else {
            for class in &course.classes {
                panel = panel.child(self.class_card(class, cx, operable));
            }
        }
        panel.into_any_element()
    }

    fn class_card(
        &self,
        class: &TeachingClass,
        cx: &mut Context<Self>,
        operable: bool,
    ) -> impl IntoElement {
        let class_id = class.id.clone();
        let title = format!("{} {}", class.course_name, class.teacher);
        let chosen = class.chosen;
        let phase = self.phase();
        GroupBox::new()
            .outline()
            .content_style(StyleRefinement::default().px_3().py_2())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(rgb(TEXT)).child(format!(
                        "{}  {}",
                        empty_dash(&class.teacher),
                        empty_dash(&class.course_index)
                    )))
                    .child(div().text_color(rgb(TEXT)).child(class.place.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Tag::secondary()
                                    .child(format!("课容量 {}", empty_zero(&class.capacity))),
                            )
                            .when(phase == SelectPhase::Preselect, |this| {
                                this.child(Tag::info().outline().child(format!(
                                    "第一志愿 {}",
                                    empty_zero(&class.first_volunteer)
                                )))
                            })
                            .child(
                                Tag::success()
                                    .outline()
                                    .child(format!("已选中 {}", empty_zero(&class.selected_count))),
                            )
                            .when(class.has_test, |this| {
                                this.child(Tag::warning().outline().child("含实验班"))
                            })
                            .when(chosen, |this| this.child(Tag::primary().child("已选")))
                            .when(
                                phase == SelectPhase::Preselect && !class.volunteer.is_empty(),
                                |this| {
                                    this.child(
                                        Tag::warning().child(format!("志愿 {}", class.volunteer)),
                                    )
                                },
                            ),
                    )
                    .when(!class.credit.is_empty(), |this| {
                        this.child(
                            div()
                                .text_color(rgb(HINT))
                                .child(format!("学分 {}", class.credit)),
                        )
                    })
                    .child(
                        div()
                            .text_color(rgb(HINT))
                            .child(format!("教学班编号 {}", class.id)),
                    )
                    .when(class.conflict, |this| {
                        this.child(conflict_list(&class.conflict_desc))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new(SharedString::from(format!("copy-{}", class.id)))
                                    .ghost()
                                    .small()
                                    .label("复制编号")
                                    .on_click(cx.listener({
                                        let class_id = class_id.clone();
                                        move |this, _, _, cx| this.copy_text(class_id.clone(), cx)
                                    })),
                            )
                            .when(operable && !chosen, |this| {
                                this.child(
                                    Button::new(SharedString::from(format!("add-{}", class.id)))
                                        .primary()
                                        .label(if class.has_test && phase == SelectPhase::Direct {
                                            "选择实验班"
                                        } else {
                                            phase.choose_label()
                                        })
                                        .disabled(self.busy || !class.can_operate)
                                        .on_click(cx.listener({
                                            let class_id = class_id.clone();
                                            let title = title.clone();
                                            let has_test = class.has_test;
                                            move |this, _, _, cx| {
                                                this.begin_add(
                                                    class_id.clone(),
                                                    title.clone(),
                                                    has_test,
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                            })
                            .when(operable && chosen, |this| {
                                this.child(
                                    Button::new(SharedString::from(format!("del-{}", class.id)))
                                        .label(phase.drop_label())
                                        .disabled(self.busy)
                                        .on_click(cx.listener({
                                            let class_id = class_id.clone();
                                            let title = title.clone();
                                            move |this, _, _, cx| {
                                                this.confirm = Some(ConfirmAction::Delete {
                                                    class_id: class_id.clone(),
                                                    title: title.clone(),
                                                });
                                                cx.notify();
                                            }
                                        })),
                                )
                            }),
                    ),
            )
    }

    fn begin_add(&mut self, class_id: String, title: String, has_test: bool, cx: &mut Context<Self>) {
        if !has_test || self.phase() != SelectPhase::Direct {
            self.test_choices.clear();
            self.confirm = Some(ConfirmAction::Add {
                class_id,
                title,
                test_id: String::new(),
            });
            cx.notify();
            return;
        }
        let Some(school) = self.school.clone() else {
            return;
        };
        let Some(session) = self.session.clone() else {
            return;
        };
        let kind = self.kind;
        self.busy = true;
        self.status = "正在读取实验班...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    school.test_classes(&session.student, &session.token, kind, &class_id)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(classes) => {
                        let test_id = classes
                            .iter()
                            .find(|item| !item.full && !item.conflict)
                            .map(|item| item.id.clone())
                            .unwrap_or_default();
                        this.test_choices = classes;
                        this.confirm = Some(ConfirmAction::Add {
                            class_id,
                            title,
                            test_id,
                        });
                    }
                    Err(err) => this.status = err.into(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn confirm_bar(&self, action: ConfirmAction, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase();
        let text = match &action {
            ConfirmAction::Add { title, .. } => format!("确认{} {title}?", phase.choose_label()),
            ConfirmAction::Delete { title, .. } => format!("确认{} {title}?", phase.drop_label()),
        };
        let tests = if let ConfirmAction::Add { .. } = &action {
            self.test_choices.clone()
        } else {
            Vec::new()
        };
        let mut tests_row = div().flex().flex_wrap().gap_2();
        for class in &tests {
            let selected = matches!(
                &action,
                ConfirmAction::Add { test_id, .. } if *test_id == class.id
            );
            let label = format!(
                "{} {} {}",
                class.course_index,
                class.teacher,
                if class.full { "已满" } else { "可选" }
            );
            let class_id = class.id.clone();
            let mut button = Button::new(SharedString::from(format!("test-{class_id}")))
                .small()
                .label(label)
                .disabled(class.full || class.conflict)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(ConfirmAction::Add { test_id, .. }) = this.confirm.as_mut() {
                        *test_id = class_id.clone();
                        cx.notify();
                    }
                }));
            if selected {
                button = button.primary();
            }
            tests_row = tests_row.child(button);
        }
        div().absolute().bottom_4().left_4().right_4().child(
            GroupBox::new().fill().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(!tests.is_empty(), |this| this.child(tests_row))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().flex_1().child(text))
                            .child(
                                Button::new("confirm-ok")
                                    .primary()
                                    .label("确认")
                                    .on_click(cx.listener(|this, _, _, cx| this.run_confirm(cx))),
                            )
                            .child(
                                Button::new("confirm-cancel")
                                    .label("取消")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm = None;
                                        this.test_choices.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            ),
        )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(next) = self.pending_size.take() {
            window.resize(next);
        }
        if self.page == Page::Shell {
            self.sync_filters(window, cx);
        }
        let body = match self.page {
            Page::Boot => self.boot_page().into_any_element(),
            Page::Login => self.login_page(cx).into_any_element(),
            Page::Shell => self.shell(cx).into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new())
            .child(body)
    }
}

pub fn run() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        theme::apply_dracula(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(280.)), cx)),
            ..TitleBar::window_options()
        };
        open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let mut view = AppView::new(window, cx);
                view.start_boot(cx);
                view
            })
        })
        .detach_and_log_err(cx);
    });
}

fn metric_card(label: &'static str, value: &str, color: u32) -> impl IntoElement {
    GroupBox::new().fill().w(px(180.)).child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(rgb(HINT)).child(label))
            .child(
                div()
                    .text_xl()
                    .text_color(rgb(color))
                    .child(value.to_string()),
            ),
    )
}

fn conflict_list(desc: &str) -> impl IntoElement {
    let items = conflict_items(desc);
    let mut list = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(rgb(RED)).child("冲突"));
    for item in items {
        list = list.child(
            div()
                .pl_3()
                .text_color(rgb(RED))
                .child(format!("•  {item}")),
        );
    }
    list
}

fn conflict_items(desc: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = desc;
    while let Some(start) = rest.find('[') {
        rest = &rest[start..];
        let Some((name, after_name)) = take_bracket(rest) else {
            break;
        };
        let Some((index, after_index)) = take_bracket(after_name) else {
            rest = after_name;
            continue;
        };
        let after_index = after_index.trim_start();
        let after_label = after_index
            .strip_prefix("上课时间")
            .unwrap_or(after_index)
            .trim_start();
        if let Some((time, after_time)) = take_bracket(after_label) {
            items.push(format!("{name}  {index}  {time}"));
            rest = after_time;
        } else {
            items.push(format!("{name}  {index}"));
            rest = after_index;
        }
    }
    if items.is_empty() {
        let text = desc.trim().trim_end_matches("冲突").trim();
        if !text.is_empty() {
            items.push(text.to_string());
        }
    }
    items
}

fn take_bracket(input: &str) -> Option<(&str, &str)> {
    let input = input.strip_prefix('[')?;
    let end = input.find(']')?;
    Some((&input[..end], &input[end + 1..]))
}

fn course_cache_key(student: &str, batch: &str, query: &CourseQuery) -> String {
    format!(
        "courses:{student}:{batch}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        query.kind.code(),
        query.page,
        query.keyword,
        query.teacher,
        query.week,
        query.weekday,
        query.section,
        query.conflict,
        query.capacity,
        query.nature,
        query.category,
        query.public_category,
        query.grade,
        query.college,
        query.major,
        query.retake_type,
        query.department
    )
}

fn fill_slot_details(slots: &mut [TimetableSlot], selected: &[VolunteerItem]) {
    for slot in slots {
        if let Some(item) = selected
            .iter()
            .find(|item| item.teaching_class_id == slot.teaching_class_id)
        {
            if slot.teacher.is_empty() {
                slot.teacher = item.teacher.clone();
            }
            if slot.place.is_empty() {
                slot.place = item.place.clone();
            }
        }
    }
}

fn slot_has_week(slot: &TimetableSlot, week: u32) -> bool {
    if week == 0 {
        return true;
    }
    let index = week.saturating_sub(1) as usize;
    slot.week
        .chars()
        .nth(index)
        .map(|flag| flag == '1')
        .unwrap_or(true)
}

fn slot_color(index: usize) -> u32 {
    const COLORS: [u32; 5] = [PURPLE, CYAN, GREEN, ORANGE, 0xff79c6];
    COLORS[index % COLORS.len()]
}

fn slot_detail(slot: &TimetableSlot) -> impl IntoElement {
    GroupBox::new().fill().child(
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_color(rgb(TEXT))
                    .child(format!("[{}] {}", slot.course_number, slot.course_name)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(!slot.course_index.is_empty(), |this| {
                        this.child(Tag::secondary().child(format!("课序号 {}", slot.course_index)))
                    })
                    .when(!slot.week_name.is_empty(), |this| {
                        this.child(Tag::info().child(slot.week_name.clone()))
                    })
                    .when(slot.begin_section > 0, |this| {
                        this.child(
                            Tag::warning()
                                .outline()
                                .child(format!("{}-{}节", slot.begin_section, slot.end_section)),
                        )
                    }),
            )
            .child(div().text_color(rgb(TEXT)).child(format!(
                "{}  {}",
                empty_dash(&slot.teacher),
                empty_dash(&slot.place)
            )))
            .when(!slot.start_time.is_empty(), |this| {
                this.child(
                    div()
                        .text_color(rgb(HINT))
                        .child(format!("{} - {}", slot.start_time, slot.end_time)),
                )
            })
            .child(div().text_color(rgb(HINT)).child(format!(
                "教学班编号 {}",
                empty_dash(&slot.teaching_class_id)
            ))),
    )
}

fn filter_row(label: &'static str, chips: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap_3()
        .child(div().w(px(56.)).pt_1().text_color(rgb(HINT)).child(label))
        .child(div().flex_1().min_w_0().child(chips))
}

fn time_summary(query: &CourseQuery) -> String {
    let week = if query.week == 0 {
        "全部周".to_string()
    } else {
        format!("第{}周", query.week)
    };
    let day = if query.weekday.is_empty() {
        "全部星期".to_string()
    } else {
        query.weekday.clone()
    };
    let section = if query.section.is_empty() {
        "全部节次".to_string()
    } else {
        format!("第{}节", query.section)
    };
    format!("{week}  {day}  {section}")
}

fn empty_dash(value: &str) -> String {
    if value.trim().is_empty() {
        "-".to_string()
    } else {
        value.to_string()
    }
}

fn empty_card(text: &'static str) -> impl IntoElement {
    GroupBox::new()
        .outline()
        .child(div().text_color(rgb(HINT)).child(text))
}

fn clock_label() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() + 8 * 3600)
        .unwrap_or(0);
    let hours = (secs / 3600) % 24;
    let minutes = (secs / 60) % 60;
    let seconds = secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

fn empty_zero(value: &str) -> &str {
    if value.is_empty() { "0" } else { value }
}

fn subscribe_filter(cx: &mut Context<AppView>, select: &FilterSelect, field: FilterField) {
    cx.subscribe(
        select,
        move |this, _, event: &SelectEvent<SearchableVec<FilterOption>>, cx| {
            if let SelectEvent::Confirm(Some(code)) = event {
                this.apply_filter(field, code.clone(), cx);
            }
        },
    )
    .detach();
}

pub(crate) fn filter_select(
    options: Vec<FilterOption>,
    selected: &str,
    searchable: bool,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> FilterSelect {
    let index = options
        .iter()
        .position(|item| item.code == selected)
        .unwrap_or(0);
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(options),
            Some(IndexPath::new(index)),
            window,
            cx,
        )
        .searchable(searchable)
    })
}

pub(crate) fn filter_box(
    select: &FilterSelect,
    prefix: &'static str,
    width: f32,
) -> impl IntoElement {
    div()
        .w(px(width))
        .child(Select::new(select).title_prefix(prefix).placeholder("全部"))
}

fn set_filter_items(
    select: &FilterSelect,
    items: Vec<FilterOption>,
    selected: &str,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    select.update(cx, |state, cx| {
        state.set_items(SearchableVec::new(items), window, cx);
        state.set_selected_value(&selected.to_string(), window, cx);
    });
}

fn set_filter_value(
    select: &FilterSelect,
    selected: &str,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    select.update(cx, |state, cx| {
        state.set_selected_value(&selected.to_string(), window, cx);
    });
}

fn option(code: &str, label: &str) -> FilterOption {
    FilterOption {
        code: code.to_string(),
        label: label.to_string(),
    }
}

fn all_option(label: &str) -> Vec<FilterOption> {
    vec![option("", label)]
}

fn capacity_options() -> Vec<FilterOption> {
    vec![
        option("1", "已满"),
        option("0", "未满"),
        option("2", "全部"),
    ]
}

fn conflict_options() -> Vec<FilterOption> {
    vec![
        option("2", "全部"),
        option("1", "冲突"),
        option("0", "不冲突"),
    ]
}

fn nature_options() -> Vec<FilterOption> {
    vec![
        option("", "全部"),
        option("1", "必修课"),
        option("2", "选修课"),
    ]
}

fn category_options() -> Vec<FilterOption> {
    vec![
        option("", "全部"),
        option("1", "公共必修课程"),
        option("2", "博雅教育课程"),
        option("3", "自主发展课程"),
        option("5", "专业基础课程"),
        option("6", "专业主干课程"),
        option("7", "学科基础课程"),
        option("8", "教师教育课程"),
    ]
}

fn public_category_options() -> Vec<FilterOption> {
    vec![
        option("", "全部"),
        option("01", "人文与社会"),
        option("02", "科技与社会\\科技与自然"),
        option("03", "艺术与人生\\艺术与审美"),
        option("06", "创新与创业"),
        option("08", "国际视野与文明互鉴"),
        option("09", "身心健康与生命关怀"),
        option("10", "数理基础与科学技术"),
        option("11", "人文经典与社会研究"),
        option("12", "艺术鉴赏与审美体验"),
        option("13", "文化根脉与家国情怀"),
    ]
}

fn retake_options() -> Vec<FilterOption> {
    vec![
        option("", "全部"),
        option("1", "缓考首修"),
        option("2", "重修"),
    ]
}

fn department_options() -> Vec<FilterOption> {
    let mut items = all_option("全部");
    items.extend([
        option("01", "文学院"),
        option("02", "历史文博学院"),
        option("03", "公共管理学院"),
        option("100193", "美育中心"),
        option("04", "教育科学学院"),
        option("05", "外国语学院"),
        option("06", "数学科学学院"),
        option("07", "物理科学与技术学院"),
        option("08", "化学与材料科学学院"),
        option("09", "生命科学学院"),
        option("10", "地理科学学院"),
        option("11", "音乐学院"),
        option("12", "美术学院"),
        option("13", "体育科学学院"),
        option("14", "新闻与传播学院"),
        option("15", "商学院"),
        option("16", "金陵女子学院"),
        option("17", "法学院"),
        option("18", "心理学院"),
        option("19", "计算机与电子信息学院"),
        option("20", "能源科学与工程学院"),
        option("21", "电气与自动化工程学院"),
        option("22", "教师教育学院"),
        option("23", "强化培养学院"),
        option("24", "国际文化教育学院"),
        option("25", "马克思主义学院"),
        option("26", "环境学院"),
        option("27", "海洋科学与工程学院"),
        option("28", "食品与制药工程学院"),
        option("100811", "麦考瑞大学联合学院"),
        option("90", "学生工作处"),
        option("91", "人民武装部"),
        option("100", "大学外语教学部"),
        option("102", "大学计算机教学部"),
        option("103", "大学数学教学部"),
        option("00", "教务处"),
    ]);
    items
}

fn cascade_options(items: &[CascadeOption]) -> Vec<FilterOption> {
    let mut options = all_option("全部");
    options.extend(items.iter().map(|item| option(&item.code, &item.name)));
    options
}

fn major_options(items: &[MajorOption], grade: &str, college: &str) -> Vec<FilterOption> {
    let mut options = all_option("全部");
    if grade.is_empty() || college.is_empty() {
        return options;
    }
    options.extend(
        items
            .iter()
            .filter(|item| item.grade == grade && item.college == college)
            .map(|item| option(&item.code, &item.name)),
    );
    options
}
