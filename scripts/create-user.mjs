import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { parseEnv } from "node:util";
import { fileURLToPath } from "node:url";

const serverDirectory = new URL("../", import.meta.url);
const variables = {};
for (const path of [new URL("../../tauri-agent-app/src-tauri/.env", import.meta.url), new URL("../.env", import.meta.url)]) {
  if (existsSync(path)) Object.assign(variables, parseEnv(readFileSync(path, "utf8")));
}
Object.assign(variables, process.env);
const email = process.argv[2]?.trim();
const key = variables.SUPABASE_SECRET_KEY;
const baseUrl = variables.SUPABASE_URL;
if (!email || !email.includes("@")) {
  console.error("用法：node scripts/create-user.mjs 用户邮箱");
  process.exit(1);
}
if (!key?.startsWith("sb_secret_")) {
  console.error("请先在 .env 设置 SUPABASE_SECRET_KEY。它只用于此管理员脚本，登录服务不需要此密钥。");
  process.exit(1);
}
const url = new URL(baseUrl);
if (url.protocol !== "https:" || !/^[a-z0-9-]+\.supabase\.co$/.test(url.hostname)
  || url.username || url.password || url.search || url.hash || url.pathname !== "/") {
  throw new Error("SUPABASE_URL 必须是 Supabase 官方项目的 HTTPS 根地址。");
}

const credentialsPath = new URL("test-user.local", serverDirectory);
if (existsSync(credentialsPath)) {
  console.error(`凭据文件已存在：${fileURLToPath(credentialsPath)}。为避免覆盖现有用户密码，已停止。`);
  process.exit(1);
}
const password = `${randomBytes(24).toString("base64url")}aA1!`;
const credentials = { email, password, status: "pending" };
// Save before creating the user so a network interruption cannot lose its password.
writeFileSync(credentialsPath, JSON.stringify(credentials, null, 2) + "\n", { mode: 0o600, flag: "wx" });
try {
  const response = await fetch(new URL("/auth/v1/admin/users", url), {
    method: "POST", redirect: "error", signal: AbortSignal.timeout(20000),
    headers: { apikey: key, "Content-Type": "application/json" },
    body: JSON.stringify({ email, password, email_confirm: true, user_metadata: { display_name: email.split("@")[0] } }),
  });
  if (!response.ok) throw new Error(`用户创建失败，HTTP ${response.status}。请在控制台核对账号是否已存在；脚本不会覆盖现有账号。`);
  const user = await response.json();
  writeFileSync(credentialsPath, JSON.stringify({ ...credentials, status: "created", user_id: user.id }, null, 2) + "\n", { mode: 0o600 });
  console.log(`已创建用户：${email}\n初始密码保存在被 Git 忽略的本机文件：${fileURLToPath(credentialsPath)}`);
} catch (error) {
  console.error(error instanceof Error ? error.message : "用户创建失败。");
  console.error("本机凭据文件保留为 pending。请先核对远端结果，避免重复创建。");
  process.exitCode = 1;
}
