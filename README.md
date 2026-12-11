# PromptDock

> **自动适配大部分主流对话式 AI 应用**，自动查找输入框，一键填入或发送常用提示词。适用场景包括网页端（GPT、Gemini、DeepSeek）、桌面端（Codex、Cherry Studio）及 VS Code 插件（Claude Code）等。具体适配效果取决于目标应用是否向 Windows 暴露可识别的输入框。

面向 Windows 的轻量本地提示词管理器，使用 **Tauri 2 + Vue 3 + TypeScript + Rust** 开发。

保存常用提示词，在置顶面板中点击按钮，即可向所选桌面应用的输入框填入内容或触发发送。提示词库默认保存在本地，可选 WebDAV 同步，无需模型 API 密钥。

![管理界面（浏览器预览）](docs/images/manager.png)

## 功能

- 提示词新增、编辑、复制、删除、搜索、收藏和拖动排序。
- 独立的类别管理；空类别可保存，删除类别后条目移入“默认”。
- `{{变量}}` 模板支持多行填写和粘贴；JSON 导入合并 / 替换、导出及自动备份。
- 管理窗口、置顶悬浮面板、系统托盘和全局快捷键。
- 每张卡片直接提供“复制 / 仅填入 / 发送”按钮，管理窗口和悬浮面板均可使用。
- 自动识别目标输入框，支持 Enter / Ctrl+Enter 发送。
- 填入和发送会临时使用剪贴板，完成后恢复原内容；“复制”按钮会主动替换剪贴板。
- WebDAV 手动双向合并、上传覆盖、下载配置；Windows 加密保存密码。
- 完整 JSON 配置文件备份，可导入合并或替换提示词、类别和偏好设置。
- 浅色、深色和跟随系统主题。

初始库只有“默认”类别和一条 `test` 提示词。

## 开发环境

- Windows 10 / 11 x64，Microsoft Edge WebView2 Runtime。
- Node.js 20.11 或更新的受支持版本，及 npm。
- Rust stable 的 MSVC 工具链。本项目已使用 Rust 1.99.1 编译。
- Visual Studio Build Tools 的“使用 C++ 的桌面开发”，包含 Windows SDK。

安装要求见 [Tauri 官方前置条件](https://v2.tauri.app/start/prerequisites/)。

## 本地运行

在仓库根目录执行：

```powershell
npm ci
npm run dev:desktop
```

也可以双击 `scripts/dev.cmd`。

只预览界面时运行 `npm run dev`，然后打开终端显示的本地地址。浏览器预览支持管理和复制提示词，无法控制其他桌面应用。

## 测试与构建

```powershell
npm run build
npm test
npm run test:rust
npm run build:desktop
```

`build:desktop` 会先构建前端，再生成 `src-tauri/target/release/prompt-dock.exe`。也可以双击 `scripts/build-windows.cmd` 完成测试和构建。

如需 NSIS 安装包，运行 `npm run tauri build`；输出位于 `src-tauri/target/release/bundle/nsis/`。首次打包可能需要下载 NSIS。

两个依赖锁文件均保留在仓库中。具体检查记录和手动验收步骤见 [验证说明](docs/VALIDATION.md)。

## 使用

1. 打开目标聊天，在“发送至”中选择对应窗口。
2. 打开悬浮面板，或使用默认快捷键 `Ctrl+Alt+Space` 唤出。
3. 点击提示词按钮；程序会自动查找并聚焦输入框、粘贴内容，再按所选方式处理。
4. 如目标应用使用 `Ctrl+Enter` 发送，在偏好设置中更改。

输入框被目标应用重建后会自动重新识别，无需手动绑定。发送按普通粘贴行为处理已有文字和选区，不检查草稿；保留在输入框中的其他文字可能一起发送。焦点变化或无法确定输入框时会停止并报错。

点击关闭按钮会收起到托盘；通过托盘菜单完全退出。升级程序前先退出旧版。

## 数据

默认数据文件为 `%APPDATA%/local.promptdock.desktop/prompts.json`，实际位置可在偏好设置查看。每次修改会保留 `prompts.backup.json`，使用临时文件和原子替换保存。

可指定便携数据目录：

```powershell
$env:PROMPTDOCK_DATA_DIR = "$PWD\data"
.\prompt-dock.exe
```

升级旧版数据时，仅清理未修改过的内置示例，保留用户改动及迁移前备份。主动导入旧备份时会保留文件中的全部条目。`legacy-default-data.json` 用于这项迁移及其回归测试。

源码仓库忽略构建产物、个人提示词、环境文件和本地缓存。生成的 EXE / 安装包适合通过 GitHub Releases 分发。

## 目录

```text
src/                  Vue 界面、提示词逻辑及桌面适配
src-tauri/            Rust 后端、Windows 自动化、图标和配置
tests/                JavaScript 回归测试
scripts/              Windows 开发与构建入口
docs/                 截图和验证记录
package-lock.json     前端依赖锁
src-tauri/Cargo.lock  Rust 依赖锁
```

版本变更见 [CHANGELOG.md](CHANGELOG.md)。

## WebDAV 同步和配置备份

打开侧栏或偏好设置中的“同步与备份”。

1. 填写完整的远端 JSON 文件地址，例如 `https://example.com/dav/PromptDock.json`。父目录需在服务端提前创建。
2. 填写用户名和密码（服务要求时使用应用专用密码），保存连接设置，再测试连接。
3. 点击“双向合并同步”：保留两端提示词和类别，相同 ID 使用 `updatedAt` 较新的修改，本机偏好设置保留。
4. “上传覆盖”会用本机完整配置替换远端，需在界面确认；“下载配置”后可选择合并或替换。

合并不会传播删除，排序保持本机顺序；需要同步删除和远端偏好时使用明确的覆盖/替换操作。同步期间另一窗口修改了本机数据时，不覆盖该修改，并提示再次同步。使用强 ETag 检测远端并发修改；未提供强 ETag 的服务可下载配置或使用明确的上传覆盖。网络超时为 30 秒，配置文件上限为 10 MB。

“导出配置文件”包含提示词、类别、使用记录及偏好设置。“导入配置文件”兼容旧版 JSON，并在本机写入前保留上一版备份。WebDAV 的地址、用户名及密码不放入导出或同步文件；连接设置保存在应用数据目录的 `webdav.json`，密码用 Windows DPAPI 加密。迁移到另一台电脑或 Windows 用户后需重新输入 WebDAV 密码。
