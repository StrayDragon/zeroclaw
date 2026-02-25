# ZeroClaw 本机安全精简部署（仅 CLI + 飞书 Feishu）

本教程面向“只在本机运行、只启用 CLI + 飞书控制端（Feishu WebSocket）”的最小配置。

> 目标：最小暴露面、默认拒绝、可控权限；不需要公网端口，也不需要 Webhook 回调。

文末附带：
- HTTP 代理与网络（进阶）
- ZeroClaw 特有配置速查（本机安全常用）
- 裸机部署风险评估（Threat Model）

---

## 0) 前提与约定

- 你需要一个可用的模型 Provider（本教程不强绑定某一家）：
  - 方案 A：本地模型（例如 Ollama）——无需云 API key
  - 方案 B：云模型（OpenRouter/OpenAI/Anthropic 等）——需要 API key 或订阅鉴权
- 飞书接入建议使用 **WebSocket 模式**：不需要公网 HTTPS 回调。
- 代理（可选）：网络不稳定时可用
  - `HTTPS_PROXY=http://127.0.0.1:20171`
  - `HTTP_PROXY=http://127.0.0.1:20171`

---

## 1) 本地编译（启用 Feishu/Lark Channel）

Feishu/Lark channel 需要编译 feature：`channel-lark`。

```bash
cd /path/to/zeroclaw

# 如遇网络问题，先开代理（可选）
export HTTPS_PROXY=http://127.0.0.1:20171
export HTTP_PROXY=http://127.0.0.1:20171

cargo build --release --locked --features channel-lark
./target/release/zeroclaw --version
```

编译产物：`./target/release/zeroclaw`

---

## 2) 生成并定位配置文件

ZeroClaw 会在首次运行时创建默认目录与配置：

```bash
./target/release/zeroclaw status
```

默认配置路径一般是：

- `~/.zeroclaw/config.toml`
- workspace：`~/.zeroclaw/workspace/`

如果你希望把配置/工作区放到一个专用目录（更“干净”/更安全），可使用环境变量固定。

> 你提到不要用 `~/zeroclaw_local`，以下以 `~/Agents/zeroclaw_local` 为例：

```bash
export ZEROCLAW_CONFIG_DIR="$HOME/Agents/zeroclaw_local"
# config.toml => $HOME/Agents/zeroclaw_local/config.toml
# workspace   => $HOME/Agents/zeroclaw_local/workspace/
```

然后再执行 `./target/release/zeroclaw status`。

---

## 3) 最小安全配置（只启用 CLI + Feishu）

编辑 `~/.zeroclaw/config.toml`（或你设置的 `ZEROCLAW_CONFIG_DIR/config.toml`），填入/保留以下关键段落。

### 3.0 Provider：OpenAI-compatible（仅配置必需项）

如果你使用 OpenAI-compatible API，推荐这样做（避免把 key 写进 config）：

```bash
# 必需：API key
export OPENAI_API_KEY="sk-xxx"

# 可选：自建/代理的 OpenAI-compatible endpoint（通常以 /v1 结尾）
export OPENAI_BASE_URL="https://your-api.example.com/v1"
```

然后在 `config.toml` 里指定 provider/model：

```toml
default_provider = "openai"
default_model = "gpt-5.2" # 也可以换成你 endpoint 上实际可用的 model id
```

> 说明：如果你不想用 `OPENAI_BASE_URL`，也可以直接在 `config.toml` 里写 `api_url = "https://.../v1"`。

### 3.1 Channels：仅 CLI + Feishu

```toml
[channels_config]
cli = true

[channels_config.feishu]
app_id = "cli_xxx"
app_secret = "xxx"

# 安全默认：空数组 = 拒绝所有人（deny-by-default）
allowed_users = []

# 群聊必须 @ 机器人 才响应；私聊不受影响
mention_only = true

# 推荐：websocket（无需公网回调）
receive_mode = "websocket"
```

`allowed_users` 需要填飞书的用户标识（通常是 open_id / union_id）。建议流程：

1. 先保持 `allowed_users = []` 启动（拒绝所有）
2. 用你自己的飞书账号给机器人发一条消息
3. 从日志里找到“未授权用户”的标识（open_id/union_id）
4. 把该值加入 `allowed_users = ["ou_xxx"]`，重启

> 注意：`allowed_users = ["*"]` 会放开所有人，只建议短期验证用。

### 3.2 Gateway：保持本机绑定（不对外开放）

即使你不使用 Web 端，建议显式固定为 localhost：

```toml
[gateway]
host = "127.0.0.1"
port = 42617
allow_public_bind = false
require_pairing = true
trust_forwarded_headers = false
```

### 3.3 Autonomy：在“非 CLI 通道”禁用高风险工具（推荐）

为了让飞书控制端更安全（即使模型被 prompt-injection 诱导也更难造成破坏），建议把高风险工具从非 CLI 通道剔除：

```toml
[autonomy]
level = "supervised"

# 非 CLI 通道（例如 Feishu）不把这些工具暴露给模型
non_cli_excluded_tools = [
  "shell",
  "file_write",
  "file_edit",
  "git_operations",
  "http_request",
  "web_fetch",
  "web_search_tool",
  "browser",
  "browser_open",
]

# 如需让子进程也使用代理（例如 shell 里 curl），允许透传代理环境变量名
shell_env_passthrough = ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"]
```

#### 3.3.1（可选）更强的“白名单”策略：只允许少量工具

如果你觉得“黑名单 excluded_tools”不够可控（例如将来新增工具会默认暴露给飞书），可以改用白名单：

```toml
[autonomy]
level = "supervised"

# 非 CLI 通道（Feishu 等）只允许这些工具（空数组 = 不启用白名单；["*"] = 允许全部）
non_cli_allowed_tools = [
  "memory_recall",
  "memory_store",
  "model_routing_config",
  # 如你启用了 Vibe Kanban MCP 集成，可加上：
  # "vibe_kanban",
]

# deny wins：白名单之后仍会应用 excluded（可留空）
non_cli_excluded_tools = []
```

### 3.4 代理（可选，但建议）

如果你希望 **Feishu/Lark 的出站 HTTP** 也稳定走代理，推荐写入 config（比临时 export 更一致）：

```toml
[proxy]
enabled = true
scope = "zeroclaw"
http_proxy = "http://127.0.0.1:20171"
https_proxy = "http://127.0.0.1:20171"
no_proxy = ["127.0.0.1", "localhost"]
```

> 说明：`[proxy]` 主要影响 ZeroClaw 内部的 HTTP client（例如调用飞书开放平台的 REST API）。
> Feishu 的 WebSocket 长连接是否可经由 HTTP 代理，取决于网络环境；如遇 WS 连接失败，见文末 §7。

---

## 3.5（可选）配置 Vibe Kanban MCP：让飞书能“分配任务/验收”

ZeroClaw 现在提供一个可选工具 `vibe_kanban`，通过 **MCP stdio** 调用 Vibe Kanban 的 `mcp_task_server`（位于 `../vibe-kanban`）。

### 3.5.1 编译 ZeroClaw（开启 MCP 工具）

```bash
cargo build --release --locked --features channel-lark,tool-vibe-kanban
```

### 3.5.2 配置 `config.toml`

```toml
[vibe_kanban]
enabled = true
command = "cargo"
args = ["run", "-q", "-p", "server", "--bin", "mcp_task_server"]
cwd = "../vibe-kanban"
timeout_secs = 30
```

### 3.5.3 让飞书可用该工具（推荐配合白名单）

```toml
[autonomy]
non_cli_allowed_tools = ["memory_recall", "memory_store", "vibe_kanban"]
```

然后重启：

```bash
./target/release/zeroclaw channel start
```

---

## 4) 启动（只跑 Channels）

只想用 CLI + Feishu 控制，不需要 Web 端时：

```bash
# 如遇网络问题可临时加代理（可选）
HTTPS_PROXY=http://127.0.0.1:20171 HTTP_PROXY=http://127.0.0.1:20171 \
  ./target/release/zeroclaw channel start
```

你也可以用 daemon（包含 gateway + channels + scheduler 等）：

```bash
./target/release/zeroclaw daemon
```

---

## 5) 有没有 Web 端？

有。Gateway 内置 Web Dashboard（静态资源编译进二进制，默认路径 `/`，API 前缀 `/api/*`，并有 `/ws/chat`）。

本机安全用法（仍只绑定 localhost）：

```bash
./target/release/zeroclaw gateway
```

然后访问：

- `http://127.0.0.1:42617/`

首次会要求你输入终端输出的 **6 位配对码**完成 pairing，之后浏览器会保存 bearer token。

> 如果你不想提供 Web 管理面：不要运行 `gateway`/`daemon`，只运行 `channel start` 即可。

---

## 6) 常见问题（精简版）

### 6.1 Feishu 没回复

按顺序检查：

1. `channels_config.feishu.allowed_users` 是否包含你的 open_id/union_id（空数组会拒绝所有）
2. 群聊里是否 @ 了机器人（若 `mention_only=true`）
3. 编译是否带 `--features channel-lark`
4. 网络是否可访问飞书开放平台（必要时开启代理）

### 6.2 我只想让 CLI 有“更强权限”，飞书只做控制

保留 `[autonomy].non_cli_excluded_tools` 的限制即可：CLI 仍可用完整工具面；Feishu 被收口。

---

## 7) HTTP 代理与网络（进阶，可选）

这一节专门讲清楚两类“代理”：

- **编译期代理（Cargo 下载依赖）**：影响 `cargo build` 拉取 crates / git 依赖。
- **运行期代理（ZeroClaw 出站请求）**：影响 ZeroClaw 在运行时访问 Provider / 渠道 / 工具的 HTTP 出站流量。

### 7.1 编译期：让 Cargo 走代理

最直接的方式是给命令加环境变量（对当前命令生效）：

```bash
HTTPS_PROXY=http://127.0.0.1:20171 HTTP_PROXY=http://127.0.0.1:20171 \
  cargo build --release --locked --features channel-lark
```

小提示：有些工具更偏好小写 `http_proxy/https_proxy`；如果你遇到“明明设了代理但没生效”，可以同时设置大小写两套变量。

如果你经常需要代理，可以在 shell profile 中设置，但要注意不要把它泄漏到不该走代理的场景。

### 7.2 运行期：ZeroClaw 的 `[proxy]` 配置 + 环境变量覆盖

ZeroClaw 支持两种方式：

1) 写入 `config.toml` 的 `[proxy]`（推荐：可审计、可版本化）
2) 运行时环境变量覆盖（适合临时切换）

**环境变量覆盖（优先级较高）**：

- `ZEROCLAW_PROXY_ENABLED=true|false`
- `ZEROCLAW_HTTP_PROXY` / `ZEROCLAW_HTTPS_PROXY` / `ZEROCLAW_ALL_PROXY`
- `ZEROCLAW_NO_PROXY`（逗号分隔）
- `ZEROCLAW_PROXY_SCOPE=environment|zeroclaw|services`
- `ZEROCLAW_PROXY_SERVICES=...`（逗号分隔；仅 scope=services 时使用）

另外如果你只设置了通用的 `HTTP_PROXY/HTTPS_PROXY/ALL_PROXY/NO_PROXY`，ZeroClaw 也会读取；当检测到 proxy URL 存在时，会自动启用 `proxy.enabled=true`（除非你显式设置了 `ZEROCLAW_PROXY_ENABLED=false`）。

### 7.3 `proxy.scope` 怎么选？

- `scope = "zeroclaw"`（默认）：**ZeroClaw 管理的所有 HTTP 流量**都走代理（Provider、Channel 的 REST、`http_request` 工具等）。
- `scope = "services"`：只让**选中的服务**走代理（更“精准”，也更安全）。
- `scope = "environment"`：只依赖系统环境变量（以及 ZeroClaw 可选地把 `[proxy]` 写到进程环境中）。适合你希望“所有库都按环境变量走代理”的场景。

**推荐：只让飞书出站 HTTP 走代理（更小影响面）**

```toml
[proxy]
enabled = true
scope = "services"
http_proxy = "http://127.0.0.1:20171"
https_proxy = "http://127.0.0.1:20171"
no_proxy = ["127.0.0.1", "localhost"]

# 只代理飞书（REST API）
services = ["channel.feishu"]
```

如果你还希望 Provider 也走代理，可以加上：

```toml
services = ["channel.feishu", "provider.*"]
```

> 可用的 `services` key/selector 是项目内置白名单（例如 `channel.feishu`、`provider.*`、`tool.http_request` 等）。
> 不在白名单内的 selector 会导致配置校验失败并自动禁用代理（fail fast）。

### 7.4 关于 Feishu WebSocket 和代理（重要）

飞书 WebSocket 模式需要建立到飞书域名的 **WSS 长连接**。

- `[proxy]` 配置主要作用于 ZeroClaw 内部的 HTTP client（REST API），**不保证**能让 WebSocket 长连接也走你的 HTTP 代理。
- 如果你的网络环境必须通过代理才能访问外网，且 WSS 直连被拦截，通常会表现为 WebSocket 连接失败/频繁断线。

可选解决思路（按安全优先级排序）：

1. 换到可直连飞书的网络环境（最简单、暴露面最小）
2. 使用支持 WSS 的代理/转发能力（例如系统级透明代理、或支持 `socks5h://...` 的代理），并确保进程网络能直连
3. 改用 `receive_mode="webhook"` + 安全隧道（`[tunnel] provider=...`）暴露回调（这会引入公网暴露面，务必配合 pairing、速率限制、以及最小工具面）

### 7.5 Shell 工具里的代理：为什么要 `shell_env_passthrough`？

ZeroClaw 的 `shell` 工具会对环境变量做“安全清洗”（默认只保留 `PATH/HOME/...` 等少量变量）。

如果你希望模型在 `shell` 里执行的子进程（例如 `curl`）也走代理，需要：

```toml
[autonomy]
shell_env_passthrough = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"]
```

安全提醒：只透传“功能型变量名”，不要把 `API_KEY` 之类的敏感变量加入透传列表。

---

## 8) ZeroClaw 特有配置速查（本机安全常用，可选）

### 8.1 配置与工作区目录的优先级

目录解析优先级大致是：

1. `--config-dir ...`（命令行参数）
2. `ZEROCLAW_CONFIG_DIR=...`
3. `ZEROCLAW_WORKSPACE=...`
4. `active_workspace.toml` 标记文件
5. 默认 `~/.zeroclaw/`

建议：本机部署用一个专用目录（权限更好收口），并把它加入你的备份/加密策略中。

### 8.2 只跑 Feishu + CLI：推荐的运行模式

- 只做控制端（不需要 Web Dashboard）：`zeroclaw channel start`
- 需要 Web Dashboard / API：`zeroclaw gateway`（仍建议 `127.0.0.1` 绑定）
- 一体化常驻：`zeroclaw daemon`（包含 gateway + channels + scheduler）

### 8.3 隐私与落盘：Memory / Trace

默认 memory 会 `auto_save=true`（只保存用户输入，不保存助手输出）。如果你希望更“干净”：

```toml
[memory]
backend = "none"
auto_save = false
```

同时建议保持：

```toml
[observability]
runtime_trace_mode = "none"
```

### 8.4 更强隔离：让高风险工具在 Docker 里跑（可选）

如果你允许使用 `shell` 等工具，又担心直接在宿主机执行带来风险，可考虑：

```toml
[runtime]
kind = "docker"

[runtime.docker]
image = "alpine:3.20"
network = "none"
read_only_rootfs = true
mount_workspace = true
```

注意：这需要宿主机安装并可用 Docker。网络模式 `none` 会禁止容器出网（更安全），但也会影响需要联网的命令。

### 8.5 网关与公网暴露面：Pairing / Tunnel

- 建议始终保持 `[gateway].require_pairing = true`
- 除非你明确知道自己在做什么，否则不要：
  - `gateway.host = "0.0.0.0"`
  - `gateway.allow_public_bind = true`
  - 开启 `[tunnel] provider != "none"`

### 8.6 安全“开关”：OTP 与紧急停止（E-Stop）

如果你希望对高风险动作做二次确认，可以考虑启用 OTP gating（例如 gate `shell/file_write/browser` 等）：

```toml
[security.otp]
enabled = true
method = "totp"
```

紧急停止（适合常驻 daemon 的“断路器”）：

```toml
[security.estop]
enabled = true
```

CLI 侧可用：`zeroclaw estop status` / `zeroclaw estop resume ...`

---

## 9) 裸机部署风险评估（Threat Model，可选）

如果你“直接在当前 host 裸机运行 ZeroClaw”，主要风险来自三类输入面：

1) **外部通道输入（例如飞书群聊）**：任何消息都可能是 prompt-injection（诱导模型执行工具/泄漏信息）。
2) **网关暴露（HTTP/WebSocket/API/Webhook）**：一旦对外开放，攻击面从“消息平台”扩大到“任何能连你端口的人”。
3) **高风险工具面（shell / file_write / browser / http_request）**：这决定了“被诱导”后能造成多大真实破坏。

建议的“最小可接受安全基线”（本教程已覆盖大部分）：

- 通道侧：`allowed_users = []` 起步（deny-by-default），逐个放行；群聊建议 `mention_only = true`
- 工具侧：对非 CLI 通道设置 `non_cli_excluded_tools`，收口到只读/低风险工具
- 网关侧：仅 `127.0.0.1` 绑定 + `require_pairing = true`；不启用 tunnel；不 public bind
- 运行侧：需要 shell 能力时，优先用 `runtime.kind="docker"` 做隔离；保持 `workspace_only=true`
- 数据侧：对敏感环境禁用 memory auto-save / trace 落盘；确保配置目录权限最小化（`chmod 700` 目录、`chmod 600` 配置）

如果你需要把网关暴露到局域网或公网（不推荐）：

- 先用 tunnel（例如 tailscale serve/funnel）而不是裸开端口
- pairing 必须开启；并配合更严格的速率限制与工具冻结/OTP gating
- 把 ZeroClaw 跑在专用 VM/容器/专用用户账号下，避免影响宿主机核心数据

---

## 10) 功能概览（快速地图，可选）

为了便于你判断“哪些能力该开/不该开”，这里按子系统做一个功能速览：

- CLI：`zeroclaw agent` 交互式对话 / 单条 `--message`；`zeroclaw status/doctor` 健康与诊断
- Gateway（Web 端）：Web Dashboard（静态页面）+ `/api/*` + `/ws/chat` + webhook；支持 pairing、速率限制、metrics/SSE
- Channels（消息平台）：支持多种平台（本教程只用 `feishu`）；部分 channel 受编译 feature 控制（例如 `channel-lark`）
- Tools（模型可调用能力）：`shell`、文件读写/编辑、`git_operations`、`http_request`、`web_fetch`、`web_search_tool`、`browser`、cron/memory 等；**这是裸机风险的核心来源**
- Memory：多后端（`sqlite/markdown/postgres/qdrant/lucid/none`），可配置 auto-save、保留策略、embedding、response cache、snapshot
- Runtime：`native` 或 `docker`（用于隔离执行环境，尤其是 `shell`）
- Scheduler/Cron：定时/周期任务管理（`zeroclaw cron ...`）
- Security：pairing、沙箱/资源限制、OTP gating、E-Stop、审计/策略（见 `config schema` 与 `docs/security/*`）

进一步的权威参考：
- 命令与配置：`docs/commands-reference.md`、`docs/config-reference.md`
- 渠道：`docs/channels-reference.md`
