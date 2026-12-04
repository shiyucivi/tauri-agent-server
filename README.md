# Tauri Agent Server

独立的 Rust / Axum 服务，使用 Supabase Auth 验证用户，并通过用户 JWT 和 RLS 管理用户资料与模型 API 配置。

## 本地开发

在本仓库根目录配置 `.env`（参考 `.env.example`），然后运行：

```powershell
cargo run
```

默认监听 `127.0.0.1:3000`。进程环境变量优先于 `.env`；与 `tauri-agent-app` 并列放置时，可回退读取 `../tauri-agent-app/src-tauri/.env`。独立部署时请直接提供本仓库 `.env` 或进程环境变量。

首次使用时，将前端仓库的 `../tauri-agent-app/supabase/migrations/20261129055010_create_users.sql` 应用到 Supabase 项目，创建用户资料表、RLS 策略和 Auth 同步触发器。

随后应用同目录的 `20261203090500_create_model_api_configs.sql`，创建模型配置表、权限、RLS 策略和更新时间触发器。可通过 Supabase MCP 的迁移工具应用文件内容，并核对本地文件与远端迁移版本一致。

还必须在服务端 `.env` 或进程环境变量中设置 `MODEL_API_KEY_ENCRYPTION_KEY`。用以下命令生成一次，将结果保存到该变量并备份，不要提交到 Git：

```powershell
node -e "console.log(require('node:crypto').randomBytes(32).toString('base64'))"
```

该变量必须是 Base64 编码的 32 字节随机密钥，缺失或格式错误时服务拒绝启动。多个服务实例必须使用同一个主密钥；丢失或直接替换主密钥将使历史 API Key 无法解密。主密钥仅保存在服务端，不放入前端或数据库。本版本不提供密钥轮换。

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
| GET | `/api/model-configs` | Bearer JWT，返回本人的模型配置摘要列表 |
| POST | `/api/model-configs` | Bearer JWT，创建模型配置；返回 201 和摘要 |
| GET | `/api/model-configs/{id}` | Bearer JWT，返回本人配置详情及完整 API Key |
| PATCH | `/api/model-configs/{id}` | Bearer JWT，部分更新配置；返回摘要 |
| DELETE | `/api/model-configs/{id}` | Bearer JWT，删除本人配置；返回 204 |

远端服务应使用 HTTPS 反向代理，并通过 `ALLOWED_ORIGINS` 明确配置前端来源。

### 模型配置

创建请求示例：

```json
{
  "name": "本地模型",
  "model": "local-model",
  "baseUrl": "http://localhost:11434/v1",
  "apiKey": ""
}
```

`name`、`model`、`baseUrl` 必填，`apiKey` 默认空字符串。ID 为服务端生成的 UUID，不接受客户端指定 ID 或用户归属。字段去除首尾空白；名称、模型、地址、Key 上限分别为 100、255、2048、4096 字符。请求体上限为 8 KiB。

API 地址仅允许 HTTP/HTTPS，可使用 localhost，不能包含账号、密码、查询参数或片段；末尾斜杠会移除。Key 可为空，非空时仅允许可打印 ASCII。配置保存时不会请求模型服务。

列表、创建和更新返回摘要：`id`、`name`、`model`、`baseUrl`、`hasApiKey`、`createdAt`、`updatedAt`。只有详情额外返回解密后的 `apiKey`。列表按 `created_at`、`id` 升序排列，服务端内部处理 Supabase 分页并返回完整列表。

PATCH 仅提交需要修改的字段：省略 `apiKey` 保留原密钥，传入 `"apiKey": ""` 清空密钥。拒绝 null、空更新和未知字段。

非空 Key 使用 AES-256-GCM 加密，随机 nonce 与密文一起编码为 Base64，用户 ID 和配置 ID 参与认证；数据库不保存明文 Key。空 Key 保存为 NULL。时间戳由数据库维护，登录用户只能访问自己的记录，不能修改归属、ID 和时间戳。服务端运行时仍只使用 Publishable key 与当前用户 JWT。

错误统一为 `{ "code": "...", "message": "..." }`：输入无效返回 400，未认证或令牌失效返回 401，不存在及不属于本人的配置统一返回 404，请求过大返回 413，上游限流返回 429，上游故障或无效响应返回 502，密文损坏或解密失败返回 500。所有响应均为 `Cache-Control: no-store`，日志不包含 Key 或令牌。

同级 `tauri-agent-app` 前端已接入这些接口，登录后加载配置摘要，发送前读取详情。前端本机仅保存按用户隔离的模型选择；旧版 localStorage 配置不自动迁移，当前模型选择不进行云端同步。

## 代码结构

服务端采用单个 crate 内的三层结构，调用方向为 `api → service → infrastructure`：

| 模块 | 职责 |
| --- | --- |
| `src/api/` | 路由和 HTTP 处理函数、请求 DTO、Bearer 解析、限流及错误响应映射 |
| `src/service/` | 认证业务流程、输入和会话校验、模型配置校验与密钥加解密 |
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

数据库权限测试位于 `../tauri-agent-app/supabase/tests/model_api_configs_rls.sql`。迁移后通过 Supabase MCP SQL 工具执行完整文件；测试在同一个事务中创建两名临时 Auth 用户，验证匿名访问、用户隔离及不可变字段，最后回滚全部数据。运行 Rust 集成测试时需允许本机回环网络；网络隔离的沙箱可能导致模拟 Supabase 请求返回 502。
