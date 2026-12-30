use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{COOKIE, HeaderMap, HeaderValue, SET_COOKIE, USER_AGENT};
use serde_json::Value;

use crate::auth::{des, ocr};
use crate::phase::SelectPhase;

const BASE: &str = "https://xsxk.nnu.edu.cn/xsxkapp";
const PAGE_SIZE: u32 = 10;
static PROBE: OnceLock<Client> = OnceLock::new();

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct BatchView {
    pub name: String,
    pub type_code: String,
    pub type_name: String,
    pub begin_time: String,
    pub end_time: String,
    pub current_time: String,
    pub can_select: bool,
}

#[derive(Clone, Default)]
struct CookieJar {
    pairs: Arc<Mutex<BTreeMap<String, String>>>,
}

impl CookieJar {
    fn header(&self) -> String {
        let pairs = self.pairs.lock().unwrap_or_else(|err| err.into_inner());
        pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn absorb(&self, response: &Response) {
        let mut pairs = self.pairs.lock().unwrap_or_else(|err| err.into_inner());
        for value in response.headers().get_all(SET_COOKIE) {
            let Ok(text) = value.to_str() else {
                continue;
            };
            let Some(pair) = text.split(';').next() else {
                continue;
            };
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            pairs.insert(name.to_string(), value.trim().to_string());
        }
    }

    fn import(&self, header: &str) {
        let mut pairs = self.pairs.lock().unwrap_or_else(|err| err.into_inner());
        pairs.clear();
        for part in header.split(';') {
            let Some((name, value)) = part.trim().split_once('=') else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            pairs.insert(name.to_string(), value.trim().to_string());
        }
    }

    fn clear(&self) {
        self.pairs
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
    }
}

#[derive(Clone)]
pub struct School {
    http: Client,
    jar: CookieJar,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub token: String,
    pub student: Student,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Student {
    pub name: String,
    pub number: String,
    pub college: String,
    pub department: String,
    pub grade: String,
    pub batch_name: String,
    pub batch_code: String,
    pub batch_type: String,
    pub type_code: String,
    pub type_name: String,
    pub campus: String,
    pub campus_name: String,
    pub strategy: String,
    pub can_select: bool,
    pub display_sport: bool,
    pub display_minor: bool,
    pub display_micro: bool,
    pub term_label: String,
    pub begin_time: String,
    pub end_time: String,
    pub current_time: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CourseKind {
    #[default]
    Recommend,
    Program,
    UnProgram,
    Public,
    Retake,
    Sport,
    Minor,
    Micro,
    School,
}

impl CourseKind {
    pub const ALL: [CourseKind; 9] = [
        CourseKind::Recommend,
        CourseKind::Program,
        CourseKind::UnProgram,
        CourseKind::Public,
        CourseKind::Retake,
        CourseKind::Sport,
        CourseKind::Minor,
        CourseKind::Micro,
        CourseKind::School,
    ];

    pub fn code(self) -> &'static str {
        match self {
            CourseKind::Recommend => "TJKC",
            CourseKind::Program => "FANKC",
            CourseKind::UnProgram => "FAWKC",
            CourseKind::Public => "XGXK",
            CourseKind::Retake => "CXKC",
            CourseKind::Sport => "TYKC",
            CourseKind::Minor => "FXKC",
            CourseKind::Micro => "WZYKC",
            CourseKind::School => "QXKC",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CourseKind::Recommend => "系统推荐课程",
            CourseKind::Program => "跨年级选课",
            CourseKind::UnProgram => "跨专业选课",
            CourseKind::Public => "博雅教育课程",
            CourseKind::Retake => "重修课程",
            CourseKind::Sport => "体育课程",
            CourseKind::Minor => "辅修课程",
            CourseKind::Micro => "微专业课程",
            CourseKind::School => "全校课程查询",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            CourseKind::Recommend => "推荐",
            CourseKind::Program => "年级",
            CourseKind::UnProgram => "专业",
            CourseKind::Public => "博雅",
            CourseKind::Retake => "重修",
            CourseKind::Sport => "体育",
            CourseKind::Minor => "辅修",
            CourseKind::Micro => "微专业",
            CourseKind::School => "全校",
        }
    }

    pub fn enabled(self) -> bool {
        true
    }

    pub fn visible(self, student: &Student) -> bool {
        match self {
            CourseKind::Sport => student.display_sport,
            CourseKind::Minor => student.display_minor,
            CourseKind::Micro => student.display_micro,
            _ => true,
        }
    }

    pub fn query_major(self) -> &'static str {
        if matches!(self, CourseKind::Minor | CourseKind::Micro) {
            "0"
        } else {
            "1"
        }
    }

    pub fn add_major(self, phase: SelectPhase) -> &'static str {
        if phase == SelectPhase::Direct {
            "1"
        } else {
            self.query_major()
        }
    }

    pub fn class_rows(self) -> bool {
        matches!(self, CourseKind::Public | CourseKind::School)
    }

    pub fn can_add(self) -> bool {
        !matches!(self, CourseKind::School)
    }

    fn endpoint(self) -> &'static str {
        match self {
            CourseKind::Recommend => "recommendedCourse.do",
            CourseKind::Public => "publicCourse.do",
            CourseKind::School => "queryCourse.do",
            _ => "programCourse.do",
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CourseQuery {
    pub kind: CourseKind,
    pub page: u32,
    pub keyword: String,
    pub teacher: String,
    pub week: u32,
    pub weekday: String,
    pub section: String,
    pub term: String,
    pub conflict: String,
    pub capacity: String,
    pub nature: String,
    pub category: String,
    pub public_category: String,
    pub grade: String,
    pub college: String,
    pub major: String,
    pub retake_type: String,
    pub department: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CascadeOption {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MajorOption {
    pub grade: String,
    pub college: String,
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CascadeCatalog {
    pub grades: Vec<CascadeOption>,
    pub colleges: Vec<CascadeOption>,
    pub majors: Vec<MajorOption>,
}

impl serde::Serialize for CourseKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> serde::Deserialize<'de> for CourseKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(match code.as_str() {
            "FANKC" => CourseKind::Program,
            "FAWKC" => CourseKind::UnProgram,
            "XGXK" => CourseKind::Public,
            "CXKC" => CourseKind::Retake,
            "TYKC" => CourseKind::Sport,
            "FXKC" => CourseKind::Minor,
            "WZYKC" => CourseKind::Micro,
            "QXKC" => CourseKind::School,
            _ => CourseKind::Recommend,
        })
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CoursePage {
    pub total: u32,
    pub page: u32,
    pub courses: Vec<Course>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Course {
    pub number: String,
    pub name: String,
    pub class_count: String,
    pub category: String,
    pub nature: String,
    pub department: String,
    pub credit: String,
    pub selected: bool,
    pub classes: Vec<TeachingClass>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TeachingClass {
    pub id: String,
    pub course_number: String,
    pub course_name: String,
    pub course_index: String,
    pub teacher: String,
    pub place: String,
    pub capacity: String,
    pub first_volunteer: String,
    pub selected_count: String,
    pub credit: String,
    pub conflict: bool,
    pub conflict_desc: String,
    pub chosen: bool,
    pub volunteer: String,
    pub can_operate: bool,
    pub school_term: String,
    #[serde(default)]
    pub has_test: bool,
    #[serde(default)]
    pub is_test: bool,
    #[serde(default)]
    pub full: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct VolunteerItem {
    pub course_number: String,
    pub course_name: String,
    pub course_index: String,
    pub teacher: String,
    pub place: String,
    pub volunteer: String,
    pub teaching_class_id: String,
    pub department: String,
    pub credit: String,
    pub nature: String,
    pub category: String,
    pub capacity: String,
    pub first_volunteer: String,
    pub campus: String,
    #[serde(default)]
    pub is_test: bool,
    #[serde(default)]
    pub has_test: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct UnsuccessfulItem {
    pub date: String,
    pub course_name: String,
    pub course_index: String,
    pub teacher: String,
    pub result: String,
    pub teaching_class_id: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TimetableSlot {
    pub teaching_class_id: String,
    pub course_number: String,
    pub course_name: String,
    pub course_index: String,
    pub teacher: String,
    pub place: String,
    pub week_name: String,
    pub week: String,
    pub day: u32,
    pub begin_section: u32,
    pub end_section: u32,
    pub start_time: String,
    pub end_time: String,
    pub school_term: String,
}

#[derive(Clone, Debug)]
pub struct Captcha {
    pub token: String,
    pub image: Vec<u8>,
    pub text: String,
}

struct OperateSettle<'a> {
    teaching_class_id: &'a str,
    add: bool,
    value: &'a Value,
    ok: &'a str,
    quick: bool,
}

impl School {
    pub fn new() -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            ),
        );
        let http = Client::builder()
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|err| format!("创建选课客户端失败: {err}"))?;
        let school = Self {
            http,
            jar: CookieJar::default(),
        };
        school.open_index()?;
        Ok(school)
    }

    pub fn cookie_header(&self) -> String {
        self.jar.header()
    }

    fn send(&self, mut request: RequestBuilder) -> Result<Response, reqwest::Error> {
        let cookies = self.jar.header();
        if !cookies.is_empty()
            && let Ok(value) = HeaderValue::from_str(&cookies)
        {
            request = request.header(COOKIE, value);
        }
        let response = request.send()?;
        self.jar.absorb(&response);
        Ok(response)
    }

    pub fn open_index(&self) -> Result<(), String> {
        self.send(
            self.http
                .get(format!("{BASE}/sys/xsxkapp/*default/index.do")),
        )
        .and_then(|response| response.error_for_status())
        .map(|_| ())
        .map_err(|err| format!("打开选课首页失败: {err}"))
    }

    pub fn captcha(&self) -> Result<Captcha, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/student/4/vcode.do?timestamp={}",
            now_ms()
        );
        let value = self.get_json(&url, None)?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"]
                .as_str()
                .unwrap_or("获取验证码失败")
                .to_string());
        }
        let token = value["data"]["token"]
            .as_str()
            .ok_or("验证码没有 token")?
            .to_string();
        let image = self
            .send(self.http.get(format!(
                "{BASE}/sys/xsxkapp/student/vcode/image.do?vtoken={token}"
            )))
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.bytes())
            .map(|bytes| bytes.to_vec())
            .map_err(|err| format!("下载验证码失败: {err}"))?;
        let text = ocr::recognize(&image)?;
        Ok(Captcha { token, image, text })
    }

    pub fn login(&self, username: &str, password: &str) -> Result<Session, String> {
        self.login_inner(username, password, false)
    }

    pub fn login_saved(&self, username: &str, encrypted_password: &str) -> Result<Session, String> {
        self.login_inner(username, encrypted_password, true)
    }

    pub fn refresh_student(&self, session: &mut Session) -> Result<(), String> {
        let mut student = self.student(&session.student.number, &session.token)?;
        if crate::store::batch_missing(&student) {
            crate::store::keep_batch(&mut student, &session.student);
        }
        self.apply_cached_batch(&mut student);
        session.student = student;
        Ok(())
    }

    pub fn restore(&self, username: &str, token: &str, cookies: &str) -> Result<Session, String> {
        if username.trim().is_empty() || token.trim().is_empty() || cookies.trim().is_empty() {
            return Err("保存的登录信息不足".to_string());
        }
        self.jar.import(cookies);
        let mut student = self.student(username.trim(), token.trim())?;
        self.apply_cached_batch(&mut student);
        self.enter_elective(&student, token.trim())?;
        Ok(Session {
            token: token.trim().to_string(),
            student,
        })
    }

    fn login_inner(
        &self,
        username: &str,
        password: &str,
        already_encrypted: bool,
    ) -> Result<Session, String> {
        self.jar.clear();
        self.open_index()?;
        let mut last = "登录失败".to_string();
        for _ in 0..6 {
            let captcha = self.captcha()?;
            match self.submit(username, password, &captcha, already_encrypted) {
                Ok(session) => return Ok(session),
                Err(err) if err == "验证码不正确" || err.contains("登录响应无法解析") =>
                {
                    last = err;
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(last)
    }

    fn submit(
        &self,
        username: &str,
        password: &str,
        captcha: &Captcha,
        already_encrypted: bool,
    ) -> Result<Session, String> {
        let login_pwd = if already_encrypted {
            password.to_string()
        } else {
            des::encrypt_password(password)
        };
        let url = format!(
            "{BASE}/sys/xsxkapp/student/check/login.do?timestrap={}",
            now_ms()
        );
        let response = self
            .send(self.http.get(url).query(&[
                ("loginName", username),
                ("loginPwd", login_pwd.as_str()),
                ("verifyCode", captcha.text.as_str()),
                ("vtoken", captcha.token.as_str()),
            ]))
            .map_err(|err| format!("登录请求失败: {err}"))?;
        let value: Value = response
            .json()
            .map_err(|err| format!("登录响应无法解析: {err}"))?;
        match value["code"].as_str() {
            Some("1") => {}
            Some("2") => return Err("用户名或密码不正确".to_string()),
            Some("3") => return Err("验证码不正确".to_string()),
            Some("4") => return Err("在线人数超过上限".to_string()),
            Some("6") => return Err("账户不可用, 请先激活".to_string()),
            _ => {
                return Err(value["msg"]
                    .as_str()
                    .unwrap_or("登录失败, 请稍后再试")
                    .to_string());
            }
        }
        let number = value["data"]["number"]
            .as_str()
            .ok_or("登录成功但没有学号")?
            .to_string();
        let token = value["data"]["token"]
            .as_str()
            .ok_or("登录成功但没有 token")?
            .to_string();
        let mut student = self.student(&number, &token)?;
        self.apply_cached_batch(&mut student);
        self.enter_elective(&student, &token)?;
        Ok(Session { token, student })
    }

    pub fn student(&self, number: &str, token: &str) -> Result<Student, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/student/{number}.do?timestamp={}",
            now_ms()
        );
        let value = self.get_json(&url, Some(token))?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"].as_str().unwrap_or("读取学籍失败").to_string());
        }
        let data = &value["data"];
        let batches = data["electiveBatchList"].as_array();
        let batch = batches.and_then(|items| items.first());
        let campus = scalar(data, "campus");
        let campus_name = campus_label(&campus, data);
        let batch_name = batch.map(|item| text(item, "name")).unwrap_or_default();
        let term_label = term_label(batch, &batch_name, &campus_name);
        let mut student = Student {
            name: text(data, "name"),
            number: first_text(data, &["number", "code"]),
            college: text(data, "collegeName"),
            department: text(data, "departmentName"),
            grade: text(data, "grade"),
            batch_name,
            batch_code: batch.map(|item| scalar(item, "code")).unwrap_or_default(),
            batch_type: batch
                .map(|item| text(item, "batchType"))
                .unwrap_or_default(),
            type_code: batch
                .map(|item| first_text(item, &["typeCode", "xklclx"]))
                .unwrap_or_default(),
            type_name: batch.map(|item| text(item, "typeName")).unwrap_or_default(),
            campus,
            campus_name,
            strategy: batch
                .map(|item| text(item, "tacticName"))
                .unwrap_or_default(),
            can_select: batch
                .map(|item| {
                    scalar(item, "canSelect") == "1" || scalar(item, "canSelectCurrent") == "1"
                })
                .unwrap_or(false),
            display_sport: display_on(batch, "displayTYKC"),
            display_minor: display_on(batch, "displayFX") || display_on(batch, "displayFXKC"),
            display_micro: display_on(batch, "displayWZYKC"),
            term_label,
            begin_time: batch
                .map(|item| first_text(item, &["beginTime", "startTime"]))
                .unwrap_or_default(),
            end_time: batch
                .map(|item| first_text(item, &["endTime"]))
                .unwrap_or_default(),
            current_time: batch
                .map(|item| first_text(item, &["currentTime", "nowTime", "sysTime"]))
                .unwrap_or_default(),
        };
        self.apply_cached_batch(&mut student);
        Ok(student)
    }

    pub fn keepalive(&self, student: &Student, token: &str) -> Result<(), String> {
        let query = CourseQuery {
            kind: CourseKind::Recommend,
            page: 0,
            conflict: "2".to_string(),
            capacity: "2".to_string(),
            ..CourseQuery::default()
        };
        self.courses(student, token, &query).map(|_| ())
    }

    pub fn school_clock(
        &self,
        student: &Student,
        _token: &str,
    ) -> Result<(String, String), String> {
        if !student.current_time.trim().is_empty() {
            return Ok((student.current_time.clone(), student.begin_time.clone()));
        }
        self.batch_clock()
    }

    pub fn apply_cached_batch(&self, student: &mut Student) {
        if let Some(cached) = crate::store::cached_student()
            && crate::store::batch_missing(student)
            && !crate::store::batch_missing(&cached)
        {
            crate::store::keep_batch(student, &cached);
        }
        if crate::store::batch_missing(student)
            && let Ok(batch) = probe_batch().map(|item| item.0)
        {
            fill_student_batch(student, &batch);
        }
    }

    pub fn batch_clock(&self) -> Result<(String, String), String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/batch.do?timestamp={}",
            now_ms()
        );
        let value = self.get_json(&url, None)?;
        let batch = first_batch(&value);
        let current = batch
            .map(|item| first_text(item, &["currentTime", "nowTime", "sysTime"]))
            .filter(|item| !item.is_empty())
            .or_else(|| {
                let text = first_text(&value, &["currentTime", "nowTime", "sysTime"]);
                if text.is_empty() { None } else { Some(text) }
            })
            .ok_or_else(|| "选课系统没有返回当前时间".to_string())?;
        let begin = batch
            .map(|item| first_text(item, &["beginTime", "startTime"]))
            .unwrap_or_default();
        Ok((current, begin))
    }

    pub fn fire_add(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
        test_teaching_class_id: Option<&str>,
    ) -> Result<(), String> {
        let phase = crate::phase::SelectPhase::of(student);
        let add = add_payload(
            student,
            kind,
            teaching_class_id,
            phase,
            (phase == crate::phase::SelectPhase::Preselect).then_some("1"),
            test_teaching_class_id,
        );
        let value = self.submit_json(
            self.http
                .post(format!("{BASE}/sys/xsxkapp/elective/volunteer.do"))
                .timeout(Duration::from_secs(3))
                .header("token", token)
                .form(&[("addParam", add.to_string())]),
            "提交选课失败",
        )?;
        self.fire_result(&value, true)
    }

    pub fn fire_drop(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
    ) -> Result<(), String> {
        let delete = serde_json::json!({
            "data": {
                "operationType": "2",
                "studentCode": student.number,
                "electiveBatchCode": student.batch_code,
                "teachingClassId": teaching_class_id,
                "isMajor": "1",
            }
        });
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/deleteVolunteer.do?timestamp={}",
            now_ms()
        );
        let value = self.submit_json(
            self.http
                .get(url)
                .timeout(Duration::from_secs(3))
                .header("token", token)
                .query(&[("deleteParam", delete.to_string())]),
            "退选失败",
        )?;
        self.fire_result(&value, false)
    }

    fn fire_result(&self, value: &Value, add: bool) -> Result<(), String> {
        let code = school_code(value);
        let msg = school_msg(value, "");
        if code == "1" {
            return Ok(());
        }
        if add && crate::api::already_held(&msg) {
            return Err(msg);
        }
        if !add && crate::api::already_dropped(&msg) {
            return Ok(());
        }
        Err(if msg.is_empty() {
            "提交已发出".to_string()
        } else {
            msg
        })
    }

    pub fn rush_drop(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
    ) -> Result<String, String> {
        let phase = crate::phase::SelectPhase::of(student);
        let delete = serde_json::json!({
            "data": {
                "operationType": "2",
                "studentCode": student.number,
                "electiveBatchCode": student.batch_code,
                "teachingClassId": teaching_class_id,
                "isMajor": "1",
            }
        });
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/deleteVolunteer.do?timestamp={}",
            now_ms()
        );
        let value = self.submit_json(
            self.http
                .get(url)
                .timeout(Duration::from_secs(3))
                .header("token", token)
                .query(&[("deleteParam", delete.to_string())]),
            "退选失败",
        )?;
        self.settle_operate(
            student,
            token,
            OperateSettle {
                teaching_class_id,
                add: false,
                value: &value,
                ok: phase.drop_ok(),
                quick: true,
            },
        )
    }

    fn enter_elective(&self, student: &Student, token: &str) -> Result<(), String> {
        let page = SelectPhase::of(student).entry_page();
        let url = format!("{BASE}/sys/xsxkapp/*default/{page}?token={token}");
        self.send(self.http.get(url).header("token", token))
            .and_then(|response| response.error_for_status())
            .map(|_| ())
            .map_err(|err| format!("进入选课页失败: {err}"))
    }

    pub fn courses(
        &self,
        student: &Student,
        token: &str,
        query: &CourseQuery,
    ) -> Result<CoursePage, String> {
        let mut data = serde_json::json!({
            "studentCode": student.number,
            "campus": student.campus,
            "electiveBatchCode": student.batch_code,
            "isMajor": query.kind.query_major(),
            "teachingClassType": query.kind.code(),
        });
        if query.kind != CourseKind::School {
            data["checkConflict"] = Value::String(if query.conflict.is_empty() {
                "2".to_string()
            } else {
                query.conflict.clone()
            });
            if SelectPhase::of(student) == SelectPhase::Direct {
                data["checkCapacity"] = Value::String(if query.capacity.is_empty() {
                    "2".to_string()
                } else {
                    query.capacity.clone()
                });
            }
        }
        data["queryContent"] = Value::String(query_content(query));
        let setting = serde_json::json!({
            "data": data,
            "pageSize": PAGE_SIZE.to_string(),
            "pageNumber": query.page.to_string(),
            "order": "",
        });
        let mut form = vec![("querySetting", setting.to_string())];
        if query.kind == CourseKind::School {
            form.push(("electiveBatchCode", student.batch_code.clone()));
        }
        let value = self
            .send(
                self.http
                    .post(format!(
                        "{BASE}/sys/xsxkapp/elective/{}",
                        query.kind.endpoint()
                    ))
                    .header("token", token)
                    .form(&form),
            )
            .and_then(|response| response.json::<Value>())
            .map_err(|err| format!("读取课程失败: {err}"))?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"].as_str().unwrap_or("读取课程失败").to_string());
        }
        let rows = value["dataList"]
            .as_array()
            .or_else(|| value["data"]["rows"].as_array())
            .cloned()
            .unwrap_or_default();
        let total = scalar_u32(&value, "totalCount").unwrap_or(rows.len() as u32);
        let courses = rows
            .iter()
            .map(|row| parse_course(row, query.kind.class_rows()))
            .collect();
        Ok(CoursePage {
            total,
            page: query.page,
            courses,
        })
    }

    pub fn all_courses(
        &self,
        student: &Student,
        token: &str,
        query: &CourseQuery,
    ) -> Result<CoursePage, String> {
        let mut query = query.clone();
        query.page = 0;
        let mut page = self.courses(student, token, &query)?;
        loop {
            if page.courses.len() as u32 >= page.total {
                break;
            }
            query.page += 1;
            let next = self.courses(student, token, &query)?;
            if next.courses.is_empty() {
                break;
            }
            let added = next.courses.len();
            page.courses.extend(next.courses);
            page.page = query.page;
            if added < PAGE_SIZE as usize {
                break;
            }
        }
        Ok(page)
    }

    pub fn volunteers(&self, student: &Student, token: &str) -> Result<Vec<VolunteerItem>, String> {
        self.volunteers_with(student, token, Duration::from_secs(6))
    }

    fn volunteers_with(
        &self,
        student: &Student,
        token: &str,
        timeout: Duration,
    ) -> Result<Vec<VolunteerItem>, String> {
        let mut items = Vec::new();
        items.extend(self.volunteer_list("volunteerResult.do", student, token, timeout)?);
        items.extend(self.volunteer_list("publicCourseResult.do", student, token, timeout)?);
        Ok(items)
    }

    pub fn course_results(
        &self,
        student: &Student,
        token: &str,
    ) -> Result<Vec<VolunteerItem>, String> {
        self.volunteer_list("courseResult.do", student, token, Duration::from_secs(6))
    }

    fn volunteer_list(
        &self,
        endpoint: &str,
        student: &Student,
        token: &str,
        timeout: Duration,
    ) -> Result<Vec<VolunteerItem>, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/{endpoint}?timestamp={}",
            now_ms()
        );
        let value = self.submit_json(
            self.http
                .get(url)
                .timeout(timeout)
                .header("token", token)
                .query(&[
                    ("studentCode", student.number.as_str()),
                    ("electiveBatchCode", student.batch_code.as_str()),
                ]),
            "读取已选志愿失败",
        )?;
        if school_code(&value) != "1" {
            return Err(school_msg(&value, "读取已选志愿失败"));
        }
        let rows = value["dataList"].as_array().cloned().unwrap_or_default();
        let mut items = Vec::new();
        for row in rows {
            items.extend(parse_volunteer_row(&row));
        }
        Ok(items)
    }

    pub fn unsuccessful(
        &self,
        student: &Student,
        token: &str,
    ) -> Result<Vec<UnsuccessfulItem>, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/unsuccessful.do?isRead=1&studentCode={}&electiveBatchCode={}&timestamp={}",
            student.number,
            student.batch_code,
            now_ms()
        );
        let value = self.get_json(&url, Some(token))?;
        if value["code"].as_str() != Some("1") {
            return Ok(Vec::new());
        }
        let rows = value["dataList"].as_array().cloned().unwrap_or_default();
        Ok(rows.iter().map(parse_unsuccessful).collect())
    }

    pub fn timetable(&self, student: &Student, token: &str) -> Result<Vec<TimetableSlot>, String> {
        self.timetable_list("teachingTime.do", student, token)
    }

    pub fn unarranged(&self, student: &Student, token: &str) -> Result<Vec<TimetableSlot>, String> {
        self.timetable_list("noArranged.do", student, token)
    }

    fn timetable_list(
        &self,
        endpoint: &str,
        student: &Student,
        token: &str,
    ) -> Result<Vec<TimetableSlot>, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/{endpoint}?timestamp={}",
            now_ms()
        );
        let value: Value = self
            .send(self.http.get(url).header("token", token).query(&[
                ("studentCode", student.number.as_str()),
                ("electiveBatchCode", student.batch_code.as_str()),
            ]))
            .and_then(|response| response.json())
            .map_err(|err| format!("读取课表失败: {err}"))?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"].as_str().unwrap_or("读取课表失败").to_string());
        }
        let rows = value["dataList"].as_array().cloned().unwrap_or_default();
        Ok(rows.iter().map(parse_slot).collect())
    }

    pub fn add_volunteer(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
        volunteer: &str,
        test_teaching_class_id: Option<&str>,
    ) -> Result<String, String> {
        let add = add_payload(
            student,
            kind,
            teaching_class_id,
            SelectPhase::Preselect,
            Some(volunteer),
            test_teaching_class_id,
        );
        let value = self.submit_json(
            self.http
                .post(format!("{BASE}/sys/xsxkapp/elective/volunteer.do"))
                .header("token", token)
                .form(&[("addParam", add.to_string())]),
            "提交志愿失败",
        )?;
        self.settle_operate(
            student,
            token,
            OperateSettle {
                teaching_class_id,
                add: true,
                value: &value,
                ok: SelectPhase::Preselect.choose_ok(),
                quick: false,
            },
        )
    }

    pub fn add_course(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
        test_teaching_class_id: Option<&str>,
        ok: &str,
    ) -> Result<String, String> {
        let add = add_payload(
            student,
            kind,
            teaching_class_id,
            SelectPhase::Direct,
            None,
            test_teaching_class_id,
        );
        let value = self.submit_json(
            self.http
                .post(format!("{BASE}/sys/xsxkapp/elective/volunteer.do"))
                .header("token", token)
                .form(&[("addParam", add.to_string())]),
            "提交选课失败",
        )?;
        self.settle_operate(
            student,
            token,
            OperateSettle {
                teaching_class_id,
                add: true,
                value: &value,
                ok,
                quick: false,
            },
        )
    }

    pub fn test_classes(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
    ) -> Result<Vec<TeachingClass>, String> {
        let value = self
            .send(
                self.http
                    .post(format!("{BASE}/sys/xsxkapp/elective/testCourse.do"))
                    .header("token", token)
                    .form(&[
                        ("jxbid", teaching_class_id.to_string()),
                        ("electiveBatchCode", student.batch_code.clone()),
                        ("studentCode", student.number.clone()),
                        (
                            "isMajor",
                            kind.add_major(SelectPhase::of(student)).to_string(),
                        ),
                        ("teachingClassType", kind.code().to_string()),
                        ("campus", student.campus.clone()),
                        ("checkCapacity", "0".to_string()),
                        ("checkConflict", "0".to_string()),
                    ]),
            )
            .and_then(|response| response.json::<Value>())
            .map_err(|err| format!("读取实验班失败: {err}"))?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"]
                .as_str()
                .unwrap_or("读取实验班失败")
                .to_string());
        }
        let rows = value["dataList"].as_array().cloned().unwrap_or_default();
        let mut classes = Vec::new();
        for row in rows {
            if let Some(list) = row["tcList"].as_array() {
                classes.extend(list.iter().map(parse_class));
            }
        }
        Ok(classes)
    }

    pub fn pick_test_class(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
    ) -> Result<Option<String>, String> {
        let classes = self.test_classes(student, token, kind, teaching_class_id)?;
        if classes.is_empty() {
            return Ok(None);
        }
        classes
            .into_iter()
            .find(|class| !class.full && !class.conflict)
            .map(|class| Some(class.id))
            .ok_or_else(|| "没有可选实验班".to_string())
    }

    pub fn delete_volunteer(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
        ok: &str,
    ) -> Result<String, String> {
        let delete = serde_json::json!({
            "data": {
                "operationType": "2",
                "studentCode": student.number,
                "electiveBatchCode": student.batch_code,
                "teachingClassId": teaching_class_id,
                "isMajor": "1",
            }
        });
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/deleteVolunteer.do?timestamp={}",
            now_ms()
        );
        let value = self.submit_json(
            self.http
                .get(url)
                .header("token", token)
                .query(&[("deleteParam", delete.to_string())]),
            "退选失败",
        )?;
        self.settle_operate(
            student,
            token,
            OperateSettle {
                teaching_class_id,
                add: false,
                value: &value,
                ok,
                quick: false,
            },
        )
    }

    pub fn cascade(&self, token: &str, kind: CourseKind) -> Result<CascadeCatalog, String> {
        let prefix = match kind {
            CourseKind::Minor => "fx",
            CourseKind::Micro => "wzy",
            _ => "zx",
        };
        let grades = self.cascade_map(token, prefix, "nj")?;
        let colleges = self.cascade_map(token, prefix, "yx")?;
        let majors = self.cascade_majors(token, prefix)?;
        Ok(CascadeCatalog {
            grades,
            colleges,
            majors,
        })
    }

    fn cascade_map(
        &self,
        token: &str,
        prefix: &str,
        kind: &str,
    ) -> Result<Vec<CascadeOption>, String> {
        let value = self.cascade_json(token, prefix, kind)?;
        let mut items = Vec::new();
        match value {
            Value::Object(map) => {
                for (code, name) in map {
                    let name = name.as_str().unwrap_or("").to_string();
                    if !code.is_empty() && !name.is_empty() {
                        items.push(CascadeOption { code, name });
                    }
                }
            }
            Value::Array(rows) => {
                for row in rows {
                    let code = first_text(
                        &row,
                        &["code", "ZXNJ", "ZXYX", "FXNJ", "FXYX", "WZYNJ", "WZYYX"],
                    );
                    let name = first_text(&row, &["name", "ZXNJ", "ZXYXMC", "FXYXMC", "WZYYXMC"]);
                    if !code.is_empty() {
                        items.push(CascadeOption {
                            name: if name.is_empty() { code.clone() } else { name },
                            code,
                        });
                    }
                }
            }
            _ => {}
        }
        if kind == "nj" {
            items.sort_by(|left, right| right.code.cmp(&left.code));
        }
        Ok(items)
    }

    fn cascade_majors(&self, token: &str, prefix: &str) -> Result<Vec<MajorOption>, String> {
        let value = self.cascade_json(token, prefix, "zy")?;
        let mut items = Vec::new();
        if let Value::Object(map) = value {
            for (_, row) in map {
                let grade = first_text(&row, &["ZXNJ", "FXNJ", "WZYNJ"]);
                let college = first_text(&row, &["ZXYX", "FXYX", "WZYYX"]);
                let code = first_text(&row, &["ZXZY", "FXZY", "WZYZY", "code"]);
                let name = first_text(&row, &["ZXZYMC", "FXZYMC", "WZYZYMC", "name"]);
                if !code.is_empty() {
                    items.push(MajorOption {
                        grade,
                        college,
                        name: if name.is_empty() { code.clone() } else { name },
                        code,
                    });
                }
            }
        }
        items.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(items)
    }

    fn cascade_json(&self, token: &str, prefix: &str, kind: &str) -> Result<Value, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/publicinfo/{prefix}/{kind}.do?timestamp={}",
            now_ms()
        );
        let value = self.get_json(&url, Some(token))?;
        if value["code"].as_str() != Some("1") {
            return Err(value["msg"]
                .as_str()
                .unwrap_or("读取年级院系专业失败")
                .to_string());
        }
        match &value["msg"] {
            Value::String(text) => {
                serde_json::from_str(text).map_err(|err| format!("年级院系专业数据无法解析: {err}"))
            }
            other => Ok(other.clone()),
        }
    }

    pub fn class_free(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
    ) -> Result<bool, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/elective/teachingclass/capacity.do?teachingClassId={teaching_class_id}&capacitySuffix=&xh={}&timestamp={}",
            student.number,
            now_ms()
        );
        let value = self.get_json(&url, Some(token))?;
        if school_code(&value) != "1" {
            return Err(school_msg(&value, "读取课容量失败"));
        }
        let data = if value["data"].is_object() {
            &value["data"]
        } else {
            &value
        };
        let Some(capacity) =
            scalar_u32(data, "classCapacity").or_else(|| scalar_u32(data, "capacity"))
        else {
            return Err("课容量字段缺失".to_string());
        };
        let selected = scalar_u32(data, "numberOfSelected")
            .or_else(|| scalar_u32(data, "selected"))
            .unwrap_or(0);
        Ok(selected < capacity)
    }

    pub fn can_choose(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
    ) -> Result<(), String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/util/canchoose.do?xh={}&jxbid={teaching_class_id}&xklcdm={}&timestamp={}",
            student.number,
            student.batch_code,
            now_ms()
        );
        let value = self.get_json(&url, Some(token))?;
        if school_code(&value) == "1" {
            Ok(())
        } else {
            Err(school_msg(&value, "当前不可选"))
        }
    }

    pub fn kernel_add(
        &self,
        student: &Student,
        token: &str,
        kind: CourseKind,
        teaching_class_id: &str,
        test_teaching_class_id: Option<&str>,
    ) -> Result<String, String> {
        let phase = crate::phase::SelectPhase::of(student);
        let add = add_payload(
            student,
            kind,
            teaching_class_id,
            phase,
            (phase == crate::phase::SelectPhase::Preselect).then_some("1"),
            test_teaching_class_id,
        );
        let value = self.submit_json(
            self.http
                .post(format!("{BASE}/sys/xsxkapp/elective/volunteer.do"))
                .header("token", token)
                .form(&[("addParam", add.to_string())]),
            "提交选课失败",
        )?;
        self.settle_operate(
            student,
            token,
            OperateSettle {
                teaching_class_id,
                add: true,
                value: &value,
                ok: phase.choose_ok(),
                quick: false,
            },
        )
    }

    pub fn online_users(&self) -> Result<String, String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/publicinfo/onlineUsers.do?timestamp={}",
            now_ms()
        );
        let value = self.get_json(&url, None)?;
        let count = first_text(&value, &["data", "onlineUsers", "count", "num"]);
        if count.is_empty() {
            Ok("--".to_string())
        } else {
            Ok(count)
        }
    }

    pub fn logout(&self, token: &str) -> Result<(), String> {
        let url = format!(
            "{BASE}/sys/xsxkapp/student/logout.do?timestamp={}",
            now_ms()
        );
        let _ = self.get_json(&url, Some(token));
        Ok(())
    }

    fn get_json(&self, url: &str, token: Option<&str>) -> Result<Value, String> {
        let mut request = self.http.get(url);
        if let Some(token) = token {
            request = request.header("token", token);
        }
        self.send(request)
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.json())
            .map_err(|err| format!("请求 {url} 失败: {err}"))
    }

    fn submit_json(&self, request: RequestBuilder, fail: &str) -> Result<Value, String> {
        let response = self.send(request).map_err(|err| format!("{fail}: {err}"))?;
        let text = response.text().map_err(|err| format!("{fail}: {err}"))?;
        serde_json::from_str::<Value>(&text).map_err(|_| {
            if text.trim().is_empty() {
                format!("{fail}: 空响应")
            } else {
                format!("{fail}: 响应不是 JSON")
            }
        })
    }

    pub fn holds_class(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
    ) -> Result<bool, String> {
        self.holds_class_timeout(student, token, teaching_class_id, Duration::from_secs(6))
    }

    pub fn holds_class_timeout(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
        timeout: Duration,
    ) -> Result<bool, String> {
        let items = match SelectPhase::of(student) {
            SelectPhase::Preselect => self.volunteers_with(student, token, timeout)?,
            SelectPhase::Direct => {
                self.volunteer_list("courseResult.do", student, token, timeout)?
            }
        };
        Ok(items.iter().any(|item| {
            !item.is_test
                && item
                    .teaching_class_id
                    .eq_ignore_ascii_case(teaching_class_id)
        }))
    }

    fn settle_operate(
        &self,
        student: &Student,
        token: &str,
        spec: OperateSettle<'_>,
    ) -> Result<String, String> {
        let code = school_code(spec.value);
        let msg = school_msg(spec.value, "");
        if code != "1" {
            if spec.add && crate::api::already_held(&msg) {
                if self.confirm_operate(student, token, spec.teaching_class_id, true, spec.quick) {
                    return Ok(spec.ok.to_string());
                }
                return Err("已选同课其他教学班, 请先退旧班".to_string());
            }
            if !spec.add && crate::api::already_dropped(&msg) {
                return Ok(spec.ok.to_string());
            }
            if self.confirm_operate(student, token, spec.teaching_class_id, spec.add, spec.quick) {
                return Ok(spec.ok.to_string());
            }
            return Err(if msg.is_empty() {
                "操作失败".to_string()
            } else {
                msg
            });
        }
        self.wait_status(
            student,
            token,
            spec.teaching_class_id,
            spec.add,
            spec.ok,
            spec.quick,
        )
    }

    fn wait_status(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
        add: bool,
        ok: &str,
        quick: bool,
    ) -> Result<String, String> {
        let budget = if quick {
            Duration::from_millis(1200)
        } else {
            Duration::from_secs(25)
        };
        let pause = if quick {
            Duration::from_millis(60)
        } else {
            Duration::from_millis(200)
        };
        let started = Instant::now();
        let mut polls = 0u32;
        let mut last_fail = String::new();
        while started.elapsed() < budget {
            polls += 1;
            match self.poll_status(student, token, quick) {
                Ok(StatusPoll::Done) => return Ok(ok.to_string()),
                Ok(StatusPoll::Failed(msg)) => {
                    if add && crate::api::already_held(&msg) {
                        if self.confirm_operate(student, token, teaching_class_id, true, quick) {
                            return Ok(ok.to_string());
                        }
                        return Err("已选同课其他教学班, 请先退旧班".to_string());
                    }
                    if !add && crate::api::already_dropped(&msg) {
                        return Ok(ok.to_string());
                    }
                    if self.confirm_operate(student, token, teaching_class_id, add, quick) {
                        return Ok(ok.to_string());
                    }
                    if crate::api::fatal(&msg) {
                        return Err(msg);
                    }
                    last_fail = msg;
                }
                Ok(StatusPoll::Pending) | Err(_) => {}
            }
            let confirm_now = if quick {
                polls == 4
            } else {
                polls.is_multiple_of(2)
            };
            if confirm_now && self.confirm_operate(student, token, teaching_class_id, add, quick) {
                return Ok(ok.to_string());
            }
            std::thread::sleep(pause);
        }
        if self.confirm_operate(student, token, teaching_class_id, add, quick) {
            return Ok(ok.to_string());
        }
        if last_fail.is_empty() {
            Err("处理中, 请稍后核对已选结果".to_string())
        } else {
            Err(last_fail)
        }
    }

    fn poll_status(
        &self,
        student: &Student,
        token: &str,
        quick: bool,
    ) -> Result<StatusPoll, String> {
        let timeout = if quick {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(6)
        };
        let value = self.submit_json(
            self.http
                .post(format!("{BASE}/sys/xsxkapp/elective/studentstatus.do"))
                .timeout(timeout)
                .header("token", token)
                .form(&[("studentCode", student.number.as_str())]),
            "查询处理进度失败",
        )?;
        match school_code(&value).as_str() {
            "1" => Ok(StatusPoll::Done),
            "-1" => Ok(StatusPoll::Failed(school_msg(&value, "操作失败"))),
            _ => Ok(StatusPoll::Pending),
        }
    }

    fn confirm_operate(
        &self,
        student: &Student,
        token: &str,
        teaching_class_id: &str,
        add: bool,
        quick: bool,
    ) -> bool {
        let timeout = if quick {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(6)
        };
        match self.holds_class_timeout(student, token, teaching_class_id, timeout) {
            Ok(held) if add => held,
            Ok(held) => !held,
            Err(_) => false,
        }
    }
}

enum StatusPoll {
    Done,
    Failed(String),
    Pending,
}

fn school_code(value: &Value) -> String {
    match value.get("code") {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(true)) => "1".to_string(),
        Some(Value::Bool(false)) => "0".to_string(),
        _ => String::new(),
    }
}

fn school_msg(value: &Value, fallback: &str) -> String {
    value
        .get("msg")
        .and_then(|item| item.as_str())
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn add_payload(
    student: &Student,
    kind: CourseKind,
    teaching_class_id: &str,
    phase: SelectPhase,
    volunteer: Option<&str>,
    test_teaching_class_id: Option<&str>,
) -> serde_json::Value {
    let mut data = serde_json::json!({
        "operationType": "1",
        "studentCode": student.number,
        "electiveBatchCode": student.batch_code,
        "teachingClassId": teaching_class_id,
        "isMajor": kind.add_major(phase),
        "campus": student.campus,
        "teachingClassType": kind.code(),
    });
    if let Some(volunteer) = volunteer {
        data["chooseVolunteer"] = serde_json::json!(volunteer);
    }
    if let Some(test_id) = test_teaching_class_id.filter(|item| !item.is_empty()) {
        data["testTeachingClassID"] = serde_json::json!(test_id);
    }
    serde_json::json!({ "data": data })
}

fn display_on(batch: Option<&Value>, key: &str) -> bool {
    !matches!(batch.map(|item| text(item, key)), Some(value) if value == "0")
}

fn query_content(query: &CourseQuery) -> String {
    let mut parts = Vec::new();
    match query.kind {
        CourseKind::Public => push_query(&mut parts, "XGXKLBDM", &query.public_category),
        CourseKind::School => {
            push_query(&mut parts, "KKDWDM", &query.department);
            push_query(&mut parts, "XGXKLBDM", &query.public_category);
        }
        _ => {
            push_query(&mut parts, "KCXZ", &query.nature);
            push_query(&mut parts, "KCLB", &query.category);
        }
    }
    match query.kind {
        CourseKind::UnProgram => {
            push_query(&mut parts, "ZXNJ", &query.grade);
            push_query(&mut parts, "ZXYX", &query.college);
            push_query(&mut parts, "ZXZY", &query.major);
        }
        CourseKind::Minor => {
            push_query(&mut parts, "FXNJ", &query.grade);
            push_query(&mut parts, "FXYX", &query.college);
            push_query(&mut parts, "FXZY", &query.major);
        }
        CourseKind::Micro => {
            push_query(&mut parts, "WZYNJ", &query.grade);
            push_query(&mut parts, "WZYYX", &query.college);
            push_query(&mut parts, "WZYZY", &query.major);
        }
        CourseKind::Retake => push_query(&mut parts, "CXCKLX", &query.retake_type),
        _ => {}
    }
    for text in [
        query.keyword.trim(),
        query.teacher.trim(),
        query.weekday.trim(),
    ] {
        if !text.is_empty() {
            parts.push(text.replace('\\', "\\\\").replace('"', "\\\""));
        }
    }
    parts.join(",")
}

fn push_query(parts: &mut Vec<String>, key: &str, value: &str) {
    if !value.is_empty() {
        parts.push(format!("{key}:{value}"));
    }
}

pub fn course_matches(course: &Course, query: &CourseQuery) -> bool {
    if !query.term.is_empty() {
        let term_ok = course.classes.iter().any(|class| {
            class.school_term.is_empty()
                || class.school_term.contains(&query.term)
                || query.term.contains(&class.school_term)
        }) || course.classes.is_empty();
        if !term_ok {
            return false;
        }
    }
    if query.week > 0
        && !course
            .classes
            .iter()
            .any(|class| place_has_week(&class.place, query.week))
    {
        return false;
    }
    if !query.weekday.is_empty()
        && !course
            .classes
            .iter()
            .any(|class| class.place.contains(&query.weekday))
    {
        return false;
    }
    if !query.section.is_empty()
        && !course
            .classes
            .iter()
            .any(|class| place_has_section(&class.place, &query.section))
    {
        return false;
    }
    true
}

fn place_has_section(place: &str, section: &str) -> bool {
    let Ok(want) = section.trim_end_matches('节').parse::<u32>() else {
        return place.contains(section);
    };
    for part in place.split_whitespace() {
        let digits = part.trim_start_matches('第').trim_end_matches('节');
        if let Some((start, end)) = digits.split_once('-') {
            if let (Ok(start), Ok(end)) = (start.parse::<u32>(), end.parse::<u32>())
                && want >= start
                && want <= end
            {
                return true;
            }
        } else if digits.parse::<u32>().ok() == Some(want) {
            return true;
        }
    }
    false
}

fn place_has_week(place: &str, week: u32) -> bool {
    if week == 0 {
        return true;
    }
    if let Some(range) = place.split_whitespace().find(|part| part.contains('周')) {
        let digits = range.trim_end_matches('周');
        if let Some((start, end)) = digits.split_once('-') {
            if let (Ok(start), Ok(end)) = (start.parse::<u32>(), end.parse::<u32>()) {
                return week >= start && week <= end;
            }
        } else if let Ok(only) = digits.parse::<u32>() {
            return week == only;
        }
    }
    true
}

fn course_category(row: &Value) -> String {
    first_text(
        row,
        &[
            "publicCourseTypeName2",
            "publicCourseTypeName",
            "typeName",
            "courseTypeName",
        ],
    )
}

fn parse_course(row: &Value, class_row: bool) -> Course {
    let mut classes = if class_row {
        vec![parse_class(row)]
    } else {
        row["tcList"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(parse_class)
            .collect()
    };
    let course_number = first_text(row, &["courseNumber", "KCH"]);
    let course_name = first_text(row, &["courseName", "KCM", "name"]);
    for class in &mut classes {
        if class.course_number.is_empty() {
            class.course_number = course_number.clone();
        }
        if class.course_name.is_empty() {
            class.course_name = course_name.clone();
        }
    }
    let class_count = if class_row {
        "1".to_string()
    } else {
        let count = first_text(row, &["number", "classCount"]);
        if count.is_empty() {
            classes.len().to_string()
        } else {
            count
        }
    };
    Course {
        number: first_text(row, &["courseNumber", "KCH"]),
        name: first_text(row, &["courseName", "KCM", "name"]),
        class_count,
        category: course_category(row),
        nature: first_text(row, &["courseNatureName", "KCXZ"]),
        department: first_text(row, &["departmentName", "KKDW"]),
        credit: number_text(row, "credit"),
        selected: row["selected"].as_bool().unwrap_or(false)
            || classes.iter().any(|item| item.chosen),
        classes,
        tags: course_tags(row),
    }
}

fn course_tags(row: &Value) -> Vec<String> {
    let raw = first_text(row, &["courseFlag", "courseFlagName", "tagName"]);
    let mut tags = Vec::new();
    for part in raw.split([',', '，', ';', '；', '|', '/', '\\']) {
        let tag = part.trim();
        if !tag.is_empty() && !tags.iter().any(|item| item == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

fn parse_volunteer_row(row: &Value) -> Vec<VolunteerItem> {
    let course_number = first_text(row, &["courseNumber", "KCH"]);
    let course_name = first_text(row, &["courseName", "KCM", "name"]);
    let credit = number_text(row, "credit");
    let campus = first_text(row, &["campusName"]);
    let category = course_category(row);
    let nature = first_text(row, &["courseNatureName", "KCXZ"]);
    let department = first_text(row, &["departmentName", "KKDW"]);
    if let Some(classes) = row["tcList"].as_array() {
        return classes
            .iter()
            .map(|item| VolunteerItem {
                course_number: first_text(item, &["courseNumber", "KCH"]).if_empty(&course_number),
                course_name: course_name.clone(),
                course_index: first_text(item, &["courseIndex", "KXH"]),
                teacher: clean_teacher(&first_text(item, &["teacherName", "SKJS"])),
                place: first_text(item, &["teachingPlace", "SKSJDD"]),
                volunteer: first_text(item, &["chooseVolunteer", "volunteerName", "zy"]),
                teaching_class_id: first_text(item, &["teachingClassID", "teachingClassId"]),
                department: first_text(item, &["departmentName", "KKDW"]).if_empty(&department),
                credit: credit.clone(),
                nature: first_text(item, &["courseNatureName", "KCXZ"]).if_empty(&nature),
                category: course_category(item).if_empty(&category),
                capacity: number_text(item, "classCapacity"),
                first_volunteer: number_text(item, "numberOfFirstVolunteer"),
                campus: campus.clone(),
                is_test: scalar(item, "isTest") == "1",
                has_test: scalar(item, "hasTest") == "1",
            })
            .collect();
    }
    vec![VolunteerItem {
        course_number,
        course_name,
        course_index: first_text(row, &["courseIndex", "KXH"]),
        teacher: clean_teacher(&first_text(row, &["teacherName", "SKJS"])),
        place: first_text(row, &["teachingPlace", "SKSJDD"]),
        volunteer: first_text(row, &["chooseVolunteer", "volunteerName", "zy"]),
        teaching_class_id: first_text(row, &["teachingClassID", "teachingClassId"]),
        department,
        credit,
        nature,
        category,
        capacity: number_text(row, "classCapacity"),
        first_volunteer: number_text(row, "numberOfFirstVolunteer"),
        campus,
        is_test: scalar(row, "isTest") == "1",
        has_test: scalar(row, "hasTest") == "1",
    }]
}

fn parse_unsuccessful(row: &Value) -> UnsuccessfulItem {
    let date = first_text(row, &["deleteOperateTime", "operateTime"]);
    UnsuccessfulItem {
        date: date.chars().take(10).collect(),
        course_name: first_text(row, &["courseName", "KCM"]),
        course_index: first_text(row, &["courseIndex", "KXH"]),
        teacher: clean_teacher(&first_text(row, &["teacherName", "SKJS"])),
        result: first_text(
            row,
            &["deleteOperateTypeName", "reason", "failReason", "msg"],
        ),
        teaching_class_id: first_text(row, &["teachingClassID", "teachingClassId"]),
    }
}

fn parse_slot(row: &Value) -> TimetableSlot {
    TimetableSlot {
        teaching_class_id: first_text(row, &["teachingClassID", "teachingClassId"]),
        course_number: first_text(row, &["courseNumber", "KCH"]),
        course_name: first_text(row, &["courseName", "KCM"]),
        course_index: first_text(row, &["courseIndex", "KXH"]),
        teacher: clean_teacher(&first_text(row, &["teacherName", "SKJS"])),
        place: first_text(row, &["teachingPlace", "SKSJDD"]),
        week_name: first_text(row, &["weekName"]),
        week: first_text(row, &["week"]),
        day: scalar_u32(row, "dayOfWeek").unwrap_or(0),
        begin_section: scalar_u32(row, "beginSection").unwrap_or(0),
        end_section: scalar_u32(row, "endSection").unwrap_or(0),
        start_time: first_text(row, &["startTime"]),
        end_time: first_text(row, &["endTime"]),
        school_term: first_text(row, &["schoolTerm"]),
    }
}

trait IfEmpty {
    fn if_empty(self, fallback: &str) -> String;
}

impl IfEmpty for String {
    fn if_empty(self, fallback: &str) -> String {
        if self.is_empty() {
            fallback.to_string()
        } else {
            self
        }
    }
}

fn parse_class(row: &Value) -> TeachingClass {
    TeachingClass {
        id: first_text(row, &["teachingClassID", "teachingClassId"]),
        course_number: first_text(row, &["courseNumber", "KCH"]),
        course_name: first_text(row, &["courseName", "KCM"]),
        course_index: first_text(row, &["courseIndex", "KXH"]),
        teacher: clean_teacher(&first_text(row, &["teacherName", "SKJS"])),
        place: first_text(row, &["teachingPlace", "SKSJDD"]),
        capacity: number_text(row, "classCapacity"),
        first_volunteer: number_text(row, "numberOfFirstVolunteer"),
        selected_count: number_text(row, "numberOfSelected"),
        credit: number_text(row, "credit"),
        conflict: text(row, "isConflict") == "1",
        conflict_desc: text(row, "conflictDesc"),
        chosen: text(row, "isChoose") != "0" && !text(row, "isChoose").is_empty()
            || !text(row, "chooseVolunteer").is_empty(),
        volunteer: text(row, "chooseVolunteer"),
        can_operate: text(row, "canOperate") != "0",
        school_term: first_text(row, &["schoolTerm"]),
        has_test: text(row, "hasTest") == "1",
        is_test: text(row, "isTest") == "1",
        full: text(row, "isFull") == "1",
    }
}

fn clean_teacher(raw: &str) -> String {
    raw.split(',')
        .map(|item| item.split('|').next().unwrap_or(item).trim())
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn campus_label(campus: &str, data: &Value) -> String {
    let named = first_text(data, &["campusName", "xqmc"]);
    if !named.is_empty() {
        return named;
    }
    match campus {
        "2" => "仙林校区".to_string(),
        other if !other.is_empty() => other.to_string(),
        _ => String::new(),
    }
}

fn term_label(batch: Option<&Value>, batch_name: &str, campus_name: &str) -> String {
    if let Some(batch) = batch {
        let year = first_text(batch, &["schoolYear", "xn"]);
        let term = first_text(batch, &["semesterName", "xq"]);
        let weeks = first_text(batch, &["weekName", "zc"]);
        if !year.is_empty() {
            let mut label = year;
            if !term.is_empty() {
                label.push_str(&term);
            }
            if !weeks.is_empty() {
                label.push(' ');
                label.push_str(&weeks);
            }
            if !campus_name.is_empty() {
                label.push(' ');
                label.push_str(campus_name);
            }
            return label;
        }
    }
    if campus_name.is_empty() {
        batch_name.to_string()
    } else {
        format!("{batch_name}  {campus_name}")
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

pub fn parse_school_time(value: &str) -> Option<i64> {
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
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second - 8 * 3600)
}

pub fn session_expired(message: &str) -> bool {
    [
        "未登录",
        "请登录",
        "请先登录",
        "登录失效",
        "登录超时",
        "重新登录",
        "会话失效",
        "身份不一致",
        "http 302",
        "status 302",
    ]
    .iter()
    .any(|item| message.contains(item))
}

pub fn probe_server() -> Result<(BatchView, u128), String> {
    let started = Instant::now();
    let (batch, _) = probe_batch()?;
    Ok((batch, started.elapsed().as_millis()))
}

fn probe_batch() -> Result<(BatchView, String), String> {
    let client = PROBE.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_millis(1500))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
            .build()
            .unwrap_or_else(|_| {
                Client::builder()
                    .timeout(Duration::from_millis(1500))
                    .build()
                    .unwrap_or_else(|_| Client::new())
            })
    });
    let url = format!(
        "{BASE}/sys/xsxkapp/elective/batch.do?timestamp={}",
        now_ms()
    );
    let text = client
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.text())
        .map_err(|err| format!("检查选课服务器失败: {err}"))?;
    if server_waiting(&text) {
        return Err("选课服务器未开放, 请同学耐心等待".to_string());
    }
    let value: Value =
        serde_json::from_str(&text).map_err(|_| "选课服务器响应不是批次数据".to_string())?;
    if value["code"].as_str() != Some("1") {
        return Err(value["msg"]
            .as_str()
            .unwrap_or("查询选课批次失败")
            .to_string());
    }
    let Some(batch) = first_batch(&value) else {
        return Err("选课服务器没有返回当前轮次".to_string());
    };
    let view = BatchView {
        name: text_value(batch, "name"),
        type_code: first_text(batch, &["typeCode", "xklclx"]),
        type_name: text_value(batch, "typeName"),
        begin_time: first_text(batch, &["beginTime", "startTime"]),
        end_time: first_text(batch, &["endTime"]),
        current_time: first_text(batch, &["currentTime", "nowTime", "sysTime"]),
        can_select: scalar(batch, "canSelect") == "1" || scalar(batch, "canSelectCurrent") == "1",
    };
    if view.name.trim().is_empty() && view.type_name.trim().is_empty() {
        return Err("选课服务器没有返回当前轮次".to_string());
    }
    if server_waiting(&view.name) || server_waiting(&view.type_name) {
        return Err("选课服务器未开放, 请同学耐心等待".to_string());
    }
    Ok((view, text))
}

pub fn server_waiting(text: &str) -> bool {
    text.contains("耐心等待") || text.contains("请同学耐心") || text.contains("系统维护")
}

fn fill_student_batch(student: &mut Student, batch: &BatchView) {
    if student.batch_name.trim().is_empty() {
        student.batch_name = batch.name.clone();
    }
    if student.type_code.trim().is_empty() {
        student.type_code = batch.type_code.clone();
    }
    if student.type_name.trim().is_empty() {
        student.type_name = batch.type_name.clone();
    }
    if student.begin_time.trim().is_empty() {
        student.begin_time = batch.begin_time.clone();
    }
    if student.end_time.trim().is_empty() {
        student.end_time = batch.end_time.clone();
    }
    if student.current_time.trim().is_empty() {
        student.current_time = batch.current_time.clone();
    }
    if !student.can_select {
        student.can_select = batch.can_select;
    }
}

fn text_value(value: &Value, key: &str) -> String {
    text(value, key)
}

fn first_batch(value: &Value) -> Option<&Value> {
    value["data"]
        .as_array()
        .and_then(|items| items.first())
        .or_else(|| value["dataList"].as_array().and_then(|items| items.first()))
        .or_else(|| {
            value["data"]["electiveBatchList"]
                .as_array()
                .and_then(|items| items.first())
        })
        .or_else(|| value.get("data").filter(|item| item.is_object()))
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

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or("").trim().to_string()
}

fn scalar(value: &Value, key: &str) -> String {
    if let Some(text) = value[key].as_str() {
        return text.trim().to_string();
    }
    if let Some(number) = value[key].as_i64() {
        return number.to_string();
    }
    if let Some(number) = value[key].as_u64() {
        return number.to_string();
    }
    if let Some(number) = value[key].as_f64() {
        return number.to_string();
    }
    String::new()
}

fn scalar_u32(value: &Value, key: &str) -> Option<u32> {
    if let Some(number) = value[key].as_u64() {
        return Some(number as u32);
    }
    if let Some(number) = value[key].as_i64() {
        return Some(number as u32);
    }
    value[key].as_str()?.parse().ok()
}

fn number_text(value: &Value, key: &str) -> String {
    let text = scalar(value, key);
    if text.is_empty() {
        first_text(value, &[key])
    } else {
        text
    }
}

fn first_text(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| {
            let text = text(value, key);
            if text.is_empty() {
                scalar(value, key)
            } else {
                text
            }
        })
        .find(|item| !item.is_empty())
        .unwrap_or_default()
}
