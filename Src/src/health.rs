use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::{self, BatchView};
use crate::backend;

static STOP: AtomicBool = AtomicBool::new(false);
static HEALTH: Mutex<Health> = Mutex::new(Health::unknown());

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health {
    pub online: bool,
    pub latency_ms: Option<u64>,
    pub message: String,
    pub logged_in: bool,
    pub batch_name: String,
    pub type_name: String,
}

impl Health {
    pub const fn unknown() -> Self {
        Self {
            online: false,
            latency_ms: None,
            message: String::new(),
            logged_in: false,
            batch_name: String::new(),
            type_name: String::new(),
        }
    }

    pub fn label(&self) -> String {
        if self.online {
            if self.type_name.trim().is_empty() {
                "在线".to_string()
            } else {
                format!("在线  {}", self.type_name)
            }
        } else if self.message.contains("耐心等待") || self.message.contains("未开放") {
            "重启中".to_string()
        } else {
            "离线".to_string()
        }
    }
}

pub fn current() -> Health {
    let mut health = HEALTH
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_else(|_| Health::unknown());
    health.logged_in = backend::live_pair().is_some();
    if health.message.is_empty() {
        health.message = health.label();
    }
    health
}

pub fn online() -> bool {
    current().online
}

pub fn start() {
    STOP.store(false, Ordering::SeqCst);
    let first = probe();
    if let Ok(mut guard) = HEALTH.lock() {
        *guard = first;
    }
    thread::spawn(|| {
        let mut was_online = online();
        let mut fail_streak = 0u8;
        while !STOP.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(500));
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            let mut next = probe();
            if next.online {
                fail_streak = 0;
            } else {
                fail_streak = fail_streak.saturating_add(1);
                if fail_streak < 3 && was_online {
                    next.online = true;
                    if let Ok(guard) = HEALTH.lock() {
                        next.latency_ms = guard.latency_ms;
                        next.batch_name = guard.batch_name.clone();
                        next.type_name = guard.type_name.clone();
                    }
                }
            }
            let online = next.online;
            if online != was_online {
                if online {
                    crate::log::write(&format!(
                        "选课服务器已恢复  {}  {} ms",
                        next.label(),
                        next.latency_ms.unwrap_or(0)
                    ));
                } else {
                    crate::log::write(&format!("选课服务器离线: {}", next.message));
                }
                was_online = online;
            }
            if let Ok(mut guard) = HEALTH.lock() {
                *guard = next;
            }
        }
    });
}

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

fn probe() -> Health {
    match api::probe_server() {
        Ok((batch, latency)) => from_batch(batch, latency),
        Err(err) => Health {
            online: false,
            latency_ms: None,
            message: err,
            logged_in: backend::live_pair().is_some(),
            batch_name: String::new(),
            type_name: String::new(),
        },
    }
}

fn from_batch(batch: BatchView, latency: u128) -> Health {
    Health {
        online: true,
        latency_ms: Some(latency as u64),
        message: if batch.type_name.trim().is_empty() {
            "在线".to_string()
        } else {
            format!("{}进行中", batch.type_name)
        },
        logged_in: backend::live_pair().is_some(),
        batch_name: batch.name,
        type_name: batch.type_name,
    }
}
