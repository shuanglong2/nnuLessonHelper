# nnuLessonHelper

NNU 选课助手. 使用 Rust 与 gpui-kit 编写. Lancher 负责启动和更新, Helper 负责界面和规划, Daemon 负责登录、查询和执行, OCR 负责验证码识别.

## 目录

- `Src`: 源代码
- `Docs`: 文档, 含 [路线图](Docs/ROADMAP.md)
- `Ref`: 参考项目 (不纳入 git)
- `Res`: 资源文件 (不纳入 git)
- `Publish`: 云编译产物 (不纳入 git)

## 程序

- `Lancher.exe`: 分发给用户的启动器, 检查更新后拉起 Helper
- `Helper.exe`: 图形界面, 由 Lancher 放到数据目录后启动
- `Daemon.exe`: 后台守护实例, 由 Helper 拉起
- 远程 OCR: 独立验证码识别服务, Daemon 用 HTTP 调用
- 更新服务: 与 OCR 同机, 端口 `17892`, 向 Lancher 提供 Helper 与 Daemon 的文件和 SHA-256

`Lancher.exe`、`Helper.exe`、`Daemon.exe` 都只允许一个同名实例. 再次打开时如果同名进程已在运行, 新进程直接退出. 运行 `Lancher.exe` 后, 它检查 `%APPDATA%\FrostDragonMeow\nnuLessonHelper` 里的 `Helper.exe` 和 `Daemon.exe`. 缺少文件就从更新服务下载; 已有文件则对照服务端 HASH. Helper 不符就终止 Helper 后覆盖; Daemon 不符就终止 Daemon 后覆盖, 并删除该目录里的 `.ipc` 和 `Cache.db`, 不清空整个数据目录. 检查期间显示小窗口和进度条, 完成后启动数据目录里的 `Helper.exe` 并退出 Lancher. Helper 再通过 named pipe 拉起同目录的 Daemon. `Cache.db`、`auth.json` 和 `daemon.log` 也放在这个目录. Helper 拉起 Daemon 时生成 `{UUID}.ipc`, UUID 作为 IPC 令牌. 若目录里已有 `.ipc`, Helper 直接用该令牌连接仍在运行的 Daemon. Daemon 向远程 OCR 发送图片并取回验证码. Helper 不直接连接 OCR. 关闭 Helper 时不停止 Daemon.

Helper 与 Daemon 用 4 字节小端长度加 UTF-8 JSON 通信. OCR 请求头带内置 token. Daemon 每 30 秒 ping 一次远程 OCR, 不发送识别请求.

Helper 启动时先看有没有 `auth.json`. 没有就先弹出登录框, 登录成功才显示主界面. 有凭据后再检查选课服务器: 不可用则进入离线模式并持续检查; 可用或恢复后先用 `auth.json` 的 cookies 和 token 复用登录, 失败再用其中的用户名和密码. 复用失败时关闭主界面并弹出登录框, 登录成功才重新显示主界面. 顶栏显示姓名、时间、在线或离线, 以及延迟. 进入后默认打开课表.

`Cache.db` 在服务器正常时保存分类、课程名称、课程编号、教学班编号、人数和类型等. 离线时仍可查询课程, 并添加或编辑任务. 抢课任务只放在 Daemon 内存里, 经 IPC 加入, 关闭 Helper 后仍由 Daemon 继续执行. 监视任务写入 `Cache.db`, 再经 IPC 同步给 Daemon.

课程页查询、选课和退课都由 Daemon 执行, Helper 只显示结果. 抢课和监视进入列队管理. 快速任务和求解任务在独立窗口里完成, 确认后才入队. 监视列队在快速和求解之间还有盲抢: 大类和小类用下拉框选择, 不知道具体课程也可以监视. 课程额外标签会收集起来, 盲抢里用勾选框筛选. 无tag默认勾选, 美育实践类课程、劳动教育课程、教师教育博雅默认不勾选, 勾选后才会选带这些标签的课. 新任务默认暂停, 在列队卡片上单独启动、暂停、删除. 执行中的任务要等本轮结束.

抢课任务各自独立执行, 共用登录凭据. 选课会持续提交, 并由确认线程核对该班是否已选; 退课同样持续提交, 直到确认已不在已选. 快速任务卡片分别显示退课和选课的成功或失败. 求解任务结束后显示实际路径和课表变更.

选课分两个阶段, 程序按轮次 `typeCode` 适配. `02` 是正选 / 补选, 进入 `grablessons.do`.

- 预选: 提交志愿, 结束后统一抽签
- 正选 / 补选: 提交后立即得到结果. 已选读取 `courseResult.do`. 选课不带志愿等级. 带实验的课先选实验班, 再把 `testTeachingClassID` 一并提交. 体育、辅修、微专业按本轮开关显示. `canSelect` 为 1 时仍要等到 `beginTime` 才算开放

Kernel 按 Safe Schedule Reconfiguration 求解: 先服从用户志愿选定目标课表, 再求最小空窗路径. 执行时逐步 Check / Delete / Add. Add 失败先 Failover, 整单失败再 Rollback 到原课或回退课. 理论稳妥方案只告警, 不改用户主选.

快速窗口只做三种简单操作: 仅单选课, 仅单退课, 先单退课再单选课. 求解窗口用关系图描述复杂换课, 支持退多选一, 退一选多, 退多选多. 课程页教学班可复制课程编号、课程类型和教学班编号. 抢课和监视可粘贴这些信息, 也可手动改. 选课请求要带课程类型, 退课不用. 同课程编号视为同课. 同课不同老师只能留一个, 时间有重叠只能留一个, 选新课前须先退冲突旧课. 抢课不能选已满班, 监视可以等余量.

抢课的执行时间可快速选开放时间或放课时间. 开放时间是本轮选课开始时刻, 放课时间是当天下午 17:00. 自定义用日期时间控件选择具体日期和时间. 抢课按选课系统的 `currentTime` 和 `beginTime` 计时. 抢课快速任务会同时退课和选课, 直到目标课选上; 并行期间出现的冲突会忽略并继续提交. 抢课求解任务仍先退完再选, 遇到冲突即停止. 监视不设执行时间, 启用后平时每 5 秒检查目标是否空闲, 整点和半点前后 30 秒改为每 1 秒检查, 空闲后再执行. 监视快速若同时勾选退课和选课, 会先确认待选课当前能选, 再退旧课, 然后选新课. 不同课程直接按系统冲突结果判断; 同课两个教学班会再看冲突说明, 只有待退教学班冲突时才允许退课. 盲抢按所选博雅小类查询未满且不冲突的课, 有新开放或变空闲就立即选课, 带实验的班先跳过. 无tag的课默认可选; 带美育实践类课程、劳动教育课程、教师教育博雅等标签的课要勾选对应标签才会选. 只勾某个标签且不勾无tag时, 只选带该标签的课. 四史按课名和类别识别. 博雅达到 3 门或 7 学分, 或学校返回门数或学分限制后停止. 登录后每 30 秒请求系统推荐课程保活, 并写回最新 cookies. 失效则重新登录并替换凭据. 开放前 1 分钟停止保活. 开放前 1 秒起每 0.05 秒提交选课, 并以已选列表确认结果. 已满、限选才停止. 超过开放时间 10 秒也停止.

## 源码结构

```
Src/src/
  auth/      连接, 登录, 鉴权, 验证码识别
  api/       选课系统接口
  phase/     预选与正选适配
  health.rs  选课服务器探测
  store/     本地缓存和监视任务
  sync.rs    在线时同步课程缓存
  kernel/    求解, 执行, Failover, Rollback
  ipc/       Helper 与 Daemon 的管道协议
  backend/   Daemon 处理 Helper 请求
  link/      Helper 调用 Daemon
  log.rs     Daemon 运行日志
  rush/      抢课列队和 Daemon 调度
  watch/     监视空闲后交给 Kernel, 盲抢扫描博雅小类
  gui/       左树右页界面, 启动默认课表, 抢课和监视进入列队, 快速、盲抢和求解用独立窗口
  bin/       Lancher, Helper 与 Daemon 入口
```

## 编译

本地不编译. 远程 OCR 来自独立仓库, 部署在服务器上. 更新服务在本仓库 `Server`, 与 OCR 同机, 用非 root 账户监听 `17892`. 之后推送本仓库 `main`, 由 GitHub Actions 在 `windows-2025` 上用最新 stable Rust 和该镜像自带的最新 MSVC 分别编译 `Lancher.exe`、`Helper.exe` 和 `Daemon.exe`, 再用 UPX `--best --lzma` 压缩后发布. 下载后覆盖 `Publish`, 用 `Res` 里的 RSA 私钥对压缩后的 `Helper.exe` 与 `Daemon.exe` 签名, 再把这两个文件和对应 `.sig` 放到更新服务目录. 私钥只留在本机 `Res`, 不进仓库, 也不上服务器. 直接依赖跟 crates.io 当前稳定版, 含 gpui-kit. 依赖和已编译 crate 走 Actions Cache, 工具链或依赖升级前不会整库重编.

## OCR HTTP

- `GET /ping`
- `POST /recognize`, JSON 为 `{"image":"<base64>","charset":"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"}`

每个请求都要带内置请求头. 默认识别数字和大写字母.

## 更新 HTTP

- `GET /ping`
- `GET /hashes`, 返回 Helper.exe 与 Daemon.exe 的 SHA-256 和 RSA 签名
- `GET /Helper.exe`, 返回 AES-GCM 加密后的文件
- `GET /Daemon.exe`, 返回 AES-GCM 加密后的文件

每个请求都要带内置请求头. Lancher 用内置 AES 密钥解密, 再用内置 RSA 公钥校验签名. 校验失败就删除下载文件, 停止更新并提示.
