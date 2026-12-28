# nnuLessonHelper

NNU 选课助手. 使用 Rust 与 gpui-kit 编写. GUI 负责管理和课程操作, Daemon 负责后台任务.

## 目录

- `Src`: 源代码
- `Docs`: 文档, 含 [路线图](Docs/ROADMAP.md)
- `Ref`: 参考项目 (不纳入 git)
- `Res`: 资源文件 (不纳入 git)
- `Publish`: 云编译产物 (不纳入 git)

## 程序

- `nnu-lesson-helper.exe`: 图形界面
- `nnu-lesson-daemon.exe`: 后台进程

课程页选课在 GUI 里直接提交. 抢课和监视进入列队管理. 快速任务和求解任务在独立窗口里完成, 确认后才入队. 新任务默认暂停, 在列队卡片上单独启动、暂停、删除. Daemon 不会自动运行, 只在主页启动和关闭. 执行中的任务要等本轮结束.

选课分两个阶段, 程序按轮次 `typeCode` 适配. `02` 是正选 / 补选, 进入 `grablessons.do`.

- 预选: 提交志愿, 结束后统一抽签
- 正选 / 补选: 提交后立即得到结果. 已选读取 `courseResult.do`. 选课不带志愿等级. 带实验的课先选实验班, 再把 `testTeachingClassID` 一并提交. 体育、辅修、微专业按本轮开关显示. `canSelect` 为 1 时仍要等到 `beginTime` 才算开放

Kernel 按 Safe Schedule Reconfiguration 求解: 先服从用户志愿选定目标课表, 再求最小空窗路径. 执行时逐步 Check / Delete / Add. Add 失败先 Failover, 整单失败再 Rollback 到原课或回退课. 理论稳妥方案只告警, 不改用户主选.

快速窗口只做三种简单操作: 仅单选课, 仅单退课, 先单退课再单选课. 求解窗口用关系图描述复杂换课, 支持退多选一, 退一选多, 退多选多. 课程页教学班可复制课程编号、课程类型和教学班编号. 抢课和监视可粘贴这些信息, 也可手动改. 选课请求要带课程类型, 退课不用. 同课程编号视为同课. 同课不同老师只能留一个, 时间有重叠只能留一个, 选新课前须先退冲突旧课. 抢课不能选已满班, 监视可以等余量.

抢课和监视的执行时间可快速选开放时间或放课时间. 开放时间是本轮选课开始时刻, 放课时间是当天下午 17:00. 自定义用日期时间控件选择具体日期和时间. 抢课按选课系统的 `currentTime` 和 `beginTime` 计时. 登录后每 30 秒请求系统推荐课程保活, 失效则重新登录并替换 cookies. 开放前 1 分钟停止保活. 开放前 1 秒起每 0.05 秒提交选课, 未开放、处理中、超时或进度接口无响应则重试, 并核对已选结果. 已满、冲突、限选才停止. 超过开放时间 10 秒也停止.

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
  gui/       左树右页界面, 抢课和监视进入列队, 快速和求解用独立窗口
  bin/       GUI 与 Daemon 入口
```

## 编译

本地不编译. 推送到 `main` 后由 GitHub Actions 在 `windows-latest` 上用固定的 Rust 1.101.0 MSVC 编译 win x64 release, 产物下载到 `Publish`. 依赖和已编译 crate 走 Actions Cache, 工具链升级前不会整库重编.

## MCP

验证码识别使用 [ddddocr](https://github.com/86maid/ddddocr). 项目 MCP 配置在 `.cursor/mcp.json`. 首次调用时会把对应平台的预编译二进制放到 `Res/ddddocr` (不纳入 git), 并在 `127.0.0.1:8000` 拉起服务.
