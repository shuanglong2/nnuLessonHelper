# nnuLessonHelper

NNU 选课助手. 使用 Rust 与 gpui-kit 编写. GUI 负责管理和手动操作, Daemon 负责后台任务.

## 目录

- `Src`: 源代码
- `Docs`: 文档, 含 [路线图](Docs/ROADMAP.md)
- `Ref`: 参考项目 (不纳入 git)
- `Res`: 资源文件 (不纳入 git)
- `Publish`: 云编译产物 (不纳入 git)

## 程序

- `nnu-lesson-helper.exe`: 图形界面
- `nnu-lesson-daemon.exe`: 后台进程

手动选课在 GUI 里直接提交. 抢课和监视进入列队管理. 快速任务和求解任务在独立窗口里完成, 确认后才入队, 再由 Daemon 交给 Kernel 执行, 与手动操作分开. 列队里可以暂停、启动、删除任务, 也可以全部暂停、全部启动或清除已结束任务. 执行中的任务要等本轮结束.

选课分两个阶段, 程序按当前轮次适配:

- 预选: 提交志愿, 结束后统一抽签
- 正选 / 补选: 提交后立即得到结果

Kernel 按 Safe Schedule Reconfiguration 求解: 先服从用户志愿选定目标课表, 再求最小空窗路径. 执行时逐步 Check / Delete / Add. Add 失败先 Failover, 整单失败再 Rollback 到原课或回退课. 理论稳妥方案只告警, 不改用户主选.

快速窗口只做三种简单操作: 仅单选课, 仅单退课, 先单退课再单选课. 求解窗口用关系图描述复杂换课, 支持退多选一, 退一选多, 退多选多. 同课不同老师只能留一个, 时间有重叠只能留一个, 选新课前须先退冲突旧课. 抢课不能选已满班, 监视可以等余量.

## 源码结构

```
Src/src/
  auth/      连接, 登录, 鉴权, 验证码识别
  api/       选课系统接口
  phase/     预选与正选适配
  store/     本地缓存和任务列队
  kernel/    求解, 执行, Failover, Rollback
  rush/      抢课列队和 Daemon 调度
  watch/     监视余量与冲突后交给 Kernel
  analyse/   分析占位
  gui/       左树右页界面, 抢课和监视进入列队, 快速和求解用独立窗口
  bin/       GUI 与 Daemon 入口
```

## 编译

本地不编译. 推送到 `main` 后由 GitHub Actions 在 `windows-latest` 上用 MSVC 编译 win x64 release, 产物下载到 `Publish`.

## MCP

验证码识别使用 [ddddocr](https://github.com/86maid/ddddocr). 项目 MCP 配置在 `.cursor/mcp.json`. 首次调用时会把对应平台的预编译二进制放到 `Res/ddddocr` (不纳入 git), 并在 `127.0.0.1:8000` 拉起服务.
