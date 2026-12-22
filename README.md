# nnuLessonHelper

NNU 选课助手. 使用 Rust 与 gpui-kit 编写.

## 目录

- `Src`: 源代码
- `Docs`: 文档
- `Ref`: 参考项目 (不纳入 git)
- `Res`: 资源文件 (不纳入 git)
- `Publish`: 云编译产物 (不纳入 git)

## 编译

本地不编译. 推送到 `main` 后由 GitHub Actions 在 `windows-latest` 上用 MSVC 编译 win x64 release, 产物下载到 `Publish`.

## MCP

验证码识别使用 [ddddocr](https://github.com/86maid/ddddocr). 项目 MCP 配置在 `.cursor/mcp.json`. 首次调用时会把对应平台的预编译二进制放到 `Res/ddddocr` (不纳入 git), 并在 `127.0.0.1:8000` 拉起服务.
