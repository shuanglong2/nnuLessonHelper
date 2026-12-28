use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::time::Duration;

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use serde::{Deserialize, Serialize};

use crate::api::{
    CascadeCatalog, CourseKind, CoursePage, CourseQuery, Student, TeachingClass, TimetableSlot,
    UnsuccessfulItem, VolunteerItem,
};
use crate::health::Health;
use crate::kernel::{Plan, WatchSpec};
use crate::paths;
use crate::store::{Job, JobKind};

const MAX_FRAME: u32 = 32 * 1024 * 1024;
pub const OCR_CHARSET: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub student: Student,
    pub selected: Vec<VolunteerItem>,
    pub online: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    Health,
    Resume,
    Login {
        username: String,
        password: String,
        remember_password: bool,
        auto_login: bool,
    },
    Logout,
    Snapshot,
    Courses {
        query: CourseQuery,
    },
    Selected,
    Timetable,
    Unarranged,
    Unsuccessful,
    Cascade {
        kind: CourseKind,
    },
    TestClasses {
        kind: CourseKind,
        teaching_class_id: String,
    },
    ClassFree {
        teaching_class_id: String,
    },
    Choose {
        kind: CourseKind,
        teaching_class_id: String,
        volunteer: String,
        test_teaching_class_id: Option<String>,
    },
    Drop {
        teaching_class_id: String,
    },
    ListJobs,
    Enqueue {
        kind: JobKind,
        plan: Plan,
        watch: Option<WatchSpec>,
        open_at: Option<i64>,
    },
    StartJob {
        id: String,
    },
    PauseJob {
        id: String,
    },
    DeleteJob {
        id: String,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DaemonResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<Health>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub courses: Option<CoursePage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<Vec<VolunteerItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timetable: Option<Vec<TimetableSlot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsuccessful: Option<Vec<UnsuccessfulItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cascade: Option<CascadeCatalog>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classes: Option<Vec<TeachingClass>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Vec<Job>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<Job>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
}

impl DaemonResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            snapshot: None,
            health: None,
            courses: None,
            selected: None,
            timetable: None,
            unsuccessful: None,
            cascade: None,
            classes: None,
            free: None,
            message: None,
            jobs: None,
            job: None,
            done: None,
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        let mut response = Self::ok();
        response.ok = false;
        response.error = Some(error.into());
        response
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OcrRequest {
    op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charset: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OcrResponse {
    ok: bool,
    text: Option<String>,
    error: Option<String>,
}

pub fn instance_id() -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    paths::exe_dir().hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

pub fn daemon_pipe() -> String {
    format!("nnu-daemon-{}", instance_id())
}

pub fn ocr_pipe() -> String {
    format!("nnu-ocr-{}", instance_id())
}

pub fn connect(name: &str) -> Result<Stream, String> {
    let ns_name = name
        .to_ns_name::<GenericNamespaced>()
        .map_err(|err| format!("管道名无效: {err}"))?;
    Stream::connect(ns_name).map_err(|err| format!("连接管道失败: {err}"))
}

pub fn connect_retry(name: &str, tries: u32) -> Result<Stream, String> {
    let tries = tries.max(1);
    let mut last = "连接管道失败".to_string();
    for attempt in 0..tries {
        match connect(name) {
            Ok(stream) => return Ok(stream),
            Err(err) => {
                last = err;
                if attempt + 1 < tries {
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
        }
    }
    Err(last)
}

pub fn write_json<T: Serialize>(stream: &mut Stream, value: &T) -> Result<(), String> {
    let payload = serde_json::to_vec(value).map_err(|err| format!("编码失败: {err}"))?;
    let len = u32::try_from(payload.len()).map_err(|_| "消息过大".to_string())?;
    stream
        .write_all(&len.to_le_bytes())
        .and_then(|_| stream.write_all(&payload))
        .and_then(|_| stream.flush())
        .map_err(|err| format!("写入管道失败: {err}"))
}

pub fn read_json<T: for<'de> Deserialize<'de>>(stream: &mut Stream) -> Result<T, String> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .map_err(|err| format!("读取管道失败: {err}"))?;
    let len = u32::from_le_bytes(len_buf);
    if len == 0 || len > MAX_FRAME {
        return Err("管道帧长度无效".to_string());
    }
    let mut payload = vec![0u8; len as usize];
    stream
        .read_exact(&mut payload)
        .map_err(|err| format!("读取管道失败: {err}"))?;
    serde_json::from_slice(&payload).map_err(|err| format!("解析管道消息失败: {err}"))
}

pub fn call_daemon(request: &DaemonRequest) -> Result<DaemonResponse, String> {
    call_daemon_retry(request, 20)
}

pub fn ping_daemon() -> Result<(), String> {
    call_daemon_retry(&DaemonRequest::Ping, 1).map(|_| ())
}

pub fn health_daemon() -> Result<crate::health::Health, String> {
    call_daemon_retry(&DaemonRequest::Health, 1)?
        .health
        .ok_or_else(|| "Daemon 没有返回服务器状态".to_string())
}

pub fn shutdown_daemon() -> Result<(), String> {
    call_daemon_retry(&DaemonRequest::Shutdown, 1).map(|_| ())
}

fn call_daemon_retry(request: &DaemonRequest, tries: u32) -> Result<DaemonResponse, String> {
    let mut stream = connect_retry(&daemon_pipe(), tries)?;
    write_json(&mut stream, request)?;
    let response: DaemonResponse = read_json(&mut stream)?;
    if response.ok {
        Ok(response)
    } else {
        Err(response
            .error
            .unwrap_or_else(|| "Daemon 调用失败".to_string()))
    }
}

pub fn ocr_ping() -> Result<(), String> {
    let mut stream = connect_retry(&ocr_pipe(), 1)?;
    write_json(
        &mut stream,
        &OcrRequest {
            op: "ping".to_string(),
            image: None,
            charset: None,
        },
    )?;
    let response: OcrResponse = read_json(&mut stream)?;
    if response.ok {
        Ok(())
    } else {
        Err(response.error.unwrap_or_else(|| "OCR 未就绪".to_string()))
    }
}

pub fn ocr_shutdown() -> Result<(), String> {
    let mut stream = connect_retry(&ocr_pipe(), 8)?;
    write_json(
        &mut stream,
        &OcrRequest {
            op: "shutdown".to_string(),
            image: None,
            charset: None,
        },
    )?;
    let response: OcrResponse = read_json(&mut stream)?;
    if response.ok {
        Ok(())
    } else {
        Err(response.error.unwrap_or_else(|| "OCR 关闭失败".to_string()))
    }
}

pub fn ocr_recognize(image: &[u8]) -> Result<String, String> {
    let mut stream = connect_retry(&ocr_pipe(), 20)?;
    write_json(
        &mut stream,
        &OcrRequest {
            op: "recognize".to_string(),
            image: Some(base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                image,
            )),
            charset: Some(OCR_CHARSET.to_string()),
        },
    )?;
    let response: OcrResponse = read_json(&mut stream)?;
    if response.ok {
        response
            .text
            .filter(|text| !text.is_empty())
            .ok_or_else(|| "OCR 没有识别出验证码".to_string())
    } else {
        Err(response.error.unwrap_or_else(|| "OCR 识别失败".to_string()))
    }
}
