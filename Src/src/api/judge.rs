pub fn already_held(message: &str) -> bool {
    contains_any(
        message,
        &[
            "已经存在选课结果",
            "已存在选课结果",
            "存在选课结果中",
            "不能重复选课",
            "不能重复选择",
            "已经选过该",
            "已选该教学班",
            "已选该课程",
        ],
    )
}

pub fn already_dropped(message: &str) -> bool {
    contains_any(
        message,
        &[
            "选课结果中找不到",
            "找不到该教学班",
            "找不到该课程",
            "未选该教学班",
            "没有该志愿",
            "志愿不存在",
        ],
    )
}

pub fn fatal(message: &str) -> bool {
    if crate::api::session_expired(message) {
        return true;
    }
    if contains_any(
        message,
        &[
            "超过课容量",
            "课容量已满",
            "人数已满",
            "教学班已满",
            "无名额",
            "没有名额",
            "没有剩余名额",
            "时间冲突",
            "上课冲突",
            "课程冲突",
            "门数或学分",
            "博雅课程限选",
            "教学班类型不合法",
            "教学班类型不能为空",
            "不在可选教学班",
        ],
    ) {
        return true;
    }
    if message.contains("已满") && !message.contains("未满") && !message.contains("读取") {
        return true;
    }
    if message.contains("冲突") && !message.contains("检查冲突") {
        return true;
    }
    message.contains("限选") && (message.contains('门') || message.contains("学分"))
}

pub fn processing(message: &str) -> bool {
    contains_any(
        message,
        &[
            "还没有处理",
            "尚未处理",
            "没有处理完",
            "处理中",
            "请核对已选",
            "提交已发出",
        ],
    )
}

pub fn not_open(message: &str) -> bool {
    contains_any(
        message,
        &[
            "不在开放",
            "未开放",
            "开放时间",
            "不在选课开放",
            "还未开抢",
            "尚未开放",
        ],
    )
}

pub fn retryable(message: &str) -> bool {
    if fatal(message) || already_held(message) || already_dropped(message) {
        return false;
    }
    contains_any(
        message,
        &[
            "不在开放",
            "未开放",
            "开放时间",
            "不在选课开放",
            "还未开抢",
            "还没有处理",
            "尚未处理",
            "没有处理完",
            "处理中",
            "请等待",
            "请稍",
            "稍后",
            "繁忙",
            "系统忙",
            "人数过多",
            "访问过于频繁",
            "超时",
            "网络",
            "连接",
            "提交选课失败",
            "提交志愿失败",
            "退选失败",
            "查询处理进度失败",
            "读取课容量失败",
            "读取已选",
            "读取课表失败",
            "读取当前课表失败",
            "响应",
            "请核对已选",
        ],
    )
}

pub fn inconclusive(message: &str) -> bool {
    retryable(message)
        || contains_any(
            message,
            &["操作失败", "当前不可选", "请求超时", "提交已发出"],
        )
}

fn contains_any(message: &str, parts: &[&str]) -> bool {
    parts.iter().any(|part| message.contains(part))
}
