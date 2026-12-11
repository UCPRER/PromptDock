# AGENTS.md

## 项目简介与主要功能

**PromptDock** 是一款面向 Windows 和 macOS 的轻量级本地提示词管理器与一键发送悬浮面板，基于 **Tauri 2 + Vue 3 + TypeScript + Rust** 开发。无需模型 API 密钥，可直接向桌面端或网页端 AI 对话应用的输入框自动填入或发送常用提示词（同时也支持浏览器预览模式用于界面查看与本地管理）。

主要功能：

- **提示词与类别管理**：支持新增、编辑、复制副本、删除、搜索、收藏、最近使用、拖拽排序，以及独立的类别管理（支持空类别，删除类别后条目自动移入“默认”）。
- **`{{变量}}` 模板填充**：包含变量占位符的提示词触发时弹出多行填写窗口，自动替换所有重复变量。
- **双窗口与系统集成**：包含主管理窗口与置顶悬浮快捷面板（`?view=dock`），支持系统托盘、单实例运行与全局快捷键唤出（默认 `Ctrl+Alt+Space`）。
- **自动定位输入框与发送**：在 Windows 上通过 UI Automation、在 macOS 上通过辅助功能（Accessibility API）自动识别并聚焦目标窗口输入框，临时备份并恢复剪贴板完成粘贴，支持按设置以 `Enter` 或 `Ctrl/Cmd+Enter` 发送。
- **本地存储与同步备份**：数据默认保存在本地 `prompts.json`（写入自动备份并兼容旧版数据迁移）；支持 JSON 配置文件导入导出，以及 WebDAV 手动双向合并同步、上传覆盖与下载配置（密码在 Windows 上通过 DPAPI 加密、在 macOS 上存入系统钥匙串）。

## 目录结构

```text
PromptDock/
├── index.html                        # 前端入口 HTML
├── package.json                      # 前端依赖与构建/测试脚本
├── tsconfig.json                     # TypeScript 配置
├── vite.config.ts                    # Vite 配置
├── README.md / CHANGELOG.md          # 使用说明与版本变更记录
├── .github/workflows/build.yml       # Windows / macOS 多平台自动测试、构建与发布工作流
├── docs/                             # 验证记录与界面截图
├── scripts/                          # Windows 本地开发与构建脚本
├── tests/                            # 前端领域逻辑测试（domain / categories）
├── src/                              # Vue 3 + TypeScript 前端
│   ├── main.ts                       # 应用挂载入口
│   ├── App.vue                       # 主管理窗口与悬浮面板界面及交互
│   ├── SyncPanel.vue                 # 同步与备份弹窗（导入导出 + WebDAV）
│   ├── bridge.ts                     # Tauri IPC 调用封装与浏览器预览降级实现
│   ├── domain.mjs / domain.d.mts     # 提示词校验、迁移、筛选、模板与合并逻辑
│   ├── types.ts                      # 前后端共享数据类型定义
│   └── style.css                     # 主题与布局样式
└── src-tauri/                        # Rust + Tauri 2 后端
    ├── Cargo.toml                    # Rust 依赖配置
    ├── tauri.conf.json               # Tauri 窗口、安全策略与打包配置
    ├── default-data.json             # 首次启动默认数据
    ├── legacy-default-data.json      # 旧版内置示例数据（用于升级迁移）
    ├── capabilities/default.json     # 窗口权限配置
    ├── icons/                        # 应用图标
    └── src/
        ├── main.rs                   # 程序入口
        ├── lib.rs                    # 应用初始化、状态管理、托盘、快捷键与 IPC 命令
        ├── data.rs                   # 数据模型、校验、迁移与原子读写
        ├── platform.rs               # Windows / macOS 窗口枚举、输入框查找与按键发送
        ├── input.rs                  # 输入框候选控件评分与选择逻辑
        ├── clipboard.rs              # Windows / macOS 剪贴板备份与恢复事务
        └── webdav.rs                 # WebDAV 同步客户端与 DPAPI / 钥匙串凭据存储
```
