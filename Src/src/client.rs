use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::des;
use crate::ocr;

const BASE: &str = "https://xsxk.nnu.edu.cn/xsxkapp";

#[derive(Clone, Debug)]
pub struct Session {
    pub token: String,
    pub student: Student,
    pub courses: Vec<Course>,
}

#[derive(Clone, Debug)]
pub struct Student {
    pub name: String,
    pub number: String,
    pub college: String,
    pub department: String,
    pub grade: String,
    pub batch_name: String,
    pub batch_code: String,
    pub batch_type: String,
    pub campus: String,
    pub strategy: String,
    pub can_select: bool,
}

#[derive(Clone, Debug)]
pub struct Course {
    pub name: String,
    pub teacher: String,
    pub place: String,
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct Captcha {
    pub token: String,
    pub image: Vec<u8>,
    pub text: String,
}

pub struct School {
    http: Client,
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
            .cookie_store(true)
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|err| format!("创建选课客户端失败: {err}"))?;
        let school = Self { http };
        school.open_index()?;
        Ok(school)
    }

    pub fn open_index(&self) -> Result<(), String> {
        self.http
            .get(format!("{BASE}/sys/xsxkapp/*default/index.do"))
            .send()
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
            .http
            .get(format!(
                "{BASE}/sys/xsxkapp/student/vcode/image.do?vtoken={token}"
            ))
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.bytes())
            .map(|bytes| bytes.to_vec())
            .map_err(|err| format!("下载验证码失败: {err}"))?;
        let text = ocr::recognize(&image)?;
        Ok(Captcha { token, image, text })
    }

    pub fn login(&self, username: &str, password: &str) -> Result<Session, String> {
        let mut last = "登录失败".to_string();
        for _ in 0..6 {
            let captcha = self.captcha()?;
            match self.submit(username, password, &captcha) {
                Ok(session) => return Ok(session),
                Err(err) if err == "验证码不正确" => {
                    last = err;
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        Err(last)
    }

    fn submit(&self, username: &str, password: &str, captcha: &Captcha) -> Result<Session, String> {
        let login_pwd = des::encrypt_password(password);
        let url = format!(
            "{BASE}/sys/xsxkapp/student/check/login.do?timestrap={}",
            now_ms()
        );
        let response = self
            .http
            .get(url)
            .query(&[
                ("loginName", username),
                ("loginPwd", login_pwd.as_str()),
                ("verifyCode", captcha.text.as_str()),
                ("vtoken", captcha.token.as_str()),
            ])
            .send()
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
        let student = self.student(&number, &token)?;
        self.enter_elective(&student, &token)?;
        let courses = self.courses(&student, &token).unwrap_or_default();
        Ok(Session {
            token,
            student,
            courses,
        })
    }

    fn student(&self, number: &str, token: &str) -> Result<Student, String> {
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
        Ok(Student {
            name: text(data, "name"),
            number: first_text(data, &["number", "code"]),
            college: text(data, "collegeName"),
            department: text(data, "departmentName"),
            grade: text(data, "grade"),
            batch_name: batch.map(|item| text(item, "name")).unwrap_or_default(),
            batch_code: batch.map(|item| scalar(item, "code")).unwrap_or_default(),
            batch_type: batch.map(|item| text(item, "typeCode")).unwrap_or_default(),
            campus: scalar(data, "campus"),
            strategy: batch
                .map(|item| text(item, "tacticName"))
                .unwrap_or_default(),
            can_select: batch.and_then(|item| item["canSelect"].as_str()) == Some("1"),
        })
    }

    fn enter_elective(&self, student: &Student, token: &str) -> Result<(), String> {
        let page = if student.batch_type == "02" {
            "grablessons.do"
        } else {
            "curriculavariable.do"
        };
        let url = format!("{BASE}/sys/xsxkapp/*default/{page}?token={token}");
        self.http
            .get(url)
            .header("token", token)
            .send()
            .and_then(|response| response.error_for_status())
            .map(|_| ())
            .map_err(|err| format!("进入选课页失败: {err}"))
    }

    fn courses(&self, student: &Student, token: &str) -> Result<Vec<Course>, String> {
        let kinds = ["FANKC", "TJKC", "FAWKC", "XGXK"];
        let mut courses = Vec::new();
        for kind in kinds {
            let endpoint = if kind == "TJKC" {
                "recommendedCourse.do"
            } else {
                "programCourse.do"
            };
            let setting = serde_json::json!({
                "data": {
                    "studentCode": student.number,
                    "campus": student.campus,
                    "electiveBatchCode": student.batch_code,
                    "teachingClassType": kind,
                    "isMajor": "1",
                },
                "pageSize": "10",
                "pageNumber": "1",
                "order": "",
                "orderBy": "courseNumber",
            });
            let value = self
                .http
                .post(format!("{BASE}/sys/xsxkapp/elective/{endpoint}"))
                .header("token", token)
                .form(&[("querySetting", setting.to_string())])
                .send()
                .and_then(|response| response.json::<Value>())
                .map_err(|err| format!("读取课程失败: {err}"))?;
            if value["code"].as_str() != Some("1") {
                continue;
            }
            let rows = value["dataList"]
                .as_array()
                .or_else(|| value["data"]["rows"].as_array())
                .cloned()
                .unwrap_or_default();
            for row in rows {
                let name = first_text(&row, &["courseName", "KCM", "name"]);
                if name.is_empty() {
                    continue;
                }
                courses.push(Course {
                    name,
                    teacher: first_text(&row, &["teacherName", "SKJS", "teacher"]),
                    place: first_text(&row, &["teachingPlace", "SKSJDD", "place"]),
                    kind: kind.to_string(),
                });
                if courses.len() >= 12 {
                    return Ok(courses);
                }
            }
            if !courses.is_empty() && student.can_select {
                break;
            }
        }
        Ok(courses)
    }

    fn get_json(&self, url: &str, token: Option<&str>) -> Result<Value, String> {
        let mut request = self.http.get(url);
        if let Some(token) = token {
            request = request.header("token", token);
        }
        request
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.json())
            .map_err(|err| format!("请求 {url} 失败: {err}"))
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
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
    String::new()
}

fn first_text(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| text(value, key))
        .find(|item| !item.is_empty())
        .unwrap_or_default()
}
