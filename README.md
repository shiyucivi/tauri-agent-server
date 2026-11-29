# Tauri Agent Server

独立的 Rust / Axum 登录服务，使用 Supabase Auth 验证用户，并通过用户 JWT 和 RLS 访问用户资料。

## 本地开发

在本仓库根目录配置 `.env`（参考 `.env.example`），然后运行：

```powershell
cargo run
```

默认监听 `127.0.0.1:3000`。进程环境变量优先于 `.env`；与 `tauri-agent-app` 并列放置时，可回退读取 `../tauri-agent-app/src-tauri/.env`。独立部署时请直接提供本仓库 `.env` 或进程环境变量。

首次使用时，将前端仓库的 `../tauri-agent-app/supabase/migrations/20261129055010_create_users.sql` 应用到 Supabase 项目，创建用户资料表、RLS 策略和 Auth 同步触发器。

可在 Supabase Dashboard 创建已确认的邮箱密码用户，或在本仓库 `.env` 配置仅供管理员脚本使用的 `SUPABASE_SECRET_KEY` 后运行：

```powershell
node scripts/create-user.mjs user@example.com
```

脚本将生成的凭据保存到 `test-user.local`；该文件、`.env` 和 `target/` 均被 Git 忽略。已有凭据文件不会被覆盖。

## 日志

Rust 服务端统一通过 `tracing` 输出日志，由启动入口初始化 `tracing-subscriber`。日志写入标准错误流，默认级别为 `info`，监听地址和错误原因以结构化字段记录。

日志级别通过进程环境变量 `RUST_LOG` 控制（不从项目 `.env` 加载），例如在 PowerShell 中只开启本服务的调试日志：

```powershell
$env:RUST_LOG = "warn,agent_server=debug"
cargo run
```

后续 Rust 代码需要输出诊断信息时，使用 `tracing::info!`、`tracing::warn!` 或 `tracing::error!` 等宏。避免将密码、令牌和密钥写入日志。

## 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/health` | 存活状态 |
| POST | `/api/auth/login` | 邮箱密码登录 |
| POST | `/api/auth/refresh` | 刷新会话 |
| GET | `/api/auth/me` | Bearer JWT 查询当前用户 |
| POST | `/api/auth/logout` | 撤销当前会话 |

远端服务应使用 HTTPS 反向代理，并通过 `ALLOWED_ORIGINS` 明确配置前端来源。

## 代码结构

服务端采用单个 crate 内的三层结构，调用方向为 `api → service → infrastructure`：

| 模块 | 职责 |
| --- | --- |
| `src/api/` | 路由和 HTTP 处理函数、请求 DTO、Bearer 解析、限流及错误响应映射 |
| `src/service/` | 认证业务流程、输入和会话校验、身份与用户资料组合 |
| `src/infrastructure/` | Supabase 请求、超时、响应解析及上游错误归类 |
| `src/config.rs` | 环境配置加载与校验 |
| `src/models.rs` | 用户、会话及层间数据模型 |
| `src/error.rs` | 不依赖 HTTP 框架的语义错误 |
| `src/lib.rs` | 依赖装配，对外保留 `Config` 和 `build_router` |
| `src/main.rs` | 监听、进程启动及优雅退出 |

新增接口时，在 `api` 中添加路由、请求 DTO 和处理函数，在 `service` 中组织业务规则，在 `infrastructure` 中实现外部服务访问。处理函数不直接请求 Supabase；业务服务不使用 Axum 或 reqwest 的请求、响应类型；业务错误统一由 HTTP 层映射，避免泄露上游响应内容。

登录和刷新共享独立的限流状态；HTTP 客户端由 Supabase 客户端复用。分层不改变配置优先级、接口格式及安全策略。

## 测试

```powershell
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

测试使用本地模拟 Supabase，不创建云端用户。前端位于同级 `tauri-agent-app` 仓库；也可在前端目录使用 `npm run dev:server` 启动本服务。
