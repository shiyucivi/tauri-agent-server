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

## 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/health` | 存活状态 |
| POST | `/api/auth/login` | 邮箱密码登录 |
| POST | `/api/auth/refresh` | 刷新会话 |
| GET | `/api/auth/me` | Bearer JWT 查询当前用户 |
| POST | `/api/auth/logout` | 撤销当前会话 |

远端服务应使用 HTTPS 反向代理，并通过 `ALLOWED_ORIGINS` 明确配置前端来源。

## 测试

```powershell
cargo test --locked
```

测试使用本地模拟 Supabase，不创建云端用户。前端位于同级 `tauri-agent-app` 仓库；也可在前端目录使用 `npm run dev:server` 启动本服务。
