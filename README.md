# FofaEyes

FOFA 搜索 API 参数化客户端。从浏览器抓包还原请求流程，逆向签名算法，实现**参数可控、零依赖**的 Python 脚本。

## 特性

- **参数可控**：搜索词、过滤条件、任意 API 参数均可自定义
- **零依赖**：纯 Python 标准库，无需 `pip install`
- **签名已验证**：与 fofa.info 前端真实签名逐字节一致
- **通用请求**：支持任意 FOFA API 端点

## 快速开始

### 1. 配置凭证

凭证从环境变量读取（不要写进代码或提交到仓库）：

```bash
export FOFA_TOKEN='<fofa_token JWT>'       # 从浏览器 Cookie 中提取
export FOFA_COOKIE='<完整 Cookie 字符串>'   # 可选，建议提供
```

如需代理：

```bash
export HTTPS_PROXY=http://127.0.0.1:10808
export HTTP_PROXY=http://127.0.0.1:10808
```

### 2. 运行

```bash
# 搜索统计
python3 fofa_client.py stats --query 'app="Sub2API"'
python3 fofa_client.py stats --query 'app="nginx"' --filter-type last_year --pretty

# 搜索提示
python3 fofa_client.py tip --query 'app="nginx"'

# 风险计数
python3 fofa_client.py fraud --query 'app="Sub2API"'

# 用户信息 / 权限
python3 fofa_client.py profile
python3 fofa_client.py perm

# 通用调用：任意端点 + 任意参数
python3 fofa_client.py raw --param path=search/stats --param 'qbase64=...' --param filter_type=last_year
```

### 3. 作为模块导入

```python
from fofa_client import FofaClient

client = FofaClient()
result = client.stats('app="Sub2API"', filter_type='last_year')
print(result['data']['size'])

# 批量查询
for q in ['app="nginx"', 'port="8080"', 'title="Admin"']:
    print(q, client.stats(q)['data']['size'])
```

## Rust 客户端（搜索结果列表）

`rust-client/` 是参数可控的 Rust 版客户端，支持**搜索结果列表**（Python 版只覆盖统计类接口）。

```bash
cd rust-client

# 1. 配置凭证（保存到平台标准配置目录，见下方「跨平台说明」）
cargo run --release -- config set-token '<fofa_token JWT>'
cargo run --release -- config set-cookie '<完整 Cookie>'   # 可选
cargo run --release -- config show                          # 脱敏查看
cargo run --release -- config clear                         # 清空

# 2. 单次查询（表格展示结果列表）
cargo run --release -- -q 'app="nginx"' -p 1 -s 10

# 时间过滤
cargo run --release -- -q 'app="nginx"' -f last_year

# 自定义时间范围（API 参数：filter_type=custom + filter_start_time / filter_end_time）
cargo run --release -- -q 'app="nginx"' --filter-start 2026-11-01 --filter-end 2026-12-01

# 交互模式：n 下一页 / p 上一页 / q 退出
cargo run --release -- -i

# 原始 JSON 输出
cargo run --release -- -q 'app="nginx"' --json

# 自检：验证 RSA 签名与抓包一致（无需 token）
cargo run --release -- --verify-sign
```

凭证加载优先级：`--token` 参数 > 环境变量 `FOFA_TOKEN` > 当前启用账号。
Cookie 同理（`--cookie` > `FOFA_COOKIE` > 当前启用账号）。配置文件权限 0600，不会提交到仓库。

配置文件已升级为 v2 多账号格式（`version` / `active` / `accounts`）；旧版单账号文件
`{"token": ..., "cookie": ...}` 会在首次读取时自动迁移为「默认账号」，不会丢失凭证。

结果列表接口：`GET /search`，参数 `qbase64` / `page` / `size` / `filter_type`，
来自 fofa.info 结果页 chunk `CNb26Oz5.js`（导出函数 `Go`）。支持 `HTTPS_PROXY` 环境变量。

核心模块 `client.rs` / `config.rs` / `signer.rs` 已通过 `rust-client/src/lib.rs` 导出为共享库，
CLI 与 GUI 复用同一套签名与请求逻辑，不重复实现协议。

## Tauri + React 桌面版（GUI）

`tauri-app/` 是基于 Tauri v2 + React + TypeScript 的桌面界面，提供查询语法输入、时间过滤
（含自定义日期范围）、批量页数查询、分页结果表格与页码跳转、多账号凭据管理与首页切换、
额度展示、结果下载、MCP 接口、网络代理与签名自检。查询输入框的 `app="nginx"` 只是占位示例，不会作为默认值实际提交。
GUI 与 CLI 共用同一份凭证文件，路径随平台而定（见下方「跨平台说明」）。

```bash
cd tauri-app
npm install

# 开发模式：先启动 Vite，再编译 Rust 并打开窗口
npm run tauri dev

# 构建 macOS .app / .dmg
npm run tauri build
```

实现说明：

- Rust 侧 `src-tauri/src/commands.rs` 暴露 `search` / `get_config` / `save_config` /
  `clear_config` / `list_accounts` / `add_account` / `update_account` / `delete_account` /
  `set_active_account` / `get_quota` / `get_proxy` / `set_proxy` / `search_batch` /
  `save_text_file` / `verify_signature` / `get_routing` / `set_routing` / `clear_cooldown`；
  耗时搜索都在阻塞线程池中执行，避免卡住界面。
- 自定义时间范围通过 API 参数实现：`filter_type=custom&filter_start_time=YYYY-MM-DD&filter_end_time=YYYY-MM-DD`，
  与查询语法无关；这些参数同样参与 RSA 签名，起止日期按界面原样传入。
- 分页总数取 `data.page.total`，页码取 `data.page.num`，每页条数取 `data.page.size`。
- 时间过滤旁可设置「页数」（默认 1，最多 50）和「每页条数」；搜索会连续请求这些页（页间 2 秒间隔），结果按页缓存并展示第 1 页。翻回已访问页时直接复用缓存，切换账号会清空缓存。
- 遇到 `429 / 45012 请求速度过快` 会自动退避重试（2s、4s、8s、16s，最多 4 次），仍然失败才报错。
- 「下载」按当前条件重新批量查询并导出；「导出缓存」直接汇总当前缓存结果。两者都弹出系统保存对话框，可保存为 TXT 或 CSV，写文件由 `save_text_file` 命令完成。
- 额度展示为「已用 / 额度」：分子来自 `GET /v1/m/data_usage/month` 的 `data.*`，
  分母来自 `GET /v1/m/profile` 的 `data.info.data_limit.*`；每次查询后自动刷新，并显示本次查询消耗的 F 点。
- 网络代理在「设置 → 网络代理」中配置，支持 `http://`、`https://`、`socks5://`，对搜索、额度、账号等所有 FOFA 请求生效。代理地址保存在凭证文件的 `proxy` 字段（空字符串表示关闭），显式配置优先于环境变量；修改后下一次请求即生效。
- 浏览器指纹在「设置 → 浏览器指纹」中切换（详见下节），档位保存在同一文件的 `profile` 字段。
- 签名密钥通过 `include_str!` 编译进共享库，GUI 运行时不依赖仓库目录中的 `signing_key.pem`。
- 前端只通过 Tauri IPC 调用 Rust，凭证不进入 WebView 之外的存储。
- 首次使用请在「账号管理」中新建账号并保存 token；未配置时匿名请求可能触发 FOFA 风控。

### 账号调度（路由 / 分流）

「设置 → 账号管理」顶部有**自动路由**和**账号分流**两个开关（互斥，只能开一个或都不开）。

**自动路由**：适合日常单页/少量查询，配合**冷却时长**（默认 60 秒）：

- 开启后，查询时按「**默认账号 → 当前账号 → 其余账号（按添加顺序）**」遍历整个账号池
  （可含任意多个账号），逐个尝试；
- **限流**（`429` / `45012`）先等待 2 秒**重试 1 次**，仍失败才进入冷却；
- 其他业务错误（`code != 0`，如 `-3000` IP 异常）或请求报错（含 `403 / 风控 / 禁止` 等关键字）
  则立即把该账号**置入冷却期**（写入 `cooldown_until` 时间戳），随后切换到下一个可用账号；
- 冷却期内、无 token、**额度用完**的账号都会被跳过；冷却过期后自动恢复，也可手动解除；
- 查询成功后会刷新该账号的额度状态；账号列表显示「可用 / 额度用完 / 冷却中 / 无凭证」，
  可点「刷新状态」批量检测所有账号；
- 「设为默认」按钮指定默认账号（路由优先使用），「清除默认」回退到当前账号优先；
- 至少配置两个有 token 的账号才有切换效果；关闭路由后退化为单账号查询，失败不会冷却、不会切换。

**账号分流**：适合多页批量查询。开启后按页数把请求**均匀轮转分配**给每个账号
（第 i 页优先给 `accounts[i % N]`，N = 可用账号数），最终**汇总所有页结果**展示：
- 若某账号请求失败或风控，该页**顺位**到下一个可用账号重试，失败账号按同一冷却策略处理；
- 本批次内已失败的账号后续页直接跳过；某页所有账号都失败时该页无结果，其余页正常返回；
- 分流只对**批量查询**（页数 > 1）有意义；单页查询仍用当前账号；
- 冷却中、额度用完、无 token 的账号不参与分配；候选顺序同路由（默认 > 当前 > 其余）。

额度口径：查询次数(`web_query`)或数据条数(`web_data`)任一 `used >= limit`（`limit > 0`）即判为用完，
`-1` 表示不限。状态持久化保存，新账号/跨月默认满额度，以下次查询或手动刷新后的结果为准。

CLI 对应命令：

```bash
fofa-search config status             # 列出账号状态（可用/额度用完/冷却）
fofa-search config default <账号ID>   # 设为默认账号
fofa-search config default            # 查看默认账号
fofa-search config default clear      # 清除默认账号
fofa-search config routing on|off     # 路由开关（与分流互斥）
fofa-search config split on|off       # 分流开关（与路由互斥）
fofa-search config cooldown 60        # 冷却时长（秒）
fofa-search config clear-cooldown [账号ID]   # 解除冷却
```

CLI 在路由开启且未用 `--token` / `--cookie` 手动覆盖时生效；GUI 查询与 MCP 的 `fofa_search`
同样走路由逻辑。限流重试策略统一为 1 次（GUI/CLI/MCP 一致）。

MCP 新增 `fofa_set_mode`（`mode: routing|split|none`），`fofa_get_routing` 返回中带 `mode`。

配置格式升级为 `version: 6`，store 级新增 `routing` / `split` / `cooldown_seconds` / `default_id`，
账号级新增 `cooldown_until` / `quota_exhausted` / `quota_month`；旧配置缺字段时按默认值处理，
无需迁移。路由与分流互斥由 `save_routing` / `save_split` 保证，加载时会兜底纠正。

### 浏览器指纹

HTTP 层从 ureq 换成 [wreq](https://github.com/0x676e67/wreq)（BoringSSL）+
[wreq-util](https://github.com/0x676e67/wreq-util)，模拟范围包括：

| 层面 | 实现方式 |
|---|---|
| TLS 指纹（JA3 / JA4） | BoringSSL 按档位下发密码套件、扩展集、椭圆曲线与 ALPS 顺序 |
| HTTP/2 指纹 | 自定义 SETTINGS 帧、WINDOW_UPDATE、伪首部顺序、优先级树（Akamai 指纹一致） |
| 请求头集合 | UA、`sec-ch-ua` / `sec-ch-ua-mobile` / `sec-ch-ua-platform`、`sec-fetch-*`、`priority`、`accept-encoding` 成套下发 |
| 请求头顺序 | `OrigHeaderMap` 固定为浏览器实际顺序：`sec-ch-ua*` → `user-agent` → `accept` → `sec-fetch-*` → `accept-encoding` → `accept-language` → `priority` |
| 协议协商 | ALPN 优先 h2 |

可选档位（`--profiles` 可列出，界面上是下拉框）：

```
chrome131  chrome136（默认）  chrome142  chrome149  edge142
firefox135 firefox151  safari18.5  safari26.4
random（按市占加权）  headers（仅请求头，不模拟 TLS）
```

同一 Chrome 大版本内 TLS/h2 指纹一致、只有 UA 随版本变化，这与真实浏览器一致。
仍不执行 JavaScript，因此 canvas / WebGL / 字体等 JS 层指纹不存在。

自检命令（会请求 `tls.peet.ws` 回显服务端看到的指纹，走当前代理）：

```bash
cargo run --example fingerprint_probe            # 全部档位
cargo run --example fingerprint_probe -- chrome136
```

界面上「设置 → 浏览器指纹 → 自检指纹」做同一件事。实测参考值：

| 档位 | JA4 | h2 Akamai |
|---|---|---|
| chrome136 | `t13d1516h2_8daaf6152771_d8a2da3f94cd` | `52d84b11737d980aef856699f885ca86` |
| firefox151 | `t13d1717h2_5b57614c22b0_3cbfd9057e0d` | `6ea73faa8fc5aac76bded7bd238f6433` |
| safari26.4 | `t13d2014h2_a09f3c656075_e42f34c56612` | `c52879e43202aeb92740be6e8c86ea96` |

#### 按账号独立配置

每个账号可以单独指定指纹档位，切换账号时自动使用那个账号的档位——适合多账号轮换、避免共用同一指纹被关联。

- **GUI**：「设置 → 账号管理」里新建/编辑账号时直接选指纹；「设置 → 浏览器指纹」页签配置的是**当前账号**的档位，并标注来源是账号独立设置、继承全局档还是内置默认档。账号列表里也会显示每个账号实际生效的档位。
- **CLI**：优先级为 `--profile` 命令行参数 > 当前账号独立档位 > 全局兜底档位 > 内置默认档。
- **MCP**：`fofa_set_profile` 传 `account` 参数可指定账号 id，不传则作用于当前账号；传空字符串表示清除该账号的独立设置（回退全局/默认）。

配置文件中每个账号的 `profile` 字段独立存储，旧配置文件没有该字段时自动视为「继承全局」，无需迁移：

```json
{
  "version": 3,
  "active": "acct_1",
  "profile": "chrome136",
  "accounts": [
    { "id": "acct_1", "name": "工作账号", "token": "...", "cookie": "", "profile": "chrome142" },
    { "id": "acct_2", "name": "备用账号", "token": "...", "cookie": "", "profile": "firefox151" },
    { "id": "acct_3", "name": "继承全局", "token": "...", "cookie": "", "profile": "" }
  ]
}
```

上例中 `acct_1` 用 chrome142、`acct_2` 用 firefox151、`acct_3` 继承全局的 chrome136。

CLI 也支持临时覆盖：`fofa-search -q 'app="nginx"' --profile firefox151`。

### MCP 接口

主界面右上角有独立的 MCP 开关；点击旁边的齿轮按钮进入「设置」，其中包含「账号管理」「MCP」「网络代理」「浏览器指纹」四个页签。MCP 服务默认关闭，开启后只监听本机：

```
http://127.0.0.1:3333/mcp
```

端口可在界面修改（1024–65535）。协议为 HTTP POST JSON-RPC 2.0，兼容 MCP `initialize` /
`tools/list` / `tools/call`。提供的工具：

| 工具 | 说明 |
|---|---|
| `fofa_search` | 按 FOFA 语法查询，支持 `query` / `pages` / `size` / `filter_type` / `filter_start_time` / `filter_end_time` |
| `fofa_get_quota` | 获取额度与本月用量 |
| `fofa_list_accounts` | 列出已配置账号（脱敏） |
| `fofa_get_last_result` | 获取最近一次批量查询结果 |
| `fofa_fingerprint` | 查看当前账号生效档位；`probe: true` 时自检 JA3/JA4 与请求头顺序 |
| `fofa_set_profile` | 切换指纹档位；可选 `account` 参数指定账号（不传为当前账号） |
| `fofa_get_routing` | 查看路由配置与各账号冷却状态 |
| `fofa_set_routing` | 设置路由开关与冷却时长；`clear_cooldown: "all"` 或账号 id 可解除冷却 |
| `fofa_set_mode` | 设置调度模式：`mode: routing|split|none`（互斥） |
| `fofa_set_default_account` | 设置默认账号（路由优先）；不传 `account` 表示清除 |
| `fofa_refresh_account_status` | 刷新并列出各账号额度/冷却状态 |
| `fofa_verify_signature` | 签名自检 |

Agent 配置示例（Streamable HTTP / URL 方式）：

```json
{
  "mcpServers": {
    "fofaeyes": {
      "url": "http://127.0.0.1:3333/mcp"
    }
  }
}
```

## 跨平台说明（macOS / Windows / Linux）

CLI 与 GUI 共用同一套 Rust 核心，已在 macOS 与 Windows 两个目标上做兼容处理：

### 凭证与配置路径

按各平台的标准配置目录存放，路径由 `config_path()` 统一计算，全程用 `PathBuf::join`，
不手写 `/` 或 `\`：

| 平台 | 配置目录 | 说明 |
|---|---|---|
| Windows | `%APPDATA%\fofa-search\credentials.json` | 回退 `USERPROFILE\.config`；Windows 通常没有 `HOME` |
| macOS | `~/.config/fofa-search/credentials.json` | 尊重 `XDG_CONFIG_HOME` |
| Linux | `$XDG_CONFIG_HOME/fofa-search/credentials.json` | 未设置时为 `~/.config/...` |

- 旧版本固定在 `~/.config/fofa-search/credentials.json` 的配置会在首次读取时**自动迁移**到新路径（只复制、不删除原文件）。
- Unix 上凭证文件权限为 `0600`；Windows 由用户目录 ACL 保护，无八进制权限概念（`config show` 在 Windows 下不打印权限位）。
- `config path` 子命令可直接打印当前平台的实际路径；GUI 窗口底部状态栏也会显示。

### 编译与运行

- **签名密钥**：通过 `include_str!` 编译进共享库；CLI 优先读取磁盘上的 `signing_key.pem`，找不到时回退内置密钥，因此发布后脱离源码目录也能运行。
- **构建依赖**：HTTP 层使用 wreq（BoringSSL）。Windows 原生编译需要安装 **CMake** 与 **MSVC 构建工具**（BoringSSL 在 Windows 上会关闭汇编支持）；macOS 需要 Xcode 命令行工具。
- **Windows 特性**：GUI Release 构建带 `windows_subsystem = "windows"`，不弹出控制台窗口；MCP 服务仅监听 `127.0.0.1`。
- **代理 / 环境变量**：同时识别 `HTTPS_PROXY`/`https_proxy`/`HTTP_PROXY`/`http_proxy`；`FOFA_TOKEN`、`FOFA_COOKIE`、`FOFA_BASE` 在三个平台行为一致。

### 应用图标

图标直接取自界面左上角的品牌标记（「椭圆环 + 中心圆点」的极简眼睛），
放大精修后放到圆角背景上。矢量源文件位于
`tauri-app/src-tauri/icons/icon-macos.svg` 与 `icon-windows.svg`，绿色渐变延续品牌色。

- macOS：连续曲率的 squircle 圆角，四周留标准边距，打包进 `icon.icns`（含全部 Retina 尺寸）。
- Windows：近全幅圆角，打包进 `icon.ico`（16 / 24 / 32 / 48 / 64 / 128 / 256 多尺寸），保持视觉一致。

需要重新生成时（需 `librsvg` 与 macOS `iconutil`）：

```bash
cd tauri-app/src-tauri/icons
python3 build_icons.py
```

## 文件结构

| 文件 | 说明 |
|---|---|
| `fofa_client.py` | Python 核心客户端：RSA 签名 + 统计类 API + CLI |
| `rust-client/` | **Rust 共享库 + CLI**：RSA 签名 + 搜索结果列表 + 表格展示 |
| `rust-client/src/lib.rs` | 共享核心库入口：导出 `client` / `config` / `signer` |
| `rust-client/src/config.rs` | 多账号凭证存储（v2 格式，兼容旧版单账号） |
| `tauri-app/` | **Tauri v2 + React 桌面版**：复用 Rust 核心的 GUI |
| `signing_key.pem` | 从 fofa.info 公开前端解密的签名私钥（Python / Rust / GUI 共用） |
| `TECH_DESIGN.md` | **完整技术方案**：抓包分析、签名逆向全过程、算法原理、验证结果 |
| `README.md` | 本文件 |
| `.gitignore` | 忽略凭证文件 |
| `examples/` | 使用示例 |

## 验证结果

| 端点 | 参数 | 结果 |
|---|---|---|
| `stats` | `app="Sub2API"` | code:0, 164,934 条 / 95,850 IP |
| `stats` | `app="nginx"` | code:0, 1,173,623,036 条 / 82,871,729 IP |
| `profile` | — | code:0 |
| `tip` | `app="nginx"` | code:0 |

签名算法复现与抓包真实 sign 逐字节一致（344 字符）。

## 安全提示

- 脚本**不含真实 token**，凭证全部从环境变量读取
- `signing_key.pem` 是 fofa.info 公开前端下发的密钥，仅用于复现公开接口协议
- 请勿将真实凭证写入代码或提交到仓库
- FOFA 官方若变更签名算法或密钥，脚本需同步更新

详细技术细节见 [TECH_DESIGN.md](TECH_DESIGN.md)。
